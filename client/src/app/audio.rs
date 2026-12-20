//! The ear: the microphone and the system's own speech recognition, for [`desksteer::voice`]. It does what the voice
//! module says ([`Ear::start`], [`Ear::stop`]) and reports what the recogniser says ([`Ear::poll`]); it decides
//! nothing.
//!
//!   * Recognition is on the device or not at all: a recogniser that cannot do that is not used, and every request
//!     is marked as on-device only. No sound and no text leaves the machine through this app.
//!   * The person is asked for the two permissions (speech recognition, the microphone) only from [`Ear::start`],
//!     which the voice module calls only after the person switched voice on. [`speech_allowed`] and
//!     [`microphone_allowed`] read the state without asking.
//!   * Nothing that is heard is written anywhere: it waits in memory until [`Ear::poll`] hands it over.
//!
//! The recogniser's results arrive on the main thread and the microphone's sound on a thread of the audio system;
//! neither touches the app's state. Results are put in a list that `poll` empties, and the sound goes straight to
//! the request that is current.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, Bool};
use objc2::AnyThread;
use objc2_avf_audio::{AVAudioApplication, AVAudioApplicationRecordPermission, AVAudioEngine, AVAudioPCMBuffer, AVAudioTime};
use objc2_foundation::{NSBundle, NSError, NSLocale, NSString};
use objc2_speech::{SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask, SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus};

use desksteer::panel::Ms;
use desksteer::voice::{Heard, Unavailable};

/// While the ear is busy, how often it is asked what it heard.
pub const EVERY: Ms = 50;
/// The microphone's sound is handed over in pieces of about this many samples.
const PIECE: u32 = 1024;

/// What was heard and not yet handed over: when, in which take, what.
type Inbox = Arc<Mutex<Vec<(Ms, u32, Heard)>>>;

/// The request the microphone's sound goes to. It is set on the main thread and read where the sound arrives.
struct Feed(Mutex<Option<Retained<SFSpeechAudioBufferRecognitionRequest>>>);

// SAFETY: a recognition request takes sound on the thread a tap delivers it on while the main thread holds the
// request: that is how the system means it to be used. The lock keeps an append apart from the exchange of one
// request for the next, and a request is only ever let go of on the main thread.
unsafe impl Send for Feed {}
unsafe impl Sync for Feed {}

fn class_exists(name: &std::ffi::CStr) -> bool {
    AnyClass::get(name).is_some()
}

/// The person lets the app use speech recognition (`None`: not asked yet). Reading this asks nothing.
pub fn speech_allowed() -> Option<bool> {
    // SAFETY: a class method without arguments that returns the state
    let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
    (status != SFSpeechRecognizerAuthorizationStatus::NotDetermined).then_some(status == SFSpeechRecognizerAuthorizationStatus::Authorized)
}

/// The person lets the app use the microphone (`None`: not asked yet, or this system cannot say). Reading this asks
/// nothing.
pub fn microphone_allowed() -> Option<bool> {
    if !class_exists(c"AVAudioApplication") {
        return None;
    }
    // SAFETY: the class exists; the shared object answers with the state
    let may = unsafe { AVAudioApplication::sharedInstance().recordPermission() };
    (may != AVAudioApplicationRecordPermission::Undetermined).then_some(may == AVAudioApplicationRecordPermission::Granted)
}

/// The recogniser's way of saying that nobody spoke.
fn is_silence(error: &NSError) -> bool {
    error.code() == 1110 && error.domain().to_string() == "kAFAssistantErrorDomain"
}

pub struct Ear {
    /// the language to listen for (`None`: the system's)
    language: Option<String>,
    /// the session's time is counted from here, and so is the time of what is heard
    epoch: Instant,
    inbox: Inbox,
    feed: Arc<Feed>,
    recognizer: Option<Retained<SFSpeechRecognizer>>,
    engine: Option<Retained<AVAudioEngine>>,
    task: Option<Retained<SFSpeechRecognitionTask>>,
    /// the take that is being listened to
    take: Option<u32>,
    /// the take that waits for the person's answer to the system's question
    pending: Option<u32>,
    /// the person answered a question of the system (set from whatever thread the system answers on)
    answered: Arc<AtomicBool>,
    /// asked in this attempt: for speech recognition, for the microphone
    asked: (bool, bool),
}

impl Ear {
    pub fn new(language: Option<String>, epoch: Instant) -> Ear {
        Ear {
            language,
            epoch,
            inbox: Inbox::default(),
            feed: Arc::new(Feed(Mutex::new(None))),
            recognizer: None,
            engine: None,
            task: None,
            take: None,
            pending: None,
            answered: Arc::new(AtomicBool::new(false)),
            asked: (false, false),
        }
    }

    /// The ear has something going on: it is to be polled every [`EVERY`].
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.engine.is_some()
    }

    fn report(&self, take: u32, heard: Heard) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push((self.epoch.elapsed().as_millis() as Ms, take, heard));
        }
    }

    /// Listen, as take `take`. A take that is running is cut; the microphone stays on. If the person has not been
    /// asked for a permission yet, the system asks now, and the take begins when they have answered.
    pub fn start(&mut self, take: u32) {
        self.pending = None;
        if let Err(instead) = self.begin(take) {
            self.report(take, instead);
        }
    }

    /// `Err`: what is reported instead of listening.
    fn begin(&mut self, take: u32) -> Result<(), Heard> {
        let no = |why: Unavailable| Err(Heard::Unavailable(why));
        if !class_exists(c"AVAudioApplication") {
            return no(Unavailable::NotHere);
        }
        // the system ends a program that asks for a permission without saying what for; the app's bundle says it
        let described = |key: &str| NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key)).is_some();
        if !described("NSSpeechRecognitionUsageDescription") || !described("NSMicrophoneUsageDescription") {
            return no(Unavailable::NoBundle);
        }
        match speech_allowed() {
            Some(true) => {}
            Some(false) => return no(Unavailable::SpeechDenied),
            None if self.asked.0 => return no(Unavailable::SpeechDenied), // asked, and no answer that counts
            None => {
                self.asked.0 = true;
                let answered = self.answered.clone();
                let done = RcBlock::new(move |_status: SFSpeechRecognizerAuthorizationStatus| answered.store(true, Ordering::SeqCst));
                // SAFETY: the bundle has the text the system shows; the block only stores to an atomic, on whatever
                // thread it is called
                unsafe { SFSpeechRecognizer::requestAuthorization(&done) };
                self.pending = Some(take);
                return Err(Heard::Asking);
            }
        }
        match microphone_allowed() {
            Some(true) => {}
            Some(false) => return no(Unavailable::MicrophoneDenied),
            None if self.asked.1 => return no(Unavailable::MicrophoneDenied),
            None => {
                self.asked.1 = true;
                let answered = self.answered.clone();
                let done = RcBlock::new(move |_granted: Bool| answered.store(true, Ordering::SeqCst));
                // SAFETY: as above
                unsafe { AVAudioApplication::requestRecordPermissionWithCompletionHandler(&done) };
                self.pending = Some(take);
                return Err(Heard::Asking);
            }
        }

        if self.recognizer.is_none() {
            // SAFETY: the initialisers of a class that was just allocated; a locale is made from any text
            let recognizer = unsafe {
                match &self.language {
                    Some(tag) => SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &NSLocale::localeWithLocaleIdentifier(&NSString::from_str(tag))),
                    None => SFSpeechRecognizer::init(SFSpeechRecognizer::alloc()),
                }
            };
            let Some(recognizer) = recognizer else { return no(Unavailable::NoLanguage) };
            // the system may hand over a recogniser for another language than the one asked for: that is not it
            let first = |tag: &str| tag.split(['-', '_']).next().unwrap_or("").to_lowercase();
            // SAFETY: plain getters of the recogniser
            let (got, on_device) = unsafe { (recognizer.locale().localeIdentifier().to_string(), recognizer.supportsOnDeviceRecognition()) };
            if self.language.as_ref().is_some_and(|tag| first(tag) != first(&got)) {
                return no(Unavailable::NoLanguage);
            }
            if !on_device {
                return no(Unavailable::NotOnDevice);
            }
            self.recognizer = Some(recognizer);
        }
        let Some(recognizer) = self.recognizer.clone() else { return no(Unavailable::NoLanguage) };
        // SAFETY: a plain getter
        if !unsafe { recognizer.isAvailable() } {
            return Err(Heard::Error("the recogniser is not available".to_string()));
        }

        if self.engine.is_none() {
            // SAFETY: the engine is made, asked for its input and the input for its format: plain calls
            let (engine, input, format) = unsafe {
                let engine = AVAudioEngine::new();
                let input = engine.inputNode();
                let format = input.outputFormatForBus(0);
                (engine, input, format)
            };
            // SAFETY: plain getters. Without a microphone the format is empty, and a tap with it would be refused
            if unsafe { format.sampleRate() <= 0.0 || format.channelCount() == 0 } {
                return no(Unavailable::NoMicrophone);
            }
            let feed = self.feed.clone();
            let tap = RcBlock::new(move |sound: NonNull<AVAudioPCMBuffer>, _when: NonNull<AVAudioTime>| {
                if let Ok(feed) = feed.0.lock() {
                    if let Some(request) = feed.as_ref() {
                        // SAFETY: the sound is valid for the time of the call, and the request copies what it needs
                        unsafe { request.appendAudioPCMBuffer(sound.as_ref()) };
                    }
                }
            });
            // SAFETY: the input has no tap yet (the engine is new) and the format is its own; the engine copies the
            // block and keeps it for as long as the tap exists
            unsafe {
                input.installTapOnBus_bufferSize_format_block(0, PIECE, Some(&format), RcBlock::as_ptr(&tap));
                engine.prepare();
                if let Err(error) = engine.startAndReturnError() {
                    input.removeTapOnBus(0);
                    return Err(Heard::Error(format!("audio: {} {}", error.domain(), error.code())));
                }
            }
            self.engine = Some(engine);
        }

        // the take: a request that must be served on the device, and a task that reports into the list
        // SAFETY: a new request and its two settings
        let request = unsafe {
            let request = SFSpeechAudioBufferRecognitionRequest::new();
            request.setRequiresOnDeviceRecognition(true);
            request.setShouldReportPartialResults(true);
            request
        };
        let (inbox, epoch) = (self.inbox.clone(), self.epoch);
        let heard = RcBlock::new(move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            // SAFETY: the system hands over a result, an error, or both, each valid for the time of the call
            let heard = unsafe {
                match (result.as_ref(), error.as_ref()) {
                    (Some(result), _) => {
                        let text = result.bestTranscription().formattedString().to_string();
                        if result.isFinal() {
                            Heard::Final(text)
                        } else {
                            Heard::Partial(text)
                        }
                    }
                    (None, Some(error)) if is_silence(error) => Heard::Silence,
                    (None, Some(error)) => Heard::Error(format!("{} {}", error.domain(), error.code())),
                    (None, None) => return,
                }
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push((epoch.elapsed().as_millis() as Ms, take, heard));
            }
        });
        let before = self.feed.0.lock().ok().and_then(|mut feed| feed.replace(request.clone()));
        // SAFETY: the take before this one is over: its request gets no more sound and its task is told to stop.
        // The recogniser copies the block and calls it on the main thread.
        unsafe {
            if let Some(before) = before {
                before.endAudio();
            }
            if let Some(task) = self.task.take() {
                task.cancel();
            }
            self.task = Some(recognizer.recognitionTaskWithRequest_resultHandler(&request, &heard));
        }
        self.take = Some(take);
        Ok(())
    }

    /// The microphone off, and the recogniser with it.
    fn close(&mut self) {
        (self.pending, self.take, self.asked) = (None, None, (false, false));
        let request = self.feed.0.lock().ok().and_then(|mut feed| feed.take());
        // SAFETY: the engine is stopped and its tap taken away, the request is told that no more sound comes, and
        // the task is told to stop: each a plain call on an object this owns
        unsafe {
            if let Some(engine) = self.engine.take() {
                engine.stop();
                engine.inputNode().removeTapOnBus(0);
            }
            if let Some(request) = request {
                request.endAudio();
            }
            if let Some(task) = self.task.take() {
                task.cancel();
            }
        }
    }

    /// The microphone off. What was heard and not yet handed over is dropped.
    pub fn stop(&mut self) {
        self.close();
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.clear();
        }
    }

    /// What was heard since the last call, in its order. This is also where a take that waited for the person's
    /// answer goes on, and where it is noticed that the microphone went away.
    pub fn poll(&mut self) -> Vec<(Ms, u32, Heard)> {
        if let Some(take) = self.pending {
            if self.answered.swap(false, Ordering::SeqCst) {
                self.start(take);
            }
        }
        // SAFETY: a plain getter
        if let (Some(take), true) = (self.take, self.engine.as_ref().is_some_and(|engine| !unsafe { engine.isRunning() })) {
            // the system stopped the engine (the microphone was unplugged, or another one chosen): begin again
            self.close();
            self.report(take, Heard::Error("the audio stopped".to_string()));
        }
        self.inbox.lock().map(|mut inbox| std::mem::take(&mut *inbox)).unwrap_or_default()
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.stop();
    }
}
