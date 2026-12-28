//! The session: the panel, the loop on its worker thread and the world outside, driven the way a window drives them.
//! Every test goes through `intent` and `poll` only (and for the set-up page `form_intent`), against the fake Driver,
//! the fake endpoint and a stand-in for the keychain. Nothing of the environment of the test run is read.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{calls, fake_found, fixture, log_file, machine, sse_reply, Endpoint, Keys, Reply, REFUSED};
use desksteer::driver::{Found, Kind as DriverKind};
use desksteer::early::Step;
use desksteer::json::Json;
use desksteer::keys::{account_of, KeyStore};
use desksteer::panel::{words, Input, Kind, Mode, Press, Speed, HOLD_MS, REST_MS};
use desksteer::session::{granted, pick_window, setup_rows, window_of, Allowed, Env, Own, Pane, Session, Target, View, POLL_MS};
use desksteer::settings::{self, Shortcut, HOSTED_ENDPOINT, HOSTED_MODEL};
use desksteer::setup::{self, Choice, Fill, Typed};

/// The process the fake Driver lists as the client's own (`fake_driver.DESK`).
const OWN: i64 = 7001;

/// A world of fakes: the fake Driver with the desk's windows, `front` in front; a settings file that names the fake
/// endpoint; a keychain that keeps its keys in memory; every app the fake lists has the bundle id `bundle`.
struct World {
    dir: PathBuf,
    log: PathBuf,
    endpoint: Endpoint,
    keys: Keys,
}

impl World {
    fn new(test: &str, replies: Vec<Reply>) -> World {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("desksteer-test-session-{}-{}-{test}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = World { log: log_file(test), endpoint: Endpoint::serve(replies), dir, keys: Keys::default() };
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
            driver: Some(fake_found(&self.log, &format!("--desk {driver_options}"), DriverKind::Custom)),
            hidden: Some(machine()),
            own_pid: OWN,
            bundle_of: Box::new(move |_| bundle.to_string()),
            var: Box::new(|_| None),
            keys: Box::new(self.keys.clone()),
            may: Box::new(|| (None, None)),
        }
    }

    /// The same world with the fake Driver as the one inside the app: the two permissions of the desktop are the
    /// app's own, and `may` is what the system says about them.
    fn embedded(&self, bundle: &'static str, may: &Arc<Mutex<Own>>) -> Env {
        let may = may.clone();
        Env { driver: Some(fake_found(&self.log, "--desk", DriverKind::Embedded)), may: Box::new(move || *may.lock().unwrap()), ..self.env("", bundle) }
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

/// What the three fields of the "Model" form hold.
fn typed(endpoint: &str, model: &str, key: &str) -> Typed {
    Typed { endpoint: endpoint.to_string(), model: model.to_string(), key: key.to_string(), relaxed: false }
}

/// Poll as a window would until the "Model" form says something else than that a test is on its way.
fn tested(s: &mut Session) -> String {
    let give_up = Instant::now() + Duration::from_secs(30);
    while s.form().testing {
        assert!(Instant::now() < give_up, "waited in vain for the answer to the test");
        assert!(s.deadline().is_some(), "an answer is waited for");
        s.poll(s.now());
        std::thread::sleep(Duration::from_millis(5));
    }
    s.form().says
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

/// A text-only model behind the endpoint (what happened with the first build people ran: "Connected.", then a task
/// that ended with "The model or the desktop could not be reached."). The test request finds it out, and a task
/// that is started anyway says which side refused, in the server's own words, and sends nothing to the desktop.
#[test]
fn a_model_that_takes_no_pictures() {
    let refusal = r#"{"error": {"message": "At most 0 image(s) may be provided in one prompt.", "type": "BadRequestError", "param": null, "code": 400}}"#;
    let world = World::new("no-pictures", vec![Reply::Status(400, refusal), Reply::Status(200, "{}"), Reply::Status(400, refusal)]);
    let mut s = world.session("", "com.apple.TextEdit");
    let url = world.endpoint.url();
    let told = format!("{} It says: At most 0 image(s) may be provided in one prompt.", words::NO_PICTURES);

    s.form_intent(s.now(), setup::Input::Test(typed(&url, "test-model", "")));
    assert_eq!((tested(&mut s), s.form().wrong), (told.clone(), true));
    let asked = world.endpoint.requests();
    assert_eq!(asked.iter().map(|r| String::from_utf8_lossy(&r.body).contains("image_url")).collect::<Vec<_>>(), [true, false]);

    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("reply with one word and do nothing else".into()));
    let end = until(&mut s, &mut drafts, "the end of the task", |v| !v.busy);
    assert_eq!((end.kind, end.title.as_str(), end.note.as_str()), (Kind::Failed, words::FAILED, told.as_str()));
    assert!(world.acted().is_empty(), "nothing was sent to the desktop: {:?}", world.acted());
    // the window was read before the request went out: the desktop side worked
    assert!(world.tools().iter().any(|t| t == "get_window_state"));
    assert!(String::from_utf8_lossy(&world.endpoint.requests()[2].body).contains("data:image/jpeg;base64,"));
}

/// The language voice listens for, chosen in the menu: it goes into the settings file, the file is read again, and
/// everything else in it is as it was.
#[test]
fn the_voice_language_from_the_menu() {
    let world = World::new("voice-language", vec![]);
    let mut s = world.session("", "com.apple.calculator");
    let before = std::fs::read_to_string(world.settings()).unwrap();
    let settings = s.settings().clone().unwrap();
    assert_eq!(settings.voice_language, None);
    let view = s.set_voice_language(s.now(), "zh-CN").unwrap();
    assert_eq!(view.kind, Kind::Idle, "the window is as ready as before");
    assert_eq!(s.settings().clone().unwrap(), desksteer::settings::Settings { voice_language: Some("zh-CN".to_string()), ..settings });
    let after = std::fs::read_to_string(world.settings()).unwrap();
    let squeezed = |text: &str| text.split_whitespace().collect::<String>();
    assert_eq!(squeezed(&after.replacen("\"voice_language\": \"zh-CN\",", "", 1)), squeezed(&before), "only the one member was added: {after}");
    // a file that cannot be used is left as it is, and the sentence says so
    std::fs::write(world.settings(), "[]").unwrap();
    assert!(s.set_voice_language(s.now(), "en-US").unwrap_err().contains("was left as it is"));
    assert_eq!(std::fs::read_to_string(world.settings()).unwrap(), "[]");
    assert!(world.endpoint.requests().is_empty() && world.tools().is_empty(), "choosing a language sends nothing anywhere");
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

/// A request that says exactly one command is done without the model: the endpoint is never asked, and the window
/// says "Done" as for any task.
#[test]
fn a_request_that_is_one_command_is_not_sent_to_the_model() {
    let world = World::new("instant", Vec::new());
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    let at = s.now();
    let view = s.intent(at, Input::Submit("Scroll down a little.".into()));
    assert_eq!((view.kind, view.busy), (Kind::Working, true));
    let done = until(&mut s, &mut drafts, "the end of the instant task", |v| v.kind == Kind::Done);
    assert_eq!((done.title.as_str(), done.note.as_str(), done.busy), (words::DONE, words::FINISHED, false));
    assert_eq!(world.acted(), ["scroll"]);
    assert_eq!(world.endpoint.requests().len(), 0, "the model was asked for a request that is one command");

}

/// A password is the person's to enter: the window asks, points at the field, and Continue lets the task go on.
/// The text is never typed for them.
#[test]
fn a_password_is_handed_over_and_continued() {
    a_password_hand_over("password", "com.apple.TextEdit", &[]);
}

/// Relaxed limits leave the password rule as it is: in an app without a policy of its own, with the question before
/// a consequential click switched off, the password is still the person's to enter and never typed for them.
#[test]
fn a_password_is_handed_over_with_relaxed_limits() {
    a_password_hand_over("password-relaxed", "org.example.notes", &[("limits", "relaxed")]);
}

/// The hand-over of a password from the question to the end of the task, in the app `bundle` with `more` in the
/// settings file.
fn a_password_hand_over(test: &str, bundle: &'static str, more: &[(&str, &str)]) {
    let world = World::new(test, vec![sse_reply(&common::fill("type #ac \"{password}\"\n"), 9), sse_reply("done \"signed in\"\n", 9)]);
    world.write_settings(more);
    let mut s = world.session("--front 3", bundle);
    assert_eq!(s.view().mark, if more.is_empty() { "" } else { words::RELAXED_MARK });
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

/// The switch for testing. Standard: a task does not start in an app without a policy of its own. Relaxed: it
/// starts there, a click with consequences is sent without a question, and the window says that the limits are
/// relaxed for as long as they are.
#[test]
fn relaxed_limits_start_a_task_in_any_app() {
    let world = World::new("limits", vec![sse_reply("click #ae\n", 9), sse_reply("done\n", 9)]);
    let mut s = world.session("--front 3", "org.example.notes");
    let mut drafts = Vec::new();
    assert_eq!(s.view().mark, "");
    s.intent(s.now(), Input::Submit("send the note".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str(), view.mark), (Kind::Failed, words::NOT_STARTED, "Desksteer cannot work in Notes yet.", ""));
    assert_eq!((world.acted().len(), world.endpoint.requests().len(), s.target()), (0, 0, None));

    // the file says "relaxed" now, written by hand, and nothing is read again: the task reads the file itself,
    // and from its start the window says under which limits it runs
    world.write_settings(&[("limits", "relaxed")]);
    let view = s.intent(s.now(), Input::Submit(drafts.pop().unwrap()));
    assert_eq!((view.kind, view.mark), (Kind::Working, ""));
    // no question on the way: nobody answers one here
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind != Kind::Working);
    assert_eq!((done.kind, done.note.as_str(), done.mark), (Kind::Done, words::FINISHED, words::RELAXED_MARK));
    assert_eq!(world.acted(), ["click"], "the click on Send was sent");
    assert_eq!(s.target().map(|t| (t.app.as_str(), t.bundle.as_str(), t.window_id)), Some(("Notes", "org.example.notes", 3)));
    assert!(!world.prompt(2).contains("the user declined"));

    // the file says "standard" again: looked at again, the mark is gone, and so is the task
    world.write_settings(&[("limits", "standard")]);
    assert_eq!(s.reload(s.now()).mark, "");
    s.intent(s.now(), Input::Submit("send it again".into()));
    let view = until(&mut s, &mut drafts, "the second refusal", |v| v.kind == Kind::Failed);
    assert_eq!((view.note.as_str(), view.mark, world.acted().len()), ("Desksteer cannot work in Notes yet.", "", 1));

    // the checkbox of the set-up page: Save writes the member, and the window shows the mark at once
    let url = world.endpoint.url();
    let view = s.form_intent(s.now(), setup::Input::Save(Typed { relaxed: true, ..typed(&url, "test-model", "") }));
    assert_eq!((s.form().says.as_str(), view.mark), (words::SAVED, words::RELAXED_MARK));
    assert!(std::fs::read_to_string(world.settings()).unwrap().contains("\"limits\": \"relaxed\""));
    assert_eq!(s.form_fill().and_then(|fill| fill.relaxed), Some(true));
    let view = s.form_intent(s.now(), setup::Input::Save(typed(&url, "test-model", "")));
    assert_eq!((s.form().says.as_str(), view.mark), (words::SAVED, ""));
    assert!(std::fs::read_to_string(world.settings()).unwrap().contains("\"limits\": \"standard\""));

    // a session that begins with a file that says "relaxed" shows the mark from the start; a value that is
    // neither of the two is a file that cannot be used, and relaxes nothing
    drop(s);
    world.write_settings(&[("limits", "relaxed")]);
    let s = world.session("--front 3", "org.example.notes");
    assert_eq!((s.view().kind, s.view().mark), (Kind::Idle, "Relaxed limits"));
    drop(s);
    world.write_settings(&[("limits", "off")]);
    let mut s = world.session("--front 3", "org.example.notes");
    assert_eq!((s.view().kind, s.view().mark), (Kind::Setup, ""));
    assert!(s.view().note.ends_with("cannot be used: \"limits\" is \"standard\" or \"relaxed\""), "{}", s.view().note);
    s.intent(s.now(), Input::Submit("send the note".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, world.acted().len()), (Kind::Setup, 1));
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
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
    until(&mut s, &mut drafts, "the first turn", |v| v.note == words::LOOKING);
    // Esc twice, in the window: the same stop
    s.intent(s.now(), Input::Esc { field_has_text: false });
    let view = s.intent(s.now(), Input::Esc { field_has_text: false });
    assert_eq!(view.title, words::STOPPING);
    until(&mut s, &mut drafts, "the stop", |v| v.kind == Kind::Stopped);
    assert!(world.acted().is_empty(), "the reply was cut before its command: {:?}", world.acted());
    let asked = world.endpoint.requests().len();
    s.intent(s.now(), Input::Submit("press the 8 button".into()));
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
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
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
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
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
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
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
    let no_driver = Found { kind: DriverKind::Custom, args: vec![fixture("no-such-driver").display().to_string()], there: true };
    let mut s = Session::new(Env { driver: Some(no_driver), ..world.env("", "com.apple.calculator") });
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
    let file = settings::shown(&world.settings());
    assert_eq!(view.note, format!("No model is set yet. Fill in \u{201c}Model\u{201d} on the set-up page and press Save, or write {file} yourself."));
    assert!(s.settings().is_err());
    assert_eq!(s.deadline(), None);
    // the set-up page offers the hosted model, and says that nothing is saved
    let form = s.form();
    assert_eq!((form.choice, form.says.as_str(), form.wrong), (Choice::Hosted, words::NOT_SAVED_YET, false));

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
    // the set-up page says it as well when it opens
    s.open_form();
    assert_eq!((s.form().says, s.form().wrong, s.form().key_editable), (view.note.clone(), true, false));

    // the file is written: read again, the window is ready, and the task runs
    world.write_settings(&[("speed", "deliberate"), ("shortcut", "option+space")]);
    let view = s.reload(s.now());
    assert_eq!((view.kind, view.note.as_str()), (Kind::Idle, ""));
    assert_eq!(s.settings().as_ref().map(|s| s.shortcut.clone()), Ok(Shortcut::parse("option+space").unwrap()));
    assert_eq!((s.form().says.as_str(), s.form().wrong, s.form().choice), ("", false, Choice::Own), "the form began again with what the file says now");
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, "ok");
}

/// The set-up page: every permission with its state and the page of System Settings that changes it. With a Driver
/// of its own in the Applications folder (or a named one), the two permissions of the desktop are the Driver's.
#[test]
fn the_setup_page() {
    let rows = setup_rows(DriverKind::Standalone, true, Some(true), Some(false), Allowed::default());
    let line = |i: usize| (rows[i].name, rows[i].state.as_str(), rows[i].pane, rows[i].open);
    assert_eq!(rows.len(), 5);
    assert_eq!(line(0), (words::ACCESSIBILITY, words::ALLOWED, Some(Pane::Accessibility), false));
    assert_eq!(line(1), (words::SCREEN_RECORDING, words::NOT_ALLOWED, Some(Pane::ScreenRecording), true));
    assert_eq!(line(2), (words::INPUT_MONITORING, words::NOT_KNOWN, Some(Pane::InputMonitoring), true));
    // voice is asked for when the person first presses the microphone: until then nothing is wrong, and nothing is open
    assert_eq!(line(3), (words::MICROPHONE, words::NOT_ASKED, Some(Pane::Microphone), false));
    assert_eq!(line(4), (words::SPEECH, words::NOT_ASKED, Some(Pane::Speech), false));
    assert_eq!((rows[3].note.as_str(), rows[4].note.as_str()), (words::FOR_VOICE, words::FOR_VOICE));
    // asked, and answered: the page says which of the two is not allowed
    let rows = setup_rows(DriverKind::Standalone, true, Some(true), Some(true), Allowed { watching: Some(true), microphone: Some(true), speech: Some(false) });
    let line = |i: usize| (rows[i].name, rows[i].state.as_str(), rows[i].pane, rows[i].open);
    assert_eq!(line(3), (words::MICROPHONE, words::ALLOWED, Some(Pane::Microphone), false));
    assert_eq!(line(4), (words::SPEECH, words::NOT_ALLOWED, Some(Pane::Speech), true));
    // the Driver's permissions are changed in System Settings only: Desksteer cannot ask for them
    for kind in [DriverKind::Standalone, DriverKind::Custom] {
        let rows = setup_rows(kind, true, Some(true), Some(false), Allowed::default());
        assert_eq!((rows[0].note.as_str(), rows[1].note.as_str()), ("For Cua Driver: it reads the window and operates it.", "For Cua Driver: it takes the picture of the window."));
        assert!(rows[2].note.contains("Desksteer") && rows.iter().all(|row| !row.allow), "{kind:?}");
    }
    // the app may not watch the mouse and the keys: it works all the same, and says what is off
    let rows = setup_rows(DriverKind::Standalone, true, None, None, Allowed { watching: Some(false), ..Allowed::default() });
    assert!(rows[2].note.ends_with(words::PAUSE_OFF) && rows[2].state == words::NOT_ALLOWED);
    assert_eq!((rows[0].state.as_str(), rows[0].open), (words::NOT_KNOWN, true));
    for pane in [Pane::Accessibility, Pane::ScreenRecording, Pane::InputMonitoring, Pane::Microphone, Pane::Speech] {
        assert!(pane.url().starts_with("x-apple.systempreferences:com.apple.preference.security?Privacy_"));
    }

    // what the Driver says about itself, whatever the shape of its answer
    let answer = Json::parse(r#"{"permissions": {"accessibility": true, "screen_recording": {"granted": false}}, "note": "x"}"#).unwrap();
    assert_eq!((granted(&answer, "accessib"), granted(&answer, "screen"), granted(&answer, "micro")), (Some(true), Some(false), None));
    let answer = Json::parse(r#"[{"name": "Accessibility", "accessibility_granted": false}]"#).unwrap();
    assert_eq!(granted(&answer, "accessib"), Some(false));
    assert_eq!(granted(&Json::parse(r#"{"code": "refused"}"#).unwrap(), "screen"), None);

    // asked through the session, as the window does when the page opens: the answer comes with a poll
    let world = World::new("permissions", vec![]);
    let mut s = world.session("", "com.apple.calculator");
    let watching = Allowed { watching: Some(true), ..Allowed::default() };
    assert_eq!((s.driver(), s.setup(watching)[0].state.as_str()), (DriverKind::Custom, words::NOT_KNOWN));
    s.check_permissions();
    assert!(s.deadline().is_some(), "an answer is waited for");
    let give_up = Instant::now() + Duration::from_secs(20);
    while s.setup(watching)[0].state == words::NOT_KNOWN {
        assert!(Instant::now() < give_up);
        s.poll(s.now());
        std::thread::sleep(Duration::from_millis(5));
    }
    let rows = s.setup(watching);
    assert_eq!((rows[0].state.as_str(), rows[1].state.as_str(), rows[2].state.as_str()), (words::ALLOWED, words::NOT_ALLOWED, words::ALLOWED));
    assert_eq!((world.tools(), s.deadline()), (vec!["check_permissions".to_string()], None));
}

/// No Cua Driver anywhere: the two lines say so, nothing is started to ask it, and a task says the same.
#[test]
fn the_setup_page_without_a_driver() {
    let rows = setup_rows(DriverKind::Standalone, false, None, None, Allowed::default());
    for row in &rows[..2] {
        assert_eq!((row.note.as_str(), row.state.as_str(), row.pane, row.allow, row.open), (words::DRIVER_MISSING, words::NOT_KNOWN, None, false, true));
    }
    assert_eq!(rows[0].note, "Cua Driver was not found: it is neither inside Desksteer nor in the Applications folder.");
    assert_eq!((rows[2].name, rows[2].pane), (words::INPUT_MONITORING, Some(Pane::InputMonitoring)), "the other lines are as ever");

    let world = World::new("no-driver-anywhere", vec![]);
    let missing = Found { kind: DriverKind::Standalone, args: vec![fixture("no-such-driver").display().to_string(), "mcp".to_string()], there: false };
    let mut s = Session::new(Env { driver: Some(missing), ..world.env("", "com.apple.calculator") });
    s.check_permissions();
    assert_eq!((s.driver(), s.deadline()), (DriverKind::Standalone, None), "there is nobody to ask");
    assert_eq!(s.setup(Allowed::default())[1].note, words::DRIVER_MISSING);
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str()), (Kind::Failed, words::NO_DRIVER));
}

/// With the Driver inside the app, the two permissions of the desktop are Desksteer's own: the system is asked about
/// them (never the Driver), the page offers to ask the person, and a task is not started without them.
#[test]
fn the_apps_own_permissions() {
    let rows = setup_rows(DriverKind::Embedded, true, Some(false), None, Allowed::default());
    assert_eq!(rows[0].note, "For Desksteer: it reads the window and operates it.");
    assert_eq!(rows[1].note, "For Desksteer: it takes the picture of the window. After switching it on, quit Desksteer and open it again.");
    let line = |i: usize| (rows[i].state.as_str(), rows[i].pane, rows[i].allow, rows[i].open);
    assert_eq!(line(0), (words::NOT_ALLOWED, Some(Pane::Accessibility), true, true));
    assert_eq!(line(1), (words::NOT_KNOWN, Some(Pane::ScreenRecording), true, true));
    assert!(rows[2..].iter().all(|row| !row.allow), "only these two can be asked for with a button of their own");
    // what is allowed needs no asking
    let rows = setup_rows(DriverKind::Embedded, true, Some(true), Some(true), Allowed::default());
    assert_eq!((rows[0].allow, rows[0].open, rows[1].allow, rows[1].open, rows[1].pane), (false, false, false, false, Some(Pane::ScreenRecording)));

    let world = World::new("own-permissions", vec![sse_reply("click #af\n", 9), sse_reply("done \"one\"\n", 9), sse_reply("done \"two\"\n", 9), sse_reply("done \"three\"\n", 9)]);
    let may: Arc<Mutex<Own>> = Arc::new(Mutex::new((Some(false), Some(false))));
    let mut s = Session::new(world.embedded("com.apple.calculator", &may));
    let mut drafts = Vec::new();
    assert_eq!((s.driver(), s.setup(Allowed::default())[0].state.as_str()), (DriverKind::Embedded, words::NOT_KNOWN));
    // the page opens: the state is there at once, and no Driver was started for it
    s.check_permissions();
    let rows = s.setup(Allowed::default());
    assert_eq!((rows[0].state.as_str(), rows[1].state.as_str(), rows[0].allow, s.deadline()), (words::NOT_ALLOWED, words::NOT_ALLOWED, true, None));
    assert!(!world.log.exists());

    // a task without them is not started: the window names Desksteer and the set-up page, and the text is kept
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str()), (Kind::Setup, "Desksteer does not have the Accessibility permission yet. Allow it on the set-up page."));
    *may.lock().unwrap() = (Some(true), Some(false));
    s.intent(s.now(), Input::Submit(drafts.pop().unwrap()));
    let view = until(&mut s, &mut drafts, "the second refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str()), (Kind::Setup, "Desksteer does not have the Screen Recording permission yet. Allow it on the set-up page."));
    assert!(!world.log.exists() && world.endpoint.requests().is_empty(), "neither the Driver nor the model was asked");
    // that is not about the settings: the "Model" form has nothing to say
    s.open_form();
    assert_eq!((s.form().says.as_str(), s.form().wrong), ("", false));

    // the person allows it and looks again: the page shows it, and the task runs. What the system cannot tell
    // (`None`) holds nothing up.
    *may.lock().unwrap() = (Some(true), None);
    s.check_permissions();
    let view = s.reload(s.now());
    let rows = s.setup(Allowed::default());
    assert_eq!((view.kind, rows[0].state.as_str(), rows[0].allow, rows[1].state.as_str(), rows[1].allow), (Kind::Idle, words::ALLOWED, false, words::NOT_KNOWN, true));
    s.intent(s.now(), Input::Submit(drafts.pop().unwrap()));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!((done.note.as_str(), world.acted()), ("one", vec!["click".to_string()]));
    assert!(!world.tools().contains(&"check_permissions".to_string()), "the Driver is not asked what the app may do");

    // the Driver is kept for the next task as long as nothing changed: the fake's window still shows the one click
    let shows = |world: &World, request: usize, count: &str| world.prompt(request).contains(&format!("centre X Y):\\ntext \\\"{count}\\\"\\n"));
    s.intent(s.now(), Input::Submit("look".into()));
    until(&mut s, &mut drafts, "the second task", |v| v.kind == Kind::Done && v.note == "two");
    assert!(shows(&world, 3, "1"), "{}", world.prompt(3));
    // a permission changed: a Driver that was started before does not see it, so the next task starts a fresh one
    *may.lock().unwrap() = (Some(true), Some(true));
    s.intent(s.now(), Input::Submit("look again".into()));
    until(&mut s, &mut drafts, "the third task", |v| v.kind == Kind::Done && v.note == "three");
    assert!(shows(&world, 4, "0"), "{}", world.prompt(4));

    // the Driver that comes with the app does not start: said as that, not as a Driver that is to be installed
    drop(s);
    let world = World::new("own-driver-broken", vec![]);
    let broken = Found { kind: DriverKind::Embedded, args: vec![fixture("no-such-driver").display().to_string()], there: true };
    let mut s = Session::new(Env { driver: Some(broken), may: Box::new(|| (Some(true), Some(true))), ..world.env("", "com.apple.calculator") });
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.as_str()), (Kind::Failed, "The Cua Driver that comes with Desksteer could not be started."));
}

/// The "Model" form from a first start to a task: nothing is set, the hosted model is offered, the person enters an
/// endpoint of their own with a key, tests it, saves it, and the task that follows is sent with the key from the
/// keychain.
#[test]
fn the_model_form_from_a_first_start_to_a_task() {
    let world = World::new("form", vec![Reply::Status(200, "{}"), Reply::Status(401, "no"), Reply::Status(200, "{}"), sse_reply("done \"ok\"\n", 9)]);
    std::fs::remove_file(world.settings()).unwrap();
    let mut s = world.session("", "com.apple.calculator");
    let url = world.endpoint.url();
    assert_eq!(s.form_fill(), Some(Fill { fields: Some((HOSTED_ENDPOINT.to_string(), HOSTED_MODEL.to_string())), clear_key: true, relaxed: Some(false) }));
    assert_eq!((s.form().choice, s.form().editable, s.form().key_placeholder, s.view().kind), (Choice::Hosted, false, words::KEY_EMPTY_HOSTED, Kind::Setup));

    // "Test" tries what is in the fields, saved or not, with the key in the field: nothing is written anywhere
    s.form_intent(s.now(), setup::Input::Choose(Choice::Own, typed(HOSTED_ENDPOINT, HOSTED_MODEL, "")));
    let view = s.form_intent(s.now(), setup::Input::Test(typed(&url, "test-model", "invented-key")));
    assert_eq!((view.kind, s.form().says.as_str(), s.form().testing), (Kind::Setup, words::TESTING, true));
    assert_eq!(tested(&mut s), words::CONNECTED);
    assert_eq!(s.deadline(), None, "nothing more to wait for");
    s.form_intent(s.now(), setup::Input::Test(typed(&url, "test-model", "another-invented-key")));
    assert_eq!((tested(&mut s), s.form().wrong), (words::KEY_NOT_ACCEPTED.to_string(), true));
    let asked = world.endpoint.requests();
    assert!(asked[0].head.to_lowercase().contains("authorization: bearer invented-key\r\n") && asked[1].head.to_lowercase().contains("authorization: bearer another-invented-key\r\n"));
    assert!(!world.settings().exists() && world.keys.kept().is_empty() && s.settings().is_err());

    // "Save": the address and the name go to the settings file, the key to the keychain and nowhere else
    let view = s.form_intent(s.now(), setup::Input::Save(typed(&format!(" {url} "), "test-model", "invented-key")));
    assert_eq!((view.kind, view.note.as_str()), (Kind::Idle, ""), "the window is ready");
    let written = std::fs::read_to_string(world.settings()).unwrap();
    assert_eq!(written, format!("{{\n  \"endpoint\": \"{url}\",\n  \"model\": \"test-model\"\n}}\n"));
    assert_eq!(world.keys.kept(), [(account_of(&url), "invented-key".to_string())]);
    assert_eq!(s.settings().as_ref().map(|settings| settings.model.clone()), Ok(Some("test-model".to_string())));
    let form = s.form();
    assert_eq!((form.says.as_str(), form.wrong, form.key_placeholder, form.forget), (words::SAVED_WITH_KEY, false, words::KEY_STORED, true));
    assert_eq!(s.form_fill(), Some(Fill { fields: Some((url.clone(), "test-model".to_string())), clear_key: true, relaxed: Some(false) }), "the key is gone from the window");
    // saving again with an empty key field leaves the key as it is
    s.form_intent(s.now(), setup::Input::Save(typed(&url, "test-model", "")));
    assert_eq!((s.form().says.as_str(), world.keys.kept().len()), (words::SAVED, 1));

    // a test without a key in the field, and the task: both go with the key that is kept
    s.form_intent(s.now(), setup::Input::Test(typed(&url, "test-model", "")));
    assert_eq!(tested(&mut s), words::CONNECTED);
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    assert_eq!(done.note, "ok");
    let asked = world.endpoint.requests();
    assert_eq!(asked.len(), 4);
    assert!(asked[2..].iter().all(|request| request.head.to_lowercase().contains("authorization: bearer invented-key\r\n")));

    // "Forget key": the keychain keeps none for this address any more, and the settings file is as it was
    s.form_intent(s.now(), setup::Input::Forget(typed(&url, "test-model", "")));
    let form = s.form();
    assert_eq!((form.says.as_str(), form.forget, form.key_placeholder, world.keys.kept().len()), (words::KEY_FORGOTTEN, false, words::KEY_EMPTY_OWN, 0));
    assert_eq!(std::fs::read_to_string(world.settings()).unwrap(), written);
}

/// Saving into a settings file that is there: everything else in it stays as the person wrote it, a file that cannot
/// be used is not written to, and a keychain that refuses is said without losing what was saved.
#[test]
fn the_model_form_and_a_settings_file_that_is_there() {
    let world = World::new("form-file", vec![]);
    let mut s = world.session("", "com.apple.calculator");
    let url = world.endpoint.url();
    // the world's file names a key file: the file's choice wins, and a key in the field is not kept anywhere
    assert!(!s.form().key_editable && s.form().key_note.starts_with("The key comes from the file that the settings file names: "));
    s.form_intent(s.now(), setup::Input::Save(typed(&url, "another-model", "invented-key")));
    assert_eq!((s.form().says.as_str(), world.keys.kept().len()), (words::SAVED, 0));
    assert!(std::fs::read_to_string(world.settings()).unwrap().contains("\"model\": \"another-model\", \"api_key_file\": "));

    // a file as a person writes it: only the two values change
    let own = "{\n\t\"speed\" : \"balanced\",\n\t\"endpoint\":\"http://127.0.0.1:1/v1\",   \"shortcut\": \"option+space\",\n\t\"note to self\": [1, {\"model\": \"not this one\"}],\n\t\"model\": \"old\"\n}\n";
    std::fs::write(world.settings(), own).unwrap();
    s.reload(s.now());
    assert_eq!(s.form_fill().and_then(|fill| fill.fields), Some(("http://127.0.0.1:1/v1".to_string(), "old".to_string())), "the form began again with the file");
    s.form_intent(s.now(), setup::Input::Save(typed(&url, "new", "invented-key")));
    let expected = own.replace("http://127.0.0.1:1/v1", &url).replace("\"model\": \"old\"", "\"model\": \"new\"");
    assert_eq!(std::fs::read_to_string(world.settings()).unwrap(), expected);
    assert_eq!((s.form().says.as_str(), world.keys.kept()), (words::SAVED_WITH_KEY, vec![(account_of(&url), "invented-key".to_string())]));
    assert_eq!(s.settings().as_ref().map(|settings| (settings.speed, settings.shortcut.clone())), Ok((Speed::Balanced, Shortcut::parse("option+space").unwrap())));

    // the keychain refuses: the two values are saved, the key is not, and the form says exactly that
    world.keys.refuses.store(true, Ordering::SeqCst);
    s.form_intent(s.now(), setup::Input::Save(typed(&url, "newer", "a-key-that-is-not-kept")));
    assert_eq!((s.form().says, s.form().wrong), (format!("The address and the model name are saved, but the key is not: {REFUSED}."), true));
    assert!(std::fs::read_to_string(world.settings()).unwrap().contains("\"model\": \"newer\""));
    s.form_intent(s.now(), setup::Input::Forget(typed(&url, "newer", "")));
    assert_eq!(s.form().says, format!("The key could not be removed from your keychain: {REFUSED}."));
    // and a task that needs the key says why it has none
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("add".into()));
    let view = until(&mut s, &mut drafts, "the refusal", |v| !v.busy);
    assert_eq!((view.kind, view.note.clone()), (Kind::Setup, format!("The key could not be read from your keychain: {REFUSED}.")));
    world.keys.refuses.store(false, Ordering::SeqCst);
    assert!(!s.form().says.contains("a-key-that-is-not-kept") && world.keys.kept()[0].1 == "invented-key");

    // a file that cannot be used is left as it is: the form says so, and nothing is kept either
    let broken = "{\"endpoint\": \"http://127.0.0.1:1/v1\", \"model\": \"old\", \"speed\": \"warp\"}";
    std::fs::write(world.settings(), broken).unwrap();
    let view = s.reload(s.now());
    assert!(view.kind == Kind::Setup && s.form().wrong && s.form().says.ends_with(words::BAD_SPEED), "{}", s.form().says);
    world.keys.forget(&account_of(&url)).unwrap();
    let view = s.form_intent(s.now(), setup::Input::Save(typed(&url, "new", "invented-key")));
    let file = settings::shown(&world.settings());
    assert_eq!(s.form().says, format!("{file} was left as it is: {}. Correct or remove the file, then press Save again.", words::BAD_SPEED));
    assert_eq!((view.kind, s.form().wrong, world.keys.kept().len()), (Kind::Setup, true, 0));
    assert_eq!(std::fs::read_to_string(world.settings()).unwrap(), broken);
    for not_json in ["{\"model\": \"old\"", "[]", ""] {
        std::fs::write(world.settings(), not_json).unwrap();
        s.form_intent(s.now(), setup::Input::Save(typed(&url, "new", "")));
        assert!(s.form().wrong && s.form().says.contains(" was left as it is: "), "{not_json:?}: {}", s.form().says);
        assert_eq!(std::fs::read_to_string(world.settings()).unwrap(), not_json);
    }
}

/// Where the model's settings come from when the file leaves them out: the environment, as the session is given it.
#[test]
fn the_environment_stands_in_for_what_the_file_leaves_out() {
    let world = World::new("form-env", vec![sse_reply("done \"ok\"\n", 9)]);
    std::fs::write(world.settings(), "{}").unwrap();
    let url = world.endpoint.url();
    let var = move |name: &str| match name {
        "DESKSTEER_ENDPOINT" => Some(url.clone()),
        "DESKSTEER_MODEL" => Some("model-from-the-environment".to_string()),
        "DESKSTEER_API_KEY" => Some("key-from-the-environment".to_string()),
        _ => None,
    };
    world.keys.set(&account_of(&world.endpoint.url()), "key-from-the-keychain").unwrap();
    let mut s = Session::new(Env { var: Box::new(var), ..world.env("", "com.apple.calculator") });
    assert_eq!(s.form_fill().and_then(|fill| fill.fields), Some((world.endpoint.url(), "model-from-the-environment".to_string())));
    assert_eq!((s.form().choice, s.form().key_note.as_str(), s.form().key_editable), (Choice::Own, words::KEY_FROM_ENVIRONMENT, true));
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("add".into()));
    until(&mut s, &mut drafts, "the end of the task", |v| v.kind == Kind::Done);
    let asked = world.endpoint.requests();
    assert!(asked[0].head.to_lowercase().contains("authorization: bearer key-from-the-environment\r\n"), "the environment's key comes before the keychain's");
    assert!(world.prompt(1).contains("model-from-the-environment"));
    assert_eq!(world.keys.read.load(Ordering::SeqCst), 0);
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

/// Poll until the early step with this number has reported back. -> it was taken
fn step_over(s: &mut Session, n: u64) -> bool {
    let give_up = Instant::now() + Duration::from_secs(30);
    loop {
        s.poll(s.now());
        if let Some((_, ok)) = s.steps().into_iter().find(|(m, _)| *m == n) {
            return ok;
        }
        assert!(Instant::now() < give_up, "waited in vain for step {n}");
        assert!(s.deadline().is_some(), "a step that was asked for is polled for");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Wait until the endpoint has had `n` requests, then a moment for the reply to be read.
fn asked(world: &World, n: usize) {
    let give_up = Instant::now() + Duration::from_secs(30);
    while world.endpoint.requests().len() < n {
        assert!(Instant::now() < give_up, "waited in vain for request {n}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Steps that can be taken back, while the person is still speaking: a scroll in the window in front, and an app
/// brought to the front. The model is not asked, and the window goes on saying that it is ready.
#[test]
fn early_steps() {
    let world = World::new("early", Vec::new());
    let mut s = world.session("", "com.apple.calculator");
    s.ready();
    s.early(1, Step::Scroll("scroll 500 500 0 600".into()));
    assert!(step_over(&mut s, 1));
    assert_eq!(world.acted(), ["scroll"]);
    let last = calls(&world.log).into_iter().rfind(|c| c.str_at("tool") == Some("scroll")).unwrap();
    assert_eq!(last.get("args").and_then(|a| a.get("window_id")), Some(&Json::Int(77)));

    s.early(2, Step::Switch("notes".into()));
    assert!(step_over(&mut s, 2));
    let last = calls(&world.log).pop().unwrap();
    assert_eq!((last.str_at("tool"), last.get("args").and_then(|a| a.get("window_id"))), (Some("bring_to_front"), Some(&Json::Int(3))));
    // no app of that name, one on another desktop, and Desksteer itself
    for (n, name) in [(3, "Nowhere"), (4, "Elsewhere"), (5, "Desksteer")] {
        s.early(n, Step::Switch(name.into()));
        assert!(!step_over(&mut s, n), "{name}");
    }
    // a line that is no scroll is never sent from here, whoever made it
    s.early(6, Step::Scroll("click #af".into()));
    assert!(!step_over(&mut s, 6));
    assert_eq!(world.acted(), ["scroll"]);
    assert_eq!(world.tools().iter().filter(|t| *t == "bring_to_front").count(), 1);
    assert_eq!((s.view().kind, world.endpoint.requests().len()), (Kind::Idle, 0));
}

/// The app that is meant: by its name in the window list, or by the last part of its bundle id where the list has the
/// name in another language; the window nearest the front, and never a part of a name.
#[test]
fn the_window_of_an_app_that_was_named() {
    let window = |pid: i64, id: i64, app: &str, z: i64| {
        Json::parse(&format!(r#"{{"pid": {pid}, "window_id": {id}, "app_name": "{app}", "layer": 0, "z_index": {z}, "is_on_screen": true, "bounds": {{"x": 0, "y": 0, "width": 400, "height": 300}}}}"#)).unwrap()
    };
    let windows = [window(1, 10, "计算器", 3), window(2, 20, "Text Edit", 2), window(2, 21, "Text Edit", 5), window(3, 30, "Notes", 9)];
    let bundle = |pid: i64| ["", "com.apple.calculator", "com.apple.TextEdit", ""][pid as usize].to_string();
    let found = |name: &str| window_of(&windows, 3, name, &bundle).and_then(|w| w.get("window_id")).and_then(Json::as_i64);
    for (name, id) in [("Calculator", Some(10)), ("计算器", Some(10)), ("textedit", Some(21)), ("Text Edit", Some(21)), ("calc", None), ("apple", None), ("Notes", None), ("", None), ("Mail", None)] {
        assert_eq!(found(name), id, "{name:?}");
    }
}

/// An app a task may not work in is not scrolled and not brought to the front either.
#[test]
fn no_early_step_where_no_task_may_start() {
    let world = World::new("early-no", Vec::new());
    let mut s = world.session("", "org.example.unknown");
    for (n, step) in [(1, Step::Scroll("scroll 500 500 0 600".into())), (2, Step::Switch("Notes".into()))] {
        s.early(n, step);
        assert!(!step_over(&mut s, n));
    }
    assert!(world.acted().is_empty() && !world.tools().contains(&"bring_to_front".to_string()));
}

/// The model is asked while the words wait for a yes. Until the yes nothing reaches the desktop, and after it the
/// first turn is that reply: no second request for it, and no second read with a picture.
#[test]
fn a_reply_asked_for_ahead_is_the_first_turn() {
    let replies = || vec![sse_reply("click #af\nclick #ah\n", 7), sse_reply("done \"15\"\n", 7)];
    let world = World::new("ahead", replies());
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    s.ahead(Some("add 7 and 8".into()));
    asked(&world, 1);
    std::thread::sleep(Duration::from_millis(300));
    s.poll(s.now());
    assert!(world.acted().is_empty() && !world.tools().contains(&"bring_to_front".to_string()), "before the yes the desktop is only read: {:?}", world.tools());
    assert_eq!(s.view().kind, Kind::Idle);

    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    let done = until(&mut s, &mut drafts, "the end of the task", |v| !v.busy);
    assert_eq!((done.kind, done.note.as_str()), (Kind::Done, "15"));
    assert_eq!(world.acted(), ["click", "click"]);
    assert_eq!(world.endpoint.requests().len(), 2, "one for each turn");

    // the request is the one the task would have sent
    let plain = World::new("not-ahead", replies());
    let mut s = plain.session("", "com.apple.calculator");
    s.intent(s.now(), Input::Submit("add 7 and 8".into()));
    until(&mut s, &mut drafts, "the end of the plain task", |v| !v.busy);
    assert_eq!(world.prompt(1), plain.prompt(1));
    let pictures = |w: &World| calls(&w.log).iter().filter(|c| c.str_at("tool") == Some("get_window_state") && c.get("args").is_some_and(|a| a.has("screenshot_format"))).count();
    assert_eq!(pictures(&world), pictures(&plain));
}

/// A reply that was asked for ahead is dropped when the person sends other words, drops them, or when the window is
/// another one or looks different by then: the task begins with a request of its own.
#[test]
fn a_reply_asked_for_ahead_that_does_not_fit() {
    let wrong = || sse_reply("click #ag\n", 7);
    let rest = || vec![wrong(), sse_reply("click #af\n", 7), sse_reply("done\n", 7)];
    type Meanwhile = fn(&mut Session);
    let cases: [(&str, &str, Meanwhile); 3] = [
        ("other words", "press the 8 button", |_| {}),
        ("dropped", "press the 7 button", |s| s.ahead(None)),
        ("a step in between", "press the 7 button", |s| {
            s.early(1, Step::Scroll("scroll 500 500 0 600".into()));
            assert!(step_over(s, 1));
        }),
    ];
    for (name, sent, meanwhile) in cases {
        let world = World::new("ahead-dropped", rest());
        let mut s = world.session("", "com.apple.calculator");
        let mut drafts = Vec::new();
        s.ahead(Some("press the 7 button".into()));
        asked(&world, 1);
        std::thread::sleep(Duration::from_millis(300));
        meanwhile(&mut s);
        s.intent(s.now(), Input::Submit(sent.into()));
        until(&mut s, &mut drafts, name, |v| !v.busy);
        assert_eq!(world.endpoint.requests().len(), 3, "{name}: the task asked for itself");
        assert_eq!(world.acted().iter().filter(|t| *t == "click").count(), 1, "{name}: nothing of the dropped reply was sent");
        assert!(world.prompt(2).contains(&format!("Task: {sent}")), "{name}");
    }
}

/// A step or a question ahead is nothing while a task runs.
#[test]
fn nothing_early_while_a_task_runs() {
    let world = World::new("early-busy", vec![slow("wait 1\nclick #af\n", 60), sse_reply("done\n", 7)]);
    let mut s = world.session("", "com.apple.calculator");
    let mut drafts = Vec::new();
    s.intent(s.now(), Input::Submit("press the 7 button".into()));
    s.ready();
    s.ahead(Some("something else".into()));
    s.early(4, Step::Scroll("scroll 500 500 0 600".into()));
    assert_eq!(s.steps(), [(4, false)], "it is over at once");
    until(&mut s, &mut drafts, "the end of the task", |v| !v.busy);
    assert_eq!((world.acted(), world.endpoint.requests().len()), (vec!["click".to_string()], 2));
}
