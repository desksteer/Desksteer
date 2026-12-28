//! The floating window's logic as a state machine: inputs in, effects and a view out.
//!
//! Nothing here draws, listens, waits or reads a clock. The shell around it (the window itself) turns what happens
//! into [`Input`]s, each with the time it happened at, and does what the returned [`Effect`]s say:
//!
//!   * the loop's events (`turn`, `command`, `reply`, `need`, `need_end`, `hold`, `hold_end`, `said`, `end`) come in
//!     through [`Input::from_event`];
//!   * what the person does comes in as an intent: a text, a button, a shortcut, the Esc key, a drag, and
//!     [`Input::Activity`] whenever they move the mouse or press a key anywhere;
//!   * [`Input::Tick`] lets time pass ([`Panel::deadline`] says when one is due).
//!
//!   * what the shell finds out by itself comes in as [`Input::Setup`] (something is to be set before a task can
//!     run) and [`Input::NotStarted`] (the task that was asked for could not be started).
//!
//! The effects map onto the loop like this: `StartTask` starts a run (with [`Panel::pace_ms`] as its pace and a
//! cleared stop flag), `Say` puts a text where the run's `inbox` finds it, `RaiseStop` raises the stop flag, `Answer`
//! is what `on_need` returns, `Hold` sets what the run's `hold` returns. When a run ends the shell empties its queue
//! of texts: what was never picked up comes back as `Draft`, into the text field, however the run ended. A task
//! starts only when the person asks for one: never by itself.
//!
//! [`Panel::view`] is everything the window shows, ready to draw. Every text a person reads is in [`words`].

use std::collections::VecDeque;

use crate::agent_loop::{Answer, Need};
use crate::json::Json;
use crate::text::{head, is_space};

/// A time in milliseconds, from any fixed start. It only ever comes in with an input.
pub type Ms = u64;

/// After this long without activity the person counts as having stopped, and the hold goes off.
pub const HOLD_MS: Ms = 700;
/// Two presses of Esc at most this far apart stop the task.
pub const ESC_MS: Ms = 1000;
/// How long "Done" and "Stopped" stay before the window is ready again.
pub const REST_MS: Ms = 4000;
/// Activity this soon after one of the loop's own actions is taken for that action's echo and ignored, and so is
/// activity this soon after the person used the window itself. A shell that tells its own events and the Driver's
/// from the person's sets [`Panel::own_action_ms`] to 0.
pub const OWN_ACTION_MS: Ms = 150;
/// Characters of a command or an instruction in a line of the window.
pub const LINE_MAX: usize = 80;

/// Every text a person reads, in one place. Model text is shown in three places only: the command line next to a
/// question (as the command line shows it too), what the model wrote with `done`, and the reason it gave with `fail`.
pub mod words {
    pub const READY: &str = "Ready";
    pub const WORKING: &str = "Working";
    pub const STOPPING: &str = "Stopping";
    pub const PAUSED: &str = "Paused";
    pub const YOUR_TURN: &str = "Your turn";
    pub const DONE: &str = "Done";
    pub const STOPPED: &str = "Stopped";
    pub const FAILED: &str = "Could not finish";
    pub const NOT_STARTED: &str = "Not started";
    pub const SETUP: &str = "Set up";

    pub const ASK_ME: &str = "What should I do?";
    pub const ADD: &str = "Add an instruction";
    pub const LISTENING: &str = "Listening";

    pub const STARTING: &str = "Starting.";
    pub const LOOKING: &str = "Looking at the window.";
    pub const CHECKING: &str = "Checking the window before going on.";
    pub const GOING_ON: &str = "Going on.";
    pub const CHANGED: &str = "The window changed while you were deciding. Looking again.";
    pub const DECLINED: &str = "Not sent.";
    pub const SKIPPED: &str = "Going on without the password.";
    pub const WAITING_TO_STOP: &str = "Stopping after this step.";
    pub const PAUSED_NOTE: &str = "You are using the computer. The task goes on when you stop.";
    pub const ESC_AGAIN: &str = "Press Esc again to stop.";
    pub const STOPPED_NOTE: &str = "Nothing more was sent.";
    pub const FINISHED: &str = "The task is finished.";
    pub const GAVE_UP: &str = "The task was not completed. The model gave no reason.";

    pub const STOP: &str = "Stop";
    pub const APPROVE: &str = "Approve";
    pub const DISMISS: &str = "Dismiss";
    pub const CONTINUE: &str = "Continue";
    pub const SKIP: &str = "Skip";

    pub const DELIBERATE: &str = "Deliberate";
    pub const BALANCED: &str = "Balanced";
    pub const FAST: &str = "Fast";

    pub const NO_WINDOW: &str = "There is no window to work in. Bring the app's window to the front and ask again.";
    pub const NO_DRIVER: &str = "Cua Driver could not be started. Is it installed?";
    pub const NO_OWN_DRIVER: &str = "The Cua Driver that comes with Desksteer could not be started.";
    // voice: what the text field says while the microphone is the way in
    pub const VOICE_QUESTION: &str = "Say approve or dismiss.";
    pub const VOICE_IGNORED: &str = "Not taken as an answer. Say approve or dismiss.";
    pub const VOICE_PASSWORD: &str = "The microphone is off. Type the password yourself.";
    pub const VOICE_AGAIN: &str = "Did not catch that.";
    // the small window's menu: the language voice listens for
    pub const VOICE_ENGLISH: &str = "Voice: English";
    pub const VOICE_CHINESE: &str = "Voice: 中文（普通话）";
    pub const VOICE_EARLY: &str = "Voice: begin while I speak";
    pub const VOICE_ERRORS: &str = "Voice stopped after repeated errors. Press the microphone to try again.";
    pub const VOICE_ASKING: &str = "Waiting for your answer to the system's question.";
    pub const VOICE_NOT_ON_DEVICE: &str = "Voice is off: this Mac cannot recognise this language on the device, and Desksteer never sends audio to a server.";
    pub const VOICE_NO_LANGUAGE: &str = "Voice is off: speech recognition is not available for this language.";
    pub const VOICE_SPEECH_DENIED: &str = "Voice is off: Speech Recognition is not allowed for Desksteer.";
    pub const VOICE_MICROPHONE_DENIED: &str = "Voice is off: the microphone is not allowed for Desksteer.";
    pub const VOICE_NO_MICROPHONE: &str = "Voice is off: no microphone was found.";
    pub const VOICE_NOT_HERE: &str = "Voice is off: it needs a newer macOS.";
    pub const VOICE_NO_BUNDLE: &str = "Voice is off: start Desksteer as the app, not as a bare program.";
    pub const VOICE_TIP: &str = "Voice on or off (Command-D)";
    pub const PAUSE_OFF: &str = "Pausing while you use the computer is off: Desksteer is not allowed to watch the mouse and the keys.";

    // the set-up page
    pub const SETUP_TITLE: &str = "Desksteer set-up";
    pub const SETUP_INTRO: &str = "Desksteer never changes a permission itself. A button either opens the page of System Settings where you can, or lets the system ask you: \u{201c}Allow\u{2026}\u{201d} does, and for Input Monitoring the first press.";
    pub const ACCESSIBILITY: &str = "Accessibility";
    pub const ACCESSIBILITY_NOTE: &str = "For Cua Driver: it reads the window and operates it.";
    pub const ACCESSIBILITY_OWN_NOTE: &str = "For Desksteer: it reads the window and operates it.";
    pub const SCREEN_RECORDING: &str = "Screen Recording";
    pub const SCREEN_RECORDING_NOTE: &str = "For Cua Driver: it takes the picture of the window.";
    pub const SCREEN_RECORDING_OWN_NOTE: &str = "For Desksteer: it takes the picture of the window. After switching it on, quit Desksteer and open it again.";
    pub const DRIVER_MISSING: &str = "Cua Driver was not found: it is neither inside Desksteer nor in the Applications folder.";
    pub const INPUT_MONITORING: &str = "Input Monitoring";
    pub const INPUT_MONITORING_NOTE: &str = "For Desksteer: a task pauses while you use the computer.";
    pub const MICROPHONE: &str = "Microphone";
    pub const SPEECH: &str = "Speech Recognition";
    pub const FOR_VOICE: &str = "For voice: asked for when you first press the microphone.";
    pub const NOT_ASKED: &str = "Not asked yet";
    pub const ALLOWED: &str = "Allowed";
    pub const NOT_ALLOWED: &str = "Not allowed";
    pub const NOT_KNOWN: &str = "Not known";
    pub const OPEN_SETTINGS: &str = "Open System Settings";
    pub const ALLOW: &str = "Allow\u{2026}";
    pub const CHECK_AGAIN: &str = "Check again";
    pub const CLOSE: &str = "Close";
    pub const SPEED: &str = "Speed";
    pub const SHOW_SETUP: &str = "Set-up";
    pub const HIDE: &str = "Hide";
    pub const QUIT: &str = "Quit Desksteer";
    // the editing commands: their keys work in the app's text fields, the menu itself is never shown
    pub const EDIT: &str = "Edit";
    pub const CUT: &str = "Cut";
    pub const COPY: &str = "Copy";
    pub const PASTE: &str = "Paste";
    pub const SELECT_ALL: &str = "Select All";

    pub fn cannot_work_in(app: &str) -> String {
        format!("Desksteer cannot work in {} yet.", if app.is_empty() { "this app" } else { app })
    }

    // the set-up page: the model, and the key it is asked with
    pub const MODEL: &str = "Model";
    pub const HOSTED_CHOICE: &str = "Desksteer hosted model";
    pub const OWN_CHOICE: &str = "My own endpoint";
    pub const ADDRESS: &str = "Address";
    pub const MODEL_NAME: &str = "Model name";
    pub const KEY: &str = "Key";
    pub const SAVE: &str = "Save";
    pub const TEST: &str = "Test";
    pub const FORGET_KEY: &str = "Forget key";
    pub const HOSTED_KEY_NOTE: &str = "The hosted model needs a key: desksteer.com/hosted";
    pub const KEY_STORED: &str = "saved in your keychain";
    pub const KEY_EMPTY_HOSTED: &str = "paste your key";
    pub const KEY_EMPTY_OWN: &str = "leave empty if your endpoint needs none";
    pub const KEY_FROM_ENVIRONMENT: &str = "DESKSTEER_API_KEY is set in the environment: it is used before a key that is saved here.";
    pub const NOT_SAVED_YET: &str = "Nothing is saved yet.";
    pub const SAVED: &str = "Saved.";
    pub const SAVED_WITH_KEY: &str = "Saved. The key is in your keychain.";
    pub const KEY_FORGOTTEN: &str = "The key was removed from your keychain.";
    pub const TESTING: &str = "Testing.";
    pub const CONNECTED: &str = "Connected.";
    pub const KEY_NOT_ACCEPTED: &str = "The key was not accepted.";
    pub const NO_PICTURES: &str = "This model does not take pictures, and Desksteer sends one of the window with every request. Choose a model that takes images.";
    // why a task ended on an error, when the reason is known
    pub const ENDPOINT_LOST: &str = "The connection to the model endpoint was lost.";
    pub const ENDPOINT_UNREADABLE: &str = "The model endpoint sent a reply that Desksteer cannot read.";
    pub const DESKTOP_LOST: &str = "Cua Driver stopped answering, so the window could not be read or operated.";
    pub const UNREACHABLE: &str = "The model or the desktop could not be reached.";
    pub const UNREADABLE: &str = "The window is there, but Desksteer could not read what is in it, so nothing was done. Try again in a moment. If it stays like this, macOS may not let Desksteer control this app.";
    pub const KEY_NEEDED: &str = "The server asks for a key, and none was given.";
    pub const BAD_ADDRESS: &str = "The address is a URL like https://api.desksteer.com/v1 or http://127.0.0.1:8000/v1.";
    pub const NO_MODEL_NAME: &str = "Enter the model name.";
    pub const NO_HOME: &str = "There is no home folder to keep the settings in.";
    // the set-up page: the switch for testing, and the mark the small window shows while it is on
    pub const RELAXED: &str = "Relaxed limits (for testing)";
    pub const RELAXED_NOTE: &str = "Tasks may start in any app, and Desksteer does not ask before a consequential click. Password fields are still typed by you. Use a separate macOS account.";
    pub const RELAXED_MARK: &str = "Relaxed limits";

    /// `path`: the file or the variable, as the settings file names it.
    pub fn key_from_file(path: &str) -> String {
        format!("The key comes from the file that the settings file names: {path}")
    }

    pub fn key_from_variable(name: &str) -> String {
        format!("The key comes from the environment variable {name}, as the settings file says.")
    }

    /// `said`: the start of the server's own error message ("" when it sent none).
    pub fn not_known_to_server(said: &str) -> String {
        with_said("The address or the model name is not known to the server.", said)
    }

    /// A step that was taken while the person is still speaking.
    pub fn done_early(step: &crate::early::Step) -> String {
        match step {
            crate::early::Step::Scroll(line) if line.contains(" 0 -") => "Scrolled up. Go on.".to_string(),
            crate::early::Step::Scroll(_) => "Scrolled down. Go on.".to_string(),
            crate::early::Step::Switch(app) => format!("Switched to {app}. Go on."),
        }
    }

    /// What is heard while other words wait in the text field.
    pub fn heard_meanwhile(text: &str) -> String {
        format!("Heard: {text}")
    }

    pub fn server_answered(status: u16, said: &str) -> String {
        with_said(&format!("The server answered {status}."), said)
    }

    /// The test request was refused with its picture and answered without it.
    pub fn no_pictures(said: &str) -> String {
        with_said(NO_PICTURES, said)
    }

    fn with_said(sentence: &str, said: &str) -> String {
        if said.is_empty() { sentence.to_string() } else { format!("{sentence} It says: {said}") }
    }

    pub fn cannot_reach(address: &str) -> String {
        format!("Cannot reach {address}.")
    }

    pub fn no_answer_in_time(address: &str, seconds: u64) -> String {
        format!("No answer from {address} within {seconds} seconds.")
    }

    // the keychain: why it did not do what was asked, in words that follow a colon
    pub const KEYCHAIN_REFUSED: &str = "the keychain did not allow it";
    pub const KEYCHAIN_UNAVAILABLE: &str = "no keychain is available";
    pub const KEY_NOT_TEXT: &str = "what is kept there is not a text";
    pub const NO_KEYCHAIN: &str = "this program has no keychain";

    pub fn keychain_error(code: i32) -> String {
        format!("the keychain answered with error {code}")
    }

    pub fn key_not_saved(why: &str) -> String {
        format!("The address and the model name are saved, but the key is not: {why}.")
    }

    pub fn key_not_read(why: &str) -> String {
        format!("The key could not be read from your keychain: {why}.")
    }

    pub fn key_not_forgotten(why: &str) -> String {
        format!("The key could not be removed from your keychain: {why}.")
    }

    /// `path`: the settings file, as a person would write it.
    pub fn left_as_it_is(path: &str, why: &str) -> String {
        format!("{path} was left as it is: {why}. Correct or remove the file, then press Save again.")
    }

    pub fn not_written(path: &str) -> String {
        format!("{path} could not be written.")
    }

    /// `path`: the settings file, as a person would write it.
    pub fn no_settings(path: &str) -> String {
        format!("No model is set yet. Fill in \u{201c}Model\u{201d} on the set-up page and press Save, or write {path} yourself.")
    }

    /// `name`: the permission, as System Settings names it.
    pub fn not_allowed_yet(name: &str) -> String {
        format!("Desksteer does not have the {name} permission yet. Allow it on the set-up page.")
    }

    pub fn bad_settings(path: &str, why: &str) -> String {
        format!("{path} cannot be used: {why}")
    }

    // what can be wrong with the settings file
    pub const NOT_READABLE: &str = "it cannot be read";
    pub const NOT_AN_OBJECT: &str = "it is not a JSON object";
    pub const BAD_SPEED: &str = "\"speed\" is \"deliberate\", \"balanced\" or \"fast\"";
    pub const BAD_LIMITS: &str = "\"limits\" is \"standard\" or \"relaxed\"";
    pub const BAD_LANGUAGE: &str = "\"voice_language\" is a language tag like \"en-US\"";
    pub const BAD_VOICE_START: &str = "\"voice_start\" is \"after\" or \"early\"";
    pub const BAD_SHORTCUT: &str = "\"shortcut\" is a key with Control, Option or Command, like \"control+space\"";
    pub const TWO_KEYS: &str = "name the key file or the environment variable, not both";
    pub const NO_KEY_FILE: &str = "the key file it names cannot be read";
    pub const NO_KEY_VARIABLE: &str = "the environment variable it names for the key is not set";

    pub fn not_text(name: &str) -> String {
        format!("\"{name}\" is not a text")
    }

    pub fn no_engine(why: &str) -> String {
        format!("The model cannot be reached: {why}")
    }

    pub fn shortcut(keys: &str) -> String {
        format!("{keys} shows and hides the window.")
    }

    pub fn shortcut_taken(keys: &str) -> String {
        format!("{keys} could not be taken as the shortcut: something else uses it. Name another one as \"shortcut\" in the settings file.")
    }

    pub const VOICE: &str = "Voice";

    pub const PASSWORD_HERE: &str = "Enter your password here.";
    pub const CLICK_HERE: &str = "The click would land here.";

    /// A line for a command that was sent. `hit` is the client's own name for the element ("button \"Send\"").
    pub fn sent(kind: &str, hit: Option<&str>, line: &str) -> String {
        match (kind, hit) {
            ("click", Some(hit)) => format!("Clicked {hit}."),
            ("double", Some(hit)) => format!("Double-clicked {hit}."),
            _ => format!("Sent: {line}"),
        }
    }

    pub fn not_sent(line: &str) -> String {
        format!("Not sent: {line}")
    }

    pub fn heard(text: &str) -> String {
        format!("New instruction: {text}")
    }

    pub fn password(name: &str) -> String {
        if name.is_empty() {
            "Enter the password yourself, then press Continue. It is never typed for you.".to_string()
        } else {
            format!("Enter the password in \u{201c}{name}\u{201d} yourself, then press Continue. It is never typed for you.")
        }
    }

    pub fn click(name: &str) -> String {
        if name.is_empty() { "Allow this click? It may send, delete or pay.".to_string() } else { format!("Allow a click on \u{201c}{name}\u{201d}?") }
    }

    /// `key` is "return", "cmd+return" or "cmd+delete"; `typed`: the key is a line break at the end of typed text.
    pub fn key(key: &str, controls: &[String], typed: bool) -> String {
        let what = match (key, typed) {
            ("cmd+return", _) => "Allow Command-Return? It usually sends or submits.".to_string(),
            ("cmd+delete", _) => "Allow Command-Delete? It usually deletes.".to_string(),
            (_, true) => "Allow this text? It ends with Return.".to_string(),
            _ => "Allow the Return key?".to_string(),
        };
        if controls.is_empty() {
            return what;
        }
        let names: Vec<String> = controls.iter().map(|c| format!("\u{201c}{c}\u{201d}")).collect();
        format!("{what} It may press {}.", names.join(", "))
    }

    /// Why a task ended without being finished or stopped by the person. `stop` is the loop's own word, and
    /// `error` what went wrong when the word is "error".
    pub fn failed(stop: &str, error: Option<&str>) -> String {
        match stop.split(':').next().unwrap_or("") {
            "turns" => "The task was not finished within its turns.".to_string(),
            "refused" => "Nothing was sent.".to_string(),
            "time" => "The task was not finished within its time.".to_string(),
            "error" => super::broke(error.or_else(|| stop.split_once(':').map(|(_, why)| why)).unwrap_or("").trim()),
            "window_gone" => "The window is gone.".to_string(),
            "unreadable" => super::unreadable(error.unwrap_or("").trim()),
            "outside" => "A window of another app appeared, so the task stopped.".to_string(),
            "left" => "The window shows something else now, so the task stopped.".to_string(),
            _ => "The task could not go on.".to_string(),
        }
    }
}

/// A task ended on an error: which side it was, in a sentence. `error` is the loop's own text. What the engine
/// client reports starts with "endpoint": the model's side, and for an answer with an error status the sentence
/// carries the status and the server's own words. Anything else came from the conversation with Cua Driver; its
/// text may name what is in the window and is not shown.
fn broke(error: &str) -> String {
    use crate::engine::{about_pictures, server_words};
    let said = |sentence: &str, body: &str| {
        let said = server_words(body);
        if said.is_empty() { sentence.to_string() } else { format!("{sentence} It says: {said}") }
    };
    if error.is_empty() {
        return words::UNREACHABLE.to_string();
    }
    let Some(rest) = error.strip_prefix("endpoint ") else { return words::DESKTOP_LOST.to_string() };
    let Some((status, body)) = rest.strip_prefix("HTTP ").and_then(|answer| answer.split_once(':')).and_then(|(status, body)| Some((status.trim().parse::<u16>().ok()?, body.trim()))) else {
        let lost = rest.starts_with("request failed") || rest.starts_with("stream broke");
        return if lost { words::ENDPOINT_LOST } else { words::ENDPOINT_UNREADABLE }.to_string();
    };
    match status {
        401 | 403 => words::KEY_NOT_ACCEPTED.to_string(),
        400..=499 if status != 429 && about_pictures(body) => said(words::NO_PICTURES, body),
        _ => said(&format!("The model endpoint answered {status}."), body),
    }
}

/// A task ended because its window was there and could not be read. `said` is the Driver's own sentence on it ("":
/// it gave none); its first sentence is shown, which says what kind of trouble it was.
fn unreadable(said: &str) -> String {
    let first = said.split_once(". ").map_or(said, |(first, _)| first).trim().trim_end_matches('.');
    if first.is_empty() {
        words::UNREADABLE.to_string()
    } else {
        format!("{} Cua Driver says: {first}.", words::UNREADABLE)
    }
}

/// Where the window sits. A drag ends at the nearest of the three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopCentre,
    TopLeft,
    TopRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Typing,
    Voice,
}

/// How fast actions are sent, and nothing else: the pause after each action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Deliberate,
    Balanced,
    Fast,
}

impl Speed {
    pub fn pace_ms(self) -> u64 {
        match self {
            Speed::Deliberate => 1000,
            Speed::Balanced => 300,
            Speed::Fast => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Speed::Deliberate => words::DELIBERATE,
            Speed::Balanced => words::BALANCED,
            Speed::Fast => words::FAST,
        }
    }
}

/// A place on the screen, as the Driver reported it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Frame {
    fn of(frame: &Json) -> Option<Frame> {
        let side = |k: &str| frame.num_at(k);
        Some(Frame { x: side("x")?, y: side("y")?, w: side("w")?, h: side("h")? })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKind {
    /// the person enters a password: Continue and Skip
    Password,
    /// a click on a control with consequences: Dismiss and Approve
    Click,
    /// a key that may send, submit or delete: Dismiss and Approve, nothing to point at
    Key,
}

/// A step that is the person's, as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub kind: AskKind,
    /// the command as the model wrote it (a click or a key; never what was to be typed into a password field)
    pub line: Option<String>,
    /// the field or the control; for a key: "return", "cmd+return" or "cmd+delete"
    pub name: String,
    pub frame: Option<Frame>,
    /// for a key: the controls it may press
    pub controls: Vec<String>,
}

impl Ask {
    pub fn of(need: &Need) -> Ask {
        let kind = match (need.kind, &need.controls) {
            ("password", _) => AskKind::Password,
            (_, Some(_)) => AskKind::Key,
            _ => AskKind::Click,
        };
        Ask { kind, line: need.line.clone(), name: need.name.clone(), frame: Frame::of(&need.frame), controls: need.controls.clone().unwrap_or_default() }
    }

    /// From the "need" event.
    pub fn of_event(data: &Json) -> Ask {
        let controls: Option<Vec<String>> = data.get("controls").map(|c| c.items().iter().map(Json::py_str).collect());
        let kind = match (data.str_at("need"), &controls) {
            (Some("password"), _) => AskKind::Password,
            (_, Some(_)) => AskKind::Key,
            _ => AskKind::Click,
        };
        Ask {
            kind,
            line: data.str_at("line").map(str::to_string),
            name: data.str_at("name").unwrap_or("").to_string(),
            frame: data.get("frame").and_then(Frame::of),
            controls: controls.unwrap_or_default(),
        }
    }

    fn note(&self) -> String {
        match self.kind {
            AskKind::Password => words::password(&one_line(&self.name)),
            AskKind::Click => words::click(&one_line(&self.name)),
            AskKind::Key => {
                let typed = self.line.as_deref().is_some_and(|l| l.trim_start().starts_with("type"));
                let controls: Vec<String> = self.controls.iter().map(|c| one_line(c)).collect();
                words::key(&self.name, &controls, typed)
            }
        }
    }

    fn pointer(&self) -> Option<Pointer> {
        let note = match self.kind {
            AskKind::Password => words::PASSWORD_HERE,
            AskKind::Click => words::CLICK_HERE,
            AskKind::Key => return None,
        };
        self.frame.map(|frame| Pointer { frame, note: note.to_string() })
    }
}

/// A command the loop reports with its "command" event.
#[derive(Clone, Debug, PartialEq)]
pub struct Did {
    pub line: String,
    /// "click", "double", "type", "press", "scroll", "wait", "done", "fail", or "reject" for one that was not sent
    pub kind: String,
    /// the element a click landed on, in the client's words
    pub hit: Option<String>,
}

impl Did {
    /// The command reached the desktop as an action.
    pub fn acted(&self) -> bool {
        matches!(self.kind.as_str(), "click" | "double" | "type" | "press" | "scroll")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    // what the loop reports
    Turn,
    Command(Did),
    Reply,
    Need(Ask),
    /// `answer`: "proceed", "decline", "stop" or "stale"; `password`: the need was one
    NeedEnd { answer: String, password: bool },
    Hold,
    HoldEnd,
    Said { text: String },
    /// `stop`: the loop's word for why it ended; `done_said`: what the model wrote with `done`; `fail_said`: the
    /// reason it gave with `fail`, when it ended the task as not completed
    /// `error`: what went wrong, when the task ended on an error and the loop said what it was
    End { stop: String, done_said: Option<String>, fail_said: Option<String>, error: Option<String> },
    // what the person does
    Submit(String),
    Stop,
    Approve,
    Dismiss,
    Continue,
    Skip,
    /// the shortcut that shows and hides the window
    ToggleWindow,
    /// the window's X: it puts the window away, it does not quit
    Close,
    /// the shortcut and the microphone button
    ToggleVoiceTyping,
    Esc { field_has_text: bool },
    /// the mouse moved or a key was pressed, anywhere
    Activity,
    /// nothing happened: time passed
    Tick,
    /// what is to be set before a task can run, in the shell's words (`None`: nothing any more)
    Setup(Option<String>),
    /// the task that was asked for could not be started, and why; `setup`: because something is to be set first
    NotStarted { text: String, instruction: String, setup: bool },
    /// the window was dropped with its centre at `x` on a screen `screen_w` wide
    Drag { x: f64, screen_w: f64 },
    Speed(Speed),
    /// the limits a task is given: relaxed (the setting for testing) or not
    Limits { relaxed: bool },
}

impl Input {
    /// One of the loop's events as an input (`None`: an event this window has no use for).
    pub fn from_event(kind: &str, data: &Json) -> Option<Input> {
        let text = |k: &str| data.str_at(k).map(str::to_string);
        Some(match kind {
            "turn" => Input::Turn,
            "command" => Input::Command(Did { line: text("line").unwrap_or_default(), kind: text("kind").unwrap_or_default(), hit: text("hit") }),
            "reply" => Input::Reply,
            "need" => Input::Need(Ask::of_event(data)),
            "need_end" => Input::NeedEnd { answer: text("answer").unwrap_or_default(), password: data.str_at("need") == Some("password") },
            "hold" => Input::Hold,
            "hold_end" => Input::HoldEnd,
            "said" => Input::Said { text: text("text").unwrap_or_default() },
            "end" => Input::End { stop: text("stop").unwrap_or_default(), done_said: text("done_said"), fail_said: text("fail_said"), error: text("error") },
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// start a task with this instruction
    StartTask(String),
    /// an instruction for the task that is running
    Say(String),
    RaiseStop,
    /// the person's answer to the need that is open
    Answer(Answer),
    ShowPointer { frame: Frame, note: String },
    HidePointer,
    /// what the run's `hold` returns from now on
    Hold(bool),
    /// empty the text field
    ClearDraft,
    /// put this text into the text field: it never reached the task
    Draft(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// put away: nothing is drawn
    Minimised,
    Idle,
    Working,
    YourTurn,
    /// a task is running and holds still while the person uses the computer
    Paused,
    Done,
    Stopped,
    Failed,
    /// something is to be set before a task can run
    Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Stop,
    Approve,
    Dismiss,
    Continue,
    Skip,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    /// the input a press of it is: [`Input::Stop`], [`Input::Approve`], ...
    pub press: Press,
    pub label: &'static str,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pointer {
    pub frame: Frame,
    pub note: String,
}

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub visible: bool,
    pub kind: Kind,
    /// a task is running (also while the window is put away)
    pub busy: bool,
    pub corner: Corner,
    pub mode: Mode,
    pub speed: Speed,
    /// a few words that stay in sight while the limits are relaxed ("": they are not)
    pub mark: &'static str,
    pub title: String,
    pub note: String,
    /// next to a question: the command as the model wrote it
    pub detail: Option<String>,
    /// what the empty text field says
    pub placeholder: &'static str,
    /// instructions given during the task that it has not picked up yet
    pub waiting: usize,
    /// the question that is open: its kind, and its number among the questions this window has asked
    pub asking: Option<(AskKind, u64)>,
    pub buttons: Vec<Button>,
    pub pointer: Option<Pointer>,
}

enum Phase {
    Idle,
    /// `stopping`: the person stopped the task and its end has not been reported yet
    Working { line: String, stopping: bool },
    YourTurn(Ask),
    Done { text: String, at: Ms },
    Stopped { at: Ms },
    Failed { title: &'static str, text: String },
    Setup { text: String },
}

/// The window's state. `step` is the only way in.
pub struct Panel {
    phase: Phase,
    visible: bool,
    corner: Corner,
    mode: Mode,
    speed: Speed,
    /// the limits are relaxed: the window says so for as long as they are
    relaxed: bool,
    /// see [`OWN_ACTION_MS`]
    pub own_action_ms: Ms,
    /// the person is using the computer: (since, the last sign of it)
    active: Option<(Ms, Ms)>,
    /// activity before this time is not the person's
    ignore_until: Ms,
    /// the loop says it is holding
    core_held: bool,
    /// what the shell was last told with `Hold`
    hold_on: bool,
    /// the first of two presses of Esc
    esc_at: Option<Ms>,
    /// instructions given during the task that it has not picked up yet
    unsaid: VecDeque<String>,
    pointer: Option<Pointer>,
    /// how many questions were asked so far
    asked: u64,
}

impl Default for Panel {
    fn default() -> Panel {
        Panel::new()
    }
}

/// One line, cut to what a line of the window holds.
fn one_line(text: &str) -> String {
    let joined = text.split(is_space).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    head(&joined, LINE_MAX).to_string()
}

impl Panel {
    /// Shown at the top centre, typing, at the speed that sends actions as today: without a pause.
    pub fn new() -> Panel {
        Panel {
            phase: Phase::Idle,
            visible: true,
            corner: Corner::TopCentre,
            mode: Mode::Typing,
            speed: Speed::Fast,
            relaxed: false,
            own_action_ms: OWN_ACTION_MS,
            active: None,
            ignore_until: 0,
            core_held: false,
            hold_on: false,
            esc_at: None,
            unsaid: VecDeque::new(),
            pointer: None,
            asked: 0,
        }
    }

    /// The pause after each action for the task that is started next.
    pub fn pace_ms(&self) -> u64 {
        self.speed.pace_ms()
    }

    /// When the next [`Input::Tick`] is due (`None`: time changes nothing as things are).
    pub fn deadline(&self) -> Option<Ms> {
        let rest = match self.phase {
            Phase::Done { at, .. } | Phase::Stopped { at } => Some(at + REST_MS),
            _ => None,
        };
        [self.active.map(|(_, last)| last + HOLD_MS), rest, self.esc_at.map(|at| at + ESC_MS + 1)].into_iter().flatten().min()
    }

    /// A task is running, whatever it waits for.
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Working { .. } | Phase::YourTurn(_))
    }

    fn work(&mut self, line: impl Into<String>) {
        let stopping = matches!(self.phase, Phase::Working { stopping: true, .. });
        self.phase = Phase::Working { line: if stopping { words::WAITING_TO_STOP.to_string() } else { line.into() }, stopping };
    }

    /// What passes with time alone.
    fn timers(&mut self, at: Ms) {
        if self.active.is_some_and(|(_, last)| at >= last + HOLD_MS) {
            self.active = None;
        }
        if matches!(self.phase, Phase::Done { at: since, .. } | Phase::Stopped { at: since } if at >= since + REST_MS) {
            self.phase = Phase::Idle;
        }
        if self.esc_at.is_some_and(|first| at > first + ESC_MS) {
            self.esc_at = None;
        }
    }

    /// The person used the window itself: that is no reason to hold, and neither is what the mouse does next.
    fn own(&mut self, at: Ms) {
        self.active = None;
        self.ignore_until = self.ignore_until.max(at + self.own_action_ms);
    }

    fn hide_pointer(&mut self, out: &mut Vec<Effect>) {
        if self.pointer.take().is_some() {
            out.push(Effect::HidePointer);
        }
    }

    /// The person answered the question that is open.
    fn answer(&mut self, at: Ms, press: Press, out: &mut Vec<Effect>) {
        let Phase::YourTurn(ask) = &self.phase else { return }; // no question is open (any more): a late press is nothing
        let asked = ask.kind;
        let answer = match (asked, press) {
            (AskKind::Password, Press::Continue) | (AskKind::Click | AskKind::Key, Press::Approve) => Answer::Proceed,
            (AskKind::Password, Press::Skip) | (AskKind::Click | AskKind::Key, Press::Dismiss) => Answer::Decline,
            _ => return, // a button this question does not have
        };
        out.push(Effect::Answer(answer));
        self.hide_pointer(out);
        let line = match (answer, asked) {
            (Answer::Proceed, _) => words::CHECKING,
            (_, AskKind::Password) => words::SKIPPED,
            _ => words::DECLINED,
        };
        self.phase = Phase::Working { line: line.to_string(), stopping: false };
        self.own(at);
    }

    fn stop(&mut self, at: Ms, out: &mut Vec<Effect>) {
        match &self.phase {
            Phase::Working { stopping: false, .. } => out.push(Effect::RaiseStop),
            Phase::YourTurn(_) => {
                // the loop is waiting for an answer: the flag alone would not reach it
                out.push(Effect::RaiseStop);
                out.push(Effect::Answer(Answer::Stop));
                self.hide_pointer(out);
            }
            _ => return,
        }
        self.phase = Phase::Working { line: words::WAITING_TO_STOP.to_string(), stopping: true };
        self.esc_at = None;
        self.own(at);
    }

    /// Take one input that happened at `at`; do what the effects say, in their order, then draw [`Panel::view`].
    pub fn step(&mut self, at: Ms, input: Input) -> Vec<Effect> {
        let mut out = Vec::new();
        self.timers(at);
        match input {
            Input::Tick | Input::Reply => {}
            Input::Activity => {
                if at >= self.ignore_until {
                    self.active = Some((self.active.map_or(at, |(since, _)| since), at));
                }
            }
            Input::Turn => {
                // a task this window did not start is shown like one it did
                if !self.busy() || matches!(&self.phase, Phase::Working { line, .. } if line == words::STARTING) {
                    self.work(words::LOOKING);
                }
            }
            Input::Command(did) => {
                if did.acted() {
                    // what the mouse and the keys did just now was this action, not the person
                    self.ignore_until = self.ignore_until.max(at + self.own_action_ms);
                    if self.active.is_some_and(|(since, _)| since + self.own_action_ms >= at) {
                        self.active = None;
                    }
                }
                // done and fail end the task: the end says what the model wrote
                if !matches!(self.phase, Phase::YourTurn(_)) && did.kind != "done" && did.kind != "fail" {
                    let line = one_line(&did.line);
                    self.work(if did.kind == "reject" { words::not_sent(&line) } else { words::sent(&did.kind, did.hit.as_deref().map(one_line).as_deref(), &line) });
                }
            }
            Input::Need(ask) => {
                self.asked += 1;
                self.hide_pointer(&mut out);
                if let Some(pointer) = ask.pointer() {
                    out.push(Effect::ShowPointer { frame: pointer.frame, note: pointer.note.clone() });
                    self.pointer = Some(pointer);
                }
                self.phase = Phase::YourTurn(ask);
                self.visible = true; // a question is never asked out of sight
            }
            Input::NeedEnd { answer, password } => {
                self.hide_pointer(&mut out);
                let line = match answer.as_str() {
                    "stale" if !password => Some(words::CHANGED),
                    "decline" if password => Some(words::SKIPPED),
                    "decline" => Some(words::DECLINED),
                    "stop" => Some(words::WAITING_TO_STOP),
                    _ if password || matches!(self.phase, Phase::YourTurn(_)) => Some(words::GOING_ON),
                    _ => None, // a yes: the command that follows says what was done
                };
                match (&self.phase, line) {
                    (Phase::YourTurn(_), Some(line)) | (Phase::Working { .. }, Some(line)) => self.work(line),
                    _ => {}
                }
            }
            Input::Hold => self.core_held = true,
            Input::HoldEnd => self.core_held = false,
            Input::Said { text } => {
                self.unsaid.pop_front();
                if matches!(self.phase, Phase::Working { .. }) {
                    self.work(words::heard(&one_line(&text)));
                }
            }
            Input::End { stop, done_said, fail_said, error } => {
                // whatever was shown or held for the task is over with it
                self.pointer = None;
                self.hold_on = false;
                self.core_held = false;
                self.esc_at = None;
                out.push(Effect::HidePointer);
                out.push(Effect::Hold(false));
                let left = self.unsaid.drain(..).collect::<Vec<_>>().join(" ");
                self.phase = match stop.as_str() {
                    "done" => Phase::Done { text: done_said.map(|t| one_line(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| words::FINISHED.to_string()), at },
                    "stopped" => Phase::Stopped { at },
                    // the model gave up: the task is not completed, and this is the reason it gave
                    "fail" => Phase::Failed { title: words::FAILED, text: fail_said.map(|t| one_line(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| words::GAVE_UP.to_string()) },
                    other => Phase::Failed { title: words::FAILED, text: words::failed(other, error.as_deref()) },
                };
                if !left.is_empty() {
                    // what the task never took goes back into the field: the person decides whether it is the next
                    // task (Return). A task never starts by itself.
                    out.push(Effect::Draft(left));
                }
            }
            Input::Setup(text) => match (text, &self.phase) {
                (Some(text), Phase::Idle | Phase::Setup { .. } | Phase::Failed { .. }) => self.phase = Phase::Setup { text },
                (None, Phase::Setup { .. }) => self.phase = Phase::Idle,
                _ => {} // a task is running or has just ended: it is told when the next one is asked for
            },
            Input::NotStarted { text, instruction, setup } => {
                if matches!(self.phase, Phase::Working { .. }) {
                    self.core_held = false;
                    self.esc_at = None;
                    // nothing of what was asked is lost: it is back in the text field
                    let mut asked = vec![instruction];
                    asked.extend(self.unsaid.drain(..));
                    out.push(Effect::Draft(asked.join(" ")));
                    self.phase = if setup { Phase::Setup { text } } else { Phase::Failed { title: words::NOT_STARTED, text } };
                }
            }
            Input::Submit(text) => {
                let text = text.trim_matches(is_space).to_string();
                if !text.is_empty() {
                    if self.busy() {
                        out.push(Effect::Say(text.clone()));
                        self.unsaid.push_back(text);
                    } else {
                        out.push(Effect::StartTask(text));
                        self.phase = Phase::Working { line: words::STARTING.to_string(), stopping: false };
                    }
                    self.own(at);
                }
            }
            Input::Stop => self.stop(at, &mut out),
            Input::Approve => self.answer(at, Press::Approve, &mut out),
            Input::Dismiss => self.answer(at, Press::Dismiss, &mut out),
            Input::Continue => self.answer(at, Press::Continue, &mut out),
            Input::Skip => self.answer(at, Press::Skip, &mut out),
            Input::ToggleWindow | Input::Close => {
                // a question that is open stays in sight
                let hide = self.visible && !matches!(self.phase, Phase::YourTurn(_));
                self.visible = !hide && (self.visible || input == Input::ToggleWindow);
                self.own(at);
            }
            Input::ToggleVoiceTyping => {
                self.mode = if self.mode == Mode::Typing { Mode::Voice } else { Mode::Typing };
                self.own(at);
            }
            Input::Esc { field_has_text: true } => {
                // with a draft in the field Esc is about the draft, and it does not count towards a stop
                out.push(Effect::ClearDraft);
                self.esc_at = None;
            }
            Input::Esc { field_has_text: false } => {
                if !self.busy() || matches!(self.phase, Phase::Working { stopping: true, .. }) {
                    self.esc_at = None;
                } else if self.esc_at.is_some_and(|first| at <= first + ESC_MS) {
                    self.stop(at, &mut out);
                } else {
                    self.esc_at = Some(at);
                }
            }
            Input::Drag { x, screen_w } => {
                if screen_w > 0.0 && x.is_finite() {
                    self.corner = match x / screen_w {
                        r if r < 0.25 => Corner::TopLeft,
                        r if r > 0.75 => Corner::TopRight,
                        _ => Corner::TopCentre,
                    };
                }
                self.own(at);
            }
            Input::Speed(speed) => {
                self.speed = speed;
                self.own(at);
            }
            Input::Limits { relaxed } => self.relaxed = relaxed,
        }
        // the task holds still while the person uses the computer, except while it waits for their answer anyway
        let hold = self.active.is_some() && matches!(self.phase, Phase::Working { .. });
        if hold != self.hold_on {
            self.hold_on = hold;
            out.push(Effect::Hold(hold));
        }
        out
    }

    pub fn view(&self) -> View {
        let button = |press: Press, enabled: bool| {
            let label = match press {
                Press::Stop => words::STOP,
                Press::Approve => words::APPROVE,
                Press::Dismiss => words::DISMISS,
                Press::Continue => words::CONTINUE,
                Press::Skip => words::SKIP,
            };
            Button { press, label, enabled }
        };
        let paused = self.hold_on || self.core_held;
        let (kind, title, note, detail, buttons) = match &self.phase {
            Phase::Idle => (Kind::Idle, words::READY, String::new(), None, Vec::new()),
            Phase::Working { stopping: true, line } => (Kind::Working, words::STOPPING, line.clone(), None, vec![button(Press::Stop, false)]),
            Phase::Working { .. } if paused => (Kind::Paused, words::PAUSED, words::PAUSED_NOTE.to_string(), None, vec![button(Press::Stop, true)]),
            Phase::Working { line, .. } => (Kind::Working, words::WORKING, line.clone(), None, vec![button(Press::Stop, true)]),
            Phase::YourTurn(ask) => {
                let buttons = match ask.kind {
                    AskKind::Password => vec![button(Press::Skip, true), button(Press::Continue, true)],
                    _ => vec![button(Press::Dismiss, true), button(Press::Approve, true)],
                };
                (Kind::YourTurn, words::YOUR_TURN, ask.note(), ask.line.as_deref().map(one_line), buttons)
            }
            Phase::Done { text, .. } => (Kind::Done, words::DONE, text.clone(), None, Vec::new()),
            Phase::Stopped { .. } => (Kind::Stopped, words::STOPPED, words::STOPPED_NOTE.to_string(), None, Vec::new()),
            Phase::Failed { title, text } => (Kind::Failed, *title, text.clone(), None, Vec::new()),
            Phase::Setup { text } => (Kind::Setup, words::SETUP, text.clone(), None, Vec::new()),
        };
        let note = if self.esc_at.is_some() { words::ESC_AGAIN.to_string() } else { note };
        View {
            visible: self.visible,
            kind: if self.visible { kind } else { Kind::Minimised },
            busy: self.busy(),
            corner: self.corner,
            mode: self.mode,
            speed: self.speed,
            mark: if self.relaxed { words::RELAXED_MARK } else { "" },
            title: title.to_string(),
            note,
            detail,
            placeholder: match (self.mode, self.busy()) {
                (Mode::Voice, _) => words::LISTENING,
                (_, true) => words::ADD,
                _ => words::ASK_ME,
            },
            waiting: self.unsaid.len(),
            buttons,
            asking: match &self.phase {
                Phase::YourTurn(ask) => Some((ask.kind, self.asked)),
                _ => None,
            },
            pointer: self.pointer.clone(),
        }
    }
}
