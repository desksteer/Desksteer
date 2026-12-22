//! The session: the panel, the loop on its worker thread and the world outside, driven the way a window drives them.
//! Every test goes through `intent` and `poll` only, against the fake Driver and the fake endpoint.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{calls, fake_driver_cmd, fixture, log_file, machine, sse_reply, Endpoint, Reply};
use desksteer::json::Json;
use desksteer::panel::{words, Input, Kind, Mode, Press, Speed, HOLD_MS, REST_MS};
use desksteer::session::{granted, pick_window, setup_rows, Allowed, Env, Pane, Session, Target, View, POLL_MS};
use desksteer::settings::Shortcut;

/// The process the fake Driver lists as the client's own (`fake_driver.DESK`).
const OWN: i64 = 7001;

/// A world of fakes: the fake Driver with the desk's windows, `front` in front; a settings file that names the fake
/// endpoint; every app the fake lists has the bundle id `bundle`.
struct World {
    dir: PathBuf,
    log: PathBuf,
    endpoint: Endpoint,
}

impl World {
    fn new(test: &str, replies: Vec<Reply>) -> World {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("desksteer-test-session-{}-{}-{test}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = World { log: log_file(test), endpoint: Endpoint::serve(replies), dir };
        std::fs::write(world.dir.join("key"), "invented-key\n").unwrap();
        world.write_settings(&[]);
        world
    }

    fn settings(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    /// The settings file: the fake endpoint, a model, the key file, and `more`.
    fn write_settings(&self, more: &[(&str, &str)]) {
        let mut all = Json::obj([("endpoint", Json::from(self.endpoint.url())), ("model", Json::from("test-model")), ("api_key_file", Json::from(self.dir.join("key").to_str().unwrap()))]);
        for (key, value) in more {
            all.set(key, Json::from(*value));
        }
        std::fs::write(self.settings(), all.dumps(false)).unwrap();
    }

    fn env(&self, driver_options: &str, bundle: &'static str) -> Env {
        Env {
            settings: Some(self.settings()),
            driver_cmd: Some(format!("{} --desk {driver_options}", fake_driver_cmd(&self.log))),
            hidden: Some(machine()),
            own_pid: OWN,
            bundle_of: Box::new(move |_| bundle.to_string()),
        }
    }

    fn session(&self, driver_options: &str, bundle: &'static str) -> Session {
        Session::new(self.env(driver_options, bundle))
    }

    /// The tools the fake Driver was called with, in order.
    fn tools(&self) -> Vec<String> {
        calls(&self.log).iter().map(|c| c.str_at("tool").unwrap_or("").to_string()).collect()
    }

    /// The calls that act on the desktop.
    fn acted(&self) -> Vec<String> {
        self.tools().into_iter().filter(|t| !matches!(t.as_str(), "list_windows" | "get_window_state" | "bring_to_front" | "check_permissions")).collect()
    }

    /// The text of the prompt of request `n` (from 1).
    fn prompt(&self, n: usize) -> String {
        String::from_utf8_lossy(&self.endpoint.requests()[n - 1].body).to_string()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        let _ = std::fs::remove_file(&self.log);
    }
}

/// Poll as a window would until the view is as wanted; the drafts that came by are kept in `drafts`.
fn until(s: &mut Session, drafts: &mut Vec<String>, what: &str, wanted: impl Fn(&View) -> bool) -> View {
    let give_up = Instant::now() + Duration::from_secs(30);
    loop {
        let view = s.poll(s.now());
        drafts.extend(view.draft.clone());
        if wanted(&view) {
            return view;
        }
        assert!(Instant::now() < give_up, "waited in vain for {what}; the window shows {:?}", view.panel);
        // a window sleeps until the deadline; while a task runs that is never long
        if view.busy {
            assert!(s.deadline().is_some_and(|d| d <= s.now() + POLL_MS), "a running task is polled");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn presses(view: &View) -> Vec<Press> {
    view.buttons.iter().map(|b| b.press).collect()
}

/// A reply that comes slowly: in pieces of three characters, `pause_ms` apart.
fn slow(text: &str, pause_ms: u64) -> Reply {
    match sse_reply(text, 3) {
        Reply::Sse { pieces, finish, .. } => Reply::Sse { pieces, pause_ms, finish },
        other => other,
    }
}

/// The model gives up: the window says that the task could not be finished, with the reason the model gave.
#[test]
fn a_task_the_model_gave_up_on_through_the_window() {
    let world = World::new("fail", vec![sse_reply("click #af\n", 7), sse_reply("fail \"the window has no percent key\"\nclick #ag\n", 7)]);
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    let at = s.now();
    s.intent(at, Input::Submit("compute 20 percent of 50".into()));
    let end = until(&mut s, &mut drafts, "the end of the task", |v| !v.busy);
    assert_eq!((end.kind, end.title.as_str(), end.note.as_str()), (Kind::Failed, words::FAILED, "the window has no percent key"));
    assert!(end.buttons.is_empty() && end.pointer.is_none() && drafts.is_empty());
    assert_eq!(world.acted(), ["click"], "nothing is sent after fail");
    // the second request carried the line that compares the window with the start of the task
    assert!(world.prompt(2).contains("Since the start of the task: no longer shown: text \\\"0\\\"; newly shown: text \\\"1\\\""));
    assert!(!world.prompt(1).contains("Since the start of the task: no"));
}

/// A whole task, from the text the person enters to "Done", through intents and polls only.
#[test]
fn a_whole_task_through_the_window() {
    let world = World::new("whole", vec![sse_reply("click #af\nclick #ah\nclick #ag\n", 7), sse_reply("done \"15\"\n", 7)]);
    world.write_settings(&[("speed", "balanced")]);
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    let idle = s.view();
    assert_eq!((idle.kind, idle.title.as_str(), idle.busy, idle.speed, idle.placeholder), (Kind::Idle, words::READY, false, Speed::Balanced, words::ASK_ME));
    assert_eq!(s.deadline(), None, "nothing to wait for");
    assert!(!world.log.exists(), "the Driver is not started before a task is asked for");

    let at = s.now();
    let view = s.intent(at, Input::Submit("add 7 and 8".into()));
    assert_eq!((view.kind, view.note.as_str(), view.busy, view.placeholder), (Kind::Working, words::STARTING, true, words::ADD));
    assert_eq!(presses(&view), [Press::Stop]);
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!((done.title.as_str(), done.note.as_str(), done.busy), (words::DONE, "15", false));
    assert!(done.buttons.is_empty() && done.pointer.is_none() && drafts.is_empty());

    // the window in front, not the client's own and not the one on another desktop; brought to the front, then used
    assert_eq!(s.target(), Some(&Target { app: "Calculator".into(), bundle: "com.apple.calculator".into(), pid: 4242, window_id: 77 }));
    assert_eq!(world.tools()[..3], ["list_windows", "bring_to_front", "list_windows"]);
    assert_eq!(world.acted(), ["click", "click", "click"]);
    assert!(calls(&world.log).iter().all(|c| c.get("args").and_then(|a| a.get("window_id")).is_none_or(|w| w == &Json::Int(77))));
    // the engine is the one the settings name, with the key from the file they name
    let asked = world.endpoint.requests();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].head.to_lowercase().contains("authorization: bearer invented-key"));
    assert!(world.prompt(1).contains("\"model\":\"test-model\"") || world.prompt(1).contains("\"model\": \"test-model\""));
    assert!(world.prompt(1).contains("Task: add 7 and 8"));

    // "Done" rests for a while, then the window is ready again
    let rest = s.deadline().expect("the rest ends");
    assert!(rest <= s.now() + REST_MS);
    let view = s.poll(rest);
    assert_eq!((view.kind, s.deadline()), (Kind::Idle, None));
}

/// A password is the person's to enter: the window asks, points at the field, and Continue lets the task go on.
/// The text is never typed for them.
#[test]
fn a_password_is_handed_over_and_continued() {
    let world = World::new("password", vec![sse_reply(&common::fill("type #ac \"{password}\"\n"), 9), sse_reply("done \"signed in\"\n", 9)]);
    let mut s = world.session("--front 3", "com.apple.TextEdit");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("sign in".into()));
    let ask = until(&mut s, &mut drafts, "the hand-over", |v| v.kind == Kind::YourTurn);
    assert_eq!((ask.title.as_str(), presses(&ask)), (words::YOUR_TURN, vec![Press::Skip, Press::Continue]));
    assert!(ask.note.starts_with("Enter the password in ") && ask.note.ends_with("It is never typed for you."), "{}", ask.note);
    assert_eq!(ask.detail, None, "what the model wanted to type is not shown");
    let pointer = ask.pointer.clone().expect("the field is pointed at");
    assert_eq!(pointer.note, words::PASSWORD_HERE);
    assert!(pointer.frame.w > 0.0 && pointer.frame.h > 0.0);
    assert_eq!(s.target().map(|t| (t.app.as_str(), t.window_id)), Some(("Notes", 3)));
    // the task waits for as long as the person takes: polls change nothing
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(s.poll(s.now()).panel, ask.panel);
    assert_eq!(world.endpoint.requests().len(), 1);

    let view = s.intent(s.now(), Input::Continue);
    assert_eq!((view.kind, view.note.as_str(), view.pointer.is_none()), (Kind::Working, words::CHECKING, true));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, "signed in");
    assert_eq!(world.acted(), ["click"], "the click into the field is sent, the text never is");
    assert!(world.prompt(2).contains("the user entered the password themselves"));
    let everything = world.endpoint.requests().iter().map(|r| String::from_utf8_lossy(&r.body).to_string()).collect::<String>();
    assert!(!everything.contains(&common::password()));
}

/// A click with consequences is the person's to allow: Dismiss, and it is not sent.
#[test]
fn an_approval_is_dismissed() {
    let world = World::new("dismiss", vec![sse_reply("click #ae\n", 9), sse_reply("done\n", 9)]);
    let mut s = world.session("--front 3", "com.apple.TextEdit");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("send the note".into()));
    let ask = until(&mut s, &mut drafts, "the question", |v| v.kind == Kind::YourTurn);
    assert_eq!((presses(&ask), ask.detail.as_deref()), (vec![Press::Dismiss, Press::Approve], Some("click #ae")));
    assert_eq!(ask.note, "Allow a click on \u{201c}Send\u{201d}?");
    assert_eq!(ask.pointer.as_ref().map(|p| p.note.as_str()), Some(words::CLICK_HERE));
    // a button this question does not have is nothing
    assert_eq!(s.intent(s.now(), Input::Continue).panel, ask.panel);

    let view = s.intent(s.now(), Input::Dismiss);
    assert_eq!((view.kind, view.note.as_str(), view.pointer.is_none()), (Kind::Working, words::DECLINED, true));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, words::FINISHED);
    assert!(world.acted().is_empty(), "the click was not sent: {:?}", world.acted());
    assert!(world.prompt(2).contains("the user declined"));
}

/// Stop while a question is open: the question is answered with a stop, nothing is sent, and the model is not asked
/// again.
#[test]
fn stop_during_a_question() {
    let world = World::new("stop", vec![sse_reply("click #ae\n", 9), sse_reply("done\n", 9)]);
    let mut s = world.session("--front 3", "com.apple.TextEdit");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("send the note".into()));
    until(&mut s, &mut drafts, "the question", |v| v.kind == Kind::YourTurn);
    let view = s.intent(s.now(), Input::Stop);
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str()), (Kind::Working, words::STOPPING, words::WAITING_TO_STOP));
    assert_eq!((view.buttons[0].press, view.buttons[0].enabled, view.pointer.is_none()), (Press::Stop, false, true));
    let stopped = until(&mut s, &mut drafts, "the stop", |v| v.kind == Kind::Stopped);
    assert_eq!((stopped.title.as_str(), stopped.note.as_str(), stopped.busy), (words::STOPPED, words::STOPPED_NOTE, false));
    assert!(world.acted().is_empty());
    assert_eq!(world.endpoint.requests().len(), 1);

    // the next task starts with the stop flag down
    drop(s);
    let world = World::new("stop-then-go", vec![slow("click #af\n", 60), sse_reply("done\n", 9), sse_reply("click #ag\n", 9), sse_reply("done \"again\"\n", 9)]);
    let mut s = world.session("", "com.apple.calculator");
    s.intent(s.now(), Input::Submit("press 7".into()));
    until(&mut s, &mut drafts, "the first turn", |v| v.note == words::LOOKING);
    // Esc twice, in the window: the same stop
    s.intent(s.now(), Input::Esc { field_has_text: false });
    let view = s.intent(s.now(), Input::Esc { field_has_text: false });
    assert_eq!(view.title, words::STOPPING);
    until(&mut s, &mut drafts, "the stop", |v| v.kind == Kind::Stopped);
    assert!(world.acted().is_empty(), "the reply was cut before its command: {:?}", world.acted());
    let asked = world.endpoint.requests().len();
    s.intent(s.now(), Input::Submit("press 8".into()));
    let done = until(&mut s, &mut drafts, "the second task", |v| v.kind == Kind::Done);
    assert!(world.endpoint.requests().len() > asked && !done.busy);
}

/// A text entered while a task runs is an instruction for it: it waits until the next turn takes it, and the model
/// reads it from then on.
#[test]
fn an_instruction_during_a_task() {
    let world = World::new("said", vec![slow("click #af\n", 80), sse_reply("click #ag\n", 9), sse_reply("done \"5\"\n", 9)]);
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("press 7".into()));
    until(&mut s, &mut drafts, "the first turn", |v| v.note == words::LOOKING);
    let view = s.intent(s.now(), Input::Submit("  now press 8 as well ".into()));
    assert_eq!((view.waiting, view.kind, view.placeholder), (1, Kind::Working, words::ADD));
    let heard = until(&mut s, &mut drafts, "the instruction to be taken", |v| v.waiting == 0);
    assert_eq!((heard.kind, heard.busy), (Kind::Working, true));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, "5");
    assert!(!world.prompt(1).contains("the user says"));
    for turn in [2, 3] {
        assert!(world.prompt(turn).contains("Feedback:\\nthe user says: now press 8 as well\\n"), "turn {turn}");
    }
    assert_eq!(world.acted(), ["click", "click"]);
    assert!(drafts.is_empty());

    // an instruction that comes too late for the task that is finishing goes back into the field: no task starts by
    // itself. Return on it is the next task.
    drop(s);
    let world = World::new("said-late", vec![slow("done \"first\"\n", 80), sse_reply("done \"second\"\n", 9)]);
    let mut s = world.session("", "com.apple.calculator");
    s.intent(s.now(), Input::Submit("press 7".into()));
    until(&mut s, &mut drafts, "the first turn", |v| v.note == words::LOOKING);
    s.intent(s.now(), Input::Submit("then press 8".into()));
    let done = until(&mut s, &mut drafts, "the end of the first task", |v| v.kind == Kind::Done);
    assert_eq!((done.note.as_str(), done.waiting, done.busy, drafts.as_slice()), ("first", 0, false, &["then press 8".to_string()][..]));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!((s.poll(s.now()).busy, world.endpoint.requests().len()), (false, 1), "nothing started by itself");
    s.intent(s.now(), Input::Submit(drafts.pop().unwrap()));
    until(&mut s, &mut drafts, "the second task", |v| v.kind == Kind::Done && v.note == "second");
    assert!(world.prompt(2).contains("Task: then press 8") && !world.prompt(2).contains("the user says"));
}

/// The person uses the computer while a task runs: the task holds still, the command that was about to go is not
/// sent, and the task goes on by itself once they have stopped.
#[test]
fn a_hold_from_activity() {
    let world = World::new("hold", vec![slow("click #af\n", 80), sse_reply("click #ag\n", 9), sse_reply("done\n", 9)]);
    let mut s = world.session("", "com.apple.calculator");
    s.tells_input_apart(true);
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("press 7".into()));
    until(&mut s, &mut drafts, "the first turn", |v| v.note == words::LOOKING);
    let moved = s.now();
    let view = s.intent(moved, Input::Activity);
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str()), (Kind::Paused, words::PAUSED, words::PAUSED_NOTE));
    assert_eq!(presses(&view), [Press::Stop]);
    assert!(s.deadline().is_some_and(|d| d <= moved + HOLD_MS));
    // while they go on, it stays held
    std::thread::sleep(Duration::from_millis(350));
    let again = s.now();
    assert_eq!(s.intent(again, Input::Activity).kind, Kind::Paused);
    let on = until(&mut s, &mut drafts, "the task to go on", |v| v.kind == Kind::Working);
    assert!(s.now() >= again + HOLD_MS, "it went on {} ms after the last sign of the person", s.now() - again);
    assert!(on.busy);
    until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    // the click of the reply that was cut was never sent; the one of the turn after it was
    assert_eq!(world.acted(), ["click"]);
    assert!(world.prompt(2).contains("not sent: click #af (the user was using the computer: look again)"));
    assert!(world.prompt(2).contains("Turn 2 of 11."), "the turn that was cut does not count");
}

/// No window to work in: the task is not started, the window says why, and the text is back in the field.
#[test]
fn no_usable_window() {
    // the app in front has no policy of its own
    let world = World::new("no-policy", vec![sse_reply("click #af\n", 9)]);
    let mut s = world.session("", "org.example.calculator");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str()), (Kind::Failed, words::NOT_STARTED, "Desksteer cannot work in Calculator yet."));
    assert_eq!(drafts, ["add 7 and 8"]);
    assert_eq!((world.tools(), world.endpoint.requests().len(), s.target()), (vec!["list_windows".to_string()], 0, None));
    assert_eq!(s.deadline(), None);

    // no telling which window is in front: none is taken
    drop(s);
    let world = World::new("no-order", vec![]);
    let mut s = world.session("--no-order", "com.apple.calculator");
    drafts.clear();
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str(), world.tools()), (Kind::Failed, words::NO_WINDOW, vec!["list_windows".to_string()]));
    // asked again with the same text, it is tried again
    let view = s.intent(s.now(), Input::Submit(drafts.pop().unwrap()));
    assert_eq!((view.kind, view.note.as_str()), (Kind::Working, words::STARTING));
    until(&mut s, &mut drafts, "the second refusal", |v| v.kind == Kind::Failed);

    // no Driver
    drop(s);
    let world = World::new("no-driver", vec![]);
    let mut s = Session::new(Env { driver_cmd: Some(fixture("no-such-driver").display().to_string()), ..world.env("", "com.apple.calculator") });
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str()), (Kind::Failed, words::NO_DRIVER));

    // the model's endpoint is down: said before anything touches the desktop
    drop(s);
    let world = World::new("no-endpoint", vec![]);
    std::fs::write(world.settings(), r#"{"endpoint": "http://127.0.0.1:1/v1", "model": "m"}"#).unwrap();
    let mut s = world.session("", "com.apple.calculator");
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert!(view.kind == Kind::Failed && view.note.starts_with("The model cannot be reached: "), "{}", view.note);
    assert!(!world.log.exists(), "the Driver was not started");
}

/// The window in front, from the Driver's list.
#[test]
fn the_window_in_front() {
    let window = |pid: i64, id: i64, z: Json, on: bool, w: i64, h: i64| Json::obj([("pid", Json::Int(pid)), ("window_id", Json::Int(id)), ("layer", Json::Int(0)), ("z_index", z), ("is_on_screen", Json::Bool(on)), ("bounds", Json::obj([("width", Json::Int(w)), ("height", Json::Int(h))]))]);
    let id = |w: Option<&Json>| w.and_then(|w| w.get("window_id")).and_then(Json::as_i64);
    let all = vec![
        window(1, 10, Json::Int(3), true, 600, 400),
        window(2, 20, Json::Int(7), true, 600, 400),
        window(OWN, 30, Json::Int(9), true, 420, 120),  // the client's own window, in front of everything
        window(3, 40, Json::Int(8), false, 900, 700),   // on another desktop
        window(2, 50, Json::Int(8), true, 60, 20),      // a palette
        window(4, 60, Json::Null, true, 600, 400),      // stacking unknown
    ];
    assert_eq!(id(pick_window(&all, OWN)), Some(20));
    assert_eq!(id(pick_window(&all, 2)), Some(30), "for another process the client's window is a window like any other");
    // the order of the list says nothing
    let reversed: Vec<Json> = all.iter().rev().cloned().collect();
    assert_eq!(id(pick_window(&reversed, OWN)), Some(20));
    // stacking unknown for all of them: none, unless there is only one to choose from
    let unknown = vec![window(1, 10, Json::Null, true, 600, 400), window(2, 20, Json::Null, true, 600, 400)];
    assert_eq!(id(pick_window(&unknown, OWN)), None);
    assert_eq!(id(pick_window(&unknown[..1], OWN)), Some(10));
    assert_eq!(id(pick_window(&[], OWN)), None);
    assert_eq!(id(pick_window(&all[2..5], OWN)), None, "only the client's own, one off the screen and a palette");
    // a list without the two fields (an older Driver): one window is taken, two are not told apart
    let plain = |pid: i64, id: i64| Json::obj([("pid", Json::Int(pid)), ("window_id", Json::Int(id)), ("layer", Json::Int(0)), ("bounds", Json::obj([("width", Json::Int(600)), ("height", Json::Int(400))]))]);
    assert_eq!(id(pick_window(&[plain(1, 10)], OWN)), Some(10));
    assert_eq!(id(pick_window(&[plain(1, 10), plain(2, 20)], OWN)), None);
}

/// Without a settings file the window says what to set; nothing is started until it is there.
#[test]
fn missing_settings() {
    let world = World::new("settings", vec![sse_reply("done \"ok\"\n", 9)]);
    std::fs::remove_file(world.settings()).unwrap();
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    let view = s.view();
    assert_eq!((view.kind, view.title.as_str(), view.busy), (Kind::Setup, words::SETUP, false));
    assert!(view.note.starts_with("Create ") && view.note.contains("settings.json") && view.note.contains("\"endpoint\" and \"model\""), "{}", view.note);
    assert!(s.settings().is_err());
    assert_eq!(s.deadline(), None);
    let rows = s.setup(Allowed::default());
    assert_eq!((rows[0].name, rows[0].open, rows[0].note.as_str()), (words::SETTINGS_FILE, true, view.note.as_str()));

    // asking anyway: not started, the text is kept
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, drafts.as_slice()), (Kind::Setup, &["add 7 and 8".to_string()][..]));
    assert!(!world.log.exists() && world.endpoint.requests().is_empty(), "neither the Driver nor the model was asked");

    // a file that cannot be used says what is wrong with it
    std::fs::write(world.settings(), r#"{"model": "m", "speed": "warp"}"#).unwrap();
    let view = s.reload(s.now());
    assert!(view.kind == Kind::Setup && view.note.ends_with(words::BAD_SPEED), "{}", view.note);
    // a key file that is not there is found when a task is asked for
    std::fs::write(world.settings(), Json::obj([("endpoint", Json::from(world.endpoint.url())), ("model", Json::from("m")), ("api_key_file", Json::from(world.dir.join("no-key").to_str().unwrap()))]).dumps(false)).unwrap();
    assert_eq!(s.reload(s.now()).kind, Kind::Idle);
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert!(view.kind == Kind::Setup && view.note.ends_with(words::NO_KEY_FILE), "{}", view.note);

    // the file is written: read again, the window is ready, and the task runs
    world.write_settings(&[("speed", "deliberate"), ("shortcut", "option+space")]);
    let view = s.reload(s.now());
    assert_eq!((view.kind, view.note.as_str()), (Kind::Idle, ""));
    assert_eq!(s.settings().as_ref().map(|s| s.shortcut.clone()), Ok(Shortcut::parse("option+space").unwrap()));
    assert!(!s.setup(Allowed::default())[0].open);
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, "ok");
}

/// The set-up page: every permission with its state and the page of System Settings that changes it.
#[test]
fn the_setup_page() {
    let rows = setup_rows("~/settings.json", None, Some(true), Some(false), Allowed::default());
    let line = |i: usize| (rows[i].name, rows[i].state.as_str(), rows[i].pane, rows[i].open);
    assert_eq!(line(0), (words::SETTINGS_FILE, words::SETTINGS_FINE, None, false));
    assert_eq!(line(1), (words::ACCESSIBILITY, words::ALLOWED, Some(Pane::Accessibility), false));
    assert_eq!(line(2), (words::SCREEN_RECORDING, words::NOT_ALLOWED, Some(Pane::ScreenRecording), true));
    assert_eq!(line(3), (words::INPUT_MONITORING, words::NOT_KNOWN, Some(Pane::InputMonitoring), true));
    // voice is asked for when the person first presses the microphone: until then nothing is wrong, and nothing is open
    assert_eq!(line(4), (words::MICROPHONE, words::NOT_ASKED, Some(Pane::Microphone), false));
    assert_eq!(line(5), (words::SPEECH, words::NOT_ASKED, Some(Pane::Speech), false));
    assert_eq!((rows[4].note.as_str(), rows[5].note.as_str()), (words::FOR_VOICE, words::FOR_VOICE));
    // asked, and answered: the page says which of the two is not allowed
    let rows = setup_rows("~/settings.json", None, Some(true), Some(true), Allowed { watching: Some(true), microphone: Some(true), speech: Some(false) });
    let line = |i: usize| (rows[i].name, rows[i].state.as_str(), rows[i].pane, rows[i].open);
    assert_eq!(line(4), (words::MICROPHONE, words::ALLOWED, Some(Pane::Microphone), false));
    assert_eq!(line(5), (words::SPEECH, words::NOT_ALLOWED, Some(Pane::Speech), true));
    let rows = setup_rows("~/settings.json", None, Some(true), Some(false), Allowed::default());
    assert!(rows[1].note.contains("Cua Driver") && rows[2].note.contains("Cua Driver") && rows[3].note.contains("Desksteer"));
    // the app may not watch the mouse and the keys: it works all the same, and says what is off
    let rows = setup_rows("~/settings.json", Some("it is missing"), None, None, Allowed { watching: Some(false), ..Allowed::default() });
    assert!(rows[3].note.ends_with(words::PAUSE_OFF) && rows[3].state == words::NOT_ALLOWED);
    assert_eq!((rows[0].note.as_str(), rows[0].open), ("it is missing", true));
    for pane in [Pane::Accessibility, Pane::ScreenRecording, Pane::InputMonitoring, Pane::Microphone, Pane::Speech] {
        assert!(pane.url().starts_with("x-apple.systempreferences:com.apple.preference.security?Privacy_"));
    }

    // what the Driver says about itself, whatever the shape of its answer
    let answer = Json::parse(r#"{"permissions": {"accessibility": true, "screen_recording": {"granted": false}}, "note": "x"}"#).unwrap();
    assert_eq!((granted(&answer, "accessib"), granted(&answer, "screen"), granted(&answer, "micro")), (Some(true), Some(false), None));
    let answer = Json::parse(r#"[{"name": "Accessibility", "accessibility_granted": false}]"#).unwrap();
    assert_eq!(granted(&answer, "accessib"), Some(false));
    assert_eq!(granted(&Json::parse(r#"{"code": "refused"}"#).unwrap(), "screen"), None);

    // asked through the session: the answer comes with a poll
    let world = World::new("permissions", vec![]);
    let mut s = world.session("", "com.apple.calculator");
    let watching = Allowed { watching: Some(true), ..Allowed::default() };
    assert_eq!(s.setup(watching)[1].state, words::NOT_KNOWN);
    s.check_permissions();
    assert!(s.deadline().is_some(), "an answer is waited for");
    let give_up = Instant::now() + Duration::from_secs(20);
    while s.setup(watching)[1].state == words::NOT_KNOWN {
        assert!(Instant::now() < give_up);
        s.poll(s.now());
        std::thread::sleep(Duration::from_millis(5));
    }
    let rows = s.setup(watching);
    assert_eq!((rows[1].state.as_str(), rows[2].state.as_str(), rows[3].state.as_str()), (words::ALLOWED, words::NOT_ALLOWED, words::ALLOWED));
    assert_eq!((world.tools(), s.deadline()), (vec!["check_permissions".to_string()], None));
}

/// What the window does that is not a task: put away and shown, voice and typing, the speed, a draft cleared by Esc.
#[test]
fn the_window_between_tasks() {
    let world = World::new("window", vec![]);
    let mut s = world.session("", "com.apple.calculator");
    let view = s.intent(s.now(), Input::ToggleWindow);
    assert_eq!((view.visible, view.kind), (false, Kind::Minimised));
    assert_eq!(s.intent(s.now(), Input::ToggleWindow).kind, Kind::Idle);
    assert_eq!(s.intent(s.now(), Input::ToggleVoiceTyping).mode, Mode::Voice);
    assert_eq!(s.intent(s.now(), Input::ToggleVoiceTyping).mode, Mode::Typing);
    assert_eq!(s.intent(s.now(), Input::Speed(Speed::Deliberate)).speed, Speed::Deliberate);
    assert_eq!(s.intent(s.now(), Input::Esc { field_has_text: true }).draft.as_deref(), Some(""));
    assert_eq!(s.intent(s.now(), Input::Tick).draft, None, "a change to the text field is handed over once");
    // activity while nothing runs holds nothing
    assert_eq!(s.intent(s.now(), Input::Activity).kind, Kind::Idle);
    assert!(!world.log.exists());
}
