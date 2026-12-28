//! One window, one person, one task at a time: the glue between [`crate::panel`], the loop on a worker thread, and
//! the world outside. Nothing here draws; a shell with a real window calls three things:
//!
//!   * [`Session::intent`] with what the person did (an [`Input`]) and when,
//!   * [`Session::poll`] to take in what the loop reported since, and to let time pass,
//!   * [`Session::deadline`] for when the next `poll` is due at the latest.
//!
//! Each returns the [`View`] to draw. The panel's effects are carried out here: a task is started on the worker
//! thread, an instruction is queued for it, the stop flag is raised, an answer is handed to the loop's `on_need`, the
//! hold flag is set.
//!
//! Time is one clock, [`Session::now`]: milliseconds since the session began. The loop's events are stamped with it on
//! the worker thread as they happen and reach the panel with that time, not with the time they were collected.
//!
//! A task works in the window that is in front when it is asked for: the front-most ordinary window on the screen
//! that is not the app's own. The app in it must have a policy of its own ([`policy::entry`]); in any other app the
//! task is not started. The settings ([`crate::settings`]) are read again for every task.
//!
//! The settings can relax this, for testing ([`policy::for_task`], `"limits": "relaxed"`): a task then starts in any
//! app and without the app's own limits. The window says so for as long as it holds (the panel's `mark`), and the
//! `start` event names the limits the task runs under.
//!
//! With `"voice_start": "early"` the shell hands on what [`crate::voice`] finds in words that are still being said, and
//! only while no task runs: [`Session::ready`] starts what a task needs, [`Session::early`] takes a step that can be
//! taken back, [`Session::ahead`] asks the model about words that wait for the person's yes. The worker keeps that
//! reply; the task that is started with the same words, in the same window, begins with it
//! ([`crate::agent_loop::Hooks::ahead`]), and any other task drops it.
//!
//! The set-up page is served from here as well: its "Model" form ([`crate::setup`], through [`Session::form`] and
//! [`Session::form_intent`]) and its lines about permissions ([`Session::setup`]). Whose the two permissions of the
//! desktop are depends on the Driver that is used ([`crate::driver::Kind`]): with the Driver inside the app they
//! are the app's own, and the system is asked about them; with any other Driver they are the Driver's, and it is.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::agent_loop::{execute, read_ahead, run_task_with, Ahead, Answer, Hooks, Need};
use crate::cli::{bundle_of, front};
use crate::early::{squeeze, Step};
use crate::driver::{driver_here, machine_ids, Driver, Found, Kind, Win};
use crate::engine::{self, Engine};
use crate::grammar::{self, Parsed};
use crate::instant;
use crate::json::{first_truthy, py_eq, Json};
use crate::keys::{account_of, kept_key, key_for, KeyStore, NoKey, NoKeys};
use crate::panel::{self, words, Effect, Input, Ms, Panel};
use crate::policy::{self, Limits, Policy};
use crate::settings::{self, Settings};
use crate::setup::{self, Fill, Form, FormView, Start};

/// While a task runs, the loop's events are collected at least this often.
pub const POLL_MS: Ms = 30;
/// A reply that was asked for ahead is used for this long, and so is an engine that was made ready.
pub const KEPT_FOR: Duration = Duration::from_secs(20);
/// How often a wait for the person's answer looks at the stop flag.
const ANSWER_POLL: Duration = Duration::from_millis(50);

/// The world a session lives in. Tests give their own.
pub struct Env {
    /// the settings file (`None`: there is no home folder to keep one in)
    pub settings: Option<PathBuf>,
    /// the Driver to start (`None`: it is looked for: `DESKSTEER_DRIVER_CMD`, else the one inside the app, else the
    /// installed one)
    pub driver: Option<Found>,
    /// the strings that never go to the model (`None`: this machine's serial number and hardware UUID, read once)
    pub hidden: Option<Vec<String>>,
    /// the process whose windows are the app's own
    pub own_pid: i64,
    /// the bundle id of a running app, by its process id ("" when it has none)
    pub bundle_of: Box<dyn Fn(i64) -> String + Send + Sync>,
    /// an environment variable of this process, by its name (`None`: it is not set)
    pub var: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
    /// where a key that is entered in the set-up page is kept
    pub keys: Box<dyn KeyStore>,
    /// what the system lets this process itself do: Accessibility, Screen Recording (`None` each: no telling).
    /// Asked only when the Driver is the one inside the app.
    pub may: Box<dyn Fn() -> Own + Send + Sync>,
}

/// Accessibility and Screen Recording, each allowed or not (`None`: not known).
pub type Own = (Option<bool>, Option<bool>);

impl Env {
    /// This machine, this process, the settings file in the home folder; no keychain, and no telling what the
    /// process itself is allowed (the window gives both).
    pub fn of_this_machine() -> Env {
        Env {
            settings: settings::default_path(),
            driver: None,
            hidden: None,
            own_pid: std::process::id() as i64,
            bundle_of: Box::new(bundle_of),
            var: Box::new(|name| std::env::var(name).ok()),
            keys: Box::new(NoKeys),
            may: Box::new(|| (None, None)),
        }
    }

    /// An environment variable that is set to something.
    fn set(&self, name: &str) -> Option<String> {
        (self.var)(name).filter(|value| !value.is_empty())
    }

    /// The Driver to start.
    fn found(&self) -> Result<Found, String> {
        self.driver.clone().map_or_else(|| driver_here(None), Ok)
    }

    /// The endpoint in effect: the settings', else the environment's, else the engine's default.
    fn endpoint(&self, settings: &Settings) -> String {
        settings.endpoint.clone().or_else(|| self.set("DESKSTEER_ENDPOINT")).unwrap_or_else(|| engine::DEFAULT_ENDPOINT.to_string())
    }

    /// The sentence for a key that could not be had.
    fn no_key(&self, why: NoKey) -> String {
        match why {
            NoKey::Settings(why) => words::bad_settings(&self.settings.as_deref().map(settings::shown).unwrap_or_default(), why),
            NoKey::Keychain(why) => words::key_not_read(&why),
        }
    }
}

/// What the window shows, and what it does to its text field.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub panel: panel::View,
    /// a change to the text field, to be made once: `Some("")` empties it
    pub draft: Option<String>,
}

impl std::ops::Deref for View {
    type Target = panel::View;

    fn deref(&self) -> &panel::View {
        &self.panel
    }
}

/// The window a task works in.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub app: String,
    pub bundle: String,
    pub pid: i64,
    pub window_id: i64,
}

/// A page of System Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Accessibility,
    ScreenRecording,
    InputMonitoring,
    Microphone,
    Speech,
}

impl Pane {
    /// The address that opens the page.
    pub fn url(self) -> &'static str {
        match self {
            Pane::Accessibility => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            Pane::ScreenRecording => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            Pane::InputMonitoring => "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
            Pane::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
            Pane::Speech => "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition",
        }
    }
}

/// One line of the set-up page.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupRow {
    pub name: &'static str,
    pub note: String,
    pub state: String,
    /// the page of System Settings its button opens (`None`: no button)
    pub pane: Option<Pane>,
    /// a second button, "Allow": it lets the system put its own question to the person. Only for a permission of
    /// the app's own that is not given yet.
    pub allow: bool,
    /// something is to be done here before everything works
    pub open: bool,
}

/// The front-most ordinary window on the screen that is not the app's own, from the Driver's list of normal windows:
/// `is_on_screen` is not false, it is larger than a palette, and its `z_index` is the largest (the Driver's larger
/// numbers are nearer the front; null means it cannot tell, and the order of the list says nothing). With one
/// candidate there is nothing to tell apart. `None`: there is no such window, or no telling which is in front.
pub fn pick_window(windows: &[Json], own_pid: i64) -> Option<&Json> {
    let wider = |w: &Json, key: &str, min: f64| w.get("bounds").and_then(|b| b.num_at(key)).is_some_and(|v| v > min);
    let usable = |w: &&Json| {
        py_eq(w.get("layer"), Some(&Json::Int(0)))
            && !py_eq(w.get("pid"), Some(&Json::Int(own_pid)))
            && w.get("is_on_screen") != Some(&Json::Bool(false))
            && wider(w, "width", 120.0)
            && wider(w, "height", 80.0)
    };
    let found: Vec<&Json> = windows.iter().filter(usable).collect();
    if found.len() == 1 {
        return Some(found[0]);
    }
    let z = |w: &&Json| match w.get("z_index") {
        Some(Json::Int(z)) => Some(*z),
        _ => None,
    };
    found.into_iter().filter(|w| z(w).is_some()).max_by_key(z)
}

/// The window that "switch to `name`" means: of the ordinary windows on the screen that belong to an app of this name,
/// the one that is nearest the front. Capitals and spaces do not count ("text edit" is TextEdit). The window list has
/// an app's name in the system's language; people also say the other one, which is the last part of the app's bundle id
/// ("calculator" of com.apple.calculator): `bundle_of` gives the id for a process.
pub fn window_of<'a>(windows: &'a [Json], own_pid: i64, name: &str, bundle_of: &dyn Fn(i64) -> String) -> Option<&'a Json> {
    let name = squeeze(name);
    let named = |w: &&Json| {
        let bundle = || w.get("pid").and_then(Json::as_i64).map(bundle_of).unwrap_or_default();
        !name.is_empty() && (w.str_at("app_name").is_some_and(|app| squeeze(app) == name) || bundle().rsplit('.').next().is_some_and(|last| squeeze(last) == name))
    };
    let of_app: Vec<Json> = windows.iter().filter(named).cloned().collect();
    let id = pick_window(&of_app, own_pid)?.get("window_id").cloned();
    windows.iter().find(|w| w.get("window_id") == id.as_ref())
}

/// What the app itself is allowed, as far as the shell knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowed {
    /// watching the mouse and the keys (`None`: not known)
    pub watching: Option<bool>,
    /// the microphone, for voice (`None`: the person has not been asked yet)
    pub microphone: Option<bool>,
    /// speech recognition, for voice (`None`: the person has not been asked yet)
    pub speech: Option<bool>,
}

/// The lines of the set-up page. `driver`: which Driver is used, and `there`: whether it was found.
/// `accessibility` and `screen_recording` are the two permissions of the desktop (`None` each: not known): with the
/// Driver inside the app they are the app's own, and the person can be asked for them; with any other Driver they
/// are the Driver's, as it reports them. `app`: what else the app itself is allowed.
pub fn setup_rows(driver: Kind, there: bool, accessibility: Option<bool>, screen_recording: Option<bool>, app: Allowed) -> Vec<SetupRow> {
    let watching = app.watching;
    let state = |granted: Option<bool>| match granted {
        Some(true) => words::ALLOWED,
        Some(false) => words::NOT_ALLOWED,
        None => words::NOT_KNOWN,
    };
    let row = |name, note: &str, granted: Option<bool>, pane| SetupRow { name, note: note.to_string(), state: state(granted).to_string(), pane: Some(pane), allow: false, open: granted != Some(true) };
    // the two permissions of the desktop: whose they are, and what can be done about them here
    let desktop = |name, pane, granted: Option<bool>, own_note: &str, drivers_note: &str| match (driver, there) {
        (Kind::Embedded, _) => SetupRow { allow: granted != Some(true), ..row(name, own_note, granted, pane) },
        (Kind::Standalone, false) => SetupRow { name, note: words::DRIVER_MISSING.to_string(), state: words::NOT_KNOWN.to_string(), pane: None, allow: false, open: true },
        _ => row(name, drivers_note, granted, pane),
    };
    // voice is the person's choice: nothing is open until they were asked and said no
    let voice = |name, pane, granted: Option<bool>| SetupRow {
        name,
        note: words::FOR_VOICE.to_string(),
        state: granted.map_or(words::NOT_ASKED, |yes| state(Some(yes))).to_string(),
        pane: Some(pane),
        allow: false,
        open: granted == Some(false),
    };
    let pause = if watching == Some(false) { format!("{} {}", words::INPUT_MONITORING_NOTE, words::PAUSE_OFF) } else { words::INPUT_MONITORING_NOTE.to_string() };
    vec![
        desktop(words::ACCESSIBILITY, Pane::Accessibility, accessibility, words::ACCESSIBILITY_OWN_NOTE, words::ACCESSIBILITY_NOTE),
        desktop(words::SCREEN_RECORDING, Pane::ScreenRecording, screen_recording, words::SCREEN_RECORDING_OWN_NOTE, words::SCREEN_RECORDING_NOTE),
        row(words::INPUT_MONITORING, &pause, watching, Pane::InputMonitoring),
        voice(words::MICROPHONE, Pane::Microphone, app.microphone),
        voice(words::SPEECH, Pane::Speech, app.speech),
    ]
}

/// What the Driver's answer to `check_permissions` says about a permission: the first yes or no under a name that
/// contains `word`, as a value or as the `granted` of an object. `None`: the answer has no such thing.
pub fn granted(answer: &Json, word: &str) -> Option<bool> {
    match answer {
        Json::Obj(pairs) => pairs.iter().find_map(|(key, value)| match value {
            Json::Bool(yes) if key.to_lowercase().contains(word) => Some(*yes),
            Json::Obj(_) if key.to_lowercase().contains(word) => match value.get("granted") {
                Some(Json::Bool(yes)) => Some(*yes),
                _ => granted(value, word),
            },
            _ => granted(value, word),
        }),
        Json::Arr(items) => items.iter().find_map(|item| granted(item, word)),
        _ => None,
    }
}

enum Job {
    Task { instruction: String, pace_ms: u64 },
    Permissions,
    /// the person began to speak: make ready what a task needs
    Ready,
    /// a step that can be taken back, while the person is still speaking
    Early { n: u64, step: Step },
    /// ask the model about words that wait for a yes, unless `number` is no longer the one that is wanted
    Ahead { number: u64, instruction: String },
    Quit,
}

struct Event {
    at: Ms,
    kind: String,
    data: Json,
}

/// What the window's thread and the worker thread both hold.
#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    hold: AtomicBool,
    /// instructions given during the task, until it takes them
    inbox: Mutex<VecDeque<String>>,
    /// the number of the words that wait for a yes: a reply to any others is not wanted any more
    ahead: AtomicU64,
}

/// Why a task was not started.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// the settings: something is to be set first, and the set-up page says it as well
    Settings,
    /// a permission of the app's own is missing: something is to be set first
    Permission,
    Other,
}

struct Refusal {
    text: String,
    why: Why,
}

/// The Driver the worker keeps, and what the process was allowed when it was started: a Driver inside the app does
/// not see a permission that is given later.
#[derive(Default)]
struct Desk {
    drv: Option<Driver>,
    may: Own,
    /// the engine that was made ready, and when
    engine: Option<(Engine, Instant)>,
    /// the first reply for a task that may be started
    ahead: Option<Asked>,
}

/// A first reply that was asked for ahead, and what it was asked about.
struct Asked {
    /// the number of the words, as [`Shared::ahead`] had it
    number: u64,
    instruction: String,
    at: Instant,
    limits: Limits,
    bundle: String,
    win: Win,
    reply: Ahead,
}

impl Desk {
    fn close(&mut self) {
        self.ahead = None; // it was read through this Driver
        if let Some(mut drv) = self.drv.take() {
            drv.close();
        }
    }
}

pub struct Session {
    panel: Panel,
    env: Arc<Env>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    /// for what reports back without being the worker: the test request of the set-up page
    reports: Sender<Event>,
    answers: Sender<Answer>,
    shared: Arc<Shared>,
    epoch: Instant,
    /// the latest time the panel was given: its time never runs backwards
    last: Ms,
    draft: Option<String>,
    /// the words the model was asked about ahead
    ahead: Option<String>,
    /// what became of early steps, until the shell takes it
    steps: Vec<(u64, bool)>,
    settings: Result<Settings, String>,
    /// what the last task that was asked for found wrong with the settings
    told: Option<String>,
    /// the "Model" form of the set-up page, and whether a key is kept for the address in it
    form: Form,
    stored: bool,
    target: Option<Target>,
    /// which Driver is used, and whether it was found
    driver: (Kind, bool),
    /// the two permissions of the desktop, Accessibility and Screen Recording: what the Driver said about its own,
    /// or with the Driver inside the app what the system said about the app's
    driver_may: Own,
    /// jobs given to the worker that have not reported back
    asked: usize,
    worker: Option<JoinHandle<()>>,
}

impl Session {
    /// Read the settings and start the worker thread. Nothing else is started: the Driver only with the first task.
    pub fn new(env: Env) -> Session {
        let (env, shared, epoch) = (Arc::new(env), Arc::new(Shared::default()), Instant::now());
        let (jobs, jobs_in) = channel();
        let (events_out, events) = channel();
        let (answers, answers_in) = channel();
        let worker = {
            let (env, shared) = (env.clone(), shared.clone());
            let events_out = events_out.clone();
            std::thread::spawn(move || work(&env, &jobs_in, &events_out, &answers_in, &shared, epoch))
        };
        let settings = settings::load(env.settings.as_deref());
        let mut panel = Panel::new();
        match &settings {
            Ok(settings) => {
                panel.step(0, Input::Speed(settings.speed));
                panel.step(0, Input::Limits { relaxed: settings.limits == Limits::Relaxed });
            }
            Err(what) => drop(panel.step(0, Input::Setup(Some(what.clone())))),
        }
        let driver = which_driver(&env);
        let mut session = Session {
            panel,
            env,
            jobs,
            events,
            reports: events_out,
            answers,
            shared,
            epoch,
            last: 0,
            draft: None,
            ahead: None,
            steps: Vec::new(),
            settings,
            told: None,
            form: Form::new(),
            stored: false,
            target: None,
            driver,
            driver_may: (None, None),
            asked: 0,
            worker: Some(worker),
        };
        session.open_form();
        session
    }

    /// The session's clock: the time to give with an intent or a poll.
    /// The moment the session's time is counted from: for whoever stamps what happens elsewhere with the same time.
    pub fn epoch(&self) -> Instant {
        self.epoch
    }

    pub fn now(&self) -> Ms {
        self.epoch.elapsed().as_millis() as Ms
    }

    /// The settings as they were last read, or what to set.
    pub fn settings(&self) -> &Result<Settings, String> {
        &self.settings
    }

    /// Read the settings file again (the person may have written it just now). The "Model" form begins again when
    /// what the file says changed; else it keeps what the person is typing.
    pub fn reload(&mut self, at: Ms) -> View {
        let before = self.settings.clone();
        self.read_settings(at);
        if self.settings != before {
            self.open_form();
        }
        self.look_for_key();
        self.out()
    }

    /// The language voice listens for, chosen in the small window's menu: it is written to the settings file
    /// (nothing else in the file changes) and the file is read again. `Err`: a sentence that says why it was not
    /// written; the file is as it was.
    pub fn set_voice_language(&mut self, at: Ms, language: &str) -> Result<View, String> {
        settings::save_voice_language(self.env.settings.as_deref(), language)?;
        Ok(self.reload(at))
    }

    /// Whether voice begins while the person speaks, chosen in the small window's menu: like the language.
    pub fn set_voice_early(&mut self, at: Ms, early: bool) -> Result<View, String> {
        settings::save_voice_early(self.env.settings.as_deref(), early)?;
        Ok(self.reload(at))
    }

    /// The person began to say something that may be a task: the Driver is started and the endpoint is reached now.
    /// Nothing is read and nothing is sent. What is in the way is said when a task is asked for, not here.
    pub fn ready(&mut self) {
        if !self.panel.busy() {
            let _ = self.jobs.send(Job::Ready);
        }
    }

    /// Take a step that can be taken back, while the person is still speaking. What became of it comes with a later
    /// `poll`: [`Session::steps`].
    pub fn early(&mut self, n: u64, step: Step) {
        if !self.panel.busy() && self.jobs.send(Job::Early { n, step }).is_ok() {
            self.asked += 1;
        } else {
            self.steps.push((n, false));
        }
    }

    /// The early steps that have reported back since this was last called: the number, and whether it was taken.
    pub fn steps(&mut self) -> Vec<(u64, bool)> {
        std::mem::take(&mut self.steps)
    }

    /// These words wait for the person's yes (`None`: they were dropped): the window in front is read and the model is
    /// asked about them. What it says is kept for the task that is started with these words; nothing is carried out.
    pub fn ahead(&mut self, instruction: Option<String>) {
        let instruction = instruction.map(|text| text.trim().to_string()).filter(|text| !text.is_empty() && !self.panel.busy());
        let number = self.shared.ahead.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(instruction) = &instruction {
            let _ = self.jobs.send(Job::Ahead { number, instruction: instruction.clone() });
        }
        self.ahead = instruction;
    }

    fn read_settings(&mut self, at: Ms) {
        self.settings = settings::load(self.env.settings.as_deref());
        self.told = None;
        let told = self.settings.as_ref().err().cloned();
        self.step(at, Input::Setup(told));
        // the mark in the window follows the file: a file that cannot be used relaxes nothing
        let relaxed = self.settings.as_ref().is_ok_and(|settings| settings.limits == Limits::Relaxed);
        self.step(at, Input::Limits { relaxed });
    }

    /// Which Driver is used, as it was last looked for.
    pub fn driver(&self) -> Kind {
        self.driver.0
    }

    /// Begin the "Model" form again from what is set: the settings as they were last read, the environment, the
    /// keychain. For when the set-up page opens, and when everything is looked at again.
    pub fn open_form(&mut self) {
        let there = self.env.settings.as_deref().is_some_and(Path::exists);
        let file = match &self.settings {
            Ok(settings) => Ok(Some(settings.clone())),
            Err(why) if there => Err(why.clone()),
            Err(_) => Ok(None),
        };
        let set = |name: &str| self.env.set(name);
        let start = Start { file, endpoint: set("DESKSTEER_ENDPOINT"), model: set("DESKSTEER_MODEL"), key: set("DESKSTEER_API_KEY").is_some(), told: self.told.clone() };
        self.form.step(setup::Input::Open(start));
        self.look_for_key();
    }

    /// Whether a key is kept for the address in the form. Asking reads no key.
    fn look_for_key(&mut self) {
        self.stored = self.env.keys.has(&account_of(self.form.endpoint()));
    }

    /// What the "Model" form shows, besides what is typed into its fields.
    pub fn form(&self) -> FormView {
        self.form.view(self.stored)
    }

    /// A change to the form's fields, to be made once.
    pub fn form_fill(&mut self) -> Option<Fill> {
        self.form.take_fill()
    }

    /// What the person did in the "Model" form, at `at`. Saving is done here and now: the settings file, the
    /// keychain, and then the settings are read again and the permissions looked at again. The test request goes
    /// out on a thread of its own, and its answer comes with a later `poll`.
    pub fn form_intent(&mut self, at: Ms, input: setup::Input) -> View {
        let mut inputs = VecDeque::from([input]);
        while let Some(input) = inputs.pop_front() {
            for effect in self.form.step(input) {
                match effect {
                    setup::Effect::Save { endpoint, model, limits, key } => inputs.push_back(setup::Input::Saved(self.save(at, &endpoint, &model, limits, key))),
                    setup::Effect::Forget { endpoint } => {
                        let forgot = self.env.keys.forget(&account_of(&endpoint)).map_err(|why| words::key_not_forgotten(&why));
                        inputs.push_back(setup::Input::Forgot(forgot));
                    }
                    setup::Effect::Test { test, endpoint, model, key } => self.test(test, endpoint, model, key),
                }
            }
        }
        self.look_for_key();
        self.out()
    }

    /// Write the address, the model name and the limits to the settings file, then keep the key, if one was typed.
    /// -> a key was kept.
    fn save(&mut self, at: Ms, endpoint: &str, model: &str, limits: Limits, key: Option<String>) -> Result<bool, String> {
        settings::save(self.env.settings.as_deref(), endpoint, model, limits)?;
        self.read_settings(at);
        self.check_permissions();
        match key {
            Some(key) => self.env.keys.set(&account_of(endpoint), &key).map(|()| true).map_err(|why| words::key_not_saved(&why)),
            None => Ok(false),
        }
    }

    /// Send the test request on a thread of its own. `key`: the one that was typed; without one, the key a task
    /// would be sent with is looked for on that thread (the keychain may put a question to the person).
    fn test(&mut self, test: u64, endpoint: String, model: String, key: Option<String>) {
        let (env, reports, epoch) = (self.env.clone(), self.reports.clone(), self.epoch);
        let settings = self.settings.clone().ok();
        self.asked += 1;
        std::thread::spawn(move || {
            let environment = env.set("DESKSTEER_API_KEY");
            let key = match (key, &settings) {
                (Some(key), _) => Ok(Some(key)),
                (None, Some(settings)) => key_for(settings, environment.as_deref(), &endpoint, &*env.keys),
                (None, None) => kept_key(environment.as_deref(), &endpoint, &*env.keys),
            };
            let result = key.map_err(|why| env.no_key(why)).and_then(|key| engine::probe(&endpoint, &model, key.as_deref()));
            let said = result.as_ref().err().map_or(Json::Null, |why| Json::from(why.as_str()));
            let data = Json::obj([("test", Json::Int(test as i64)), ("ok", Json::Bool(result.is_ok())), ("said", said)]);
            let _ = reports.send(Event { at: epoch.elapsed().as_millis() as Ms, kind: "tested".to_string(), data });
        });
    }

    /// The window the task works in, once it has been chosen.
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// The shell tells the person's input from the Driver's and from input to its own windows (`true`), or it cannot
    /// (`false`): then activity right after one of the loop's own actions is taken for that action's echo.
    pub fn tells_input_apart(&mut self, yes: bool) {
        self.panel.own_action_ms = if yes { 0 } else { panel::OWN_ACTION_MS };
    }

    /// Look at the two permissions of the desktop again, without holding up the window. With the Driver inside the
    /// app they are the app's own: the system says at once, and no Driver is started. With any other Driver, the
    /// Driver is asked on the worker thread (which starts it), and its answer comes with a later `poll`; one that
    /// was not found is not asked.
    pub fn check_permissions(&mut self) {
        self.driver = which_driver(&self.env);
        match self.driver {
            (Kind::Embedded, _) => self.driver_may = (self.env.may)(),
            (_, false) => self.driver_may = (None, None),
            _ => {
                if self.jobs.send(Job::Permissions).is_ok() {
                    self.asked += 1;
                }
            }
        }
    }

    /// The lines of the set-up page. `app`: what the shell knows the app is allowed.
    pub fn setup(&self, app: Allowed) -> Vec<SetupRow> {
        setup_rows(self.driver.0, self.driver.1, self.driver_may.0, self.driver_may.1, app)
    }

    /// What the person did, at `at`. It meets the window as it was last drawn: the loop's events that have not been
    /// collected yet are not taken in first, so a press can never answer a question the person has not seen.
    pub fn intent(&mut self, at: Ms, input: Input) -> View {
        self.step(at, input);
        self.out()
    }

    /// Take in what the loop reported since the last call, each with its own time, then let time pass up to `at`.
    pub fn poll(&mut self, at: Ms) -> View {
        while let Ok(event) = self.events.try_recv() {
            let text = |key: &str| event.data.str_at(key).unwrap_or("").to_string();
            match event.kind.as_str() {
                "start" => {
                    let number = |key: &str| event.data.get(key).and_then(Json::as_i64).unwrap_or(0);
                    self.target = Some(Target { app: text("app"), bundle: text("bundle"), pid: number("pid"), window_id: number("window_id") });
                    // the limits this task runs under, as the settings file had them when it started: the window
                    // says so even when the file was changed since it was last read here
                    self.step(event.at, Input::Limits { relaxed: event.data.str_at("limits") == Some(Limits::Relaxed.name()) });
                }
                "permissions" => {
                    self.asked = self.asked.saturating_sub(1);
                    let may = |key: &str| match event.data.get(key) {
                        Some(Json::Bool(yes)) => Some(*yes),
                        _ => None,
                    };
                    self.driver_may = (may("accessibility"), may("screen_recording"));
                }
                "early" => {
                    self.asked = self.asked.saturating_sub(1);
                    let n = event.data.get("n").and_then(Json::as_i64).unwrap_or(0) as u64;
                    self.steps.push((n, event.data.get("ok") == Some(&Json::Bool(true))));
                }
                "tested" => {
                    self.asked = self.asked.saturating_sub(1);
                    let result = if event.data.get("ok") == Some(&Json::Bool(true)) { Ok(()) } else { Err(text("said")) };
                    let test = event.data.get("test").and_then(Json::as_i64).unwrap_or(0) as u64;
                    self.form.step(setup::Input::Tested { test, result });
                }
                "not_started" => {
                    let yes = |key: &str| event.data.get(key) == Some(&Json::Bool(true));
                    if yes("settings") {
                        // the set-up page says it as well, the next time it opens
                        self.told = Some(text("text"));
                    }
                    self.step(event.at, Input::NotStarted { text: text("text"), instruction: text("instruction"), setup: yes("setup") });
                }
                kind => {
                    if kind == "end" {
                        // what the task never took is the panel's to hand back
                        self.shared.inbox.lock().unwrap().clear();
                    }
                    if let Some(input) = Input::from_event(kind, &event.data) {
                        self.step(event.at, input);
                    }
                }
            }
        }
        self.step(at, Input::Tick);
        self.out()
    }

    /// When the next `poll` is due at the latest (`None`: nothing happens until the person does something).
    pub fn deadline(&self) -> Option<Ms> {
        let collect = (self.panel.busy() || self.asked > 0).then_some(self.last + POLL_MS);
        [self.panel.deadline(), collect].into_iter().flatten().min()
    }

    /// The window as it is, without anything happening.
    pub fn view(&self) -> panel::View {
        self.panel.view()
    }

    fn out(&mut self) -> View {
        View { panel: self.panel.view(), draft: self.draft.take() }
    }

    fn step(&mut self, at: Ms, input: Input) {
        self.last = self.last.max(at);
        for effect in self.panel.step(self.last, input) {
            match effect {
                Effect::StartTask(instruction) => self.start(instruction),
                Effect::Say(text) => self.shared.inbox.lock().unwrap().push_back(text),
                Effect::RaiseStop => self.shared.stop.store(true, Ordering::SeqCst),
                Effect::Answer(answer) => drop(self.answers.send(answer)),
                Effect::Hold(on) => self.shared.hold.store(on, Ordering::SeqCst),
                Effect::ClearDraft => self.draft = Some(String::new()),
                Effect::Draft(text) => self.draft = Some(text),
                // the view carries the pointer
                Effect::ShowPointer { .. } | Effect::HidePointer => {}
            }
        }
    }

    fn start(&mut self, instruction: String) {
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.inbox.lock().unwrap().clear();
        self.target = None;
        if self.ahead.take().is_some_and(|words| words != instruction.trim()) {
            self.shared.ahead.fetch_add(1, Ordering::SeqCst); // the task is another one: that reply is not wanted
        }
        let _ = self.jobs.send(Job::Task { instruction, pace_ms: self.panel.pace_ms() });
    }
}

impl Drop for Session {
    /// Stop the task, let the worker close the Driver, and wait for it.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.ahead.fetch_add(1, Ordering::SeqCst);
        let _ = self.jobs.send(Job::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Which Driver is used, and whether it was found. A command that cannot be read counts as a named one: the start
/// says what is wrong with it.
fn which_driver(env: &Env) -> (Kind, bool) {
    env.found().map_or((Kind::Custom, true), |found| (found.kind, found.there))
}

/// The worker thread: one job after the other. It owns the Driver, which is started with the first job that needs
/// it and kept for the next.
fn work(env: &Env, jobs: &Receiver<Job>, events: &Sender<Event>, answers: &Receiver<Answer>, shared: &Shared, epoch: Instant) {
    let mut emit = |kind: &str, data: &Json| {
        let _ = events.send(Event { at: epoch.elapsed().as_millis() as Ms, kind: kind.to_string(), data: data.clone() });
    };
    let mut desk = Desk::default();
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Quit => break,
            Job::Permissions => {
                let answer = driver(env, &mut desk).ok().and_then(|d| d.call("check_permissions", Json::empty()).ok()).map(|(answer, _, _)| answer).unwrap_or(Json::Null);
                let may = |word: &str| granted(&answer, word).map_or(Json::Null, Json::Bool);
                emit("permissions", &Json::obj([("accessibility", may("accessib")), ("screen_recording", may("screen"))]));
            }
            Job::Ready => {
                // whatever is in the way here is found again, and said, when a task is asked for
                if let Ok(settings) = settings::load(env.settings.as_deref()) {
                    let engine = engine(env, &mut desk, &settings);
                    desk.engine = engine.ok().map(|eng| (eng, Instant::now()));
                    let _ = own_permissions(env, &mut desk).map(|()| driver(env, &mut desk).is_ok());
                }
            }
            Job::Early { n, step } => {
                desk.ahead = None; // the window is about to be another one, or to look different
                let ok = early(env, &mut desk, &step).unwrap_or(false);
                emit("early", &Json::obj([("n", Json::Int(n as i64)), ("ok", Json::Bool(ok))]));
            }
            Job::Ahead { number, instruction } => {
                let wanted = || shared.ahead.load(Ordering::SeqCst) == number;
                desk.ahead = if wanted() { ahead(env, &mut desk, number, &instruction, &wanted) } else { None };
            }
            Job::Task { instruction, pace_ms } => {
                if let Err(no) = task(env, &mut desk, &instruction, pace_ms, shared, answers, &mut emit) {
                    let (setup, settings) = (no.why != Why::Other, no.why == Why::Settings);
                    emit("not_started", &Json::obj([("text", Json::from(no.text)), ("instruction", Json::from(instruction)), ("setup", Json::Bool(setup)), ("settings", Json::Bool(settings))]));
                }
            }
        }
    }
    desk.close();
}

/// The Driver, started if it is not running.
fn driver<'a>(env: &Env, desk: &'a mut Desk) -> Result<&'a mut Driver, String> {
    if desk.drv.is_none() {
        let found = env.found()?;
        desk.may = if found.kind == Kind::Embedded { (env.may)() } else { (None, None) };
        desk.drv = Some(Driver::start(&found, env.hidden.clone().unwrap_or_else(machine_ids))?);
    }
    Ok(desk.drv.as_mut().expect("just started"))
}

/// With the Driver inside the app, the two permissions of the desktop are the app's own: a task is not started
/// without them, and a Driver that was started before one of them changed is let go, because it would not see the
/// change. With any other Driver there is nothing to do here.
fn own_permissions(env: &Env, desk: &mut Desk) -> Result<(), Refusal> {
    if env.found().map(|found| found.kind) != Ok(Kind::Embedded) {
        return Ok(());
    }
    let may = (env.may)();
    for (granted, name) in [(may.0, words::ACCESSIBILITY), (may.1, words::SCREEN_RECORDING)] {
        if granted == Some(false) {
            return Err(Refusal { text: words::not_allowed_yet(name), why: Why::Permission });
        }
    }
    if desk.drv.is_some() && desk.may != may {
        desk.close();
    }
    Ok(())
}

fn plain(text: &str) -> Refusal {
    Refusal { text: text.to_string(), why: Why::Other }
}

/// The engine the settings name: the one that was made ready a moment ago, else a new one.
fn engine(env: &Env, desk: &mut Desk, settings: &Settings) -> Result<Engine, Refusal> {
    let setup = |text: String| Refusal { text, why: Why::Settings };
    let file = env.settings.as_deref().map(settings::shown).unwrap_or_default();
    let model = settings.model.clone().or_else(|| env.set("DESKSTEER_MODEL")).ok_or_else(|| setup(words::no_settings(&file)))?;
    let endpoint = env.endpoint(settings);
    let key = key_for(settings, env.set("DESKSTEER_API_KEY").as_deref(), &endpoint, &*env.keys).map_err(|why| setup(env.no_key(why)))?;
    let key = key.as_deref().unwrap_or("");
    if let Some((eng, _)) = desk.engine.take().filter(|(eng, at)| at.elapsed() < KEPT_FOR && eng.is_for(&endpoint, &model, key)) {
        return Ok(eng);
    }
    desk.ahead = None; // that reply came from another engine, or too long ago
    engine::extra_body().and_then(|extra| Engine::connect(&endpoint, &model, key, extra)).map_err(|why| plain(&words::no_engine(&why)))
}

/// The window a task would work in now, and what may be done in it.
struct Aim {
    win: Win,
    policy: Policy,
    app: String,
    bundle: String,
}

/// The windows on the screen, from a Driver that is started if it is not running, and the strings to hide.
fn windows(env: &Env, desk: &mut Desk) -> Result<(Vec<Json>, Vec<String>), Refusal> {
    own_permissions(env, desk)?;
    match driver(env, desk).and_then(|d| Ok((d.windows()?, d.hidden.clone()))) {
        Ok(found) => Ok(found),
        Err(_) => {
            desk.drv = None;
            Err(no_driver(env))
        }
    }
}

fn no_driver(env: &Env) -> Refusal {
    plain(if env.found().map(|found| found.kind) == Ok(Kind::Embedded) { words::NO_OWN_DRIVER } else { words::NO_DRIVER })
}

/// What a task may do in this window, by the limits the settings name.
fn aim(env: &Env, settings: &Settings, target: &Json, hidden: &[String]) -> Result<Aim, Refusal> {
    let app = first_truthy(&[target.get("app_name")]).map(Json::py_str).unwrap_or_default();
    let pid = target.get("pid").and_then(Json::as_i64).unwrap_or(0);
    let bundle = (env.bundle_of)(pid);
    // which apps, and whether a click or a key that may send, delete or pay is the person's to allow: by the
    // limits the settings name, as they stand in the file at this moment
    let policy = policy::for_task(&bundle, settings.limits).map_err(|_| plain(&words::cannot_work_in(&app)))?;
    let win = Win::new(target, hidden).map_err(|_| plain(words::NO_WINDOW))?;
    Ok(Aim { win, policy, app, bundle })
}

/// Take a step that can be taken back, in an app a task may work in. -> it was taken.
fn early(env: &Env, desk: &mut Desk, step: &Step) -> Result<bool, Refusal> {
    let settings = settings::load(env.settings.as_deref()).map_err(|text| Refusal { text, why: Why::Settings })?;
    let (windows, hidden) = windows(env, desk)?;
    let target = match step {
        Step::Scroll(_) => pick_window(&windows, env.own_pid),
        Step::Switch(name) => window_of(&windows, env.own_pid, name, &*env.bundle_of),
    };
    let Aim { mut win, policy, .. } = aim(env, &settings, target.ok_or_else(|| plain(words::NO_WINDOW))?, &hidden)?;
    let d = desk.drv.as_mut().expect("started above");
    let done = match step {
        Step::Scroll(line) => match grammar::parse(line) {
            Some(Parsed::Command(c)) if c.kind == grammar::Kind::Scroll => win.observe(d, true).and_then(|(_, w, h, _)| {
                let (w, h) = (w.as_f64().unwrap_or(0.0), h.as_f64().unwrap_or(0.0));
                execute(d, &win, &policy, &c, w, h, None).map(|(why, _)| why.is_empty())
            }),
            _ => Ok(false),
        },
        Step::Switch(_) => front(d, win).map(|_| true),
    };
    Ok(done.unwrap_or(false))
}

/// Ask the model about words that wait for a yes, in the window that is in front. `None`: there is nothing to keep;
/// what was in the way is found again, and said, when the task is asked for.
fn ahead(env: &Env, desk: &mut Desk, number: u64, instruction: &str, wanted: &dyn Fn() -> bool) -> Option<Asked> {
    let settings = settings::load(env.settings.as_deref()).ok()?;
    let mut eng = engine(env, desk, &settings).ok()?;
    let (windows, hidden) = windows(env, desk).ok()?;
    let Aim { mut win, policy, bundle, .. } = aim(env, &settings, pick_window(&windows, env.own_pid)?, &hidden).ok()?;
    // a request that says exactly one command needs no reply
    let needs = instant::line(instruction, &policy).is_none() && !asks_short(env);
    let reply = needs.then(|| read_ahead(&mut eng, desk.drv.as_mut()?, &mut win, instruction, wanted)).flatten();
    desk.engine = Some((eng, Instant::now()));
    Some(Asked { number, instruction: instruction.to_string(), at: Instant::now(), limits: settings.limits, bundle, win, reply: reply? })
}

fn asks_short(env: &Env) -> bool {
    env.set("DESKSTEER_SHORT").as_deref() == Some("1")
}

/// One task from its instruction to its "end" event. `Err`: it was not started, and nothing was sent to the desktop.
fn task(env: &Env, desk: &mut Desk, instruction: &str, pace_ms: u64, shared: &Shared, answers: &Receiver<Answer>, emit: &mut dyn FnMut(&str, &Json)) -> Result<(), Refusal> {
    // the settings first: an endpoint that is down is reported before anything touches the desktop
    let settings = settings::load(env.settings.as_deref()).map_err(|text| Refusal { text, why: Why::Settings })?;
    let mut eng = engine(env, desk, &settings)?;
    let (windows, hidden) = windows(env, desk)?;
    let target = pick_window(&windows, env.own_pid).ok_or_else(|| plain(words::NO_WINDOW))?;
    let Aim { mut win, policy, app, bundle } = aim(env, &settings, target, &hidden)?;
    // the first reply, when it was asked for with these words, in this window, under these limits
    let kept = desk.ahead.take().filter(|a| {
        a.number == shared.ahead.load(Ordering::SeqCst) && a.instruction == instruction.trim() && a.at.elapsed() < KEPT_FOR && a.limits == settings.limits && a.bundle == bundle && py_eq(Some(&a.win.wid), Some(&win.wid)) && py_eq(Some(&a.win.pid), Some(&win.pid))
    });
    let ahead = kept.map(|a| {
        win = a.win;
        a.reply
    });
    let d = desk.drv.as_mut().expect("started above");
    let Ok(mut win) = front(d, win) else {
        desk.drv = None;
        return Err(no_driver(env));
    };
    let limits = Json::from(settings.limits.name());
    emit("start", &Json::obj([("app", Json::from(app)), ("bundle", Json::from(bundle)), ("pid", win.pid.clone()), ("window_id", win.wid.clone()), ("limits", limits)]));

    let should_stop = || shared.stop.load(Ordering::SeqCst);
    let hold = || shared.hold.load(Ordering::SeqCst);
    let mut inbox = || shared.inbox.lock().unwrap().pop_front();
    let mut on_event = |kind: &str, data: &Json| {
        if kind == "need" {
            // an answer that is still lying about was for an earlier question
            while answers.try_recv().is_ok() {}
        }
        emit(kind, data);
    };
    let mut on_need = |_: &Need| loop {
        match answers.recv_timeout(ANSWER_POLL) {
            Ok(answer) => break answer,
            Err(RecvTimeoutError::Timeout) if !should_stop() => {}
            Err(_) => break Answer::Stop, // stopped, or the window is gone
        }
    };
    // a request that says exactly one command is not sent to the model: the loop gets the command itself
    let instant = instant::line(instruction, &policy);
    let hooks = Hooks { hold: Some(&hold), inbox: Some(&mut inbox), pace_ms, instant, ahead, short: asks_short(env) };
    if let Err(why) = run_task_with(&mut eng, d, &mut win, &policy, instruction, None, &mut on_event, &should_stop, Some(&mut on_need), hooks) {
        // the conversation with the Driver broke: the next task starts a new one
        emit("end", &Json::obj([("stop", Json::from(format!("error: {why}")))]));
        desk.close();
    }
    Ok(())
}
