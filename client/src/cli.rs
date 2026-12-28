//! Command line.
//!
//! ```text
//! desksteer windows [--json]                                  the windows a task can be given
//! desksteer run --app com.apple.calculator "compute 47 + 58"  open (or reuse) a window of the app and work in it
//! desksteer run --window PID:WINDOW_ID "..."                  work in a window that is already open
//! desksteer doctor                                            what the Driver answers, in shape: for checking a set-up
//! ```
//!
//! With `--events` every step is printed as one JSON object per line. SIGINT or SIGTERM stops the task: nothing more is
//! sent to the desktop after the signal. Environment: see the `engine` and `driver` modules.
//!
//! The Driver is looked for as the app looks for it (see the `driver` module). A copy of this program inside
//! Desksteer.app therefore starts the Driver that comes with the app, embedded, and the system then counts
//! Accessibility and Screen Recording for the program this one was started from: the terminal.
//!
//! Some steps are the user's: entering a password, and (unless `--no-confirm` is given) allowing a click that sends,
//! deletes, pays or publishes, or a key that may press such a control. `run` then prints one line on stderr and reads one line from stdin: empty or `y` = go
//! on, `n` = no, `q` = stop the task. When stdin is not a terminal nobody can answer, and the answer is no.
//!
//! This program does not read the settings file, so the window's `limits` setting does not reach it. It works in the
//! window it is given, whatever the app (an app without a policy of its own gets the default one), and keeps every
//! app's own policy; `--no-confirm` is its only switch.
//!
//! Port of `prototype/desksteer/__main__.py`, except `doctor`, which the prototype does not have.

use std::io::{BufRead, IsTerminal, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::Duration;

use crate::agent_loop::{run_task_with, Answer, Hooks, Need};
use crate::driver::{hide, is_secure, Driver, Kind, Win};
use crate::engine::Engine;
use crate::json::{first_truthy, py_eq, Json};
use crate::policy::{policy_for, Policy};
use crate::session::{granted, pick_window};
use crate::text::strip;

const USAGE: &str = "usage: desksteer windows [--json]
       desksteer run (--app BUNDLE | --window PID:WINDOW_ID) [--open PATH] [--endpoint URL] [--model NAME] [--events]
                     [--no-confirm] [--title NAME] [--short [--short-model NAME]] TASK
       desksteer doctor";

const HELP: &str = "
windows   list the windows a task can be given
  --json                 print the list as JSON

run       run one task on one app window
  --app BUNDLE           bundle id, for example com.apple.calculator
  --window PID:WINDOW_ID an open window, as printed by `windows`
  --open PATH            with --app: a file or folder to open (may be repeated)
  --endpoint URL         overrides DESKSTEER_ENDPOINT
  --model NAME           overrides DESKSTEER_MODEL
  --events               print one JSON object per step
  --no-confirm           do not ask before a click or a key that sends, deletes, pays or publishes
  --title NAME           the task ends when the window's title is no longer NAME (may be repeated: any of them),
                         for example a Finder window that is to stay in one folder
  --short                ask one short question first: a request that is one action on one listed element is
                         done from its one-line reply, once the window shows it; a request that names something
                         the window does not have ends there
  --short-model NAME     with --short: the model the short questions go to (default: the model of the task)

doctor    print, as JSON, which Driver is used and the shape of what it answers: its permissions, the window in
          front, one read of that window and what changed since. Nothing is sent to any window, and no value of a
          password field, serial number or hardware UUID is printed.

Inside Desksteer.app this program uses the Cua Driver that comes with the app, and macOS then counts Accessibility
and Screen Recording for the terminal it is started from.

The settings file of the window is not read here: its \"limits\" setting changes nothing for this program, which
works in the app it is given under that app's own policy.";

/// Set by SIGINT and SIGTERM; the loop asks for it before every turn and every command.
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_signal: i32) {
    STOP.store(true, Ordering::SeqCst); // storing to an atomic is all a signal handler may safely do here
}

extern "C" {
    /// signal(3) of the C library: the one call needed to catch the two signals, declared here instead of
    /// taking a dependency for it.
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

fn catch_stop_signals() {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    // SAFETY: `signal` is the C library's function with this signature on every Unix; the handler only stores to an atomic.
    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
    }
}

/// Print one line. When nobody reads the output any more (a closed pipe), the task is stopped.
fn say(line: &str) {
    let mut out = std::io::stdout();
    if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
        STOP.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct RunArgs {
    pub app: Option<String>,
    pub window: Option<(i64, i64)>,
    pub open: Vec<String>,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub events: bool,
    pub no_confirm: bool,
    /// the titles the window may show; none: any
    pub titles: Vec<String>,
    /// one short question before the first request ([`crate::short`])
    pub short: bool,
    /// the model the short questions go to, when it is not the model of the task
    pub short_model: Option<String>,
    pub task: String,
}

#[derive(Debug, PartialEq)]
pub enum Cli {
    Help,
    Windows { json: bool },
    Run(RunArgs),
    Doctor,
}

/// The arguments after the program name -> what to do, or a usage error.
pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut it = args.iter();
    let cmd = it.next().ok_or("a command is required: windows, run or doctor")?;
    if cmd == "-h" || cmd == "--help" {
        return Ok(Cli::Help);
    }
    if cmd != "windows" && cmd != "run" && cmd != "doctor" {
        return Err(format!("unknown command {cmd:?} (choose from windows, run, doctor)"));
    }
    let (mut run, mut json, mut tasks, mut only_positional) = (RunArgs::default(), false, Vec::new(), false);
    while let Some(arg) = it.next() {
        if only_positional || !arg.starts_with('-') || arg == "-" {
            tasks.push(arg.clone());
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next().cloned()).ok_or(format!("{name} needs a value"));
        match (cmd.as_str(), name) {
            (_, "-h" | "--help") => return Ok(Cli::Help),
            (_, "--") => only_positional = true,
            ("windows", "--json") => json = true,
            ("run", "--app") => run.app = Some(value()?),
            ("run", "--window") => {
                let v = value()?;
                let ids = v.split_once(':').and_then(|(p, w)| Some((p.trim().parse().ok()?, w.trim().parse().ok()?)));
                run.window = Some(ids.ok_or(format!("--window needs PID:WINDOW_ID, got {v:?}"))?);
            }
            ("run", "--open") => run.open.push(value()?),
            ("run", "--endpoint") => run.endpoint = Some(value()?),
            ("run", "--model") => run.model = Some(value()?),
            ("run", "--events") => run.events = true,
            ("run", "--no-confirm") => run.no_confirm = true,
            ("run", "--title") => run.titles.push(value()?),
            ("run", "--short") => run.short = true,
            ("run", "--short-model") => run.short_model = Some(value()?),
            _ => return Err(format!("unknown option {name}")),
        }
    }
    if cmd != "run" {
        let cli = if cmd == "doctor" { Cli::Doctor } else { Cli::Windows { json } };
        return if tasks.is_empty() { Ok(cli) } else { Err(format!("unexpected argument {:?}", tasks[0])) };
    }
    match (run.app.is_some(), run.window.is_some()) {
        (true, true) => return Err("--app and --window cannot be used together".into()),
        (false, false) => return Err("one of --app and --window is required".into()),
        _ => {}
    }
    if tasks.len() != 1 {
        return Err(if tasks.is_empty() { "the task is required".to_string() } else { format!("unexpected argument {:?}", tasks[1]) });
    }
    run.task = tasks.remove(0);
    Ok(Cli::Run(run))
}

/// A need in one plain line for the terminal.
pub fn need_line(need: &Need) -> String {
    let name = if need.name.is_empty() { "(no name)" } else { need.name.as_str() };
    let app = if need.app.truthy() { need.app.py_str() } else { "the app".to_string() };
    if need.kind == "password" {
        format!("your turn: enter the password in \"{name}\" ({app}), then press Return here [Return = done, n = not entered, q = stop the task]")
    } else if let Some(controls) = &need.controls {
        // a key: what it may press, as far as the window shows
        let names: Vec<String> = controls.iter().map(|n| format!("\"{n}\"")).collect();
        let may = if names.is_empty() { String::new() } else { format!(" It may press {}.", names.join(", ")) };
        format!("your turn: allow the key {name} (`{}`) in {app}?{may} [Return or y = yes, n = no, q = stop the task]", need.line.as_deref().unwrap_or(""))
    } else {
        format!("your turn: allow `{}` on \"{name}\" ({app})? [Return or y = yes, n = no, q = stop the task]", need.line.as_deref().unwrap_or(""))
    }
}

/// The user's answer from one line of input ("" without a line end: the input ended, which is a no).
pub fn read_answer(line: &str) -> Answer {
    if line.is_empty() {
        return Answer::Decline;
    }
    match strip(line).to_lowercase().as_str() {
        "" | "y" => Answer::Proceed,
        "q" => Answer::Stop,
        _ => Answer::Decline,
    }
}

/// Print the need on stderr and read the answer from stdin; without a terminal nobody can answer: no.
fn ask_user(need: &Need) -> Answer {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        eprintln!("desksteer: {} (no terminal: answered no)", need_line(need));
        return Answer::Decline;
    }
    eprint!("desksteer: {} ", need_line(need));
    let mut line = String::new();
    match stdin.lock().read_line(&mut line) {
        Ok(_) => read_answer(&line),
        Err(_) => Answer::Decline,
    }
}

/// Bundle id of a running app, read from the Info.plist of the app its executable sits in ("" when there is none).
/// The prototype reads the plist with Python's plistlib; here the system's PlistBuddy reads it.
pub fn bundle_of(pid: i64) -> String {
    let run = |program: &str, args: &[&str]| -> Option<String> {
        let out = Command::new(program).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let Some(exe) = run("/bin/ps", &["-o", "comm=", "-p", &pid.to_string()]) else { return String::new() };
    let Some(k) = exe.rfind(".app/") else { return String::new() };
    let plist = format!("{}/Contents/Info.plist", &exe[..k + 4]);
    run("/usr/libexec/PlistBuddy", &["-c", "Print :CFBundleIdentifier", &plist]).unwrap_or_default()
}

fn wider_than(w: &Json, key: &str, min: f64) -> bool {
    w.get("bounds").and_then(|b| b.num_at(key)).is_some_and(|v| v > min)
}

fn field(w: &Json, key: &str) -> Json {
    w.get(key).cloned().unwrap_or(Json::Null)
}

/// The windows a task can be given: process id, window id, app, title, size.
pub fn list_windows(drv: &mut Driver) -> Result<Vec<Json>, String> {
    let text = |w: &Json, key: &str| first_truthy(&[w.get(key)]).cloned().unwrap_or(Json::from(""));
    let bound = |w: &Json, key: &str| w.get("bounds").map_or(Json::Null, |b| field(b, key));
    Ok(drv
        .windows()?
        .iter()
        .filter(|w| wider_than(w, "width", 120.0) && wider_than(w, "height", 80.0))
        .map(|w| {
            Json::obj([
                ("pid", field(w, "pid")),
                ("window_id", field(w, "window_id")),
                ("app", text(w, "app_name")),
                ("title", text(w, "title")),
                ("width", bound(w, "width")),
                ("height", bound(w, "height")),
            ])
        })
        .collect())
}

/// Make the window the key window: keys reach the app only then.
pub(crate) fn front(drv: &mut Driver, win: Win) -> Result<Win, String> {
    drv.call("bring_to_front", win.target([]))?;
    sleep(Duration::from_millis(400));
    Ok(win)
}

/// Launch the app (or reuse it) and wait for one of its windows.
pub fn open_window(drv: &mut Driver, bundle_id: &str, urls: &[String], title: Option<&str>, tries: usize) -> Result<Option<Win>, String> {
    let before: Vec<Json> = drv.windows()?.iter().map(|w| field(w, "window_id")).collect();
    let mut args = Json::obj([("bundle_id", Json::from(bundle_id))]);
    if !urls.is_empty() {
        args.set("urls", Json::arr(urls.iter().map(|u| Json::from(u.as_str()))));
    }
    let (sc, _, _) = drv.call("launch_app", args)?;
    let name = first_truthy(&[sc.get("name")]).cloned();
    let pid = first_truthy(&[sc.get("launch_state").and_then(|s| s.get("pid")), sc.get("pid")]).cloned();
    for _ in 0..tries {
        let found = drv.windows()?.into_iter().find(|w| {
            wider_than(w, "width", 120.0)
                && title.is_none_or(|t| w.str_at("title") == Some(t))
                && (pid.as_ref().is_some_and(|p| py_eq(w.get("pid"), Some(p)))
                    || name.as_ref().is_some_and(|n| py_eq(w.get("app_name"), Some(n)))
                    || !before.contains(&field(w, "window_id")))
        });
        if let Some(w) = found {
            let win = Win::new(&w, &drv.hidden)?;
            return front(drv, win).map(Some);
        }
        sleep(Duration::from_millis(300));
    }
    Ok(None)
}

fn windows_command(drv: &mut Driver, json: bool) -> Result<i32, String> {
    let ws = list_windows(drv)?;
    if json {
        say(&Json::Arr(ws).dumps(false));
    } else {
        for w in &ws {
            let s = |k: &str| field(w, k).py_str();
            say(&format!("{}:{}\t{}\t{}", s("pid"), s("window_id"), s("app"), s("title")));
        }
    }
    Ok(0)
}

fn run_command(drv: &mut Driver, a: &RunArgs) -> Result<i32, String> {
    catch_stop_signals();
    let events = a.events;
    let mut emit = |kind: &str, data: &Json| {
        if events {
            let mut line = Json::obj([("event", Json::from(kind))]);
            if let Json::Obj(pairs) = data {
                for (k, v) in pairs.iter().filter(|(k, _)| k != "got_ms" && k != "exec_ms") {
                    line.set(k, v.clone());
                }
            }
            say(&line.dumps(false));
        } else if kind == "command" {
            let why = first_truthy(&[data.get("why")]).map(|w| format!("   [not sent: {}]", w.py_str())).unwrap_or_default();
            say(&format!("  {}{}", field(data, "line").py_str(), why));
        }
    };
    let mut eng = Engine::new(a.endpoint.as_deref(), a.model.as_deref(), None)?;
    eng.short_model = a.short_model.clone().filter(|name| !name.is_empty());
    let (mut win, bundle) = if let Some((pid, wid)) = a.window {
        let mine = drv.windows()?.into_iter().find(|w| py_eq(w.get("pid"), Some(&Json::Int(pid))) && py_eq(w.get("window_id"), Some(&Json::Int(wid))));
        let Some(mine) = mine else {
            emit("end", &Json::obj([("stop", Json::from("no such window"))]));
            return Ok(2);
        };
        let win = Win::new(&mine, &drv.hidden)?;
        (front(drv, win)?, bundle_of(pid))
    } else {
        let app = a.app.clone().unwrap_or_default();
        match open_window(drv, &app, &a.open, None, 25)? {
            Some(win) => (win, app),
            None => {
                emit("end", &Json::obj([("stop", Json::from(format!("no window of {app} appeared")))]));
                return Ok(2);
            }
        }
    };
    let policy = Policy { confirm: !a.no_confirm, ..policy_for(&bundle) };
    emit(
        "start",
        &Json::obj([
            ("app", win.app_name.clone()),
            ("bundle", Json::from(bundle.as_str())),
            ("pid", win.pid.clone()),
            ("window_id", win.wid.clone()),
            ("model", Json::from(eng.model.as_str())),
            ("endpoint", Json::from(format!("{}:{}", eng.host, eng.port))),
            ("read_only", Json::Bool(policy.read_only)),
        ]),
    );
    let hooks = Hooks { short: a.short, ..Hooks::default() };
    let titles = (!a.titles.is_empty()).then_some(a.titles.as_slice());
    let out = run_task_with(&mut eng, drv, &mut win, &policy, &a.task, titles, &mut emit, &|| STOP.load(Ordering::SeqCst), Some(&mut ask_user), hooks)?;
    if !events {
        say(&Json::obj([
            ("stop", Json::from(out.stop)),
            ("n_turns", Json::from(out.n_turns)),
            ("actions", Json::Int(out.actions)),
            ("refused", Json::Int(out.refused)),
            ("first_action_ms", Json::from(out.first_action_ms)),
            ("done_said", Json::from(out.done_said)),
            ("fail_said", Json::from(out.fail_said)),
        ])
        .dumps(false));
    }
    Ok(0)
}

/// Strings of an answer longer than this are told by their length only.
const SHAPE_TEXT: usize = 40;

/// An answer of the Driver in shape: its keys, and for each value what kind of thing it is. A yes or no is kept, and
/// so is a short word (a state like "granted"); a number is "number"; any other text is told by its length, and so
/// is anything that looks like a path. Of a list the first five items are shown.
pub fn shape(answer: &Json, hidden: &[String]) -> Json {
    match answer {
        Json::Null | Json::Bool(_) => answer.clone(),
        Json::Int(_) | Json::Float(_) => Json::from("number"),
        Json::Str(text) => {
            let shown = hide(text, hidden);
            let short = shown.chars().count() <= SHAPE_TEXT && !shown.contains(['/', '\n']);
            Json::from(if short { shown } else { format!("text({})", text.chars().count()) })
        }
        Json::Arr(items) => Json::arr(items.iter().take(5).map(|item| shape(item, hidden))),
        Json::Obj(pairs) => Json::Obj(pairs.iter().map(|(key, value)| (key.clone(), shape(value, hidden))).collect()),
    }
}

fn keys(answer: &Json) -> Json {
    match answer {
        Json::Obj(pairs) => Json::arr(pairs.iter().map(|(key, _)| Json::from(key.as_str()))),
        _ => Json::Null,
    }
}

/// What the Driver answers, in shape: what a set-up is checked against. Four calls, none of which acts on a window:
/// the permissions, the list of windows, one read of the window in front (elements, no picture) and what changed
/// since that read. `own_pid`: the process whose windows are not candidates.
///
///   * `driver`: which Driver this is ("custom", "embedded" or "standalone"); for an embedded one also whom the
///     system counts its permissions for, as the Driver says it (`source.attribution` and
///     `source.responsible_executable` of the same answer);
///   * `permissions`: the answer as received, in shape, and what the client makes of it;
///   * `windows`: how many normal windows are listed, the stacking fields of each, and of the one in front its
///     keys, its stacking fields and its app;
///   * `read`: the answer's keys, the number of elements, and the keys an element has (when the window cannot be
///     read: the answer's keys and `"failed": true`);
///   * `since`: the answer's keys, `since_status`, `focused_element`, what the client makes of that, and the first
///     300 characters of `tree_diff`.
///
/// Texts of the window are printed only as far as the last two say, and never what a password field holds or a
/// string that is hidden everywhere.
pub fn doctor(drv: &mut Driver, own_pid: i64) -> Result<Json, String> {
    let mut report = Json::empty();
    let (answer, _, _) = drv.call("check_permissions", Json::empty())?;
    let may = |word: &str| granted(&answer, word).map_or(Json::Null, Json::Bool);
    let mut driver = Json::obj([("kind", Json::from(drv.kind.name()))]);
    if drv.kind == Kind::Embedded {
        // a program's name and path, not a text of any window: printed as they are, but for what is hidden everywhere
        for key in ["attribution", "responsible_executable"] {
            let said = match answer.get("source").and_then(|source| source.get(key)) {
                Some(Json::Str(text)) => Json::from(hide(text, &drv.hidden)),
                Some(other) => shape(other, &drv.hidden),
                None => Json::Null,
            };
            driver.set(key, said);
        }
    }
    report.set("driver", driver);
    report.set("permissions", Json::obj([("answer", shape(&answer, &drv.hidden)), ("accessibility", may("accessib")), ("screen_recording", may("screen"))]));

    let windows = drv.windows()?;
    let stacking = |w: &Json| Json::obj(["layer", "z_index", "is_on_screen"].map(|key| (key, field(w, key))));
    let front = pick_window(&windows, own_pid);
    let mut listed = Json::obj([("listed", Json::from(windows.len())), ("stacking", Json::arr(windows.iter().map(stacking)))]);
    listed.set(
        "front",
        front.map_or(Json::Null, |w| {
            let app = first_truthy(&[w.get("app_name")]).map(Json::py_str).unwrap_or_default();
            let mut front = Json::obj([("app", Json::from(hide(&app, &drv.hidden))), ("keys", keys(w))]);
            for key in ["layer", "z_index", "is_on_screen"] {
                front.set(key, field(w, key));
            }
            front
        }),
    );
    report.set("windows", listed);
    let Some(front) = front else {
        return Ok(report); // no window in front, or no telling which: there is nothing to read
    };

    let mut win = Win::new(front, &drv.hidden)?;
    let read = win.observe(drv, false);
    let answer_keys = Json::arr(win.answer_keys.iter().map(|key| Json::from(key.as_str())));
    match read {
        Ok(_) => {}
        Err(why) if why.starts_with("window read failed") => {
            // the answer was not a read: its field names are the finding (its text may be the window's)
            report.set("read", Json::obj([("keys", answer_keys), ("failed", Json::Bool(true))]));
            return Ok(report);
        }
        Err(why) => return Err(why),
    }
    let mut element_keys: Vec<&str> = Vec::new();
    for e in &win.els {
        if let Json::Obj(pairs) = e {
            for (key, _) in pairs {
                if !element_keys.contains(&key.as_str()) {
                    element_keys.push(key);
                }
            }
        }
    }
    report.set("read", Json::obj([("keys", answer_keys), ("elements", Json::from(win.els.len())), ("element_keys", Json::arr(element_keys.into_iter().map(Json::from)))]));

    win.base = win.sid.clone();
    let since = win.since(drv)?.unwrap_or(Json::Null);
    let text = |key: &str| match since.get(key) {
        // masked first, cut afterwards: a cut may not leave half of a hidden string standing
        Some(Json::Str(text)) => Json::from(win.masked(text).chars().take(300).collect::<String>()),
        Some(other) => shape(other, &win.hidden),
        None => Json::Null,
    };
    let focused = win.focused(Some(&since)).map_or(Json::Null, |e| Json::obj([("index", field(e, "element_index")), ("role", field(e, "role")), ("password", Json::Bool(is_secure(Some(e))))]));
    report.set("since", Json::obj([("keys", keys(&since)), ("since_status", text("since_status")), ("focused_element", text("focused_element")), ("focused", focused), ("tree_diff", text("tree_diff"))]));
    Ok(report)
}

/// Run the command line (without the program name) and return the exit code.
pub fn run(args: &[String]) -> i32 {
    let cli = match parse_args(args) {
        Ok(Cli::Help) => {
            println!("{USAGE}\n{HELP}");
            return 0;
        }
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("{USAGE}\ndesksteer: error: {e}");
            return 2;
        }
    };
    let mut drv = match Driver::new(None) {
        Ok(drv) => drv,
        Err(e) => {
            eprintln!("desksteer: {e}");
            return 1;
        }
    };
    let code = match &cli {
        Cli::Windows { json } => windows_command(&mut drv, *json),
        Cli::Run(a) => run_command(&mut drv, a),
        Cli::Doctor => doctor(&mut drv, std::process::id() as i64).map(|report| {
            say(&report.dumps(false));
            0
        }),
        Cli::Help => Ok(0),
    };
    drv.close();
    code.unwrap_or_else(|e| {
        eprintln!("desksteer: {e}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        parse_args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn command_lines() {
        assert_eq!(parse(&["windows"]), Ok(Cli::Windows { json: false }));
        assert_eq!(parse(&["windows", "--json"]), Ok(Cli::Windows { json: true }));
        assert_eq!(parse(&["doctor"]), Ok(Cli::Doctor));
        assert!(parse(&["doctor", "--json"]).is_err() && parse(&["doctor", "x"]).is_err());
        assert_eq!(parse(&["--help"]), Ok(Cli::Help));
        let run = |r: RunArgs| Ok(Cli::Run(r));
        assert_eq!(
            parse(&["run", "--app", "com.example.calc", "add 2 and 3"]),
            run(RunArgs { app: Some("com.example.calc".into()), task: "add 2 and 3".into(), ..RunArgs::default() })
        );
        assert_eq!(
            parse(&["run", "--events", "--window=12:34", "--model", "m", "--endpoint=http://127.0.0.1:1/v1", "task"]),
            run(RunArgs { window: Some((12, 34)), events: true, model: Some("m".into()), endpoint: Some("http://127.0.0.1:1/v1".into()), task: "task".into(), ..RunArgs::default() })
        );
        assert_eq!(
            parse(&["run", "--no-confirm", "--app", "a.b", "task"]),
            run(RunArgs { app: Some("a.b".into()), no_confirm: true, task: "task".into(), ..RunArgs::default() })
        );
        assert_eq!(
            parse(&["run", "--app", "a.b", "--title", "Reports", "--title=Reports — Edited", "task"]),
            run(RunArgs { app: Some("a.b".into()), titles: vec!["Reports".into(), "Reports — Edited".into()], task: "task".into(), ..RunArgs::default() })
        );
        assert_eq!(
            parse(&["run", "--app", "a.b", "--open", "one", "--open", "two", "--", "-5 + 3"]),
            run(RunArgs { app: Some("a.b".into()), open: vec!["one".into(), "two".into()], task: "-5 + 3".into(), ..RunArgs::default() })
        );
    }

    #[test]
    fn usage_errors() {
        for bad in [
            &[][..],
            &["fly"],
            &["windows", "extra"],
            &["windows", "--events"],
            &["windows", "--no-confirm"],
            &["run", "task"],
            &["run", "--app", "a.b"],
            &["run", "--app", "a.b", "--window", "1:2", "task"],
            &["run", "--window", "12", "task"],
            &["run", "--window", "a:b", "task"],
            &["run", "--app", "a.b", "one", "two"],
            &["run", "--app", "a.b", "--json", "task"],
            &["run", "--app"],
            &["run", "--app", "a.b", "task", "--title"],
            &["windows", "--title", "x"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_process_outside_an_app_has_no_bundle() {
        assert_eq!(bundle_of(std::process::id() as i64), "");
        assert_eq!(bundle_of(-1), "");
    }
}
