//! The loop: read the window, ask the model, send each command line as it arrives, read again.
//!
//! Four things the loop does that a plain "screenshot in, click out" loop does not:
//!
//!   * the model gets an element list (ids, labels, positions) next to the screenshot;
//!   * "done" only counts in a turn of its own, after a fresh read of the window, and so does "fail", the model's way
//!     of saying that the task is not complete and that it cannot complete it;
//!   * feedback after every turn: which element each click landed on, what changed in the window, what was refused and why;
//!   * from the second read of a view on, one line that says what is different from the start of the task
//!     ([`crate::compare`]), so that the model can check the whole result before it writes done.
//!
//! Some steps belong to the user. The loop then raises a need, stops reading the model's reply (no request is open
//! while it waits), asks the user through `on_need` and goes on with a fresh read of the window:
//!
//!   * "password": text was about to go into a password field. It is never sent; the user enters it.
//!   * "confirm":  with the policy's `confirm` on, a click on a control that sends, deletes, pays or publishes waits
//!     for a yes, and so does a key that may press such a control (Enter outside a text field of several lines,
//!     cmd+return, cmd+delete).
//!
//! The loop keeps track of where the cursor is from what it sent itself (a click on a text field, Tab, Enter). In a
//! window that has a password field, text without a target is not sent while that place is not known: the model is
//! told to click the field it means first.
//!
//! A yes is bound to what the user was shown: the window is read again before anything is sent, and when the control,
//! its place, the window's title or the controls a key may press are no longer the same, nothing is sent.
//!
//! In a window that lists files the app selects the next item by itself when the selected one goes to the Trash. A model
//! that is not sure of its first cmd+delete and sends it again would lose a file nobody named, so the second one is
//! not sent until something was selected.
//!
//! [`Hooks`] holds what a window on the desktop needs on top of that: a hold while the user is using the computer, new
//! instructions during a task, and a pause after every action.
//!
//! Port of `prototype/desksteer/loop.py`. The feedback texts go to the model and are copied from it; do not rephrase them.

use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::compare::Views;
use crate::driver::{failed, hide, index_of, is_secure, kind_of, Driver, Win, DEGRADED, HIDDEN, READ_FAILED};
use crate::engine::{ask, Engine, Line};
use crate::grammar::{self, Arg, Command, Kind, Parsed};
use crate::json::{first_truthy, py_eq, Json};
use crate::policy::{is_file_name, takes_text, text_fields, text_moves, FileKey, Key, Policy, AREA, MOVES_ON, NOT_KNOWN, OPENS, TRASHED};
use crate::short::{self, Act, After};
use crate::text::{fmt_g, head, is_space, is_word, lstrip, round, round1, strip};

pub const TURNS: usize = 10;
pub const PER_TURN: usize = 6;
pub const SECONDS: f64 = 90.0;
/// What "need_end" says when the user said yes and the window was no longer what they were shown.
pub const STALE: &str = "stale";
pub const CHANGED: &str = "the window changed while you were deciding: look again";
/// Points a control's frame may differ between two reads and still be the same place.
pub const FRAME_SLACK: f64 = 2.0;
/// Between two looks at whether the user is still using the computer.
pub const HOLD_POLL: Duration = Duration::from_millis(50);
pub const HELD: &str = "the user was using the computer: look again";
/// Characters of an instruction given during a task.
pub const SAID_MAX: usize = 300;
/// Instructions given during a task that stay in the feedback.
pub const SAID_KEPT: usize = 5;

/// What a task run returns: why it stopped and the record of every turn.
#[derive(Clone, Debug)]
pub struct TaskResult {
    /// "done", "fail" (the model gave up: the task is NOT complete, and `fail_said` has its reason), "turns", "time",
    /// "stopped", "error", "window_gone...", "unreadable", or what the watch saw
    pub stop: String,
    pub turns: Vec<Json>,
    pub n_turns: usize,
    pub actions: i64,
    pub refused: i64,
    pub first_action_ms: Option<f64>,
    /// without the time spent waiting for the user
    pub wall_ms: f64,
    /// what the model wrote with `done` (`None`: it did not end the task that way)
    pub done_said: Option<String>,
    /// the reason the model wrote with `fail` (`None`: it did not end the task that way)
    pub fail_said: Option<String>,
    /// the time spent waiting for the user (`None`: the user was never asked)
    pub waited_ms: Option<f64>,
    /// the time spent on hold while the user was using the computer (`None`: there was no hold); not in `wall_ms`
    pub held_ms: Option<f64>,
    /// the time spent in the pauses of `pace_ms` (`None`: there was no pause); not in `wall_ms`
    pub paced_ms: Option<f64>,
    /// the task was one command the client wrote itself ([`Hooks::instant`]): no request was sent
    pub instant: bool,
    /// the first turn was the reply that had been asked for ahead ([`Hooks::ahead`])
    pub ahead: bool,
    /// the task ended on a short question ([`Hooks::short`]), on its command or on its `decline`: no long request
    /// was sent
    pub short: bool,
}

/// What a window on the desktop adds to a run. `Hooks::default()` changes nothing.
#[derive(Default)]
pub struct Hooks<'a> {
    /// Asked before every turn and before every command that would be sent: while it returns true (the user is
    /// using the computer) nothing is sent. Events "hold" and "hold_end"; the time counts like waiting for the user.
    /// A command that was about to be sent when the hold began is not sent afterwards: the reply ends there and the
    /// window is read again. Such a turn does not count against the turn limit.
    pub hold: Option<&'a dyn Fn() -> bool>,
    /// Asked before every turn: a text it returns is an instruction given during the task. The model gets it as a
    /// feedback line, `the user says: <text>`, that stays at the head of the feedback from then on (the last
    /// [`SAID_KEPT`] of them); event "said".
    pub inbox: Option<&'a mut dyn FnMut() -> Option<String>>,
    /// A pause after every action that was sent, in ms. Like a hold it is off the task's clock: it counts neither
    /// against the time limit nor in the time to the first action ("paced_ms").
    pub pace_ms: u64,
    /// A command line the client wrote itself, for a request that says exactly one command ([`crate::instant`]).
    /// The first turn is this line instead of a reply: the window is read, the line goes the way a line of the
    /// model goes (the policy, the steps that are the user's, a hold, stop), no request is sent, and the task ends
    /// after it. It ends as "done" when the command was sent and as "refused" when nothing was; the end event and
    /// the result say that it was an instant one.
    pub instant: Option<String>,
    /// The first reply, asked for before the task was started ([`read_ahead`]), from this same `win`. When the Driver
    /// says that nothing in the window has changed since that read, the reply's lines are the first turn: they go the
    /// way the lines of any reply go, and neither a read nor a request is made for them. When something has changed, or
    /// cannot be told, it is dropped and the task begins as always. Event "ahead". An instant task and one with
    /// `short` do not use it.
    pub ahead: Option<Ahead>,
    /// One short question before the first request of a task ([`crate::short`]): the element list, the request and
    /// the question, no screenshot, a reply of one line. When the line is one command it goes the way a line of the
    /// model goes, and no long request is sent in that turn. After a click on something that is on or off, and after
    /// text for a field, the window is read again and asked about once: a yes ends the task as "done", a no hands it
    /// to the loop. A `decline` ends the task as a fail. Every other reply, and an error, hand the task to the loop at
    /// once. Events "short", "check" and "shown" (after a click or a key: whether the window showed a change);
    /// the end event and the result say when a task ended this way. An instant task is not asked.
    pub short: bool,
}

/// The first reply of a task that is not started yet: what was read, and what the model said to it. Nothing of it
/// has reached the desktop.
pub struct Ahead {
    jpeg: Option<Vec<u8>>,
    w: Json,
    h: Json,
    lines: Vec<String>,
    rec: Json,
}

/// Ask for the first reply of a task that may be started in a moment: the window is read and the request of the
/// first turn is sent, the same one the task itself would send. The desktop is only read. `wanted` is asked before
/// anything is sent and at every line of the reply: once it returns false the reply is dropped. `None`: it was, or
/// the window or the endpoint had no answer; the task then finds that out itself.
pub fn read_ahead(eng: &mut Engine, drv: &mut Driver, win: &mut Win, instruction: &str, wanted: &dyn Fn() -> bool) -> Option<Ahead> {
    let (jpeg, w, h, _) = win.observe(drv, true).ok()?;
    let text = hide(&grammar::user_text(instruction, &w.py_str(), &h.py_str(), &[], &[], 1, TURNS, &win.rows(), &[], ""), &win.hidden);
    let body = eng.body(&grammar::system_prompt(PER_TURN), &text, jpeg.as_deref());
    if !wanted() {
        return None;
    }
    let mut lines = Vec::new();
    let mut keep = |line: &str, _: &dyn Fn() -> f64| {
        lines.push(line.to_string());
        let command = matches!(grammar::parse(strip(line)), Some(Parsed::Command(_))) || id_form(strip(line)).is_some();
        Ok::<Line, String>(if wanted() { Line::from(command) } else { Line::Cut })
    };
    let rec = ask(eng, &body, PER_TURN, &mut keep).ok()?;
    wanted().then_some(Ahead { jpeg, w, h, lines, rec })
}

/// The user's answer to a need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// a password: "I have entered it"; a confirmation: "yes, send the click"
    Proceed,
    Decline,
    /// end the task, like the stop flag
    Stop,
}

impl Answer {
    pub fn name(self) -> &'static str {
        match self {
            Answer::Proceed => "proceed",
            Answer::Decline => "decline",
            Answer::Stop => "stop",
        }
    }
}

/// A step that is the user's. The task waits until `on_need` has answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    /// "password": the user enters it in the field named here. "confirm": the user allows or refuses the click.
    pub kind: &'static str,
    /// for "confirm": the command as the model wrote it
    pub line: Option<String>,
    /// the name of the password field, or of the control the click would operate
    pub name: String,
    /// where that element is on the screen, as the Driver reported it (`{x, y, w, h}`), or null
    pub frame: Json,
    pub pid: Json,
    pub window_id: Json,
    /// the app's name, as the Driver lists it
    pub app: Json,
    /// for a key that waits for a yes: the names of up to three controls it may press, as far as the window shows
    /// (`None`: the need is not about a key)
    pub controls: Option<Vec<String>>,
}

impl Need {
    /// The need as the "need" event carries it.
    pub fn to_json(&self) -> Json {
        let mut need = Json::obj([("need", Json::from(self.kind))]);
        if let Some(line) = &self.line {
            need.set("line", Json::from(line.as_str()));
        }
        need.set("name", Json::from(self.name.as_str()));
        need.set("frame", self.frame.clone());
        need.set("window", Json::obj([("pid", self.pid.clone()), ("window_id", self.window_id.clone()), ("app", self.app.clone())]));
        if let Some(controls) = &self.controls {
            need.set("controls", Json::arr(controls.iter().map(|c| Json::from(c.as_str()))));
        }
        need
    }
}

/// The listed element a click would land on (`None`: not a click, a plain area, a point outside the screenshot, an
/// unknown id).
pub fn target<'a>(win: &'a Win, c: &Command, w: f64, h: f64, token: Option<i64>) -> Option<&'a Json> {
    if !matches!(c.kind, Kind::Click | Kind::Double) {
        return None;
    }
    if let Some(token) = token {
        return win.el(token);
    }
    let (x, y) = (c.args.first().map_or(0.0, Arg::num), c.args.get(1).map_or(0.0, Arg::num));
    if !((0.0..=1000.0).contains(&x) && (0.0..=1000.0).contains(&y)) {
        return None;
    }
    win.hit(x / 1000.0 * w, y / 1000.0 * h)
}

/// The window's title in the last read.
fn title_of(win: &Win) -> String {
    let window = win.els.iter().find(|e| e.str_at("role") == Some("AXWindow"));
    window.and_then(|e| first_truthy(&[e.get("title")])).map(Json::py_str).unwrap_or_default()
}

/// Two frames of one control in two reads: the same but for a point or two of rounding.
pub fn same_frame(a: &Json, b: &Json) -> bool {
    fn sides(f: &Json) -> Option<[f64; 4]> {
        if !matches!(f, Json::Obj(_)) {
            return None;
        }
        let mut out = [0.0; 4];
        for (side, key) in out.iter_mut().zip(["x", "y", "w", "h"]) {
            *side = match f.get(key) {
                None => 0.0,
                Some(Json::Int(v)) => *v as f64,
                Some(Json::Float(v)) => *v,
                Some(_) => return None,
            };
        }
        Some(out)
    }
    match (sides(a), sides(b)) {
        (Some(p), Some(q)) => p.iter().zip(q).all(|(x, y)| (x - y).abs() <= FRAME_SLACK),
        _ => py_eq(Some(a), Some(b)), // not two frames in numbers: the same only when equal
    }
}

/// What a yes is bound to: the control a click would operate (role, name, place) or the controls a key may press, and
/// the window's title.
struct Reviewed {
    role: Json,
    name: String,
    frame: Json,
    key: Option<String>,
    controls: Vec<String>,
    title: String,
}

impl Reviewed {
    fn same(&self, now: &Reviewed) -> bool {
        let rest = |r: &Reviewed| (r.name.clone(), r.key.clone(), r.controls.clone(), r.title.clone());
        same_frame(&self.frame, &now.frame) && py_eq(Some(&self.role), Some(&now.role)) && rest(self) == rest(now)
    }
}

/// The user is using the computer: send nothing until they stop (or stop the task). Where the cursor is afterwards is
/// not known. -> the ms it took
fn wait_out(turn: usize, task: &mut Task, hold: &dyn Fn() -> bool, should_stop: &dyn Fn() -> bool, on_event: &mut dyn FnMut(&str, &Json)) -> f64 {
    on_event("hold", &Json::obj([("turn", Json::from(turn))]));
    let t = Instant::now();
    while !should_stop() {
        sleep(HOLD_POLL);
        if !hold() {
            break;
        }
    }
    let held = round1(t.elapsed().as_secs_f64() * 1000.0);
    task.held = Some(round1(task.held.unwrap_or(0.0) + held));
    task.cursor = Cursor::Unknown;
    on_event("hold_end", &Json::obj([("turn", Json::from(turn)), ("held_ms", Json::from(held))]));
    held
}

/// What a need says about the element the user is asked about: its name, where it is on the screen, and the window.
fn place(win: &Win, e: &Json, kind: &'static str, line: Option<String>) -> Need {
    let frame = e.get("frame").cloned().unwrap_or(Json::Null);
    Need { kind, line, name: win.name_of(e), frame, pid: win.pid.clone(), window_id: win.wid.clone(), app: win.app_name.clone(), controls: None }
}

fn none() -> Json {
    Json::from("none")
}

fn no(why: impl Into<String>) -> Result<(String, String), String> {
    Ok((why.into(), String::new()))
}

/// Send one parsed command. -> (reason it was not sent or "", name of the element a click landed on). `token` is the
/// element index of a `click #id`. `Err` means the conversation with the Driver broke.
pub fn execute(drv: &mut Driver, win: &Win, policy: &Policy, c: &Command, w: f64, h: f64, token: Option<i64>) -> Result<(String, String), String> {
    let on_grid = |v: f64| (0.0..=1000.0).contains(&v);
    let a = |i: usize| c.args.get(i).map_or(0.0, Arg::num);
    match c.kind {
        Kind::Click | Kind::Double => {
            let tool = if c.kind == Kind::Click { "click" } else { "double_click" };
            let at = |px: f64, py: f64| win.target([("x", Json::Int(round(px))), ("y", Json::Int(round(py))), ("post_action_wait", none())]);
            if let Some(token) = token {
                let Some(e) = win.el(token) else { return no("no such element in this turn's list") };
                let why = policy.click(win, Some(e));
                if !why.is_empty() {
                    return no(why);
                }
                let hitname = format!("{} \"{}\"", kind_of(e), head(&win.name_of(e), 32));
                let (mut sc, _, _) = drv.call(tool, Json::obj([("element_token", Json::from(format!("{}:{}", win.sid.py_str(), token))), ("post_action_wait", none())]))?;
                if let (false, Some((px, py))) = (failed(&sc).is_empty(), win.centre(e)) {
                    sc = drv.call(tool, at(px, py))?.0; // some rows take no accessibility action: click their centre instead
                }
                return Ok((failed(&sc), hitname));
            }
            if !(on_grid(a(0)) && on_grid(a(1))) {
                return no(format!("{} {} {}: outside the screenshot", c.kind.name(), fmt_g(a(0)), fmt_g(a(1))));
            }
            let (px, py) = (a(0) / 1000.0 * w, a(1) / 1000.0 * h);
            let e = win.hit(px, py);
            let why = policy.click(win, e);
            if !why.is_empty() {
                return no(why);
            }
            let hitname = e.map_or("no listed element (plain area)".to_string(), |e| format!("{} \"{}\"", kind_of(e), head(&win.name_of(e), 32)));
            let (sc, _, _) = drv.call(tool, at(px, py))?;
            Ok((failed(&sc), hitname))
        }
        Kind::Type => {
            let why = policy.typing();
            if !why.is_empty() {
                return no(why);
            }
            let text = c.args.first().map_or("", Arg::text);
            let (mut sc, _, _) = drv.call("type_text", win.target([("text", Json::from(text)), ("post_action_wait", none())]))?;
            if policy.keys_as_text && sc.str_at("code") == Some("no_focused_text_input") && text.chars().count() <= 40 {
                for ch in text.chars() {
                    // no text field in this window: send the text as key presses
                    let ch = match ch {
                        '×' => "*".to_string(),
                        '÷' => "/".to_string(),
                        '−' => "-".to_string(),
                        '\n' => "return".to_string(),
                        ' ' => continue,
                        other => other.to_string(),
                    };
                    let (key, mods): (&str, &[&str]) = match ch.as_str() {
                        "*" => ("8", &["shift"]),
                        "+" => ("=", &["shift"]),
                        other => (other, &[]),
                    };
                    let mods = Json::arr(mods.iter().map(|m| Json::from(*m)));
                    sc = drv.call("press_key", win.target([("key", Json::from(key)), ("modifiers", mods), ("post_action_wait", none())]))?.0;
                    let why = failed(&sc);
                    if !why.is_empty() {
                        return no(format!("key {ch}: {why}"));
                    }
                    sleep(Duration::from_millis(40));
                }
            }
            no(failed(&sc))
        }
        Kind::Press => match policy.key(c.args.first().map_or("", Arg::text)) {
            Key::Refuse(why) => no(why),
            Key::Send { key, mods } => {
                let (sc, _, _) = if mods.is_empty() {
                    drv.call("press_key", win.target([("key", Json::from(key)), ("post_action_wait", none())]))?
                } else {
                    let keys = Json::arr(mods.iter().map(|m| Json::from(*m)).chain([Json::from(key)]));
                    drv.call("hotkey", win.target([("keys", keys), ("post_action_wait", none())]))?
                };
                no(failed(&sc))
            }
        },
        Kind::Scroll => {
            if !(on_grid(a(0)) && on_grid(a(1))) {
                return no("scroll: outside the screenshot");
            }
            let (dx, dy) = (a(2), a(3));
            let direction = match (dy.abs() >= dx.abs(), dy > 0.0, dx > 0.0) {
                (true, true, _) => "down",
                (true, false, _) => "up",
                (false, _, true) => "right",
                (false, _, false) => "left",
            };
            let amount = round(dx.abs().max(dy.abs()) / 100.0).clamp(1, 10);
            let args = win.target([
                ("x", Json::Int(round(a(0) / 1000.0 * w))),
                ("y", Json::Int(round(a(1) / 1000.0 * h))),
                ("direction", Json::from(direction)),
                ("amount", Json::Int(amount)),
            ]);
            let (sc, _, _) = drv.call("scroll", args)?;
            no(failed(&sc))
        }
        Kind::Wait => {
            sleep(Duration::from_secs_f64(a(0).clamp(0.0, 2000.0) / 1000.0));
            no("")
        }
        Kind::Done | Kind::Fail => no(""),
    }
}

/// Python's `repr()` of a window title, for the watch's message (plain quoting; only the common escapes).
fn title_repr(title: Option<&Json>) -> String {
    match title {
        Some(Json::Str(s)) => {
            let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
            let body: String = s
                .chars()
                .map(|c| match c {
                    '\\' => "\\\\".to_string(),
                    '\n' => "\\n".to_string(),
                    '\r' => "\\r".to_string(),
                    '\t' => "\\t".to_string(),
                    c if c == q => format!("\\{c}"),
                    c => c.to_string(),
                })
                .collect();
            format!("{q}{body}{q}")
        }
        Some(other) => other.py_str(),
        None => "None".to_string(),
    }
}

/// How often a window that could not be read is read again before the task gives up, and the pause in between. An
/// app that was brought forward a moment ago, or a browser that is still building what it shows of its page, may
/// not have its window ready at the first read.
pub const READS: usize = 3;
pub const READ_AGAIN_MS: u64 = 600;

/// The read at the start of a turn (with a picture). A window that the Driver cannot read yet is read again, up to
/// [`READS`] times; one that the Driver says is not there is not.
fn look(drv: &mut Driver, win: &mut Win, should_stop: &dyn Fn() -> bool) -> Result<(Option<Vec<u8>>, Json, Json, f64), String> {
    let mut read = win.observe(drv, true);
    for _ in 1..READS {
        match &read {
            Err(e) if e.starts_with(READ_FAILED) && !e.contains("window_not_found") && !should_stop() => {
                sleep(Duration::from_millis(READ_AGAIN_MS));
                read = win.observe(drv, true);
            }
            _ => break,
        }
    }
    read
}

/// After a turn: "" or the reason the task has to stop (a window of another app appeared, the task window left its
/// allowed titles). `base` holds the (app, title) pairs of the windows that were open when the task started.
pub fn watch(drv: &mut Driver, win: &Win, base: &[(Json, Json)], titles: Option<&[String]>) -> Result<String, String> {
    let ws = drv.windows()?;
    if let Some(why) = foreign(&ws, win, base) {
        return Ok(why);
    }
    let find = |ws: &[Json]| ws.iter().find(|w| py_eq(w.get("window_id"), Some(&win.wid))).cloned();
    let Some(mut mine) = find(&ws) else { return Ok("window_gone".into()) };
    let allowed = |w: &Json| titles.is_none_or(|t| t.is_empty() || w.str_at("title").is_some_and(|x| t.iter().any(|a| a == x)));
    if !allowed(&mine) {
        sleep(Duration::from_secs(1)); // a title can show a progress text for a moment
        mine = find(&drv.windows()?).unwrap_or(mine);
        if !allowed(&mine) {
            return Ok(format!("left: the window shows {}", title_repr(mine.get("title"))));
        }
    }
    Ok(String::new())
}

/// The stop reason when `ws` holds a window of another app that was not open when the task started.
fn foreign(ws: &[Json], win: &Win, base: &[(Json, Json)]) -> Option<String> {
    let pair = |w: &Json| (w.get("app_name").cloned().unwrap_or(Json::Null), w.get("title").cloned().unwrap_or(Json::Null));
    let other = ws.iter().find(|w| !py_eq(w.get("app_name"), Some(&win.app_name)) && !base.contains(&pair(w)))?;
    Some(format!("outside: a window of {} appeared", pair(other).0.py_str()))
}

/// The titles of the app's windows among (app, title) pairs, in order: two lists that differ say that a window
/// opened, closed, or shows something else now.
fn own_titles<'a>(pairs: impl Iterator<Item = (&'a Json, &'a Json)>, app: &Json) -> Vec<String> {
    let mut titles: Vec<String> = pairs.filter(|(name, _)| py_eq(Some(name), Some(app))).map(|(_, title)| title.py_str()).collect();
    titles.sort();
    titles
}

/// How long the window is given to show what a short click or key did: it is looked at after each of these pauses, the
/// first time at once, and the first look that finds a change ends the wait.
pub const SHOWN_AFTER_MS: [u64; 4] = [0, 80, 170, 350];

/// What the window shows after a short click or key ([`After::Shown`], [`After::Opened`]).
#[derive(Debug, PartialEq, Eq)]
enum Shown {
    /// something changed: an element, a title, the app's windows, or the window itself is gone
    Change,
    /// nothing did within [`SHOWN_AFTER_MS`], or the Driver could not say
    Nothing,
    /// the task has to stop: a window of another app appeared
    Stop(String),
}

/// Whether what the Driver says about the window since the last read ([`Win::changes`]) is a change: its rows, and
/// neither "no change" nor the empty line of an answer that could not say.
fn is_change(line: &str) -> bool {
    !line.is_empty() && line != "no change"
}

/// After a short click or key was sent: does the window show it? `opens`: something has to appear or go away, a value
/// that is different is not enough ([`After::Opened`]). Nothing is sent to the desktop here.
fn shown(drv: &mut Driver, win: &Win, opens: bool, base: &[(Json, Json)], should_stop: &dyn Fn() -> bool) -> Result<Shown, String> {
    let before = own_titles(base.iter().map(|(app, title)| (app, title)), &win.app_name);
    for pause in SHOWN_AFTER_MS {
        if should_stop() {
            break;
        }
        sleep(Duration::from_millis(pause));
        let ws = drv.windows()?;
        if let Some(why) = foreign(&ws, win, base) {
            return Ok(Shown::Stop(why));
        }
        if !ws.iter().any(|w| py_eq(w.get("window_id"), Some(&win.wid))) {
            return Ok(Shown::Change); // the window closed
        }
        const NULL: Json = Json::Null;
        if own_titles(ws.iter().map(|w| (w.get("app_name").unwrap_or(&NULL), w.get("title").unwrap_or(&NULL))), &win.app_name) != before {
            return Ok(Shown::Change);
        }
        match win.since(drv) {
            Ok(sc) if if opens { win.comes_or_goes(sc.as_ref()) } else { is_change(&win.changes(sc.as_ref())) } => return Ok(Shown::Change),
            Ok(_) => {}
            Err(e) if e.contains("window_not_found") => return Ok(Shown::Change),
            Err(e) => return Err(e),
        }
    }
    Ok(Shown::Nothing)
}

/// The window's (app, title) pair list that [`watch`] compares against.
fn open_windows(drv: &mut Driver) -> Result<Vec<(Json, Json)>, String> {
    Ok(drv.windows()?.iter().map(|w| (w.get("app_name").cloned().unwrap_or(Json::Null), w.get("title").cloned().unwrap_or(Json::Null))).collect())
}

/// `^(click|double|type)\s+#([a-z]{2})\b\s*(.*)$`, letters in either case: (verb, id as written, the rest)
fn id_form(s: &str) -> Option<(&'static str, &str, &str)> {
    let verb = ["click", "double", "type"].into_iter().find(|v| s.get(..v.len()).is_some_and(|p| p.eq_ignore_ascii_case(v)))?;
    let after = &s[verb.len()..];
    let rest = lstrip(after);
    if rest.len() == after.len() {
        return None;
    }
    let rest = rest.strip_prefix('#')?;
    let code = rest.get(..2).filter(|c| c.bytes().all(|b| b.is_ascii_alphabetic()))?;
    let tail = &rest[2..];
    if tail.chars().next().is_some_and(is_word) || tail.contains('\n') {
        return None;
    }
    Some((verb, code, lstrip(tail)))
}

/// The first `<function=(\w+)>` in a line: (where it starts, the name, where it ends)
fn find_function(s: &str) -> Option<(usize, &str, usize)> {
    const OPEN: &str = "<function=";
    let mut from = 0;
    while let Some(i) = s[from..].find(OPEN) {
        let start = from + i;
        let name_at = start + OPEN.len();
        let n: usize = s[name_at..].chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum();
        if n > 0 && s[name_at + n..].starts_with('>') {
            return Some((start, &s[name_at..name_at + n], name_at + n + 1));
        }
        from = start + 1;
    }
    None
}

/// What one task carries from turn to turn.
struct Task {
    hist: Vec<String>,
    fb: Vec<String>,
    done: Option<String>,
    /// the reason the model gave with `fail`
    fail: Option<String>,
    first: Option<f64>,
    actions: i64,
    refused: i64,
    started: Instant,
    /// where the cursor is, from what was sent
    cursor: Cursor,
    /// in a window that lists files: the key that moves the selection to the Trash was sent, and nothing was selected
    /// since (the app has selected the next item by itself)
    trashed: bool,
    /// in a window that lists files: the last click landed on an item with a file's name, and no key moved on from it
    on_file: bool,
    /// the text fields of the read before
    fields: Option<Vec<Vec<String>>>,
    /// the window has a password field
    has_secure: bool,
    /// ms spent waiting for the user so far (`None`: never asked)
    waited: Option<f64>,
    /// ms spent on hold so far (`None`: never held)
    held: Option<f64>,
    /// ms spent in the pauses of `pace_ms` so far (`None`: no pause yet)
    paced: Option<f64>,
    /// turns that were cut by a hold: they do not count against the turn limit
    free: usize,
    /// what the user said during the task, as feedback lines
    said: Vec<String>,
    /// the user answered a need with [`Answer::Stop`]
    quit: bool,
}

impl Task {
    /// The task's clock: it stands still while the user is asked, while the user is using the computer, and during
    /// the pauses the user's pace asks for.
    fn ep(&self) -> f64 {
        round1(self.started.elapsed().as_secs_f64() * 1000.0 - self.waited.unwrap_or(0.0) - self.held.unwrap_or(0.0) - self.paced.unwrap_or(0.0))
    }
}

/// Where the cursor is, as far as the client knows from what it sent itself.
enum Cursor {
    /// at the start, after Tab or Enter, after a click on a label or a button, and when the window's text fields are
    /// not the ones of the read before
    Unknown,
    /// in a text field that is not a password field (`area`: one of several lines), after a click that landed on it
    Ordinary { area: bool },
    /// in this password field, after a click that landed on it
    Password(Need),
}

/// The command of a turn that waits for the user.
struct Pending {
    need: Need,
    /// the line as the records keep it
    line: String,
    got: f64,
    /// for a confirmation: the click or the key, the line as it is fed back, the element id a click named
    command: Option<(Command, String, Option<i64>)>,
}

/// The command of a turn that was about to be sent when the user began to use the computer.
struct Held {
    line: String,
    got: f64,
    /// the line as it is fed back
    shown: String,
    /// the text that came with the click in one command, as the records keep it
    also: Option<String>,
}

type Ms<'a> = &'a dyn Fn() -> f64;

/// One turn: the lines of one reply, as they arrive.
struct Turn<'a> {
    n: usize,
    drv: &'a mut Driver,
    win: &'a mut Win,
    policy: &'a Policy,
    w: f64,
    h: f64,
    task: &'a mut Task,
    on_event: &'a mut dyn FnMut(&str, &Json),
    should_stop: &'a dyn Fn() -> bool,
    cmds: Vec<Json>,
    /// a UI command was sent in this turn
    acted: bool,
    /// a tool call that is still being written: the function name, then its lines
    tc: Option<Vec<String>>,
    /// the last command that was sent in this turn
    last: Option<Command>,
    /// whether the last line given to `run` reached the desktop (`None`: the user stopped the task)
    sent: Option<bool>,
    /// the command of this turn that waits for the user
    pending: Option<Pending>,
    /// this turn's reply holds text that may be a password: it is not kept
    hide_raw: bool,
    on_need: Option<&'a mut dyn FnMut(&Need) -> Answer>,
    /// the command of this turn that was not sent because the user is using the computer
    held: Option<Held>,
    hold: Option<&'a dyn Fn() -> bool>,
    pace_ms: u64,
}

impl Turn<'_> {
    /// The reply ends at this line: a command waits for the user, or the user is using the computer.
    fn cut(&self) -> bool {
        self.pending.is_some() || self.held.is_some()
    }

    fn holding(&self) -> bool {
        self.hold.is_some_and(|hold| hold())
    }

    fn wait_out(&mut self) -> f64 {
        match self.hold {
            Some(hold) => wait_out(self.n, self.task, hold, self.should_stop, self.on_event),
            None => 0.0,
        }
    }

    /// What a yes to this command is bound to (`None`: the command would not ask any more).
    fn reviewed(&self, c: &Command, token: Option<i64>) -> Option<Reviewed> {
        let title = title_of(self.win);
        if matches!(c.kind, Kind::Click | Kind::Double) {
            let e = target(self.win, c, self.w, self.h, token);
            let control = e.filter(|e| self.policy.click(self.win, Some(e)).is_empty()).and_then(|e| self.policy.consequential(self.win, Some(e)))?;
            let part = |k: &str| control.get(k).cloned().unwrap_or(Json::Null);
            return Some(Reviewed { role: part("role"), name: self.win.name_of(control), frame: part("frame"), key: None, controls: Vec::new(), title });
        }
        let (key, mut controls) = self.policy.key_need(self.win, c, matches!(self.task.cursor, Cursor::Ordinary { area: true }))?;
        controls.sort();
        Some(Reviewed { role: Json::Null, name: String::new(), frame: Json::Null, key: Some(key), controls, title })
    }

    /// Read the window again after a yes: is it still what the user was shown?
    fn still(&mut self, p: &Pending, was: Option<&Reviewed>) -> Result<bool, String> {
        if !self.win.check(self.drv)? {
            return Ok(false);
        }
        Ok(match &p.command {
            // the field the user was sent to
            None => self.win.els.iter().any(|e| is_secure(Some(e)) && self.win.name_of(e) == p.need.name),
            Some((c, _, token)) => match (was, self.reviewed(c, *token)) {
                (Some(was), Some(now)) => was.same(&now),
                _ => false,
            },
        })
    }

    fn note(&mut self, line: &str, kind: &str, why: Option<&str>, got: f64) {
        let mut row = Json::obj([("line", Json::from(head(line, 200))), ("kind", Json::from(kind))]);
        if let Some(why) = why {
            row.set("why", Json::from(why));
        }
        row.set("got_ms", Json::from(got));
        self.cmds.push(row);
    }

    /// Send one command; `self.sent` says afterwards whether it reached the desktop.
    fn run(&mut self, c: &Parsed, line: &str, ms: Ms, token: Option<i64>) -> Result<bool, String> {
        let got = ms();
        // the line as it is fed back to the model: hidden before it is cut to length
        let shown = hide(strip(line), &self.win.hidden);
        self.sent = if (self.should_stop)() { None } else { Some(false) };
        if self.sent.is_none() {
            // the user pressed stop: read the rest of the reply, send nothing
            self.note(line, "not_sent", Some("stopped"), got);
            return Ok(true);
        }
        let c = match c {
            Parsed::Reject(why) => {
                self.note(line, "reject", Some(why), got);
                self.task.fb.push(format!("rejected: {} ({})", head(&shown, 80), why));
                return Ok(true);
            }
            Parsed::Command(c) => c,
        };
        if c.kind == Kind::Done {
            if self.acted {
                self.note(line, "done_ignored", None, got);
                self.task.fb.push("done ignored: write done alone in a new turn, after checking the fresh screenshot".to_string());
                return Ok(true);
            }
            self.task.done = Some(c.args.first().map_or("", Arg::text).to_string());
            self.note(line, "done", None, got);
            (self.on_event)("command", &self.cmds[self.cmds.len() - 1]);
            return Ok(true);
        }
        if c.kind == Kind::Fail {
            // like done: only alone in a turn, after a fresh read
            if self.acted {
                self.note(line, "fail_ignored", None, got);
                self.task.fb.push("fail ignored: write fail alone in a new turn, after checking the fresh screenshot".to_string());
                return Ok(true);
            }
            self.task.fail = Some(c.args.first().map_or("", Arg::text).to_string());
            self.note(line, "fail", None, got);
            (self.on_event)("command", &self.cmds[self.cmds.len() - 1]);
            return Ok(true);
        }
        let area = matches!(self.task.cursor, Cursor::Ordinary { area: true });
        if self.policy.enters_text(c) {
            // What the model wanted to enter may be a password: it is kept out of the records in both cases below.
            let unseen = if c.kind == Kind::Type { format!("type \"{HIDDEN}\"") } else { format!("press {HIDDEN}") };
            if let Cursor::Password(field) = &self.task.cursor {
                // the cursor is in a password field: the text is never sent, the user is asked to enter it
                self.pending = Some(Pending { need: field.clone(), line: unseen, got, command: None });
                self.hide_raw = true;
                return Ok(true);
            }
            let why = if self.task.has_secure && matches!(self.task.cursor, Cursor::Unknown) {
                NOT_KNOWN // the text could land in the password field: the model has to say where it goes
            } else if self.task.has_secure && c.kind == Kind::Type && text_moves(c.args.first().map_or("", Arg::text), area).0 {
                MOVES_ON // the text after the tab would land in the next field
            } else {
                ""
            };
            if !why.is_empty() {
                self.task.fb.push(format!("not sent: {unseen} ({why})"));
                self.task.refused += 1;
                self.hide_raw = true;
                let row = Json::obj([("line", Json::from(unseen)), ("kind", Json::from("reject")), ("why", Json::from(why)), ("got_ms", Json::from(got))]);
                (self.on_event)("command", &row);
                self.cmds.push(row);
                return Ok(true);
            }
        }
        let why = match self.policy.file_key(c) {
            Some(FileKey::Trash) if self.task.trashed => TRASHED,
            Some(FileKey::Open) if self.task.on_file => OPENS,
            _ => "",
        };
        if !why.is_empty() {
            self.task.fb.push(format!("not sent: {} ({why})", head(&shown, 40)));
            self.task.refused += 1;
            self.note(line, "reject", Some(why), got);
            (self.on_event)("command", &self.cmds[self.cmds.len() - 1]);
            return Ok(true);
        }
        if self.policy.confirm && matches!(c.kind, Kind::Click | Kind::Double) {
            let e = target(self.win, c, self.w, self.h, token);
            let control = e.filter(|e| self.policy.click(self.win, Some(e)).is_empty()).and_then(|e| self.policy.consequential(self.win, Some(e)));
            if let Some(control) = control {
                // the click would be sent, and it has consequences: the user decides
                let need = place(self.win, control, "confirm", Some(head(strip(line), 200).to_string()));
                self.pending = Some(Pending { need, line: head(line, 200).to_string(), got, command: Some((c.clone(), shown, token)) });
                return Ok(true);
            }
        } else if self.policy.confirm {
            if let Some((name, controls)) = self.policy.key_need(self.win, c, area) {
                // the key may send, submit or delete: the user decides
                let (pid, window_id, app) = (self.win.pid.clone(), self.win.wid.clone(), self.win.app_name.clone());
                let need = Need { kind: "confirm", line: Some(head(strip(line), 200).to_string()), name, frame: Json::Null, pid, window_id, app, controls: Some(controls) };
                self.pending = Some(Pending { need, line: head(line, 200).to_string(), got, command: Some((c.clone(), shown, None)) });
                return Ok(true);
            }
        }
        if self.holding() {
            // the user is using the computer: the reply ends here, nothing is sent
            self.held = Some(Held { line: head(line, 200).to_string(), got, shown, also: None });
            return Ok(true);
        }
        self.perform(c, line, &shown, got, token, &[])?;
        Ok(true)
    }

    /// Send one command that passed the checks, and write down what came of it. `extra` goes into its record.
    fn perform(&mut self, c: &Command, line: &str, shown: &str, got: f64, token: Option<i64>, extra: &[(&str, Json)]) -> Result<(), String> {
        let landed = target(self.win, c, self.w, self.h, token);
        let landed_on = landed.map(|e| (kind_of(e), self.win.name_of(e)));
        let area = matches!(self.task.cursor, Cursor::Ordinary { area: true });
        let t = Instant::now();
        let (why, hitname) = execute(self.drv, self.win, self.policy, c, self.w, self.h, token)?;
        let why = hide(&why, &self.win.hidden); // a Driver's reason is cut to length below: hide first
        let mut row = Json::obj([
            ("line", Json::from(head(line, 200))),
            ("kind", Json::from(c.kind.name())),
            ("args", c.args_json()),
            ("got_ms", Json::from(got)),
            ("exec_ms", Json::from(round1(t.elapsed().as_secs_f64() * 1000.0))),
        ]);
        if !hitname.is_empty() {
            row.set("hit", Json::from(hitname.as_str()));
            self.task.fb.push(format!("{} -> {}", head(shown, 40), hitname));
        }
        if !why.is_empty() {
            row.set("kind", Json::from("reject"));
            row.set("why", Json::from(why.as_str()));
            self.task.fb.push(format!("not sent: {} ({})", head(shown, 40), head(&why, 140)));
            self.task.refused += 1;
        } else {
            let hit = if hitname.is_empty() { String::new() } else { format!(" ({hitname})") };
            self.task.hist.push(format!("{}{}", head(shown, 120), hit));
            self.last = Some(c.clone());
            self.sent = Some(true);
            if matches!(c.kind, Kind::Click | Kind::Double) {
                // Typed text goes where the cursor is. A click on a text field puts it there. After a click on
                // anything else the place is known only if it was a password field (asking again is the safe side); a
                // click on a label or a button can move the cursor out of an ordinary field.
                match landed {
                    Some(e) if is_secure(Some(e)) => self.task.cursor = Cursor::Password(place(self.win, e, "password", None)),
                    Some(e) if takes_text(e) => self.task.cursor = Cursor::Ordinary { area: e.str_at("role") == Some(AREA) },
                    _ if matches!(self.task.cursor, Cursor::Ordinary { .. }) => self.task.cursor = Cursor::Unknown,
                    _ => {}
                }
            } else if self.policy.leaves_field(c, area) {
                self.task.cursor = Cursor::Unknown; // Tab, Enter: the cursor may be in another field now
            }
            if self.policy.files {
                self.selection(c, landed_on.as_ref().map(|(kind, name)| (kind.as_str(), name.as_str())));
            }
            if c.kind.is_ui() {
                self.acted = true;
                self.task.actions += 1;
                if self.task.first.is_none() {
                    self.task.first = Some(self.task.ep());
                }
            }
        }
        for (k, v) in extra {
            row.set(k, v.clone());
        }
        (self.on_event)("command", &row);
        self.cmds.push(row);
        if self.pace_ms > 0 && why.is_empty() && c.kind.is_ui() {
            // the user's chosen pace: a pause after every action that was sent
            let (t, pace) = (Instant::now(), Duration::from_millis(self.pace_ms));
            while t.elapsed() < pace && !(self.should_stop)() {
                sleep(HOLD_POLL.min(pace));
            }
            // the pause is the user's choice, not the task's time: off the clock like a wait for the user
            self.task.paced = Some(round1(self.task.paced.unwrap_or(0.0) + t.elapsed().as_secs_f64() * 1000.0));
        }
        Ok(())
    }

    /// What a command that was sent means for the selection in a window that lists files. `on`: the kind and the name
    /// of the element a click landed on.
    fn selection(&mut self, c: &Command, on: Option<(&str, &str)>) {
        if self.policy.file_key(c) == Some(FileKey::Trash) {
            (self.task.trashed, self.task.on_file) = (true, false);
            return;
        }
        match c.kind {
            Kind::Click | Kind::Double => match on {
                // a button of the toolbar selects nothing
                Some((kind, _)) if short::PRESSED.contains(&kind) => {}
                Some((_, name)) => (self.task.trashed, self.task.on_file) = (false, is_file_name(name)),
                None => self.task.on_file = false,
            },
            Kind::Press | Kind::Type => {
                // a key moves the selection; with shift the item that was clicked stays in it
                let extends = c.kind == Kind::Press && c.args.first().is_some_and(|a| a.text().starts_with("Shift+"));
                (self.task.trashed, self.task.on_file) = (false, self.task.on_file && extends);
            }
            _ => {}
        }
    }

    /// The reply stopped at a command that is the user's to do or to allow: ask, then act on the answer.
    fn settle(&mut self) -> Result<(), String> {
        if let Some(h) = self.held.take() {
            let held = self.wait_out();
            self.note(&h.line, "not_sent", Some("held"), h.got);
            let at = self.cmds.len() - 1;
            self.cmds[at].set("held_ms", Json::from(held));
            if let Some(also) = &h.also {
                self.note(also, "not_sent", Some("held"), h.got); // the text that came with the click in one command
            }
            self.task.fb.push(format!("not sent: {} ({HELD})", head(&h.shown, 40)));
            self.task.free += 1; // this turn was the user's, not the model's: it is not counted
            return Ok(());
        }
        let Some(p) = self.pending.take() else { return Ok(()) };
        let seen = p.command.as_ref().and_then(|(c, _, token)| self.reviewed(c, *token));
        (self.on_event)("need", &p.need.to_json());
        let t = Instant::now();
        let mut answer = match self.on_need.as_mut() {
            Some(ask_user) => ask_user(&p.need),
            None => Answer::Decline,
        };
        let waited = round1(t.elapsed().as_secs_f64() * 1000.0);
        self.task.waited = Some(round1(self.task.waited.unwrap_or(0.0) + waited));
        let (mut stale, mut gone) = (false, false);
        if answer == Answer::Proceed && !(self.should_stop)() {
            if self.holding() {
                self.wait_out(); // the user is still using the computer: wait until they are done
            }
            if !(self.should_stop)() && !self.still(&p, seen.as_ref())? {
                if p.command.is_none() {
                    // they typed the password and pressed Return: the field left with the page
                    gone = true;
                    self.task.cursor = Cursor::Unknown;
                } else {
                    stale = true; // a yes is for what the user was shown, nothing else
                }
            }
        }
        if (self.should_stop)() {
            (answer, stale) = (Answer::Stop, false);
        }
        let extra = [("need", Json::from(p.need.kind)), ("answer", Json::from(if stale { STALE } else { answer.name() })), ("waited_ms", Json::from(waited))];
        (self.on_event)("need_end", &Json::obj(extra.clone()));
        let mut row = Json::obj([("line", Json::from(p.line.as_str()))]);
        match (answer, p.command) {
            (Answer::Stop, _) => {
                // like the stop flag: nothing more is sent
                self.task.quit = true;
                row.set("kind", Json::from("not_sent"));
                row.set("why", Json::from("stopped"));
            }
            (_, None) => {
                row.set("kind", Json::from("need"));
                let entered = answer == Answer::Proceed;
                let fb = match (entered, gone) {
                    (true, true) => "the user entered the password themselves; the field is no longer shown",
                    (true, false) => "the user entered the password themselves",
                    _ => "the user did not enter the password",
                };
                self.task.fb.push(fb.to_string());
                self.task.refused += !entered as i64;
            }
            (decided, Some((c, shown, _))) if stale || decided == Answer::Decline => {
                let why = if stale { CHANGED } else { "the user declined" };
                row.set("kind", Json::from("reject"));
                row.set("args", c.args_json());
                row.set("why", Json::from(why));
                self.task.fb.push(format!("not sent: {} ({why})", head(&shown, 40)));
                self.task.refused += 1;
                row.set("got_ms", Json::from(p.got));
                extra.iter().for_each(|(k, v)| row.set(k, v.clone()));
                (self.on_event)("command", &row);
                self.cmds.push(row);
                return Ok(());
            }
            (_, Some((c, shown, token))) => return self.perform(&c, &p.line, &shown, p.got, token, &extra),
        }
        row.set("got_ms", Json::from(p.got));
        extra.iter().for_each(|(k, v)| row.set(k, v.clone()));
        self.cmds.push(row);
        Ok(())
    }

    /// A line in the plain spelling: `click #id`, `type #id "text"`, or anything the grammar parses.
    fn plain(&mut self, s: &str, ms: Ms) -> Result<bool, String> {
        if let Some((verb, code, rest)) = id_form(strip(s)) {
            let token = index_of(&code.to_ascii_lowercase());
            let click = Parsed::Command(Command { kind: if verb == "double" { Kind::Double } else { Kind::Click }, args: Vec::new() });
            if verb != "type" {
                return self.run(&click, s, ms, Some(token));
            }
            // `type #id "text"`: click the element, then type. The pair counts as one command against the turn's limit.
            self.run(&click, &format!("click #{code}"), ms, Some(token))?;
            let text = grammar::unquote(rest).filter(|t| !t.is_empty());
            if let (Some(t), true) = (&text, self.held.is_some()) {
                // the user is using the computer: the click was not sent, and neither is its text. Text meant for a
                // password field is kept out of the records, as it is when it is asked for.
                let Parsed::Command(click) = &click else { unreachable!("a click is a command") };
                let secure = is_secure(target(self.win, click, self.w, self.h, Some(token)));
                let line = if secure { format!("type \"{HIDDEN}\"") } else { head(&format!("type \"{t}\""), 200).to_string() };
                self.held.as_mut().expect("checked above").also = Some(line);
                self.hide_raw = self.hide_raw || secure;
                return Ok(true);
            }
            if let (Some(t), true) = (&text, self.pending.is_some()) {
                // the click waits for the user's yes, and the reply stops there
                let line = format!("type \"{t}\"");
                let why = "not typed: the turn stopped at a click the user has to confirm";
                self.task.fb.push(format!("not sent: {} ({})", head(&hide(head(&line, 200), &self.win.hidden), 40), why));
                let row = Json::obj([
                    ("line", Json::from(head(&line, 200))),
                    ("kind", Json::from("reject")),
                    ("args", Json::arr([Json::from(t.as_str())])),
                    ("why", Json::from(why)),
                    ("got_ms", Json::from(ms())),
                ]);
                (self.on_event)("command", &row);
                self.cmds.push(row);
                return Ok(true);
            }
            return match (text, self.sent) {
                (Some(t), Some(true)) => {
                    let line = format!("type \"{t}\"");
                    self.run(&Parsed::Command(Command { kind: Kind::Type, args: vec![Arg::Text(t)] }), &line, ms, None)
                }
                (Some(t), None) => {
                    // the user pressed stop before the click
                    self.note(&format!("type \"{t}\""), "not_sent", Some("stopped"), ms());
                    Ok(true)
                }
                (Some(t), Some(false)) => {
                    // the click was refused or failed: the text is NOT typed
                    let line = format!("type \"{t}\"");
                    let why = format!("not typed: the click on #{} was not sent", code.to_lowercase());
                    self.task.fb.push(format!("not sent: {} ({})", head(&hide(head(&line, 200), &self.win.hidden), 40), why));
                    let row = Json::obj([
                        ("line", Json::from(head(&line, 200))),
                        ("kind", Json::from("reject")),
                        ("args", Json::arr([Json::from(t.as_str())])),
                        ("why", Json::from(why.as_str())),
                        ("got_ms", Json::from(ms())),
                    ]);
                    (self.on_event)("command", &row);
                    self.cmds.push(row);
                    Ok(true)
                }
                (None, _) => self.run(&Parsed::Reject("type: needs quoted text".to_string()), s, ms, None),
            };
        }
        match grammar::parse(s) {
            Some(c) => self.run(&c, s, ms, None),
            None => {
                self.note(s, "prose", None, ms());
                Ok(false)
            }
        }
    }

    /// The tool call that was being written is complete (or the reply ended): run it.
    fn flush_tc(&mut self, ms: Ms) -> Result<bool, String> {
        let Some(buf) = self.tc.take() else { return Ok(false) };
        let line = format!("<function={}", buf.join(" "));
        match grammar::from_toolcall(&buf) {
            None => {
                self.note(&line, "prose", None, ms());
                Ok(false)
            }
            // models often write a command as a line and then again as a tool call
            Some(Parsed::Command(c)) if self.last.as_ref() == Some(&c) => {
                self.note(&line, "repeat", None, ms());
                Ok(false)
            }
            Some(c) => self.run(&c, &grammar::toolcall_line(&buf, &c), ms, None),
        }
    }

    fn on_line(&mut self, line: &str, ms: Ms) -> Result<bool, String> {
        if self.task.done.is_some() || self.task.fail.is_some() || self.cut() {
            return Ok(false);
        }
        let s = strip(line.rsplit("</think>").next().unwrap_or(line));
        if let Some(tc) = self.tc.as_mut() {
            if s.contains("</function>") || s.contains("</tool_call>") {
                let before = s.split("</function>").next().unwrap_or("").split("</tool_call>").next().unwrap_or("");
                tc.push(before.to_string());
                return self.flush_tc(ms);
            }
            tc.push(s.to_string());
            return Ok(false);
        }
        if let Some((start, name, end)) = find_function(s) {
            let before = s[..start].replace("<tool_call>", "");
            let counted = if strip(&before).is_empty() { false } else { self.plain(strip(&before), ms)? };
            self.tc = Some(vec![name.to_string(), s[end..].to_string()]);
            return Ok(counted);
        }
        let s = s.replace("<tool_call>", "");
        if strip(&s).is_empty() {
            Ok(false)
        } else {
            self.plain(strip(&s), ms)
        }
    }
}

/// Drive one window until the model writes done or fail, the turns or the time run out, the watch stops the task, or
/// the user does. [`TaskResult::stop`] says which.
///
/// `on_event(kind, data)` is called with "turn" (a window read is about to be sent to the model), "command" (a command
/// was sent or refused), "need" (a step is the user's: the task waits), "need_end" (the user's answer), "reply" (the
/// model's turn is over) and "end". `should_stop()` is asked before every turn and before every command; once it
/// returns true nothing more is sent to the desktop. `on_need(need)` is called between "need" and "need_end"; it may
/// take as long as the user takes, and that time counts neither against the time limit nor in the time to the first
/// action. Without `on_need` every need is declined. A yes is bound to what the user was shown: the window is read
/// again before anything is sent, and if the control, its place, the window's title or (for a key) the listed
/// controls are no longer the same, nothing is sent and "need_end" says "stale". A password is different: there the
/// yes means "I have entered it", and a field that is gone by then went with the page when they pressed Return. The
/// answer stays a yes, and the model is told that the field is no longer shown.
///
/// `Err` means the conversation with the Driver broke outside a turn (the prototype raises there).
#[allow(clippy::too_many_arguments)]
pub fn run_task(
    eng: &mut Engine,
    drv: &mut Driver,
    win: &mut Win,
    policy: &Policy,
    instruction: &str,
    titles: Option<&[String]>,
    on_event: &mut dyn FnMut(&str, &Json),
    should_stop: &dyn Fn() -> bool,
    on_need: Option<&mut dyn FnMut(&Need) -> Answer>,
) -> Result<TaskResult, String> {
    run_task_with(eng, drv, win, policy, instruction, titles, on_event, should_stop, on_need, Hooks::default())
}

/// One short question ([`crate::short`]): the reply's first line, and what is kept of the request for the record.
/// An error is kept as its first words; nothing is said then.
fn short_ask(eng: &mut Engine, text: &str, max_tokens: i64) -> (String, Json) {
    let body = eng.body_short(short::SYSTEM, text, max_tokens);
    match ask(eng, &body, 1, &mut |_: &str, _: &dyn Fn() -> f64| Ok::<bool, String>(false)) {
        Ok(rec) => {
            let said = rec.str_at("raw").and_then(|raw| raw.lines().find(|l| !strip(l).is_empty())).map(|l| strip(l).to_string()).unwrap_or_default();
            let mut kept = Json::obj([("said", Json::from(said.as_str())), ("body_bytes", Json::from(body.len()))]);
            for k in ["first_token_ms", "end_ms", "usage"] {
                if let Some(v) = rec.get(k) {
                    kept.set(k, v.clone());
                }
            }
            (said, kept)
        }
        Err(e) => (String::new(), Json::obj([("error", Json::from(head(&e, 200)))])),
    }
}

/// [`run_task`] with what a window on the desktop adds (see [`Hooks`]): more events, "hold", "hold_end" and "said".
#[allow(clippy::too_many_arguments)]
pub fn run_task_with(
    eng: &mut Engine,
    drv: &mut Driver,
    win: &mut Win,
    policy: &Policy,
    instruction: &str,
    titles: Option<&[String]>,
    on_event: &mut dyn FnMut(&str, &Json),
    should_stop: &dyn Fn() -> bool,
    mut on_need: Option<&mut dyn FnMut(&Need) -> Answer>,
    mut hooks: Hooks,
) -> Result<TaskResult, String> {
    let base = open_windows(drv)?;
    let system = grammar::system_prompt(PER_TURN);
    let mut task = Task {
        hist: Vec::new(),
        fb: Vec::new(),
        done: None,
        fail: None,
        first: None,
        actions: 0,
        refused: 0,
        started: Instant::now(),
        cursor: Cursor::Unknown,
        trashed: false,
        on_file: false,
        fields: None,
        has_secure: false,
        waited: None,
        held: None,
        paced: None,
        free: 0,
        said: Vec::new(),
        quit: false,
    };
    let mut turns: Vec<Json> = Vec::new();
    // what each view of the window showed when the task first saw it
    let mut views = Views::new();
    let mut stop = "turns".to_string();
    // what went wrong when the task ends on an error: for the end event, so that the person can be told which side it was
    let mut broke: Option<String> = None;
    let mut n = 0;
    // the task is one command of the client's own: its only turn sends no request
    let mut instant = hooks.instant.take();
    let was_instant = instant.is_some();
    // the first reply, when it was asked for before the task began
    let mut ahead = hooks.ahead.take().filter(|_| !was_instant && !hooks.short);
    let mut was_ahead = false;
    // one short question before the first request, unless the task is an instant one
    let mut short_first = hooks.short && !was_instant;
    // the short command that was sent and is asked about at the next read of the window
    let mut check: Option<String> = None;
    // the task ended on a short command
    let mut was_short = false;
    // a task that is held again and again ends by the stop flag or the time limit only
    while n - task.free < TURNS {
        n += 1;
        if task.ep() > SECONDS * 1000.0 {
            stop = "time".into();
            break;
        }
        if should_stop() {
            stop = "stopped".into();
            break;
        }
        if let Some(hold) = hooks.hold.filter(|hold| hold()) {
            wait_out(n, &mut task, hold, should_stop, on_event);
            if should_stop() {
                stop = "stopped".into();
                break;
            }
        }
        let t0 = Instant::now();
        let mut since = if n > 1 || ahead.is_some() { win.since(drv)? } else { None };
        if n == 1 && ahead.is_some() {
            // it was asked about the window as it was then: good only if that is the window now
            let same = win.still(since.as_ref());
            on_event("ahead", &Json::obj([("used", Json::Bool(same))]));
            if !same {
                (ahead, since) = (None, None);
            }
        }
        let read = match ahead.as_mut() {
            Some(a) => Ok((a.jpeg.take(), a.w.clone(), a.h.clone(), 0.0)),
            None => look(drv, win, should_stop),
        };
        let (jpeg, w, h) = match read {
            Ok((jpeg, w, h, _)) => (jpeg, w, h),
            Err(e) => {
                // the window is gone, or it is there and could not be read: the person is told which, and for the
                // second what the Driver said about it
                let gone = e.contains("window_not_found") || !drv.windows()?.iter().any(|w| py_eq(w.get("window_id"), Some(&win.wid)));
                if gone {
                    stop = format!("window_gone: {}", head(&e, 80));
                } else {
                    stop = "unreadable".into();
                    // the Driver's own sentence on it, when it gave one; nothing else of its answer is passed on
                    broke = e.strip_prefix(READ_FAILED).and_then(|why| why.strip_prefix(DEGRADED)).map(str::to_string);
                }
                break;
            }
        };
        let read_ms = round1(t0.elapsed().as_secs_f64() * 1000.0);
        // made after the read: what a password field holds by now is hidden in it
        let d = win.changes(since.as_ref());
        if n > 1 && !d.is_empty() {
            task.fb.push(format!("after turn {}, changes in the window: {}", n - 1, d));
        }
        let fields = text_fields(win);
        if task.fields.as_ref().is_some_and(|before| *before != fields) {
            task.cursor = Cursor::Unknown; // a new page or sheet: the cursor may be anywhere
        }
        task.fields = Some(fields);
        task.has_secure = win.els.iter().any(|e| is_secure(Some(e)));
        // FOCUS SIGNAL: the Driver's own word on the cursor, when the answer to `since` has one (it has none after a
        // change). A password field or another text field is where the cursor is; anything else says nothing about
        // where text would go, and what the client knew stays.
        if let Some(seen) = win.focused(since.as_ref()).filter(|e| is_secure(Some(e)) || takes_text(e)) {
            task.cursor = if is_secure(Some(seen)) { Cursor::Password(place(win, seen, "password", None)) } else { Cursor::Ordinary { area: seen.str_at("role") == Some(AREA) } };
        }
        // an instruction given during the task: one feedback line, on one line
        let told = hooks.inbox.as_mut().and_then(|inbox| inbox()).unwrap_or_default();
        let told = hide(&told.split(is_space).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "), &win.hidden);
        let told = head(&told, SAID_MAX).to_string();
        if !told.is_empty() {
            ahead = None; // the reply does not know of it
            task.said.push(format!("the user says: {told}"));
            on_event("said", &Json::obj([("turn", Json::from(n)), ("text", Json::from(told.as_str()))]));
        }
        let rows = win.rows();
        let n_rows = if rows.is_empty() { 0 } else { rows.matches('\n').count() + 1 };
        // the last check on what the model reads: the machine's serial number and UUID are replaced wherever they turn up
        let pinned = &task.said[task.said.len().saturating_sub(SAID_KEPT)..];
        let (title, nodes) = win.nodes();
        let since_start = views.line(&title, nodes, &win.hidden);
        on_event("turn", &Json::obj([("turn", Json::from(n)), ("read_ms", Json::from(read_ms)), ("elements", Json::from(n_rows))]));
        // what the short questions of this turn add to its record
        let mut shorts: Vec<(&str, Json)> = Vec::new();
        let app = first_truthy(&[Some(&win.app_name)]).map(Json::py_str).unwrap_or_default();
        // the short command of the turn before: is the request done, in the window as it is now? A view that is
        // new has no line to compare with, and is left to the loop.
        if let Some(carried) = check.take().filter(|_| !since_start.is_empty()) {
            let extra = [short::carried(&carried), since_start.clone()];
            let (said, mut kept) = short_ask(eng, &hide(&short::user_text(&app, &title, &rows, instruction, &extra, short::DONE), &win.hidden), short::DONE_TOKENS);
            let yes = short::yes(&said);
            on_event("check", &Json::obj([("turn", Json::from(n)), ("done", yes.map_or(Json::Null, Json::Bool)), ("end_ms", kept.get("end_ms").cloned().unwrap_or(Json::Null))]));
            if yes == Some(true) {
                kept.set("turn", Json::from(n));
                kept.set("read_ms", Json::from(read_ms));
                kept.set("check", Json::Bool(true));
                turns.push(kept);
                was_short = true;
                stop = "done".into();
                break;
            }
            shorts.push(("check", kept));
        }
        // the short question: a reply that is one command is this turn's line, and no long request is sent
        let mut short_cmd: Option<(Act, String)> = None;
        if std::mem::take(&mut short_first) && n == 1 {
            let (said, kept) = short_ask(eng, &hide(&short::user_text(&app, &title, &rows, instruction, &[], short::ACT), &win.hidden), short::ACT_TOKENS);
            let act = short::read(&said);
            let declined = act == Some(Act::Decline);
            short_cmd = act.and_then(|act| short::command(&act).map(|line| (act, line)));
            on_event(
                "short",
                &Json::obj([("turn", Json::from(n)), ("said", Json::from(said.as_str())), ("command", Json::Bool(short_cmd.is_some())), ("end_ms", kept.get("end_ms").cloned().unwrap_or(Json::Null))]),
            );
            if declined {
                // what the request names is not in the window: the task ends here, and nothing is tried in its place
                let mut kept = kept;
                kept.set("turn", Json::from(n));
                kept.set("read_ms", Json::from(read_ms));
                turns.push(kept);
                task.fail = Some(short::NOT_HERE.to_string());
                was_short = true;
                stop = "fail".into();
                break;
            }
            shorts.push(("short", kept));
        }
        let text = hide(&grammar::user_text(instruction, &w.py_str(), &h.py_str(), &task.hist, &task.fb, n, TURNS + task.free, &rows, pinned, &since_start), &win.hidden);
        let body = eng.body(&system, &text, jpeg.as_deref());
        let mut turn = Turn {
            n,
            drv: &mut *drv,
            win: &mut *win,
            policy,
            w: w.as_f64().unwrap_or(0.0),
            h: h.as_f64().unwrap_or(0.0),
            task: &mut task,
            on_event: &mut *on_event,
            should_stop,
            cmds: Vec::new(),
            acted: false,
            tc: None,
            last: None,
            sent: None,
            pending: None,
            hide_raw: false,
            on_need: match on_need.as_mut() {
                Some(ask_user) => Some(&mut **ask_user),
                None => None,
            },
            held: None,
            hold: hooks.hold,
            pace_ms: hooks.pace_ms,
        };
        let asked = match instant.take().or_else(|| short_cmd.as_ref().map(|(_, line)| line.clone())) {
            // the client's own line, or the line of a short question: it is handled where a line of the model is,
            // and nothing more is asked
            Some(line) => {
                let t = Instant::now();
                let ms = move || round1(t.elapsed().as_secs_f64() * 1000.0);
                turn.on_line(&line, &ms).map(|_| Json::obj([("raw", Json::from(line.as_str())), ("instant", Json::Bool(true)), ("end_ms", Json::from(ms()))]))
            }
            None if ahead.is_some() => {
                was_ahead = true;
                let Ahead { lines, mut rec, .. } = ahead.take().expect("just seen");
                let t = Instant::now();
                let ms = move || round1(t.elapsed().as_secs_f64() * 1000.0);
                let mut sent = 0;
                let ran = lines.iter().try_for_each(|line| {
                    if sent < PER_TURN && !turn.cut() {
                        sent += turn.on_line(line, &ms)? as usize;
                    }
                    Ok::<(), String>(())
                });
                ran.and_then(|()| {
                    if turn.tc.is_some() && turn.task.done.is_none() && turn.task.fail.is_none() && !turn.cut() {
                        turn.flush_tc(&ms)?;
                    }
                    rec.set("ahead", Json::Bool(true));
                    Ok(rec)
                })
            }
            None => {
                // a need ends the reading of this reply, and so does a hold
                let mut on_line = |line: &str, ms: &dyn Fn() -> f64| turn.on_line(line, ms).map(|counted| if turn.cut() { Line::Cut } else { Line::from(counted) });
                ask(eng, &body, PER_TURN, &mut on_line).and_then(|rec| {
                    if turn.tc.is_some() && turn.task.done.is_none() && turn.task.fail.is_none() && !turn.cut() {
                        let end_ms = rec.num_at("end_ms").unwrap_or(0.0);
                        turn.flush_tc(&|| end_ms)?;
                    }
                    Ok(rec)
                })
            }
        };
        let asked = asked.and_then(|mut rec| {
            if turn.hide_raw {
                rec.set("raw", Json::from(HIDDEN)); // the reply holds what the model wanted to enter: it is not kept
            }
            turn.settle()?; // the request is over and dropped: only now is the user asked
            Ok(rec)
        });
        let cmds = turn.cmds;
        let mut rec = match asked {
            Ok(rec) => rec,
            Err(e) => {
                turns.push(Json::obj([("turn", Json::from(n)), ("error", Json::from(head(&e, 200)))]));
                broke = Some(head(&e, 400).to_string());
                stop = "error".into();
                break;
            }
        };
        let acted = cmds.iter().any(|c| c.has("need") || c.str_at("why") == Some("held") || c.str_at("kind").and_then(|k| Kind::from_name(k)).is_some_and(|k| k.is_ui() || k == Kind::Wait));
        let reply = Json::obj([
            ("turn", Json::from(n)),
            ("first_token_ms", rec.get("first_token_ms").cloned().unwrap_or(Json::Null)),
            ("end_ms", rec.get("end_ms").cloned().unwrap_or(Json::Null)),
            ("commands", Json::from(cmds.len())),
        ]);
        rec.set("turn", Json::from(n));
        rec.set("read_ms", Json::from(read_ms));
        rec.set("jpeg_bytes", Json::from(jpeg.as_ref().map_or(0, Vec::len)));
        rec.set("img", Json::arr([w, h]));
        rec.set("rows", Json::from(n_rows));
        rec.set("cmds", Json::Arr(cmds));
        for (k, v) in shorts {
            rec.set(k, v);
        }
        if !told.is_empty() {
            rec.set("said", Json::from(told.as_str()));
        }
        turns.push(rec);
        on_event("reply", &reply);
        if was_instant {
            // the request was this one command: sent, it is done; not sent (refused, or the user said no), nothing is
            stop = if should_stop() || task.quit { "stopped" } else if task.actions > 0 { "done" } else { "refused" }.into();
            break;
        }
        if task.done.is_some() || task.fail.is_some() {
            stop = if task.fail.is_none() { "done" } else { "fail" }.into();
            break;
        }
        if should_stop() || task.quit {
            stop = "stopped".into();
            break;
        }
        // a short command that was sent: asked about at the next read, done when the window shows a change, or
        // done as it is ([`short::after`]). One that was not sent (refused, or the user said no) leaves the task to
        // the loop, which is told so like after any line; so does one that the window does not show.
        if let Some((act, line)) = short_cmd.take().filter(|_| task.actions > 0) {
            let next = short::after(&act, &rows);
            let ended = match next {
                After::Asked => {
                    check = Some(line);
                    None
                }
                After::Sent => Some("done".to_string()),
                After::Loop => None,
                After::Shown | After::Opened => {
                    let t = Instant::now();
                    let seen = shown(drv, win, next == After::Opened, &base, should_stop)?;
                    let ms = round1(t.elapsed().as_secs_f64() * 1000.0);
                    on_event("shown", &Json::obj([("turn", Json::from(n)), ("change", Json::Bool(seen == Shown::Change)), ("ms", Json::from(ms))]));
                    if let Some(rec) = turns.last_mut() {
                        rec.set("shown", Json::obj([("change", Json::Bool(seen == Shown::Change)), ("ms", Json::from(ms))]));
                    }
                    match seen {
                        // the titles a task may show are still the watch's to judge; a window that closed is the change
                        Shown::Change => Some(match titles.map(|_| watch(drv, win, &base, titles)).transpose()? {
                            Some(left) if !left.is_empty() && left != "window_gone" => left,
                            _ => "done".to_string(),
                        }),
                        Shown::Stop(why) => Some(why),
                        Shown::Nothing => None,
                    }
                }
            };
            if let Some(ended) = ended {
                was_short = ended == "done";
                stop = ended;
                break;
            }
        }
        if !acted {
            task.fb.push(format!("turn {n}: no command was executed"));
        }
        sleep(Duration::from_millis(250));
        let seen = watch(drv, win, &base, titles)?;
        if !seen.is_empty() {
            stop = seen;
            break;
        }
    }
    let wall_ms = task.ep();
    let mut end = Json::obj([
        ("stop", Json::from(stop.as_str())),
        ("done_said", Json::from(task.done.clone())),
        ("fail_said", Json::from(task.fail.clone())),
        ("actions", Json::Int(task.actions)),
        ("refused", Json::Int(task.refused)),
        ("first_action_ms", Json::from(task.first)),
        ("wall_ms", Json::from(wall_ms)),
    ]);
    if was_instant {
        end.set("instant", Json::Bool(true)); // only for a task that was one command of the client's own
    }
    if was_ahead {
        end.set("ahead", Json::Bool(true)); // only for a task whose first reply was asked for before it began
    }
    if was_short {
        end.set("short", Json::Bool(true)); // only for a task that ended on a short question: its command, or its decline
    }
    if let Some(broke) = &broke {
        end.set("error", Json::from(broke.as_str())); // only when the task ended on an error
    }
    if let Some(waited) = task.waited {
        end.set("waited_ms", Json::from(waited)); // only when the user was asked: wall_ms does not include it
    }
    if let Some(held) = task.held {
        end.set("held_ms", Json::from(held)); // only when there was a hold: wall_ms does not include it either
    }
    if let Some(paced) = task.paced {
        end.set("paced_ms", Json::from(paced)); // only when there was a pause: wall_ms does not include it either
    }
    on_event("end", &end);
    Ok(TaskResult {
        stop,
        n_turns: turns.len(),
        turns,
        actions: task.actions,
        refused: task.refused,
        first_action_ms: task.first,
        wall_ms, // the reading the end event carries
        done_said: task.done,
        fail_said: task.fail,
        waited_ms: task.waited,
        held_ms: task.held,
        paced_ms: task.paced,
        instant: was_instant,
        ahead: was_ahead,
        short: was_short,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The task's clock stands still while the user is asked: a long wait does not use up the time limit.
    #[test]
    fn the_clock_leaves_out_the_wait() {
        let Some(started) = Instant::now().checked_sub(Duration::from_secs(100)) else { return };
        let mut task = Task {
            hist: Vec::new(),
            fb: Vec::new(),
            done: None,
            fail: None,
            first: None,
            actions: 0,
            refused: 0,
            started,
            cursor: Cursor::Unknown,
            trashed: false,
            on_file: false,
            fields: None,
            has_secure: false,
            waited: None,
            held: None,
            paced: None,
            free: 0,
            said: Vec::new(),
            quit: false,
        };
        assert!(task.ep() > SECONDS * 1000.0, "100 s of work are over the limit");
        task.waited = Some(95_000.0);
        assert!((5_000.0..6_000.0).contains(&task.ep()), "5 s of work and 95 s of waiting are not: {}", task.ep());
        (task.waited, task.held) = (Some(40_000.0), Some(57_000.0));
        assert!((3_000.0..4_000.0).contains(&task.ep()), "nor are 3 s of work, 40 s of waiting and 57 s on hold: {}", task.ep());
    }

    /// A short click or key counts when the Driver names a change; "no change" and an answer that could not say do not.
    #[test]
    fn what_counts_as_a_change() {
        assert!(is_change("[12] AXStaticText \"7\" (was \"0\")"));
        assert!(!is_change("no change"));
        assert!(!is_change(""));
    }

    /// The app's own window titles: another app's windows do not count, the order does not, a second window does.
    #[test]
    fn the_titles_of_the_apps_windows() {
        let s = |t: &str| Json::from(t);
        let (finder, mail, null) = (s("Finder"), s("Mail"), Json::Null);
        let at_start = [(finder.clone(), s("work")), (mail.clone(), s("Inbox")), (finder.clone(), s("Desktop"))];
        let titles = |pairs: &[(Json, Json)]| own_titles(pairs.iter().map(|(app, title)| (app, title)), &finder);
        assert_eq!(titles(&at_start), ["Desktop", "work"]);
        // the same windows in another order, and a new mail window: no change for this app
        assert_eq!(titles(&[(mail.clone(), s("New Message")), (finder.clone(), s("Desktop")), (finder.clone(), s("work")), (mail.clone(), s("Inbox"))]), titles(&at_start));
        // the folder was opened in the same window; a window closed; a window without a title appeared
        assert_ne!(titles(&[(finder.clone(), s("notes")), (finder.clone(), s("Desktop"))]), titles(&at_start));
        assert_ne!(titles(&[(finder.clone(), s("work"))]), titles(&at_start));
        assert_ne!(titles(&[(finder.clone(), s("work")), (finder.clone(), s("Desktop")), (finder.clone(), null)]), titles(&at_start));
    }

    #[test]
    fn id_commands() {
        assert_eq!(id_form("click #ab"), Some(("click", "ab", "")));
        assert_eq!(id_form("Double  #Cd, then"), Some(("double", "Cd", ", then")));
        assert_eq!(id_form("type #ab \"7+8\""), Some(("type", "ab", "\"7+8\"")));
        assert_eq!(id_form("click #abc"), None);
        assert_eq!(id_form("click #a1"), None);
        assert_eq!(id_form("click#ab"), None);
        assert_eq!(id_form("press #ab"), None);
        assert_eq!(id_form("click 10 20"), None);
    }

    #[test]
    fn tool_call_openers() {
        assert_eq!(find_function("x <function=click> y"), Some((2, "click", 18)));
        assert_eq!(find_function("<function=> <function=a_b1>"), Some((12, "a_b1", 27)));
        assert_eq!(find_function("<function=click"), None);
    }

    #[test]
    fn titles_like_python_repr() {
        assert_eq!(title_repr(Some(&Json::from("Untitled"))), "'Untitled'");
        assert_eq!(title_repr(Some(&Json::from("it's"))), "\"it's\"");
        assert_eq!(title_repr(Some(&Json::Null)), "None");
        assert_eq!(title_repr(None), "None");
    }
}
