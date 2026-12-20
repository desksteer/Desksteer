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

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::agent_loop::{run_task_with, Answer, Hooks, Need};
use crate::cli::{bundle_of, front};
use crate::driver::{Driver, Win};
use crate::engine::Engine;
use crate::json::{first_truthy, py_eq, Json};
use crate::panel::{self, words, Effect, Input, Ms, Panel};
use crate::policy::{self, Policy};
use crate::settings::{self, Settings};

/// While a task runs, the loop's events are collected at least this often.
pub const POLL_MS: Ms = 30;
/// How often a wait for the person's answer looks at the stop flag.
const ANSWER_POLL: Duration = Duration::from_millis(50);

/// The world a session lives in. Tests give their own.
pub struct Env {
    /// the settings file (`None`: there is no home folder to keep one in)
    pub settings: Option<PathBuf>,
    /// the command that starts the Driver (`None`: `DESKSTEER_DRIVER_CMD`, else the installed app)
    pub driver_cmd: Option<String>,
    /// the strings that never go to the model (`None`: this machine's serial number and hardware UUID, read once)
    pub hidden: Option<Vec<String>>,
    /// the process whose windows are the app's own
    pub own_pid: i64,
    /// the bundle id of a running app, by its process id ("" when it has none)
    pub bundle_of: Box<dyn Fn(i64) -> String + Send + Sync>,
}

impl Env {
    /// This machine, this process, the settings file in the home folder.
    pub fn of_this_machine() -> Env {
        Env { settings: settings::default_path(), driver_cmd: None, hidden: None, own_pid: std::process::id() as i64, bundle_of: Box::new(bundle_of) }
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

/// The lines of the set-up page. `settings`: what is wrong with the settings file, if anything; `accessibility` and
/// `screen_recording`: what the Driver says about its own permissions (`None` each: not known); `app`: what the app
/// itself is allowed.
pub fn setup_rows(settings_file: &str, settings: Option<&str>, accessibility: Option<bool>, screen_recording: Option<bool>, app: Allowed) -> Vec<SetupRow> {
    let watching = app.watching;
    let state = |granted: Option<bool>| match granted {
        Some(true) => words::ALLOWED,
        Some(false) => words::NOT_ALLOWED,
        None => words::NOT_KNOWN,
    };
    let row = |name, note: &str, granted: Option<bool>, pane| SetupRow { name, note: note.to_string(), state: state(granted).to_string(), pane: Some(pane), open: granted != Some(true) };
    // voice is the person's choice: nothing is open until they were asked and said no
    let voice = |name, pane, granted: Option<bool>| SetupRow {
        name,
        note: words::FOR_VOICE.to_string(),
        state: granted.map_or(words::NOT_ASKED, |yes| state(Some(yes))).to_string(),
        pane: Some(pane),
        open: granted == Some(false),
    };
    let pause = if watching == Some(false) { format!("{} {}", words::INPUT_MONITORING_NOTE, words::PAUSE_OFF) } else { words::INPUT_MONITORING_NOTE.to_string() };
    vec![
        SetupRow { name: words::SETTINGS_FILE, note: settings.map_or_else(|| settings_file.to_string(), str::to_string), state: if settings.is_none() { words::SETTINGS_FINE } else { "" }.to_string(), pane: None, open: settings.is_some() },
        row(words::ACCESSIBILITY, words::ACCESSIBILITY_NOTE, accessibility, Pane::Accessibility),
        row(words::SCREEN_RECORDING, words::SCREEN_RECORDING_NOTE, screen_recording, Pane::ScreenRecording),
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
}

/// Why a task was not started; `setup`: something is to be set first.
struct Refusal {
    text: String,
    setup: bool,
}

pub struct Session {
    panel: Panel,
    env: Arc<Env>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    answers: Sender<Answer>,
    shared: Arc<Shared>,
    epoch: Instant,
    /// the latest time the panel was given: its time never runs backwards
    last: Ms,
    draft: Option<String>,
    settings: Result<Settings, String>,
    target: Option<Target>,
    /// what the Driver said about its permissions: Accessibility, Screen Recording
    driver_may: (Option<bool>, Option<bool>),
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
            std::thread::spawn(move || work(&env, &jobs_in, &events_out, &answers_in, &shared, epoch))
        };
        let settings = settings::load(env.settings.as_deref());
        let mut panel = Panel::new();
        match &settings {
            Ok(settings) => drop(panel.step(0, Input::Speed(settings.speed))),
            Err(what) => drop(panel.step(0, Input::Setup(Some(what.clone())))),
        }
        Session { panel, env, jobs, events, answers, shared, epoch, last: 0, draft: None, settings, target: None, driver_may: (None, None), asked: 0, worker: Some(worker) }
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

    /// Read the settings file again (the person may have written it just now).
    pub fn reload(&mut self, at: Ms) -> View {
        self.settings = settings::load(self.env.settings.as_deref());
        let told = self.settings.as_ref().err().cloned();
        self.step(at, Input::Setup(told));
        self.out()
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

    /// Ask the Driver what it is allowed to do. The answer comes with a later `poll`; it starts the Driver.
    pub fn check_permissions(&mut self) {
        if self.jobs.send(Job::Permissions).is_ok() {
            self.asked += 1;
        }
    }

    /// The lines of the set-up page. `app`: what the shell knows the app is allowed.
    pub fn setup(&self, app: Allowed) -> Vec<SetupRow> {
        let file = self.env.settings.as_deref().map(settings::shown).unwrap_or_default();
        setup_rows(&file, self.settings.as_ref().err().map(String::as_str), self.driver_may.0, self.driver_may.1, app)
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
                }
                "permissions" => {
                    self.asked = self.asked.saturating_sub(1);
                    let may = |key: &str| match event.data.get(key) {
                        Some(Json::Bool(yes)) => Some(*yes),
                        _ => None,
                    };
                    self.driver_may = (may("accessibility"), may("screen_recording"));
                }
                "not_started" => {
                    let setup = event.data.get("setup") == Some(&Json::Bool(true));
                    if setup {
                        self.settings = Err(text("text"));
                    }
                    self.step(event.at, Input::NotStarted { text: text("text"), instruction: text("instruction"), setup });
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
        let _ = self.jobs.send(Job::Task { instruction, pace_ms: self.panel.pace_ms() });
    }
}

impl Drop for Session {
    /// Stop the task, let the worker close the Driver, and wait for it.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.jobs.send(Job::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The worker thread: one job after the other. It owns the Driver, which is started with the first job that needs
/// it and kept for the next.
fn work(env: &Env, jobs: &Receiver<Job>, events: &Sender<Event>, answers: &Receiver<Answer>, shared: &Shared, epoch: Instant) {
    let mut emit = |kind: &str, data: &Json| {
        let _ = events.send(Event { at: epoch.elapsed().as_millis() as Ms, kind: kind.to_string(), data: data.clone() });
    };
    let mut drv: Option<Driver> = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Quit => break,
            Job::Permissions => {
                let answer = driver(env, &mut drv).ok().and_then(|d| d.call("check_permissions", Json::empty()).ok()).map(|(answer, _, _)| answer).unwrap_or(Json::Null);
                let may = |word: &str| granted(&answer, word).map_or(Json::Null, Json::Bool);
                emit("permissions", &Json::obj([("accessibility", may("accessib")), ("screen_recording", may("screen"))]));
            }
            Job::Task { instruction, pace_ms } => {
                if let Err(no) = task(env, &mut drv, &instruction, pace_ms, shared, answers, &mut emit) {
                    emit("not_started", &Json::obj([("text", Json::from(no.text)), ("instruction", Json::from(instruction)), ("setup", Json::Bool(no.setup))]));
                }
            }
        }
    }
    if let Some(mut drv) = drv {
        drv.close();
    }
}

/// The Driver, started if it is not running.
fn driver<'a>(env: &Env, drv: &'a mut Option<Driver>) -> Result<&'a mut Driver, String> {
    if drv.is_none() {
        *drv = Some(match &env.hidden {
            Some(hidden) => Driver::with_hidden(env.driver_cmd.as_deref(), hidden.clone())?,
            None => Driver::new(env.driver_cmd.as_deref())?,
        });
    }
    Ok(drv.as_mut().expect("just started"))
}

/// One task from its instruction to its "end" event. `Err`: it was not started, and nothing was sent to the desktop.
fn task(env: &Env, drv: &mut Option<Driver>, instruction: &str, pace_ms: u64, shared: &Shared, answers: &Receiver<Answer>, emit: &mut dyn FnMut(&str, &Json)) -> Result<(), Refusal> {
    let setup = |text: String| Refusal { text, setup: true };
    let plain = |text: &str| Refusal { text: text.to_string(), setup: false };
    let file = env.settings.as_deref().map(settings::shown).unwrap_or_default();
    // the settings first: an endpoint that is down is reported before anything touches the desktop
    let settings = settings::load(env.settings.as_deref()).map_err(setup)?;
    if settings.model.is_none() && std::env::var("DESKSTEER_MODEL").map_or(true, |m| m.is_empty()) {
        return Err(setup(words::no_settings(&file)));
    }
    let key = settings.api_key().map_err(|why| setup(words::bad_settings(&file, why)))?;
    let mut eng = Engine::new(settings.endpoint.as_deref(), settings.model.as_deref(), key.as_deref()).map_err(|why| plain(&words::no_engine(&why)))?;

    let started = driver(env, drv).and_then(|d| Ok((d.windows()?, d.hidden.clone())));
    let Ok((windows, hidden)) = started else {
        *drv = None;
        return Err(plain(words::NO_DRIVER));
    };
    let target = pick_window(&windows, env.own_pid).ok_or_else(|| plain(words::NO_WINDOW))?;
    let app = first_truthy(&[target.get("app_name")]).map(Json::py_str).unwrap_or_default();
    let pid = target.get("pid").and_then(Json::as_i64).unwrap_or(0);
    let bundle = (env.bundle_of)(pid);
    let policy = policy::entry(&bundle).ok_or_else(|| plain(&words::cannot_work_in(&app)))?;
    // a click or a key that may send, delete or pay is the person's to allow
    let policy = Policy { confirm: true, ..policy };
    let win = Win::new(target, &hidden).map_err(|_| plain(words::NO_WINDOW))?;
    let d = drv.as_mut().expect("started above");
    let Ok(mut win) = front(d, win) else {
        *drv = None;
        return Err(plain(words::NO_DRIVER));
    };
    emit("start", &Json::obj([("app", Json::from(app)), ("bundle", Json::from(bundle)), ("pid", win.pid.clone()), ("window_id", win.wid.clone())]));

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
    let hooks = Hooks { hold: Some(&hold), inbox: Some(&mut inbox), pace_ms };
    if let Err(why) = run_task_with(&mut eng, d, &mut win, &policy, instruction, None, &mut on_event, &should_stop, Some(&mut on_need), hooks) {
        // the conversation with the Driver broke: the next task starts a new one
        emit("end", &Json::obj([("stop", Json::from(format!("error: {why}")))]));
        if let Some(mut broken) = drv.take() {
            broken.close();
        }
    }
    Ok(())
}
