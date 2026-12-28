//! Voice (`desksteer::voice`): tables of what is heard, what the window shows and what time it is, with what must
//! come back. No microphone and no recogniser: the events are written down here.

use desksteer::early::Step;
use desksteer::panel::{words, AskKind, Input, Kind, Panel};
use desksteer::voice::{normalise, phrases_for, Audio, Event, Heard, Out, Scene, Unavailable, Voice, COMMAND_GAP_MS, EARLY_GAP_MS, ERRORS_MAX, PHRASES, QUESTION_LEAD_MS, RETRY_MS, UTTERANCE_GAP_MS};

/// What came back, as a table writes it.
fn show(out: &Out) -> String {
    match out {
        Out::Intent(Input::Submit(text)) => format!("submit({text})"),
        Out::Intent(Input::Stop) => "stop".to_string(),
        Out::Intent(Input::Approve) => "approve".to_string(),
        Out::Intent(Input::Dismiss) => "dismiss".to_string(),
        Out::Intent(other) => format!("{other:?}"),
        Out::Audio(Audio::Start { take }) => format!("start({take})"),
        Out::Audio(Audio::Stop) => "off".to_string(),
        Out::Field(text) => format!("field({text})"),
        Out::Send => "send".to_string(),
        Out::Ready => "ready".to_string(),
        Out::Early { n, step: Step::Scroll(line) } => format!("early({n}, {line})"),
        Out::Early { n, step: Step::Switch(app) } => format!("early({n}, switch {app})"),
        Out::Ahead(Some(text)) => format!("ahead({text})"),
        Out::Ahead(None) => "ahead()".to_string(),
    }
}

/// time, event, what comes back, the microphone is on, what the empty field says ("*": not looked at)
type Row = (u64, Event, &'static str, bool, &'static str);

fn play(name: &str, voice: &mut Voice, rows: Vec<Row>) {
    for (i, (at, event, outs, listening, note)) in rows.into_iter().enumerate() {
        let what = format!("{name}, line {} ({event:?} at {at})", i + 1);
        let got: Vec<String> = voice.step(at, event).iter().map(show).collect();
        assert_eq!(got.join(", "), outs, "{what}: what comes back");
        let shown = voice.shown();
        assert_eq!(shown.listening, listening, "{what}: the microphone");
        if note != "*" {
            assert_eq!(shown.note, note, "{what}: the note");
        }
    }
}

fn table(name: &str, rows: Vec<Row>) -> Voice {
    let mut voice = Voice::new(None);
    play(name, &mut voice, rows);
    voice
}

fn partial(take: u32, text: &str) -> Event {
    Event::Heard { take, heard: Heard::Partial(text.to_string()) }
}

fn last(take: u32, text: &str) -> Event {
    Event::Heard { take, heard: Heard::Final(text.to_string()) }
}

fn heard(take: u32, heard: Heard) -> Event {
    Event::Heard { take, heard }
}

fn scene(scene: Scene) -> Event {
    Event::Scene(scene)
}

const CLICK: Scene = Scene::Question(AskKind::Click, 1);
const KEY: Scene = Scene::Question(AskKind::Key, 2);
const PASSWORD: Scene = Scene::Question(AskKind::Password, 3);
const GAP: u64 = UTTERANCE_GAP_MS;
const LEAD: u64 = QUESTION_LEAD_MS;

/// Listening with no task, from time 0: take 1.
fn listening(name: &str) -> Voice {
    table(name, vec![(0, Event::Unmute, "start(1)", true, words::LISTENING)])
}

/// Listening while a task runs, from time 0: take 1.
fn working(name: &str) -> Voice {
    table(name, vec![(0, scene(Scene::Working), "", false, ""), (0, Event::Unmute, "start(1)", true, words::LISTENING)])
}

/// Rule 1: an utterance ends at the recogniser's last word on it, or after a while without new words. Then it is the
/// text the person would have typed, and it waits in the field: it is not sent.
#[test]
fn an_utterance_is_a_text() {
    // ended by the recogniser: the words stay in the field; the next take begins at once
    table(
        "final",
        vec![
            (0, Event::Unmute, "start(1)", true, words::LISTENING),
            (500, partial(1, "add"), "field(add)", true, "*"),
            (800, partial(1, "add seven and"), "field(add seven and)", true, "*"),
            (1500, last(1, "Add seven and eight."), "field(Add seven and eight.), start(2)", true, words::LISTENING),
        ],
    );
    // ended by time: counted from the last new words, and the same words again are not new words
    let mut voice = listening("gap");
    play(
        "gap",
        &mut voice,
        vec![
            (500, partial(1, "add seven"), "field(add seven)", true, "*"),
            (900, partial(1, "add seven and eight"), "field(add seven and eight)", true, "*"),
            (1500, partial(1, "add seven and eight"), "field(add seven and eight)", true, "*"),
            (900 + GAP - 1, Event::Tick, "", true, "*"),
        ],
    );
    assert_eq!(voice.deadline(), Some(900 + GAP));
    play("gap", &mut voice, vec![(900 + GAP, Event::Tick, "field(add seven and eight), start(2)", true, words::LISTENING)]);
    assert_eq!(voice.deadline(), None);
    // what the take that was cut still reports is not heard twice
    play("gap", &mut voice, vec![(2200, last(1, "add seven and eight"), "", true, "*"), (2300, partial(1, "add seven and eight nine"), "", true, "*")]);

    // while a task runs it is an instruction for the task, and it waits in the field in the same way
    let mut voice = working("instruction");
    play("instruction", &mut voice, vec![(700, partial(1, "use the other one"), "field(use the other one)", true, "*"), (900, last(1, "use the other one"), "field(use the other one), start(2)", true, "*")]);
    // also while the task holds still, and while the window is put away
    for now in [Scene::Paused, Scene::Minimised { busy: true }] {
        let mut voice = working("instruction, elsewhere");
        play("instruction, elsewhere", &mut voice, vec![(100, scene(now), "", true, "*"), (900, last(1, "not that one"), "field(not that one), start(2)", true, "*")]);
    }
    // a take that ends without a word, by its end or by silence: the next take, and the field is left alone
    let mut voice = listening("nothing said");
    play(
        "nothing said",
        &mut voice,
        vec![(5000, last(1, ""), "start(2)", true, words::LISTENING), (9000, heard(2, Heard::Silence), "start(3)", true, "*"), (9500, partial(3, "  "), "", true, "*")],
    );
    assert_eq!(voice.deadline(), None);
    // silence ends an utterance that was being heard
    play("silence", &mut voice, vec![(10_000, partial(3, "press five"), "field(press five)", true, "*"), (10_400, heard(3, Heard::Silence), "field(press five), start(4)", true, "*")]);
}

/// Rule 2: while a click or a key waits for a yes, only the fixed phrases count: the whole utterance, begun after the
/// question had been showing for a while.
#[test]
fn a_question_takes_fixed_phrases_only() {
    for (said, answer) in [("approve", "approve"), ("Yes.", "approve"), ("  confirm ", "approve"), ("Go ahead!", "approve"), ("Dismiss", "dismiss"), ("no", "dismiss"), ("Cancel.", "dismiss")] {
        for question in [CLICK, KEY] {
            let mut voice = working(said);
            // a new take begins with the question: everything in it is heard after the question appeared
            play(said, &mut voice, vec![(1000, scene(question), "start(2)", true, words::VOICE_QUESTION)]);
            let outs: &'static str = Box::leak(format!("{answer}, field(), start(3)").into_boxed_str());
            play(said, &mut voice, vec![(1000 + LEAD, partial(2, said), Box::leak(format!("field({said})").into_boxed_str()), true, "*"), (1900, last(2, said), outs, true, "*")]);
        }
    }
    // anything else is ignored, and the field says so; the next phrase counts
    for said in ["yes please", "approve it", "no no", "press the other button", "yeah", "okay", "go", "ahead", "nope", "approve dismiss"] {
        let mut voice = working(said);
        play(
            said,
            &mut voice,
            vec![
                (1000, scene(CLICK), "start(2)", true, words::VOICE_QUESTION),
                (2000, last(2, said), "field(), start(3)", true, words::VOICE_IGNORED),
                (3000 + LEAD, partial(3, "yes"), "field(yes)", true, words::VOICE_QUESTION),
                (3000 + LEAD + GAP, Event::Tick, "approve, field(), start(4)", true, "*"),
            ],
        );
    }

    // words spoken before the question appeared cannot answer it: the question appears in the middle of an utterance
    let mut voice = working("mid-utterance");
    play(
        "mid-utterance",
        &mut voice,
        vec![
            (900, partial(1, "yes"), "field(yes)", true, "*"),
            (1000, scene(CLICK), "", true, words::VOICE_QUESTION), // the take is not cut while something is being said
            (1300, last(1, "yes"), "field(), start(2)", true, words::VOICE_IGNORED),
        ],
    );
    // the first words came too soon after the question appeared to be an answer to it
    let mut voice = working("too soon");
    play(
        "too soon",
        &mut voice,
        vec![(1000, scene(CLICK), "start(2)", true, "*"), (1000 + LEAD - 1, partial(2, "yes"), "field(yes)", true, "*"), (2000, last(2, "yes"), "field(), start(3)", true, words::VOICE_IGNORED)],
    );
    // an answer of which only the end was reported can have been said at any time since its take began
    let mut voice = working("no first words");
    play(
        "no first words",
        &mut voice,
        vec![
            (1000, scene(CLICK), "start(2)", true, "*"),
            (1800, last(2, "yes"), "field(), start(3)", true, words::VOICE_IGNORED), // take 2 began with the question
            (2600, last(3, "yes"), "approve, field(), start(4)", true, "*"),         // take 3 began well after it
        ],
    );
    // the question closed before the answer was complete: it answers nothing, and it is no instruction either
    let mut voice = working("closed");
    play(
        "closed",
        &mut voice,
        vec![
            (1000, scene(CLICK), "start(2)", true, "*"),
            (2000, partial(2, "yes"), "field(yes)", true, "*"),
            (2100, scene(Scene::Working), "", true, "*"),
            (2400, last(2, "yes"), "field(), start(3)", true, words::LISTENING),
        ],
    );
    // the question was followed by another one: the answer to the first is not an answer to the second
    let mut voice = working("another question");
    play(
        "another question",
        &mut voice,
        vec![
            (1000, scene(CLICK), "start(2)", true, "*"),
            (2000, partial(2, "yes"), "field(yes)", true, "*"),
            (2100, scene(KEY), "", true, "*"),
            (2400, last(2, "yes"), "field(), start(3)", true, words::VOICE_IGNORED),
            (2400 + LEAD, partial(3, "no"), "field(no)", true, "*"),
            (3200, last(3, "No."), "dismiss, field(), start(4)", true, "*"),
        ],
    );
    // a phrase with no question to answer is nothing: not a task, not an instruction
    for now in [Scene::Idle, Scene::Working, Scene::Paused] {
        let mut voice = listening("no question");
        play("no question", &mut voice, vec![(10, scene(now), "", true, "*"), (900, last(1, "yes"), "field(), start(2)", true, words::LISTENING), (1900, last(2, "Cancel."), "field(), start(3)", true, "*")]);
    }
}

/// Rule 3: "stop" on its own stops the task, whenever one runs, a question or not.
#[test]
fn stop_on_its_own_stops_the_task() {
    for now in [Scene::Working, Scene::Paused, Scene::Minimised { busy: true }, CLICK, KEY] {
        let mut voice = working("stop");
        let restart = if matches!(now, Scene::Question(..)) { "start(2)" } else { "" };
        let (take, next) = if restart.is_empty() { (1, "stop, field(), start(2)") } else { (2, "stop, field(), start(3)") };
        // no waiting for a question to have been read: stopping is always safe
        play("stop", &mut voice, vec![(1000, scene(now), restart, true, "*"), (1100, partial(take, "Stop"), "field(Stop)", true, "*"), (1300, last(take, "Stop."), next, true, "*")]);
    }
    // only on its own; inside a sentence it is part of the instruction
    let mut voice = working("stop in a sentence");
    play("stop in a sentence", &mut voice, vec![(900, last(1, "stop at the third row"), "field(stop at the third row), start(2)", true, "*")]);
    // said to a question that appeared while it was being said: a stop all the same
    let mut voice = working("stop, then a question");
    play("stop, then a question", &mut voice, vec![(900, partial(1, "stop"), "field(stop)", true, "*"), (1000, scene(CLICK), "", true, "*"), (1200, last(1, "stop"), "stop, field(), start(2)", true, "*")]);
    // with no task there is nothing to stop, and "stop" is no task
    let mut voice = listening("stop, idle");
    play("stop, idle", &mut voice, vec![(900, last(1, "stop"), "field(), start(2)", true, words::LISTENING)]);
}

/// Rule 4: while a password is asked for the microphone is off, and what was being said is never acted on.
#[test]
fn a_password_switches_the_microphone_off() {
    let mut voice = working("password");
    play(
        "password",
        &mut voice,
        vec![
            (1000, scene(PASSWORD), "off", false, words::VOICE_PASSWORD),
            // whatever the recogniser still reports is not taken
            (1100, partial(1, "my password is"), "", false, words::VOICE_PASSWORD),
            (1200, last(1, "my password is tr0ub4dor"), "", false, words::VOICE_PASSWORD),
            (5000, Event::Tick, "", false, words::VOICE_PASSWORD),
            // the question ends: the microphone is on again, with a new take
            (6000, scene(Scene::Working), "start(2)", true, words::LISTENING),
            (6500, last(1, "tr0ub4dor"), "", true, "*"),
        ],
    );
    assert_eq!(voice.deadline(), None);
    // in the middle of an utterance: the words are dropped, the field is emptied, nothing is submitted later
    let mut voice = working("password, mid-utterance");
    play(
        "password, mid-utterance",
        &mut voice,
        vec![
            (900, partial(1, "use the second"), "field(use the second)", true, "*"),
            (1000, scene(PASSWORD), "field(), off", false, words::VOICE_PASSWORD),
            (1000 + GAP, Event::Tick, "", false, "*"),
            (4000, scene(Scene::Working), "start(2)", true, "*"),
            (4000 + GAP, Event::Tick, "", true, words::LISTENING),
        ],
    );
    // "stop" cannot be said then; the window's Stop is there. A click question after it listens again.
    play("password, then a click", &mut voice, vec![(7000, scene(PASSWORD), "off", false, "*"), (8000, scene(CLICK), "start(3)", true, words::VOICE_QUESTION)]);
}

/// Rule 5: muted, put away without a task, or not set up: the microphone is off.
#[test]
fn when_the_microphone_is_off() {
    // a voice starts muted: nothing is listened to until the person asks for it
    let mut voice = Voice::new(None);
    play("muted", &mut voice, vec![(0, scene(Scene::Idle), "", false, ""), (10, scene(Scene::Working), "", false, ""), (20, partial(0, "hello"), "", false, ""), (30, Event::Tick, "", false, "")]);
    assert_eq!(voice.deadline(), None);
    for (off, on) in [(Scene::Minimised { busy: false }, Scene::Idle), (Scene::Setup, Scene::Idle), (Scene::Minimised { busy: false }, Scene::Minimised { busy: true })] {
        let mut voice = listening("off");
        play("off", &mut voice, vec![(100, scene(off), "off", false, ""), (200, Event::Unmute, "", false, ""), (300, scene(on), "start(2)", true, words::LISTENING)]);
        // asked for while it cannot be on: it comes on when it can
        let mut voice = table("off, then asked for", vec![(0, scene(off), "", false, ""), (10, Event::Unmute, "", false, ""), (20, scene(on), "start(1)", true, words::LISTENING)]);
        play("off again", &mut voice, vec![(30, Event::Mute, "off", false, ""), (40, Event::Mute, "", false, ""), (50, scene(off), "", false, ""), (60, scene(on), "", false, "")]);
    }
    // muted in the middle of an utterance: the words are dropped, and they do not come back with the next take
    let mut voice = listening("mute, mid-utterance");
    play(
        "mute, mid-utterance",
        &mut voice,
        vec![
            (500, partial(1, "delete all the"), "field(delete all the)", true, "*"),
            (600, Event::Mute, "field(), off", false, ""),
            (700, last(1, "delete all the files"), "", false, ""),
            (600 + GAP, Event::Tick, "", false, ""),
            (5000, Event::Unmute, "start(2)", true, words::LISTENING),
            (5100, last(1, "delete all the files"), "", true, "*"),
            (5000 + GAP, Event::Tick, "", true, "*"),
        ],
    );
    assert_eq!(voice.deadline(), None);
    // the window is put away while a task runs: still listening; the task ends: off
    let mut voice = working("put away");
    play("put away", &mut voice, vec![(100, scene(Scene::Minimised { busy: true }), "", true, "*"), (200, scene(Scene::Minimised { busy: false }), "off", false, "")]);
}

/// Rule 7 and the permissions: when voice cannot be had, it is off and the field says why, until the person asks
/// for it again.
#[test]
fn voice_that_cannot_be_had() {
    for (why, says) in [
        (Unavailable::NotOnDevice, words::VOICE_NOT_ON_DEVICE),
        (Unavailable::NoLanguage, words::VOICE_NO_LANGUAGE),
        (Unavailable::SpeechDenied, words::VOICE_SPEECH_DENIED),
        (Unavailable::MicrophoneDenied, words::VOICE_MICROPHONE_DENIED),
        (Unavailable::NoMicrophone, words::VOICE_NO_MICROPHONE),
        (Unavailable::NotHere, words::VOICE_NOT_HERE),
        (Unavailable::NoBundle, words::VOICE_NO_BUNDLE),
    ] {
        let mut voice = listening("unavailable");
        play(
            "unavailable",
            &mut voice,
            vec![
                (100, heard(1, Heard::Unavailable(why)), "off", false, says),
                (200, Event::Tick, "", false, says),
                (300, scene(Scene::Working), "", false, says),
                (400, Event::Mute, "", false, ""),
                // asked for again: tried again
                (500, Event::Unmute, "start(2)", true, words::LISTENING),
                (600, heard(2, Heard::Unavailable(why)), "off", false, says),
            ],
        );
        assert_eq!(voice.deadline(), None);
    }
    assert!(words::VOICE_NOT_ON_DEVICE.contains("never sends audio to a server"));
    // the system asks the person first: the field says that it waits, then listens or says no
    let mut voice = listening("asking");
    play(
        "asking",
        &mut voice,
        vec![(10, heard(1, Heard::Asking), "", true, words::VOICE_ASKING), (4000, partial(1, "add"), "field(add)", true, "*"), (4100, last(1, "add two"), "field(add two), start(2)", true, words::LISTENING)],
    );
    let mut voice = listening("asking, no");
    play("asking, no", &mut voice, vec![(10, heard(1, Heard::Asking), "", true, words::VOICE_ASKING), (4000, heard(1, Heard::Unavailable(Unavailable::MicrophoneDenied)), "off", false, words::VOICE_MICROPHONE_DENIED)]);
}

/// A take that fails: what was half heard is dropped, the microphone goes off for a moment and comes back. After
/// failures in a row it stays off until the person asks again.
#[test]
fn an_error_and_the_recovery() {
    let mut voice = listening("error");
    play(
        "error",
        &mut voice,
        vec![
            (500, partial(1, "add seven"), "field(add seven)", true, "*"),
            (800, heard(1, Heard::Error("lost".into())), "field(), off", false, words::VOICE_AGAIN),
            (800 + RETRY_MS - 1, Event::Tick, "", false, "*"),
        ],
    );
    assert_eq!(voice.deadline(), Some(800 + RETRY_MS));
    play(
        "error",
        &mut voice,
        vec![
            (800 + RETRY_MS, Event::Tick, "start(2)", true, words::VOICE_AGAIN),
            // heard again: all is well, and nothing of the half-heard words comes back
            (3000, partial(2, "add seven and eight"), "field(add seven and eight)", true, words::LISTENING),
            (3500, last(2, "add seven and eight"), "field(add seven and eight), start(3)", true, words::LISTENING),
        ],
    );
    // failures in a row: after the last one it stays off, with no timer left running
    assert_eq!(ERRORS_MAX, 3);
    let mut voice = listening("errors");
    play(
        "errors",
        &mut voice,
        vec![
            (100, heard(1, Heard::Error("a".into())), "off", false, words::VOICE_AGAIN),
            (100 + RETRY_MS, Event::Tick, "start(2)", true, "*"),
            (2000, heard(2, Heard::Error("a".into())), "off", false, "*"),
            (2000 + RETRY_MS, Event::Tick, "start(3)", true, "*"),
            (4000, heard(3, Heard::Error("a".into())), "off", false, words::VOICE_ERRORS),
            (9000, Event::Tick, "", false, words::VOICE_ERRORS),
        ],
    );
    assert_eq!(voice.deadline(), None);
    play("errors", &mut voice, vec![(9500, Event::Mute, "", false, ""), (9600, Event::Unmute, "start(4)", true, words::LISTENING)]);
    // a failure while the microphone has to be off anyway: no start until it may be on, and no timer in the past
    let mut voice = working("error, then a password");
    play("error, then a password", &mut voice, vec![(100, heard(1, Heard::Error("a".into())), "off", false, "*"), (200, scene(PASSWORD), "", false, words::VOICE_PASSWORD), (100 + RETRY_MS, Event::Tick, "", false, "*")]);
    assert_eq!(voice.deadline(), None);
    play("error, then a password", &mut voice, vec![(5000, scene(Scene::Working), "start(2)", true, "*")]);
}

/// A task never starts by itself: what was said to a task that ended meanwhile waits in the field like everything
/// else that is heard, and the person decides.
#[test]
fn said_to_a_task_that_has_ended() {
    let mut voice = working("ended");
    play(
        "ended",
        &mut voice,
        vec![
            (900, partial(1, "then close"), "field(then close)", true, "*"),
            (1000, scene(Scene::Idle), "", true, "*"),
            (1400, last(1, "then close the window"), "field(then close the window), start(2)", true, words::LISTENING),
            // the next utterance takes its place in the field once it is over, not while it is being said
            (3000, partial(2, "add two and two"), "", true, words::LISTENING),
            (3400, last(2, "add two and two"), "field(add two and two), start(3)", true, "*"),
        ],
    );
    // "stop" to a task that has ended is nothing
    let mut voice = working("ended, stop");
    play("ended, stop", &mut voice, vec![(900, partial(1, "stop"), "field(stop)", true, "*"), (1000, scene(Scene::Idle), "", true, "*"), (1400, last(1, "stop"), "field(), start(2)", true, words::LISTENING)]);
    // begun with no task, ended in one (the person typed a task meanwhile): it waits, and would be an instruction
    let mut voice = listening("begun idle");
    play("begun idle", &mut voice, vec![(900, partial(1, "use tabs"), "field(use tabs)", true, "*"), (1000, scene(Scene::Working), "", true, "*"), (1400, last(1, "use tabs"), "field(use tabs), start(2)", true, "*")]);
}

/// The phrases are in one table, by language; what is compared is the utterance in lower case without punctuation
/// around it.
#[test]
fn the_phrases() {
    assert_eq!(PHRASES.len(), 2);
    let english = phrases_for(Some("en-GB"));
    assert_eq!((english.stop, english.approve, english.dismiss), (&["stop"][..], &["approve", "yes", "confirm", "go ahead"][..], &["dismiss", "no", "cancel"][..]));
    assert_eq!(english.go, &["go", "send", "start", "do it"][..]);
    // a language without phrases of its own gets the English ones
    for tag in [None, Some("en"), Some("EN_us"), Some("de-DE"), Some("")] {
        assert_eq!(phrases_for(tag), english);
    }
    // Chinese has its own, and the English ones count there too: a recogniser writes an English word as it was said
    let chinese = phrases_for(Some("zh-CN"));
    assert_eq!(phrases_for(Some("zh_TW")), chinese);
    assert!(chinese != english);
    for (list, own) in [(chinese.stop, "停止"), (chinese.approve, "确认"), (chinese.dismiss, "取消"), (chinese.go, "开始")] {
        assert!(list.contains(&own), "{own}");
    }
    for (ours, theirs) in [(chinese.stop, english.stop), (chinese.approve, english.approve), (chinese.dismiss, english.dismiss), (chinese.go, english.go)] {
        assert!(theirs.iter().all(|word| ours.contains(word)), "{theirs:?}");
    }
    // no word means two things
    for phrases in [english, chinese] {
        let all: Vec<&str> = [phrases.stop, phrases.approve, phrases.dismiss, phrases.go].concat();
        let mut once = all.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), all.len(), "{all:?}");
    }
    // Chinese punctuation around a phrase does not count
    for (said, is) in [("停止。", "停止"), ("“开始”！", "开始"), ("取消，", "取消")] {
        assert_eq!(normalise(said), is);
    }
    for (said, is) in [("Yes.", "yes"), ("  GO   ahead!! ", "go ahead"), ("\u{201c}Stop\u{201d}", "stop"), ("no, thanks", "no, thanks"), ("...", ""), ("d\u{e9}j\u{e0} vu?", "d\u{e9}j\u{e0} vu")] {
        assert_eq!(normalise(said), is);
    }
}

/// What the window shows is what voice goes by.
#[test]
fn the_scene_of_a_view() {
    let mut panel = Panel::new();
    panel.own_action_ms = 0;
    assert_eq!(Scene::of(&panel.view()), Scene::Idle);
    panel.step(0, Input::Submit("go".into()));
    assert_eq!(Scene::of(&panel.view()), Scene::Working);
    let need = |kind: &str| Input::from_event("need", &desksteer::json::Json::parse(&format!(r#"{{"need": "{kind}", "name": "x", "frame": null}}"#)).unwrap()).unwrap();
    panel.step(10, need("confirm"));
    assert_eq!((panel.view().asking, Scene::of(&panel.view())), (Some((AskKind::Click, 1)), Scene::Question(AskKind::Click, 1)));
    panel.step(20, Input::Approve);
    assert_eq!((panel.view().asking, Scene::of(&panel.view())), (None, Scene::Working));
    // every question has its own number: the second is not the first
    panel.step(30, need("password"));
    assert_eq!(Scene::of(&panel.view()), Scene::Question(AskKind::Password, 2));
    panel.step(40, Input::Continue);
    panel.step(50, Input::Activity);
    assert_eq!((panel.view().kind, Scene::of(&panel.view())), (Kind::Paused, Scene::Paused));
    panel.step(60, Input::ToggleWindow);
    assert_eq!(Scene::of(&panel.view()), Scene::Minimised { busy: true });
    panel.step(70, Input::End { stop: "done".into(), done_said: None, fail_said: None, error: None });
    assert_eq!(Scene::of(&panel.view()), Scene::Minimised { busy: false });
    panel.step(80, Input::ToggleWindow);
    assert_eq!((panel.view().kind, Scene::of(&panel.view())), (Kind::Done, Scene::Idle));
    let mut panel = Panel::new();
    panel.step(0, Input::Setup(Some("set this".into())));
    assert_eq!(Scene::of(&panel.view()), Scene::Setup);
}

/// What is heard is never sent by itself (the first people who tried voice said a sentence in Chinese to a
/// recogniser that listened for English: it heard other words, and a task started with them). The words wait in the
/// field. "go" or Return sends them, saying it again replaces them, "cancel" drops them.
#[test]
fn heard_words_wait_for_a_yes() {
    let waiting = phrases_for(None).waiting;
    assert!(waiting.contains("Return") && waiting.contains("\u{201c}go\u{201d}") && waiting.contains("\u{201c}cancel\u{201d}"));
    // the words wait, and the line above the field says how to send them
    let mut voice = listening("go");
    assert_eq!(voice.shown().hint, "");
    play("go", &mut voice, vec![(500, partial(1, "I went down"), "field(I went down)", true, "*"), (900, last(1, "I went down Junction"), "field(I went down Junction), start(2)", true, "*")]);
    assert_eq!(voice.shown().hint, waiting);
    // said again: heard in the line above while it is said (the field may hold the person's corrections), then in
    // the field in place of what waited
    play("go", &mut voice, vec![(2000, partial(2, "type hello"), "", true, "*")]);
    assert_eq!(voice.shown().hint, "Heard: type hello");
    play("go", &mut voice, vec![(2400, last(2, "type hello in the document"), "field(type hello in the document), start(3)", true, "*")]);
    assert_eq!(voice.shown().hint, waiting);
    // "go": what the field holds is sent, as Return would send it; the field is the window's to empty
    play("go", &mut voice, vec![(4000, partial(3, "Go"), "", true, "*"), (4300, last(3, "Go."), "send, start(4)", true, words::LISTENING)]);
    assert_eq!(voice.shown().hint, "");
    // with nothing waiting, "go" is a word of command with nothing to command: dropped, like "stop" with no task
    play("go", &mut voice, vec![(6000, last(4, "go"), "field(), start(5)", true, words::LISTENING)]);

    // "cancel" drops what waits
    let mut voice = listening("cancel");
    play("cancel", &mut voice, vec![(900, last(1, "I went down Junction"), "field(I went down Junction), start(2)", true, "*"), (2500, last(2, "Cancel."), "field(), start(3)", true, words::LISTENING)]);
    assert_eq!(voice.shown().hint, "");
    // Return: the window says that the words were taken, and nothing waits any more
    let mut voice = listening("return");
    play("return", &mut voice, vec![(900, last(1, "add two"), "field(add two), start(2)", true, "*"), (1500, Event::Taken, "", true, "*")]);
    assert_eq!(voice.shown().hint, "");
    play("return", &mut voice, vec![(1600, scene(Scene::Working), "", true, "*"), (3000, partial(2, "use tabs"), "field(use tabs)", true, "*")]);

    // an instruction for a running task waits in the same way, and "go" sends it
    let mut voice = working("instruction");
    play("instruction", &mut voice, vec![(900, last(1, "use the other one"), "field(use the other one), start(2)", true, "*"), (2000, last(2, "go"), "send, start(3)", true, "*")]);
    // "stop" stops the task at once, waiting words or not, and leaves them where they are
    let mut voice = working("stop while waiting");
    play("stop while waiting", &mut voice, vec![(900, last(1, "use the other one"), "field(use the other one), start(2)", true, "*"), (2000, partial(2, "stop"), "", true, "*"), (2200, last(2, "Stop."), "stop, start(3)", true, "*")]);
    assert_eq!(voice.shown().hint, waiting);
    // at a question "go" is no answer: it neither approves nor dismisses, and it sends nothing
    let mut voice = working("go at a question");
    play(
        "go at a question",
        &mut voice,
        vec![(900, last(1, "use the other one"), "field(use the other one), start(2)", true, "*"), (1000, scene(CLICK), "start(3)", true, "*"), (1000 + LEAD, partial(3, "go"), "", true, "*"), (1900, last(3, "go"), "start(4)", true, words::VOICE_IGNORED)],
    );
    // the microphone switched off: the words stay in the field, the line above is the window's own again
    let mut voice = listening("muted");
    play("muted", &mut voice, vec![(900, last(1, "add two"), "field(add two), start(2)", true, "*"), (1500, partial(2, "and"), "", true, "*"), (1600, Event::Mute, "off", false, "")]);
    assert_eq!(voice.shown().hint, "");
}

/// The same with a recogniser that listens for Chinese: its own words for go, cancel and stop, and the English ones.
#[test]
fn chinese_words_of_command() {
    let unmuted = |name: &str, working: bool| {
        let mut voice = Voice::new(Some("zh-CN"));
        let before = if working { vec![(0, scene(Scene::Working), "", false, "")] } else { Vec::new() };
        play(name, &mut voice, before);
        play(name, &mut voice, vec![(0, Event::Unmute, "start(1)", true, words::LISTENING)]);
        voice
    };
    let mut voice = unmuted("zh", false);
    play("zh", &mut voice, vec![(900, last(1, "在文档里输入 Desksteer test"), "field(在文档里输入 Desksteer test), start(2)", true, "*")]);
    assert!(voice.shown().hint.contains("\u{201c}开始\u{201d}") && voice.shown().hint.contains("\u{201c}取消\u{201d}"));
    play("zh", &mut voice, vec![(2000, last(2, "开始。"), "send, start(3)", true, "*")]);
    let mut voice = unmuted("zh cancel", false);
    play("zh cancel", &mut voice, vec![(900, last(1, "打开计算器"), "field(打开计算器), start(2)", true, "*"), (2000, last(2, "取消"), "field(), start(3)", true, "*")]);
    let mut voice = unmuted("zh, english go", false);
    play("zh, english go", &mut voice, vec![(900, last(1, "打开计算器"), "field(打开计算器), start(2)", true, "*"), (2000, last(2, "Go"), "send, start(3)", true, "*")]);
    for said in ["停止。", "停", "stop"] {
        let mut voice = unmuted("zh stop", true);
        play("zh stop", &mut voice, vec![(900, last(1, said), "stop, field(), start(2)", true, "*")]);
    }
    // a question: "确认" approves, "取消" dismisses
    for (said, answer) in [("确认", "approve"), ("好的。", "approve"), ("取消", "dismiss"), ("不要", "dismiss")] {
        let mut voice = unmuted("zh question", true);
        let outs: &'static str = Box::leak(format!("{answer}, field(), start(3)").into_boxed_str());
        play("zh question", &mut voice, vec![(1000, scene(CLICK), "start(2)", true, "*"), (1000 + LEAD, partial(2, said), Box::leak(format!("field({said})").into_boxed_str()), true, "*"), (1900, last(2, said), outs, true, "*")]);
    }
}

/// Listening with no task and with `voice_start` set to "early", from time 0: take 1.
fn eager(name: &str) -> Voice {
    let mut voice = Voice::new(None);
    voice.set_early(true);
    play(name, &mut voice, vec![(0, Event::Unmute, "start(1)", true, words::LISTENING)]);
    voice
}

fn early_done(n: u64, ok: bool) -> Event {
    Event::EarlyDone { n, ok }
}

const DOWN: &str = "early(1, scroll 500 500 0 600)";

/// Rule 7: a first step that can be taken back is taken while the person is still speaking; the rest waits for a
/// yes, and the model is asked about the rest only.
#[test]
fn a_first_step_while_the_person_speaks() {
    let mut voice = eager("scroll, then more");
    play(
        "scroll, then more",
        &mut voice,
        vec![
            (300, partial(1, "scroll"), "ready, field(scroll)", true, "*"),
            (500, partial(1, "scroll down"), "field(scroll down)", true, "*"),
            (700, partial(1, "scroll down and"), "field(scroll down and)", true, "*"),
            (900, partial(1, "scroll down and then"), "field(scroll down and then), early(1, scroll 500 500 0 600)", true, "*"),
            (1000, early_done(1, true), "", true, "*"),
        ],
    );
    assert_eq!(voice.shown().hint, "Scrolled down. Go on.");
    play(
        "scroll, then more",
        &mut voice,
        vec![
            (1200, partial(1, "Scroll down, and then click Reports"), "field(Scroll down, and then click Reports)", true, "*"),
            (1500, last(1, "Scroll down, and then click Reports."), "field(click Reports.), ahead(click Reports.), start(2)", true, "*"),
            (2500, partial(2, "go"), "", true, "*"),
            (2500 + COMMAND_GAP_MS - 1, Event::Tick, "", true, "*"),
            (2500 + COMMAND_GAP_MS, Event::Tick, "send, start(3)", true, "*"),
        ],
    );

    // two steps, one after the other: the second only when the first is over
    let mut voice = eager("two steps");
    play(
        "two steps",
        &mut voice,
        vec![
            (300, partial(1, "switch to Notes then scroll down then click"), "ready, field(switch to Notes then scroll down then click), early(1, switch Notes)", true, "*"),
            (400, Event::Tick, "", true, "*"),
            (800, early_done(1, true), "early(2, scroll 500 500 0 600)", true, "*"),
            (900, early_done(2, true), "", true, "*"),
            (1000, last(1, "switch to Notes then scroll down then click Save"), "field(click Save), ahead(click Save), start(2)", true, "*"),
        ],
    );
}

/// Words that are one whole step and nothing else: taken after a pause, and nothing waits for a yes afterwards.
#[test]
fn a_whole_utterance_that_is_an_early_step() {
    let mut voice = eager("alone");
    play("alone", &mut voice, vec![(500, partial(1, "scroll down"), "ready, field(scroll down)", true, "*")]);
    assert_eq!(voice.deadline(), Some(500 + EARLY_GAP_MS));
    play(
        "alone",
        &mut voice,
        vec![
            (500 + EARLY_GAP_MS - 1, Event::Tick, "", true, "*"),
            (500 + EARLY_GAP_MS, Event::Tick, DOWN, true, "*"),
            (1100, early_done(1, true), "", true, "*"),
            (500 + GAP, Event::Tick, "field(), start(2)", true, "*"),
        ],
    );
    assert_eq!(voice.deadline(), None);
    // ended by the recogniser before the pause was over, and the step reports back afterwards
    let mut voice = eager("ended first");
    play("ended first", &mut voice, vec![(500, last(1, "Scroll down."), "early(1, scroll 500 500 0 600), start(2)", true, "*"), (700, early_done(1, true), "field()", true, "*")]);
}

/// A step that was not taken: all the words wait for a yes, and no later step is taken from them.
#[test]
fn an_early_step_that_was_not_taken() {
    let said = "switch to Nowhere and scroll down and click Save";
    let mut voice = eager("no such app");
    play(
        "no such app",
        &mut voice,
        vec![
            (300, partial(1, said), Box::leak(format!("ready, field({said}), early(1, switch Nowhere)").into_boxed_str()), true, "*"),
            (400, early_done(1, false), "", true, "*"),
            (900, last(1, said), Box::leak(format!("field({said}), ahead({said}), start(2)").into_boxed_str()), true, "*"),
        ],
    );
    // the words were over before the step was
    let mut voice = eager("late no");
    play("late no", &mut voice, vec![(300, last(1, "switch to Nowhere"), "early(1, switch Nowhere), start(2)", true, "*"), (900, early_done(1, false), "field(switch to Nowhere), ahead(switch to Nowhere)", true, "*")]);
    // late, and the person has sent the field meanwhile: nothing is put into it again
    let mut voice = eager("sent meanwhile");
    play("sent meanwhile", &mut voice, vec![(300, last(1, "scroll down"), "early(1, scroll 500 500 0 600), start(2)", true, "*"), (400, Event::Taken, "", true, "*"), (900, early_done(1, true), "", true, "*")]);
    // the microphone went off in the middle: what comes back belongs to nothing, also not to the next words
    let mut voice = eager("muted");
    play(
        "muted",
        &mut voice,
        vec![
            (300, partial(1, "scroll down and"), "ready, field(scroll down and)", true, "*"),
            (400, partial(1, "scroll down and click"), "field(scroll down and click), early(1, scroll 500 500 0 600)", true, "*"),
            (500, Event::Mute, "field(), off", false, "*"),
            (600, Event::Unmute, "start(2)", true, "*"),
            (700, partial(2, "click Save"), "ready, field(click Save)", true, "*"),
            (800, early_done(1, true), "", true, "*"),
            (900, last(2, "click Save"), "field(click Save), ahead(click Save), start(3)", true, "*"),
        ],
    );
}

/// The recogniser changed the words of a step that was taken: all the words it settled on wait, none is lost.
#[test]
fn words_that_changed_after_the_step() {
    let mut voice = eager("changed");
    play(
        "changed",
        &mut voice,
        vec![
            (300, partial(1, "scroll down and click"), "ready, field(scroll down and click), early(1, scroll 500 500 0 600)", true, "*"),
            (400, early_done(1, true), "", true, "*"),
            (900, last(1, "scroll town and click it"), "field(scroll town and click it), ahead(scroll town and click it), start(2)", true, "*"),
        ],
    );
}

/// What is never early: anything but a scroll and a switch, anything while a task runs or words wait, and anything
/// at all unless it was chosen.
#[test]
fn nothing_else_happens_early() {
    for said in ["click Save and then scroll down", "delete it and then close the window", "press enter then scroll down", "type hello and then press enter"] {
        let mut voice = eager(said);
        let outs: &'static str = Box::leak(format!("ready, field({said})").into_boxed_str());
        play(said, &mut voice, vec![(300, partial(1, said), outs, true, "*"), (300 + EARLY_GAP_MS, Event::Tick, "", true, "*")]);
    }
    // while a task runs, words are for the task
    let mut voice = Voice::new(None);
    voice.set_early(true);
    play(
        "task",
        &mut voice,
        vec![
            (0, scene(Scene::Working), "", false, ""),
            (0, Event::Unmute, "start(1)", true, words::LISTENING),
            (300, partial(1, "scroll down and click"), "field(scroll down and click)", true, "*"),
            (900, last(1, "scroll down"), "field(scroll down), start(2)", true, "*"),
        ],
    );
    // while words wait, new ones only replace them; and "cancel" drops them and what was asked about them
    let mut voice = eager("waiting");
    play(
        "waiting",
        &mut voice,
        vec![
            (300, last(1, "click Save"), "field(click Save), ahead(click Save), start(2)", true, "*"),
            (900, partial(2, "scroll down and click"), "", true, "*"),
            (1500, last(2, "scroll down and click Open"), "field(scroll down and click Open), ahead(scroll down and click Open), start(3)", true, "*"),
            (2500, last(3, "cancel"), "ahead(), field(), start(4)", true, "*"),
        ],
    );
    // not chosen: the words wait for a yes, all of them, as before
    let mut voice = listening("not chosen");
    play(
        "not chosen",
        &mut voice,
        vec![(300, partial(1, "scroll down and click"), "field(scroll down and click)", true, "*"), (900, last(1, "scroll down"), "field(scroll down), start(2)", true, "*"), (1500, partial(2, "go"), "", true, "*")],
    );
    assert_eq!(voice.deadline(), Some(1500 + GAP), "go takes its time as before");
}

/// "stop" does not wait for the whole pause; a sentence that begins with it is a sentence.
#[test]
fn stop_counts_sooner() {
    let mut voice = working("stop");
    play("stop", &mut voice, vec![(1000, partial(1, "stop"), "field(stop)", true, "*"), (1000 + COMMAND_GAP_MS - 1, Event::Tick, "", true, "*"), (1000 + COMMAND_GAP_MS, Event::Tick, "stop, field(), start(2)", true, "*")]);
    let mut voice = working("a sentence");
    play(
        "a sentence",
        &mut voice,
        vec![(1000, partial(1, "stop"), "field(stop)", true, "*"), (1300, partial(1, "stop at the second one"), "field(stop at the second one)", true, "*"), (1300 + COMMAND_GAP_MS, Event::Tick, "", true, "*")],
    );
    assert_eq!(voice.deadline(), Some(1300 + GAP));
}
