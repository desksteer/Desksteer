//! Voice as a way in: what a recogniser hears becomes what the person would otherwise type or press. Pure logic:
//! no audio, no window, no clock. The shell runs the system's speech recognition, hands what it hears to
//! [`Voice::step`] with the time it happened, and does what comes back.
//!
//!   * In: what the recogniser reports ([`Heard`]), what the window shows ([`Scene`]), the microphone switched on or
//!     off by the person ([`Event::Unmute`], [`Event::Mute`]), and time ([`Event::Tick`], due at
//!     [`Voice::deadline`]).
//!   * Out: intents for the window (a text, Stop, Approve, Dismiss), the text of the text field (the words as they
//!     are heard), and commands for the audio side ([`Audio`]).
//!
//! The rules:
//!
//!   1. An utterance ends when the recogniser says it is final, or [`UTTERANCE_GAP_MS`] after the last new words.
//!      Then it is the text the person would have typed, and it waits in the text field: nothing that was heard is
//!      sent by itself, because what was heard may not be what was said (rule 7 names the one exception). The person sends it with Return or with a
//!      word of [`Phrases::go`] ("go"), replaces it by saying it again, or drops it with a word of
//!      [`Phrases::dismiss`] ("cancel"). While words wait, what is heard next is not written into the field (the
//!      person may have corrected the words there): it shows in the line above, until it is known what it is.
//!   2. While a click or a key waits for a yes, only the fixed phrases of [`Phrases`] count: one of them, and
//!      nothing else, in an utterance that began after the question had been showing for [`QUESTION_LEAD_MS`].
//!      Words spoken before the question appeared cannot answer it. Anything else is ignored, and the field says so.
//!   3. "stop" on its own stops the task, whenever one runs.
//!   4. While a password is asked for, the microphone is off: not ignored, off. A password never passes through
//!      recognition.
//!   5. Muted, put away without a task, or not set up: the microphone is off.
//!   6. Nothing that was heard is kept here beyond the utterance in progress, and nothing is written anywhere.
//!   7. With `voice_start` set to "early" ([`Voice::set_early`]; off unless chosen) three things happen sooner, and
//!      only while no task runs and no words wait. With the first words the shell gets ready ([`Out::Ready`]). A
//!      first step that can be taken back ([`crate::early`]: a scroll, an app brought to the front) is taken while
//!      the person is still speaking ([`Out::Early`]); it needs no yes, and only the rest of the words waits for
//!      one. While the words wait, the model is asked about them ([`Out::Ahead`]), and what it says is kept until
//!      the yes: nothing of it reaches the desktop before. "go" then counts after [`COMMAND_GAP_MS`].
//!   8. Recognition is on the device or not at all: when the system cannot do that for the language, voice stays
//!      off and the field says why.
//!
//! One thing follows from "a task never starts by itself" and is decided here as well: a single word of command
//! ("stop", "yes", "cancel", "go" ...) is never a task or an instruction: outside the moments it has a meaning it
//! is dropped.
//!
//! Every recognition runs in a take, numbered by [`Audio::Start`]. What the recogniser reports comes with the number
//! of its take, and what belongs to an older take is dropped: a result that arrives late cannot be taken twice.

use crate::early::{self, Found, Step};
use crate::panel::{self, words, AskKind, Input, Kind, Ms};

/// An utterance ends this long after its last new words when the recogniser has not said that it is final.
pub const UTTERANCE_GAP_MS: Ms = 1200;
/// "stop", said on its own, counts this long after its last new words: a task that should stop does not run on for the
/// whole of [`UTTERANCE_GAP_MS`]. With `voice_start` set to "early" the same holds for "go".
pub const COMMAND_GAP_MS: Ms = 500;
/// Words that are one whole early step ([`crate::early`]) and nothing else are taken for it after a pause this long.
pub const EARLY_GAP_MS: Ms = 500;
/// A question must have been showing for this long before the first words of an utterance that answers it: nobody
/// reads a question and answers it faster, and the first words reach the app some time after they were spoken.
pub const QUESTION_LEAD_MS: Ms = 500;
/// After the recogniser failed, how long until it is started again.
pub const RETRY_MS: Ms = 1000;
/// This many failures in a row without anything heard in between, and voice stays off until the person switches it
/// on again.
pub const ERRORS_MAX: u32 = 3;

/// The words with a fixed meaning, in one language. Each is compared with the whole utterance, in lower case and
/// without punctuation around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phrases {
    pub stop: &'static [&'static str],
    pub approve: &'static [&'static str],
    pub dismiss: &'static [&'static str],
    /// sends the words that wait in the text field
    pub go: &'static [&'static str],
    /// what the window says while words wait in the text field
    pub waiting: &'static str,
}

/// The fixed phrases by language (the first part of a language tag). Other languages are added here. A recogniser
/// for another language than English writes an English word now and then as it was said, so the English phrases
/// count in every language.
pub const PHRASES: [(&str, Phrases); 2] = [
    (
        "en",
        Phrases {
            stop: &["stop"],
            approve: &["approve", "yes", "confirm", "go ahead"],
            dismiss: &["dismiss", "no", "cancel"],
            go: &["go", "send", "start", "do it"],
            waiting: "Return or \u{201c}go\u{201d} sends it. Say it again to replace it, \u{201c}cancel\u{201d} to drop it.",
        },
    ),
    (
        "zh",
        Phrases {
            stop: &["停", "停止", "停下", "停一下", "stop"],
            approve: &["确认", "同意", "可以", "好的", "是的", "approve", "yes", "confirm", "go ahead"],
            dismiss: &["取消", "不要", "不行", "不", "dismiss", "no", "cancel"],
            go: &["开始", "执行", "发送", "开始吧", "go", "send", "start", "do it"],
            waiting: "Return or \u{201c}开始\u{201d} sends it. Say it again to replace it, \u{201c}取消\u{201d} to drop it.",
        },
    ),
];

/// The phrases for a language tag like "en-US" or "zh-CN". A language without phrases of its own gets the English
/// ones.
pub fn phrases_for(language: Option<&str>) -> Phrases {
    let wanted = language.and_then(|tag| tag.split(['-', '_']).next()).unwrap_or("en").to_lowercase();
    PHRASES.iter().find(|(tag, _)| *tag == wanted).unwrap_or(&PHRASES[0]).1
}

/// An utterance as it is compared: lower case, one space between words, nothing but letters and digits at its ends.
pub fn normalise(said: &str) -> String {
    let lower = said.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    words.join(" ").trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Stop,
    Approve,
    Dismiss,
    Go,
}

impl Phrases {
    fn command(&self, said: &str) -> Option<Command> {
        let said = normalise(said);
        let among = |list: &[&str]| list.contains(&said.as_str());
        match () {
            _ if among(self.stop) => Some(Command::Stop),
            _ if among(self.approve) => Some(Command::Approve),
            _ if among(self.dismiss) => Some(Command::Dismiss),
            _ if among(self.go) => Some(Command::Go),
            _ => None,
        }
    }
}

/// What the window shows, as far as voice cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// no task: ready, or resting after one
    Idle,
    Working,
    /// a task holds still while the person uses the computer
    Paused,
    /// a step is the person's: which kind, and the number of the question
    Question(AskKind, u64),
    /// something is to be set before a task can run
    Setup,
    /// the window is put away; `busy`: a task runs all the same
    Minimised { busy: bool },
}

impl Scene {
    pub fn of(view: &panel::View) -> Scene {
        match (view.kind, view.asking) {
            (Kind::Minimised, _) => Scene::Minimised { busy: view.busy },
            (Kind::YourTurn, Some((kind, n))) => Scene::Question(kind, n),
            (Kind::Working | Kind::YourTurn, _) => Scene::Working,
            (Kind::Paused, _) => Scene::Paused,
            (Kind::Setup, _) => Scene::Setup,
            (Kind::Idle | Kind::Done | Kind::Stopped | Kind::Failed, _) => Scene::Idle,
        }
    }

    /// The microphone may be on.
    fn listens(self) -> bool {
        !matches!(self, Scene::Question(AskKind::Password, _) | Scene::Setup | Scene::Minimised { busy: false })
    }

    /// The same moment for an utterance: no task, a task, or one particular question.
    fn moment(self) -> Moment {
        match self {
            Scene::Question(_, n) => Moment::Question(n),
            Scene::Working | Scene::Paused | Scene::Minimised { busy: true } => Moment::Task,
            Scene::Idle | Scene::Setup | Scene::Minimised { busy: false } => Moment::Free,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moment {
    Free,
    Task,
    Question(u64),
}

/// Why voice cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// the system cannot recognise the language on the device (and nothing is ever sent to a server)
    NotOnDevice,
    /// the system has no recogniser for the language at all
    NoLanguage,
    SpeechDenied,
    MicrophoneDenied,
    NoMicrophone,
    /// this system has no way to do it
    NotHere,
    /// the program was not started as the app: it has no text to ask the person with, and the system ends a
    /// program that asks without one
    NoBundle,
}

impl Unavailable {
    pub fn words(self) -> &'static str {
        match self {
            Unavailable::NotOnDevice => words::VOICE_NOT_ON_DEVICE,
            Unavailable::NoLanguage => words::VOICE_NO_LANGUAGE,
            Unavailable::SpeechDenied => words::VOICE_SPEECH_DENIED,
            Unavailable::MicrophoneDenied => words::VOICE_MICROPHONE_DENIED,
            Unavailable::NoMicrophone => words::VOICE_NO_MICROPHONE,
            Unavailable::NotHere => words::VOICE_NOT_HERE,
            Unavailable::NoBundle => words::VOICE_NO_BUNDLE,
        }
    }
}

/// What the recogniser reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// everything heard in this take so far
    Partial(String),
    /// the take is over: everything heard in it
    Final(String),
    /// the take is over, and nothing (more) was said
    Silence,
    /// the take failed; the kind is for the person who looks into it, it is not shown
    Error(String),
    Unavailable(Unavailable),
    /// the system is asking the person whether the app may listen: nothing is heard until they have answered
    Asking,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Scene(Scene),
    /// the person switched the microphone off, or on
    Mute,
    Unmute,
    /// from the take with this number
    Heard { take: u32, heard: Heard },
    /// the person sent what the text field held (Return): no words wait there any more
    Taken,
    /// what became of the early step with this number: it was taken, or it was not (no such app, nothing to scroll)
    EarlyDone { n: u64, ok: bool },
    /// nothing happened: time passed
    Tick,
}

/// A command for the audio side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audio {
    /// Listen, as take number `take`. When a take is running it is cut and this one begins, without the microphone
    /// going off in between.
    Start { take: u32 },
    /// The microphone off.
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// what the person said, as the input the window takes: `Submit`, `Stop`, `Approve` or `Dismiss`
    Intent(Input),
    Audio(Audio),
    /// the text of the text field from now on: the words as they are heard, nothing once they were dropped
    Field(String),
    /// send what the text field holds now, as Return does: the words that waited there, as the person left them
    Send,
    /// the person began to say something that may be a task: what a task needs can be made ready now
    Ready,
    /// take this step now, and say what became of it with [`Event::EarlyDone`]
    Early { n: u64, step: Step },
    /// These words wait for the person's yes: the model can be asked about them, and nothing it says is carried out
    /// before the yes. `None`: they were dropped.
    Ahead(Option<String>),
}

/// What the window shows of voice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// the microphone is on
    pub listening: bool,
    /// what the empty text field says ("" while muted: the window's own words apply)
    pub note: &'static str,
    /// what the line above the text field says while words wait in the field ("": the window's own words apply):
    /// how to send them, or what is being heard meanwhile
    pub hint: String,
}

struct Utterance {
    /// the earliest the first words can have been spoken, as far as the app can tell
    began: Ms,
    /// the moment it began in
    moment: Moment,
    /// the last new words
    last: Ms,
    text: String,
    /// the words of the steps that were taken already, squeezed: they are not said again when the words are sent
    done: String,
    /// an early step was not taken: the words behind it may depend on it, so no other is looked for
    stuck: bool,
}

impl Utterance {
    fn new(began: Ms, moment: Moment, last: Ms, text: String) -> Utterance {
        Utterance { began, moment, last, text, done: String::new(), stuck: false }
    }

    /// What is left to do: the words without the steps that were taken. When the recogniser has changed those words
    /// since, all of them.
    fn rest(&self) -> &str {
        early::rest_after(&self.text, &self.done).filter(|_| !self.done.is_empty()).unwrap_or(&self.text)
    }

    /// The step the rest begins with.
    fn next(&self, paused: bool) -> Option<Found> {
        if self.stuck {
            return None;
        }
        early::first(early::rest_after(&self.text, &self.done)?, paused)
    }
}

/// An early step that was asked for and has not reported back.
struct Asked {
    n: u64,
    step: Step,
    /// the words up to and with this step, squeezed
    words: String,
    /// the utterance ended meanwhile: all its words. What of them waits is decided when the step reports back.
    over: Option<String>,
}

pub struct Voice {
    phrases: Phrases,
    muted: bool,
    scene: Scene,
    /// when the question that is open appeared
    asked_at: Ms,
    /// the audio side was told to listen
    audio: bool,
    take: u32,
    take_began: Ms,
    /// the moment the take began in
    take_moment: Moment,
    utterance: Option<Utterance>,
    /// words that were heard wait in the text field for the person's yes
    waiting: bool,
    /// rule 7
    early: bool,
    steps: u64,
    asked: Option<Asked>,
    /// the step that was taken last while the person was speaking, for the line above the field
    did: Option<Step>,
    off: Option<Unavailable>,
    errors: u32,
    retry_at: Option<Ms>,
    /// the system is asking the person for a permission
    asking: bool,
    note: Option<&'static str>,
}

impl Voice {
    /// Muted, as the window starts: the person switches the microphone on.
    pub fn new(language: Option<&str>) -> Voice {
        Voice {
            phrases: phrases_for(language),
            muted: true,
            scene: Scene::Idle,
            asked_at: 0,
            audio: false,
            take: 0,
            take_began: 0,
            take_moment: Moment::Free,
            utterance: None,
            waiting: false,
            early: false,
            steps: 0,
            asked: None,
            did: None,
            off: None,
            errors: 0,
            retry_at: None,
            asking: false,
            note: None,
        }
    }

    /// Rule 7, on or off.
    pub fn set_early(&mut self, on: bool) {
        self.early = on;
    }

    /// When the next [`Event::Tick`] is due (`None`: time changes nothing as things are).
    pub fn deadline(&self) -> Option<Ms> {
        [self.utterance.as_ref().map(|u| u.last + self.gap(u)), self.early_at(), self.retry_at].into_iter().flatten().min()
    }

    /// How long after its last new words an utterance is over.
    fn gap(&self, u: &Utterance) -> Ms {
        match (self.phrases.command(&u.text), self.scene.moment()) {
            (Some(Command::Stop), Moment::Task | Moment::Question(_)) => COMMAND_GAP_MS,
            (Some(Command::Go), Moment::Free) if self.early && self.waiting => COMMAND_GAP_MS,
            _ => UTTERANCE_GAP_MS,
        }
    }

    /// The utterance in progress, when an early step may be taken from it (rule 7).
    fn looks_early(&self) -> Option<&Utterance> {
        let free = self.early && !self.waiting && self.asked.is_none() && self.scene.moment() == Moment::Free;
        self.utterance.as_ref().filter(|u| free && u.moment == Moment::Free)
    }

    /// When the words heard so far count as one whole step, if nothing more is said.
    fn early_at(&self) -> Option<Ms> {
        self.looks_early().filter(|u| u.next(true).is_some()).map(|u| u.last + EARLY_GAP_MS)
    }

    /// Rule 7: ask for the step that the words begin with, if there is one now.
    fn look_early(&mut self, at: Ms, out: &mut Vec<Out>) {
        let Some(u) = self.looks_early() else { return };
        let Some(found) = u.next(at >= u.last + EARLY_GAP_MS) else { return };
        let Some(words) = early::up_to(&u.text, &u.done, &found) else { return };
        self.ask_early(found.step, words, None, out);
    }

    fn ask_early(&mut self, step: Step, words: String, over: Option<String>, out: &mut Vec<Out>) {
        self.steps += 1;
        out.push(Out::Early { n: self.steps, step: step.clone() });
        self.asked = Some(Asked { n: self.steps, step, words, over });
    }

    /// Words wait in the field from now on (none: nothing waits, and the field is empty).
    fn wait_with(&mut self, said: &str, out: &mut Vec<Out>) {
        self.waiting = !said.is_empty();
        out.push(Out::Field(said.to_string()));
        if self.waiting && self.early && self.scene.moment() == Moment::Free {
            out.push(Out::Ahead(Some(said.to_string())));
        }
    }

    pub fn shown(&self) -> Shown {
        let question = matches!(self.scene, Scene::Question(AskKind::Click | AskKind::Key, _));
        let note = match (self.muted, self.off) {
            (true, _) => "",
            (_, Some(why)) => why.words(),
            _ if matches!(self.scene, Scene::Question(AskKind::Password, _)) => words::VOICE_PASSWORD,
            _ if self.errors >= ERRORS_MAX => words::VOICE_ERRORS,
            _ if self.asking => words::VOICE_ASKING,
            _ => match self.note {
                Some(note) => note,
                None if question => words::VOICE_QUESTION,
                None if self.audio => words::LISTENING,
                None => "",
            },
        };
        let hint = match (&self.utterance, self.waiting && !self.muted) {
            (_, false) => self.did.as_ref().filter(|_| !self.muted).map(words::done_early).unwrap_or_default(),
            (Some(utterance), true) => words::heard_meanwhile(&utterance.text),
            (None, true) => self.phrases.waiting.to_string(),
        };
        Shown { listening: self.audio, note, hint }
    }

    /// The microphone should be on.
    fn wanted(&self, at: Ms) -> bool {
        !self.muted && self.off.is_none() && self.errors < ERRORS_MAX && self.retry_at.is_none_or(|retry| at >= retry) && self.scene.listens()
    }

    fn start(&mut self, at: Ms, out: &mut Vec<Out>) {
        self.take += 1;
        (self.take_began, self.take_moment, self.audio, self.retry_at) = (at, self.scene.moment(), true, None);
        out.push(Out::Audio(Audio::Start { take: self.take }));
    }

    /// What was being said is not wanted any more: it is dropped, and the field shows nothing of it. Words that
    /// wait in the field stay there: they were not being said.
    fn forget(&mut self, out: &mut Vec<Out>) {
        self.asked.take_if(|asked| asked.over.is_none());
        if self.utterance.take().is_some() && !self.waiting {
            out.push(Out::Field(String::new()));
        }
    }

    /// An utterance is over: what it is depends on the moment it began in and the moment it ends in.
    fn finish(&mut self, utterance: Utterance, out: &mut Vec<Out>) {
        let said = utterance.text.trim().to_string();
        if said.is_empty() {
            return; // a take that ended without a word
        }
        if let Some(asked) = self.asked.as_mut().filter(|asked| asked.over.is_none()) {
            // a step was asked for and is not over: it decides which of these words are left to be done
            asked.over = Some(said);
            return;
        }
        // what the field holds afterwards: `None` leaves it as it is (words wait there, or it was just sent)
        let mut field = if self.waiting { None } else { Some(String::new()) };
        self.note = None;
        let command = self.phrases.command(&said);
        match (utterance.moment, self.scene.moment(), command) {
            // rule 3: on its own, whenever a task runs
            (_, Moment::Task | Moment::Question(_), Some(Command::Stop)) => out.push(Out::Intent(Input::Stop)),
            // rule 2: a phrase, the whole utterance, begun after the question had been showing for a while
            (Moment::Question(began), Moment::Question(now), Some(command @ (Command::Approve | Command::Dismiss))) if began == now && utterance.began >= self.asked_at + QUESTION_LEAD_MS => {
                out.push(Out::Intent(if command == Command::Approve { Input::Approve } else { Input::Dismiss }));
            }
            (_, Moment::Question(_), _) => self.note = Some(words::VOICE_IGNORED),
            // rule 1, the yes: the words that wait are sent as they stand in the field
            (_, Moment::Free | Moment::Task, Some(Command::Go)) if self.waiting => {
                self.waiting = false;
                out.push(Out::Send);
                field = None;
            }
            // rule 1, the no: the words that wait are dropped
            (_, Moment::Free | Moment::Task, Some(Command::Dismiss)) if self.waiting => {
                self.waiting = false;
                field = Some(String::new());
                if self.early {
                    out.push(Out::Ahead(None));
                }
            }
            // meant for a question that is gone, or a word of command with nothing to command
            (Moment::Question(_), _, _) | (_, _, Some(_)) => {}
            // rule 1: a task or an instruction for the task, as the person would have typed it. It waits in the field
            // (in place of what waited there before): nothing that was heard is sent by itself
            (Moment::Free | Moment::Task, Moment::Free | Moment::Task, None) => {
                field = None;
                // rule 7: what is left after the steps that were taken; when that is one more whole step, it is taken
                let free = self.early && !self.waiting && utterance.moment == Moment::Free && self.scene.moment() == Moment::Free;
                match utterance.next(true).filter(|found| free && early::rest_after(utterance.rest(), &found.words) == Some("")) {
                    Some(found) => self.ask_early(found.step, early::squeeze(&said), Some(said), out),
                    None => self.wait_with(utterance.rest().trim(), out),
                }
            }
        }
        if let Some(field) = field {
            out.push(Out::Field(field));
        }
    }

    /// Take one event that happened at `at`; do what comes back, in its order.
    pub fn step(&mut self, at: Ms, event: Event) -> Vec<Out> {
        let mut out = Vec::new();
        let mut again = false; // the take is over, or cut: the next one begins if the microphone stays on
        match event {
            Event::Tick => {}
            Event::Taken => {
                (self.waiting, self.did) = (false, None);
                self.asked.take_if(|asked| asked.over.is_some()); // the field was sent with those words in it
            }
            Event::EarlyDone { n, ok } => {
                if let Some(asked) = self.asked.take_if(|asked| asked.n == n) {
                    if ok {
                        self.did = Some(asked.step);
                    }
                    match (asked.over, &mut self.utterance) {
                        // the person was done speaking: what is left of the words waits now, or all of them
                        (Some(_), _) if self.waiting => {} // newer words wait already: they replaced these
                        (Some(said), _) => {
                            let rest = if ok { early::rest_after(&said, &asked.words).unwrap_or(&said) } else { &said }.to_string();
                            self.wait_with(&rest, &mut out);
                        }
                        (None, Some(utterance)) if ok => utterance.done = asked.words,
                        (None, Some(utterance)) => utterance.stuck = true,
                        (None, None) => {}
                    }
                }
            }
            Event::Mute => self.muted = true,
            Event::Unmute => {
                // the person asks for voice: whatever kept it off is tried again
                (self.muted, self.off, self.errors, self.retry_at, self.note) = (false, None, 0, None, None);
            }
            Event::Scene(scene) => {
                if scene != self.scene {
                    if scene.moment() != self.scene.moment() {
                        if matches!(scene, Scene::Question(..)) {
                            // a new question: from now on only what is said to it can answer it. With nothing being
                            // said, a new take begins, so that all of it is heard after the question appeared.
                            self.asked_at = at;
                            again = self.audio && self.utterance.is_none();
                        }
                        self.note = None; // a note about one moment does not outlive it
                    }
                    self.scene = scene;
                }
            }
            Event::Heard { take, heard } => {
                if take == self.take && self.audio {
                    match heard {
                        Heard::Asking => self.asking = true,
                        Heard::Partial(text) => {
                            (self.asking, self.errors) = (false, 0);
                            if !text.trim().is_empty() {
                                match &mut self.utterance {
                                    Some(utterance) if utterance.text == text => {} // the same words again are not new words
                                    Some(utterance) => (utterance.text, utterance.last) = (text.clone(), at),
                                    None => {
                                        (self.note, self.did) = (None, None);
                                        self.utterance = Some(Utterance::new(at, self.scene.moment(), at, text.clone()));
                                        if self.early && !self.waiting && self.scene.moment() == Moment::Free {
                                            out.push(Out::Ready);
                                        }
                                    }
                                }
                                // while words wait in the field they stay as they are: these show in the line above
                                if !self.waiting {
                                    out.push(Out::Field(text));
                                }
                            }
                        }
                        Heard::Final(text) => {
                            (self.asking, self.errors) = (false, 0);
                            // without words before it, it can have been said at any time since the take began
                            let mut utterance = self.utterance.take().unwrap_or(Utterance::new(self.take_began, self.take_moment, at, String::new()));
                            if !text.trim().is_empty() {
                                utterance.text = text;
                            }
                            self.finish(utterance, &mut out);
                            again = true;
                        }
                        Heard::Silence => {
                            self.asking = false;
                            if let Some(utterance) = self.utterance.take() {
                                self.finish(utterance, &mut out);
                            }
                            again = true;
                        }
                        Heard::Error(_) => {
                            // half an utterance is not acted on
                            self.asking = false;
                            self.forget(&mut out);
                            self.errors += 1;
                            self.note = Some(words::VOICE_AGAIN);
                            self.retry_at = (self.errors < ERRORS_MAX).then_some(at + RETRY_MS);
                        }
                        Heard::Unavailable(why) => {
                            self.asking = false;
                            self.off = Some(why);
                        }
                    }
                }
            }
        }
        self.look_early(at, &mut out);
        // rule 1: no new words for a while
        if self.utterance.as_ref().is_some_and(|u| at >= u.last + self.gap(u)) {
            let utterance = self.utterance.take().expect("just seen");
            self.finish(utterance, &mut out);
            again = true;
        }
        if self.retry_at.is_some_and(|retry| at >= retry) {
            self.retry_at = None; // the pause after a failure is over
        }
        // the microphone: off when it should be, on when it should be, a new take when the last one is over
        match (self.wanted(at), self.audio) {
            (false, true) => {
                self.forget(&mut out); // what was being said when the microphone went off is never acted on
                (self.audio, self.asking) = (false, false);
                out.push(Out::Audio(Audio::Stop));
            }
            (true, false) => self.start(at, &mut out),
            (true, true) if again => self.start(at, &mut out),
            _ => {}
        }
        out
    }
}
