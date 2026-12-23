//! The floating window's logic (`desksteer::panel`): tables of inputs with the effects and the view each must give.
//! No window, no clock: the times in the tables are the only time there is.

mod common;

use desksteer::agent_loop::Need;
use desksteer::json::Json;
use desksteer::panel::{words, Ask, AskKind, Corner, Did, Effect, Frame, Input, Kind, Mode, Panel, Press, Speed, ESC_MS, HOLD_MS, OWN_ACTION_MS, REST_MS};

/// An effect as a table writes it.
fn show(effect: &Effect) -> String {
    match effect {
        Effect::StartTask(text) => format!("start({text})"),
        Effect::Say(text) => format!("say({text})"),
        Effect::RaiseStop => "stop".to_string(),
        Effect::Answer(answer) => format!("answer({})", answer.name()),
        Effect::ShowPointer { frame, .. } => format!("pointer({} {} {} {})", frame.x, frame.y, frame.w, frame.h),
        Effect::HidePointer => "no-pointer".to_string(),
        Effect::Hold(on) => format!("hold({})", if *on { "on" } else { "off" }),
        Effect::ClearDraft => "clear".to_string(),
        Effect::Draft(text) => format!("draft({text})"),
    }
}

/// One line of a table: when, what comes in, the effects it must give, the kind of view afterwards, and the view's
/// note ("*": any).
type Row = (u64, Input, &'static str, Kind, &'static str);

/// Run a table on a panel; every line is checked.
fn play(name: &str, panel: &mut Panel, rows: Vec<Row>) {
    for (i, (at, input, effects, kind, note)) in rows.into_iter().enumerate() {
        let what = format!("{name}, line {} ({input:?} at {at})", i + 1);
        let got: Vec<String> = panel.step(at, input).iter().map(show).collect();
        assert_eq!(got.join(", "), effects, "{what}: effects");
        let view = panel.view();
        assert_eq!(view.kind, kind, "{what}: kind");
        if note != "*" {
            assert_eq!(view.note, note, "{what}: note");
        }
        // what the view shows of the pointer is what the effects said
        assert!(view.kind == Kind::YourTurn || view.pointer.is_none(), "{what}: a pointer without a question");
    }
}

fn table(name: &str, rows: Vec<Row>) -> Panel {
    let mut panel = Panel::new();
    play(name, &mut panel, rows);
    panel
}

fn submit(text: &str) -> Input {
    Input::Submit(text.to_string())
}

fn did(line: &str, kind: &str, hit: Option<&str>) -> Input {
    Input::Command(Did { line: line.to_string(), kind: kind.to_string(), hit: hit.map(str::to_string) })
}

fn clicked() -> Input {
    did("click #af", "click", Some("button \"7\""))
}

fn end(stop: &str, said: Option<&str>) -> Input {
    Input::End { stop: stop.to_string(), done_said: said.map(str::to_string), fail_said: None, error: None }
}

/// The end of a task on an error, with what the loop said went wrong.
fn broke(error: &str) -> Input {
    Input::End { stop: "error".to_string(), done_said: None, fail_said: None, error: Some(error.to_string()) }
}

/// The end of a task the model gave up on, with the reason it wrote.
fn gave_up(reason: Option<&str>) -> Input {
    Input::End { stop: "fail".to_string(), done_said: None, fail_said: reason.map(str::to_string), error: None }
}

fn need_end(answer: &str) -> Input {
    Input::NeedEnd { answer: answer.to_string(), password: false }
}

const SEND: Frame = Frame { x: 520.0, y: 250.0, w: 80.0, h: 30.0 };

fn ask_click() -> Input {
    Input::Need(Ask { kind: AskKind::Click, line: Some("click #ae".to_string()), name: "Send".to_string(), frame: Some(SEND), controls: Vec::new() })
}

fn ask_password() -> Input {
    Input::Need(Ask { kind: AskKind::Password, line: None, name: "Passcode".to_string(), frame: Some(Frame { x: 120.0, y: 280.0, w: 300.0, h: 24.0 }), controls: Vec::new() })
}

fn ask_key() -> Input {
    Input::Need(Ask { kind: AskKind::Key, line: Some("press Enter".to_string()), name: "return".to_string(), frame: None, controls: vec!["Send".to_string(), "Pay".to_string()] })
}

const CLICK_NOTE: &str = "Allow a click on \u{201c}Send\u{201d}?";
const PASSWORD_NOTE: &str = "Enter the password in \u{201c}Passcode\u{201d} yourself, then press Continue. It is never typed for you.";
const KEY_NOTE: &str = "Allow the Return key? It may press \u{201c}Send\u{201d}, \u{201c}Pay\u{201d}.";
const CLICKED: &str = "Clicked button \"7\".";

/// A panel with a task running, at time 100.
fn working(name: &str) -> Panel {
    table(name, vec![(0, submit("press 4"), "start(press 4)", Kind::Working, words::STARTING), (100, Input::Turn, "", Kind::Working, words::LOOKING)])
}

fn buttons(panel: &Panel) -> Vec<(Press, &'static str, bool)> {
    panel.view().buttons.iter().map(|b| (b.press, b.label, b.enabled)).collect()
}

#[test]
fn a_task_from_the_first_text_to_ready_again() {
    let panel = Panel::new();
    let view = panel.view();
    assert_eq!((view.visible, view.kind, view.busy, view.corner, view.mode, view.speed), (true, Kind::Idle, false, Corner::TopCentre, Mode::Typing, Speed::Fast));
    assert_eq!((view.title.as_str(), view.note.as_str(), view.placeholder, view.buttons.len(), view.pointer, view.waiting), ("Ready", "", "What should I do?", 0, None, 0));
    assert_eq!((panel.pace_ms(), panel.deadline()), (0, None), "actions are sent as today until the person picks a slower speed");

    let mut panel = table(
        "a task",
        vec![
            (0, submit("   "), "", Kind::Idle, ""),
            (0, submit("  press 4 \n"), "start(press 4)", Kind::Working, "Starting."),
            (40, Input::Turn, "", Kind::Working, "Looking at the window."),
            (900, clicked(), "", Kind::Working, CLICKED),
            (950, did("press cmd+q", "reject", None), "", Kind::Working, "Not sent: press cmd+q"),
            (960, did("type \"7+8\"", "type", None), "", Kind::Working, "Sent: type \"7+8\""),
            (970, did("double 100 200", "double", Some("row \"Notes\"")), "", Kind::Working, "Double-clicked row \"Notes\"."),
            (980, did("click 5 5", "click", None), "", Kind::Working, "Sent: click 5 5"),
            (990, Input::Reply, "", Kind::Working, "Sent: click 5 5"),
            (1300, Input::Turn, "", Kind::Working, "Sent: click 5 5"),
            (1900, did("done \"the display shows 15\"", "done", None), "", Kind::Working, "Sent: click 5 5"),
            (1910, Input::Reply, "", Kind::Working, "*"),
            (1920, end("done", Some("the display shows 15")), "no-pointer, hold(off)", Kind::Done, "the display shows 15"),
            (1920 + REST_MS - 1, Input::Tick, "", Kind::Done, "the display shows 15"),
        ],
    );
    assert_eq!((panel.view().title.as_str(), panel.view().busy, panel.deadline()), ("Done", false, Some(1920 + REST_MS)));
    play("a task", &mut panel, vec![(1920 + REST_MS, Input::Tick, "", Kind::Idle, "")]);
    assert_eq!(panel.deadline(), None);
    // the next text starts the next task; from "Done" as well, without waiting for "Ready"
    play("the next", &mut panel, vec![(9000, submit("press 5"), "start(press 5)", Kind::Working, "Starting."), (9500, end("done", None), "no-pointer, hold(off)", Kind::Done, "The task is finished.")]);
    play("the next", &mut panel, vec![(9600, submit("press 6"), "start(press 6)", Kind::Working, "Starting.")]);
}

#[test]
fn the_view_while_working() {
    let panel = working("working");
    let view = panel.view();
    assert_eq!((view.title.as_str(), view.busy, view.placeholder, view.detail), ("Working", true, "Add an instruction", None));
    assert_eq!(buttons(&panel), [(Press::Stop, "Stop", true)]);
    // what the model wrote with done is shown on one line, cut to the line's length
    let mut panel = working("a long done");
    let said = "all\n  done ".repeat(30);
    play("a long done", &mut panel, vec![(200, end("done", Some(&said)), "no-pointer, hold(off)", Kind::Done, "*")]);
    let note = panel.view().note;
    assert!(note.starts_with("all done all done") && note.chars().count() == 80 && !note.contains('\n'), "{note:?}");
}

/// The model wrote fail: the window says that the task was not finished, and shows the reason the model gave.
#[test]
fn a_task_the_model_gave_up_on() {
    let mut panel = working("fail");
    play(
        "fail",
        &mut panel,
        vec![
            (200, clicked(), "", Kind::Working, CLICKED),
            // the command itself is not a step that was sent: the end says what the model wrote
            (900, did("fail \"the list has no file named report.txt\"", "fail", None), "", Kind::Working, CLICKED),
            (910, Input::Reply, "", Kind::Working, CLICKED),
            (920, gave_up(Some("the list has no file named report.txt")), "no-pointer, hold(off)", Kind::Failed, "the list has no file named report.txt"),
            // it stays until the person asks for something else
            (920 + REST_MS + 1, Input::Tick, "", Kind::Failed, "the list has no file named report.txt"),
        ],
    );
    assert_eq!((panel.view().title.as_str(), panel.view().busy, panel.view().buttons.len()), ("Could not finish", false, 0));
    play("the next", &mut panel, vec![(9000, submit("press 5"), "start(press 5)", Kind::Working, "Starting.")]);
    // no reason, or an empty one
    for reason in [None, Some(""), Some(" \n ")] {
        let mut panel = working("no reason");
        play("no reason", &mut panel, vec![(200, gave_up(reason), "no-pointer, hold(off)", Kind::Failed, "The task was not completed. The model gave no reason.")]);
        assert_eq!(panel.view().title, "Could not finish");
    }
    // a long reason is shown on one line, cut to the line's length
    let mut panel = working("a long reason");
    let reason = "the file\n  is gone ".repeat(30);
    play("a long reason", &mut panel, vec![(200, gave_up(Some(&reason)), "no-pointer, hold(off)", Kind::Failed, "*")]);
    let note = panel.view().note;
    assert!(note.starts_with("the file is gone the file") && note.chars().count() == 80 && !note.contains('\n'), "{note:?}");
    // an instruction the task never took goes back into the text field, as at any other end
    let mut panel = working("left over");
    play("left over", &mut panel, vec![(500, submit("also press 5"), "say(also press 5)", Kind::Working, "*"), (600, gave_up(Some("stuck")), "no-pointer, hold(off), draft(also press 5)", Kind::Failed, "stuck")]);
}

#[test]
fn a_text_during_a_task_is_an_instruction_for_it() {
    let mut panel = working("say");
    play(
        "say",
        &mut panel,
        vec![
            (500, submit(" not 4, press 5 "), "say(not 4, press 5)", Kind::Working, "*"),
            (600, submit(""), "", Kind::Working, "*"),
            (700, submit("then stop"), "say(then stop)", Kind::Working, "*"),
        ],
    );
    assert_eq!(panel.view().waiting, 2);
    // the loop picks up one per turn and says so
    play("say", &mut panel, vec![(1500, Input::Said { text: "not 4, press 5".to_string() }, "", Kind::Working, "New instruction: not 4, press 5")]);
    assert_eq!(panel.view().waiting, 1);
    play("say", &mut panel, vec![(2500, Input::Said { text: "then stop".to_string() }, "", Kind::Working, "New instruction: then stop"), (2600, clicked(), "", Kind::Working, CLICKED)]);
    assert_eq!(panel.view().waiting, 0);
}

#[test]
fn what_the_task_never_picked_up_is_not_lost() {
    // the task finished first: what was asked for goes back into the field, and no task starts by itself
    let mut panel = working("left over, done");
    play(
        "left over, done",
        &mut panel,
        vec![
            (500, submit("also press 5"), "say(also press 5)", Kind::Working, "*"),
            (520, submit("and 6"), "say(and 6)", Kind::Working, "*"),
            (600, end("done", Some("4 is pressed")), "no-pointer, hold(off), draft(also press 5 and 6)", Kind::Done, "4 is pressed"),
        ],
    );
    assert_eq!((panel.view().waiting, panel.view().busy), (0, false));
    // Return on that draft is the next task
    play("left over, done", &mut panel, vec![(700, submit("also press 5 and 6"), "start(also press 5 and 6)", Kind::Working, "Starting.")]);
    // the task was stopped or failed: the text goes back into the field
    for (stop, kind) in [("stopped", Kind::Stopped), ("turns", Kind::Failed)] {
        let mut panel = working("left over");
        play("left over", &mut panel, vec![(500, submit("also press 5"), "say(also press 5)", Kind::Working, "*"), (600, end(stop, None), "no-pointer, hold(off), draft(also press 5)", kind, "*")]);
        assert_eq!((panel.view().waiting, panel.view().busy), (0, false));
    }
}

#[test]
fn the_stop_button() {
    let mut panel = working("stop");
    play("stop", &mut panel, vec![(500, Input::Stop, "stop", Kind::Working, "Stopping after this step.")]);
    assert_eq!((panel.view().title.as_str(), buttons(&panel)), ("Stopping", vec![(Press::Stop, "Stop", false)]));
    play(
        "stop",
        &mut panel,
        vec![
            (510, Input::Stop, "", Kind::Working, "*"),
            (520, clicked(), "", Kind::Working, "Stopping after this step."),
            (530, Input::Esc { field_has_text: false }, "", Kind::Working, "Stopping after this step."),
            (540, Input::Esc { field_has_text: false }, "", Kind::Working, "Stopping after this step."),
            (600, end("stopped", None), "no-pointer, hold(off)", Kind::Stopped, "Nothing more was sent."),
            (600 + REST_MS, Input::Tick, "", Kind::Idle, ""),
            // nothing to stop
            (9000, Input::Stop, "", Kind::Idle, ""),
        ],
    );
}

#[test]
fn esc_twice_within_a_second_stops_the_task() {
    let esc = || Input::Esc { field_has_text: false };
    let draft = || Input::Esc { field_has_text: true };
    // twice, a second apart at most
    let mut panel = working("esc");
    play("esc", &mut panel, vec![(1000, esc(), "", Kind::Working, "Press Esc again to stop."), (1000 + ESC_MS, esc(), "stop", Kind::Working, "Stopping after this step.")]);
    // too far apart: the second press is a first one again
    let mut panel = working("esc, slow");
    play(
        "esc, slow",
        &mut panel,
        vec![
            (1000, esc(), "", Kind::Working, "Press Esc again to stop."),
            (1000 + ESC_MS + 1, esc(), "", Kind::Working, "Press Esc again to stop."),
            (3000 + ESC_MS + 2, Input::Tick, "", Kind::Working, "Looking at the window."),
            (9000, esc(), "", Kind::Working, "Press Esc again to stop."),
            (9500, esc(), "stop", Kind::Working, "*"),
        ],
    );
    // with a draft in the field Esc clears the draft and counts for nothing: it takes two more to stop
    let mut panel = working("esc, draft");
    play(
        "esc, draft",
        &mut panel,
        vec![
            (1000, draft(), "clear", Kind::Working, "Looking at the window."),
            (1200, esc(), "", Kind::Working, "Press Esc again to stop."),
            (1400, draft(), "clear", Kind::Working, "Looking at the window."),
            (1600, esc(), "", Kind::Working, "Press Esc again to stop."),
            (1800, esc(), "stop", Kind::Working, "*"),
        ],
    );
    // no task: Esc clears a draft and nothing else
    table("esc, idle", vec![(0, esc(), "", Kind::Idle, ""), (100, esc(), "", Kind::Idle, ""), (200, draft(), "clear", Kind::Idle, "")]);
    // the hint goes away by itself
    let mut panel = working("esc, hint");
    play("esc, hint", &mut panel, vec![(1000, esc(), "", Kind::Working, "Press Esc again to stop.")]);
    assert_eq!(panel.deadline(), Some(1000 + ESC_MS + 1));
}

#[test]
fn the_task_holds_while_the_person_uses_the_computer() {
    let mut panel = working("hold");
    play(
        "hold",
        &mut panel,
        vec![
            (1000, Input::Activity, "hold(on)", Kind::Paused, "You are using the computer. The task goes on when you stop."),
            (1300, Input::Activity, "", Kind::Paused, "*"),
            (1300 + HOLD_MS - 1, Input::Tick, "", Kind::Paused, "*"),
        ],
    );
    assert_eq!((panel.view().title.as_str(), buttons(&panel), panel.deadline()), ("Paused", vec![(Press::Stop, "Stop", true)], Some(1300 + HOLD_MS)));
    play(
        "hold",
        &mut panel,
        vec![
            (1300 + HOLD_MS, Input::Tick, "hold(off)", Kind::Working, "Looking at the window."),
            // any input lets the time pass, not only a tick
            (5000, Input::Activity, "hold(on)", Kind::Paused, "*"),
            (5000 + HOLD_MS, Input::Reply, "hold(off)", Kind::Working, "*"),
            // a stop works while paused
            (7000, Input::Activity, "hold(on)", Kind::Paused, "*"),
            (7100, Input::Stop, "stop, hold(off)", Kind::Working, "Stopping after this step."),
        ],
    );
    // without a task there is nothing to hold; the text that starts one is no reason to hold either
    table(
        "hold, idle",
        vec![
            (0, Input::Activity, "", Kind::Idle, ""),
            (100, Input::Activity, "", Kind::Idle, ""),
            (200, submit("press 4"), "start(press 4)", Kind::Working, "*"),
            (200 + OWN_ACTION_MS - 1, Input::Activity, "", Kind::Working, "*"),
            (200 + OWN_ACTION_MS, Input::Activity, "hold(on)", Kind::Paused, "*"),
        ],
    );
    // the loop's own word that it is holding shows as paused too, whatever this window thinks
    let mut panel = working("hold, the loop's");
    play("hold, the loop's", &mut panel, vec![(500, Input::Hold, "", Kind::Paused, "*"), (900, Input::HoldEnd, "", Kind::Working, "Looking at the window.")]);
}

#[test]
fn the_tasks_own_actions_are_not_the_person() {
    // activity right after an action is its echo
    let mut panel = working("own");
    play(
        "own",
        &mut panel,
        vec![
            (1000, clicked(), "", Kind::Working, CLICKED),
            (1000 + OWN_ACTION_MS - 1, Input::Activity, "", Kind::Working, "*"),
            (1000 + OWN_ACTION_MS, Input::Activity, "hold(on)", Kind::Paused, "*"),
        ],
    );
    // the echo can also be seen before the loop reports the action: the hold it started is taken back
    let mut panel = working("own, early");
    play("own, early", &mut panel, vec![(990, Input::Activity, "hold(on)", Kind::Paused, "*"), (1000, clicked(), "hold(off)", Kind::Working, CLICKED)]);
    // activity that began well before the action is the person's
    let mut panel = working("own, not");
    play("own, not", &mut panel, vec![(500, Input::Activity, "hold(on)", Kind::Paused, "*"), (1000, clicked(), "", Kind::Paused, "*")]);
    // a command that was not sent, a wait, done: no action, nothing to ignore
    let mut panel = working("own, none");
    play("own, none", &mut panel, vec![(1000, did("press cmd+q", "reject", None), "", Kind::Working, "*"), (1001, Input::Activity, "hold(on)", Kind::Paused, "*")]);
    // a shell that knows its own events and the Driver's from the person's turns the window off
    let mut panel = working("own, off");
    panel.own_action_ms = 0;
    play("own, off", &mut panel, vec![(1000, clicked(), "", Kind::Working, "*"), (1001, Input::Activity, "hold(on)", Kind::Paused, "*")]);
}

#[test]
fn a_click_that_waits_for_a_yes() {
    let mut panel = working("click");
    play("click", &mut panel, vec![(1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE)]);
    let view = panel.view();
    assert_eq!((view.title.as_str(), view.detail.as_deref(), view.busy), ("Your turn", Some("click #ae"), true));
    assert_eq!(view.pointer.as_ref().map(|p| (p.frame, p.note.as_str())), Some((SEND, "The click would land here.")));
    assert_eq!(buttons(&panel), [(Press::Dismiss, "Dismiss", true), (Press::Approve, "Approve", true)]);
    play(
        "click",
        &mut panel,
        vec![
            // the buttons of the other question are not there
            (1100, Input::Continue, "", Kind::YourTurn, CLICK_NOTE),
            (1200, Input::Skip, "", Kind::YourTurn, CLICK_NOTE),
            (2000, Input::Approve, "answer(proceed), no-pointer", Kind::Working, "Checking the window before going on."),
            (2100, need_end("proceed"), "", Kind::Working, "Checking the window before going on."),
            (2150, did("click #ae", "click", Some("button \"Send\"")), "", Kind::Working, "Clicked button \"Send\"."),
        ],
    );
    assert_eq!(buttons(&panel), [(Press::Stop, "Stop", true)]);
    // a no
    let mut panel = working("click, no");
    play(
        "click, no",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (2000, Input::Dismiss, "answer(decline), no-pointer", Kind::Working, "Not sent."),
            (2010, need_end("decline"), "", Kind::Working, "Not sent."),
            (2020, did("click #ae", "reject", None), "", Kind::Working, "Not sent: click #ae"),
        ],
    );
}

#[test]
fn a_password_is_the_persons_to_enter() {
    let mut panel = working("password");
    play("password", &mut panel, vec![(1000, ask_password(), "pointer(120 280 300 24)", Kind::YourTurn, PASSWORD_NOTE)]);
    let view = panel.view();
    assert_eq!((view.detail, view.pointer.map(|p| p.note)), (None, Some("Enter your password here.".to_string())));
    assert_eq!(buttons(&panel), [(Press::Skip, "Skip", true), (Press::Continue, "Continue", true)]);
    play(
        "password",
        &mut panel,
        vec![
            // typing the password is the person using the computer: nothing is held, the task waits for them anyway
            (1500, Input::Activity, "", Kind::YourTurn, PASSWORD_NOTE),
            (1600, Input::Approve, "", Kind::YourTurn, PASSWORD_NOTE),
            (1700, Input::Dismiss, "", Kind::YourTurn, PASSWORD_NOTE),
            (3000, Input::Continue, "answer(proceed), no-pointer", Kind::Working, "Checking the window before going on."),
            (3100, Input::NeedEnd { answer: "proceed".to_string(), password: true }, "", Kind::Working, "Going on."),
        ],
    );
    // the field is gone when the loop looks again (the person signed in): nothing to complain about
    let mut panel = working("password, gone");
    play(
        "password, gone",
        &mut panel,
        vec![
            (1000, ask_password(), "pointer(120 280 300 24)", Kind::YourTurn, PASSWORD_NOTE),
            (3000, Input::Continue, "answer(proceed), no-pointer", Kind::Working, "*"),
            (3100, Input::NeedEnd { answer: "stale".to_string(), password: true }, "", Kind::Working, "Going on."),
        ],
    );
    let mut panel = working("password, skip");
    play(
        "password, skip",
        &mut panel,
        vec![
            (1000, ask_password(), "pointer(120 280 300 24)", Kind::YourTurn, PASSWORD_NOTE),
            (3000, Input::Skip, "answer(decline), no-pointer", Kind::Working, "Going on without the password."),
            (3100, Input::NeedEnd { answer: "decline".to_string(), password: true }, "", Kind::Working, "Going on without the password."),
        ],
    );
}

#[test]
fn a_key_that_waits_for_a_yes_points_at_nothing() {
    let mut panel = working("key");
    play("key", &mut panel, vec![(1000, ask_key(), "", Kind::YourTurn, KEY_NOTE)]);
    assert_eq!((panel.view().pointer, panel.view().detail.as_deref()), (None, Some("press Enter")));
    assert_eq!(buttons(&panel), [(Press::Dismiss, "Dismiss", true), (Press::Approve, "Approve", true)]);
    play("key", &mut panel, vec![(2000, Input::Approve, "answer(proceed)", Kind::Working, "*")]);
    // the other keys and a typed line break, in words
    let note = |line: &str, name: &str, controls: &[&str]| {
        let ask = Ask { kind: AskKind::Key, line: Some(line.to_string()), name: name.to_string(), frame: None, controls: controls.iter().map(|c| c.to_string()).collect() };
        let mut panel = working("key notes");
        panel.step(1000, Input::Need(ask));
        panel.view().note
    };
    assert_eq!(note("press cmd+Enter", "cmd+return", &[]), "Allow Command-Return? It usually sends or submits.");
    assert_eq!(note("press cmd+Backspace", "cmd+delete", &[]), "Allow Command-Delete? It usually deletes.");
    assert_eq!(note("type \"hi\\n\"", "return", &["Send"]), "Allow this text? It ends with Return. It may press \u{201c}Send\u{201d}.");
    // names from the window are shown on one line
    assert_eq!(note("press Enter", "return", &["Send\nnow"]), "Allow the Return key? It may press \u{201c}Send now\u{201d}.");
}

#[test]
fn a_question_stays_in_sight() {
    // the shortcut and the X put the window away and bring it back, and the task goes on
    let mut panel = working("window");
    play("window", &mut panel, vec![(500, Input::ToggleWindow, "", Kind::Minimised, "*")]);
    assert_eq!((panel.view().visible, panel.view().busy), (false, true));
    play("window", &mut panel, vec![(600, clicked(), "", Kind::Minimised, CLICKED), (700, Input::Close, "", Kind::Minimised, "*"), (800, Input::ToggleWindow, "", Kind::Working, CLICKED), (900, Input::Close, "", Kind::Minimised, "*")]);
    // a question brings it back, and neither of the two can put it away while the question is open
    play(
        "window",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (1100, Input::ToggleWindow, "", Kind::YourTurn, CLICK_NOTE),
            (1200, Input::Close, "", Kind::YourTurn, CLICK_NOTE),
            (1300, Input::Approve, "answer(proceed), no-pointer", Kind::Working, "*"),
            (1400, Input::ToggleWindow, "", Kind::Minimised, "*"),
        ],
    );
    assert!(panel.view().pointer.is_none());
    // put away, the end of a task leaves it there
    play("window", &mut panel, vec![(2000, end("done", Some("sent")), "no-pointer, hold(off)", Kind::Minimised, "sent")]);
    assert_eq!((panel.view().visible, panel.view().busy), (false, false));
}

#[test]
fn a_question_while_the_person_is_using_the_computer() {
    let mut panel = working("need while paused");
    play(
        "need while paused",
        &mut panel,
        vec![
            (1000, Input::Activity, "hold(on)", Kind::Paused, "*"),
            // the question is asked at once; the task waits for the answer, not for the mouse to rest
            (1200, ask_click(), "pointer(520 250 80 30), hold(off)", Kind::YourTurn, CLICK_NOTE),
            (1300, Input::Activity, "", Kind::YourTurn, CLICK_NOTE),
            (1400, Input::Activity, "", Kind::YourTurn, CLICK_NOTE),
            // the press of the button is not "using the computer" either, nor what the mouse does right after it
            (1500, Input::Approve, "answer(proceed), no-pointer", Kind::Working, "Checking the window before going on."),
            (1500 + OWN_ACTION_MS - 1, Input::Activity, "", Kind::Working, "*"),
            // but the person who goes on working is held for as before
            (1500 + OWN_ACTION_MS, Input::Activity, "hold(on)", Kind::Paused, "*"),
            (1700 + OWN_ACTION_MS, Input::Hold, "", Kind::Paused, "*"),
            (1500 + OWN_ACTION_MS + HOLD_MS, Input::Tick, "hold(off)", Kind::Paused, "*"),
            (3000, Input::HoldEnd, "", Kind::Working, "*"),
            (3100, need_end("proceed"), "", Kind::Working, "*"),
        ],
    );
    // the question ends without an answer from this window while the person is still busy: the hold is back
    let mut panel = working("need ends while active");
    play(
        "need ends while active",
        &mut panel,
        vec![
            (1000, ask_key(), "", Kind::YourTurn, KEY_NOTE),
            (1900, Input::Activity, "", Kind::YourTurn, KEY_NOTE),
            (2000, need_end("decline"), "hold(on)", Kind::Paused, "*"),
        ],
    );
}

#[test]
fn a_stop_while_a_question_is_open() {
    // the loop is waiting for an answer: the stop is that answer, and the flag is raised as well
    let mut panel = working("stop in your turn");
    play(
        "stop in your turn",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (1500, Input::Stop, "stop, answer(stop), no-pointer", Kind::Working, "Stopping after this step."),
            (1510, Input::Approve, "", Kind::Working, "Stopping after this step."),
            (1520, need_end("stop"), "", Kind::Working, "Stopping after this step."),
            (1530, end("stopped", None), "no-pointer, hold(off)", Kind::Stopped, "Nothing more was sent."),
        ],
    );
    // Esc twice does the same; one Esc does not answer the question
    let mut panel = working("esc in your turn");
    play(
        "esc in your turn",
        &mut panel,
        vec![
            (1000, ask_password(), "pointer(120 280 300 24)", Kind::YourTurn, PASSWORD_NOTE),
            (1500, Input::Esc { field_has_text: false }, "", Kind::YourTurn, "Press Esc again to stop."),
            (1900, Input::Esc { field_has_text: false }, "stop, answer(stop), no-pointer", Kind::Working, "Stopping after this step."),
        ],
    );
    // a text while a question is open is an instruction for later; the question stays
    let mut panel = working("say in your turn");
    play("say in your turn", &mut panel, vec![(1000, ask_key(), "", Kind::YourTurn, KEY_NOTE), (1100, submit("use the other form"), "say(use the other form)", Kind::YourTurn, KEY_NOTE)]);
    assert_eq!(panel.view().waiting, 1);
}

#[test]
fn the_end_of_a_task_clears_the_pointer_and_the_hold() {
    // while a pointer is shown
    let mut panel = working("end with a pointer");
    play(
        "end with a pointer",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (1500, end("window_gone: window read failed", None), "no-pointer, hold(off)", Kind::Failed, "The window is gone."),
            // a late press of the button that is no longer there
            (1600, Input::Approve, "", Kind::Failed, "The window is gone."),
            (1700, Input::Dismiss, "", Kind::Failed, "The window is gone."),
        ],
    );
    assert_eq!((panel.view().pointer, panel.view().title.as_str(), panel.view().busy, buttons(&panel).len()), (None, "Could not finish", false, 0));
    // a failure stays until the next text
    play("end with a pointer", &mut panel, vec![(1700 + 10 * REST_MS, Input::Tick, "", Kind::Failed, "*"), (90_000, submit("again"), "start(again)", Kind::Working, "*")]);
    // while the hold is on: told once more, and activity after the end holds nothing
    let mut panel = working("end while paused");
    play(
        "end while paused",
        &mut panel,
        vec![
            (1000, Input::Activity, "hold(on)", Kind::Paused, "*"),
            (1100, Input::Hold, "", Kind::Paused, "*"),
            (1200, end("stopped", None), "no-pointer, hold(off)", Kind::Stopped, "*"),
            (1300, Input::Activity, "", Kind::Stopped, "*"),
            (1300 + HOLD_MS, Input::Tick, "", Kind::Stopped, "*"),
        ],
    );
    // every way a task can end, in words
    for (stop, note) in [
        ("turns", "The task was not finished within its turns."),
        ("time", "The task was not finished within its time."),
        ("error", "The model or the desktop could not be reached."),
        ("window_gone", "The window is gone."),
        ("unreadable", "The window is there, but Desksteer could not read what is in it, so nothing was done. Try again in a moment. If it stays like this, macOS may not let Desksteer control this app."),
        ("outside: a window of Mail appeared", "A window of another app appeared, so the task stopped."),
        ("left: the window shows 'Saving'", "The window shows something else now, so the task stopped."),
        ("something new", "The task could not go on."),
    ] {
        let mut panel = working("ends");
        play("ends", &mut panel, vec![(1000, end(stop, None), "no-pointer, hold(off)", Kind::Failed, note)]);
    }
    // an error says which side it was: the model's, with the status and the server's own words, or the desktop's
    for (error, note) in [
        (
            r#"endpoint HTTP 400: {"error": {"message": "At most 0 image(s) may be provided in one prompt.", "type": "BadRequestError"}}"#,
            "This model does not take pictures, and Desksteer sends one of the window with every request. Choose a model that takes images. It says: At most 0 image(s) may be provided in one prompt.",
        ),
        (r#"endpoint HTTP 400: {"error": {"message": "This model's maximum context length is 4096 tokens."#, "The model endpoint answered 400. It says: This model's maximum context length is 4096 tokens."),
        ("endpoint HTTP 500: out of memory", "The model endpoint answered 500. It says: out of memory"),
        ("endpoint HTTP 429: too many images in flight", "The model endpoint answered 429. It says: too many images in flight"),
        ("endpoint HTTP 502: ", "The model endpoint answered 502."),
        ("endpoint HTTP 401: {\"error\": \"bad key\"}", "The key was not accepted."),
        ("endpoint request failed: connection reset", "The connection to the model endpoint was lost."),
        ("endpoint stream broke: unexpected end of file", "The connection to the model endpoint was lost."),
        ("endpoint sent a line that is not JSON: at 3", "The model endpoint sent a reply that Desksteer cannot read."),
        ("the Driver did not answer: get_window_state of \"Secret plans\"", "Cua Driver stopped answering, so the window could not be read or operated."),
        ("", "The model or the desktop could not be reached."),
    ] {
        let mut panel = working("broke");
        play("broke", &mut panel, vec![(1000, broke(error), "no-pointer, hold(off)", Kind::Failed, note)]);
    }
    // the session's own end when the conversation with the Driver broke: the reason follows the word
    let mut panel = working("driver");
    play("driver", &mut panel, vec![(1000, end("error: broken pipe", None), "no-pointer, hold(off)", Kind::Failed, "Cua Driver stopped answering, so the window could not be read or operated.")]);
    let ended = Json::parse(r#"{"stop": "error", "error": "endpoint HTTP 500: out of memory"}"#).unwrap();
    assert_eq!(Input::from_event("end", &ended), Some(broke("endpoint HTTP 500: out of memory")));
}

#[test]
fn a_yes_that_came_too_late() {
    // the window changed while the person decided: the loop says so, and a second press of Approve is nothing
    let mut panel = working("stale");
    play(
        "stale",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (4000, Input::Approve, "answer(proceed), no-pointer", Kind::Working, "Checking the window before going on."),
            (4100, need_end("stale"), "", Kind::Working, "The window changed while you were deciding. Looking again."),
            (4150, Input::Approve, "", Kind::Working, "The window changed while you were deciding. Looking again."),
            (4200, did("click #ae", "reject", None), "", Kind::Working, "Not sent: click #ae"),
            // the model looks again and the question comes back, for the control where it is now
            (6000, Input::Need(Ask { kind: AskKind::Click, line: Some("click #ae".to_string()), name: "Send".to_string(), frame: Some(Frame { x: 560.0, ..SEND }), controls: Vec::new() }), "pointer(560 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (7000, Input::Approve, "answer(proceed), no-pointer", Kind::Working, "*"),
        ],
    );
    // the question was ended by the loop before any answer from this window: the pointer goes, a late yes is nothing
    let mut panel = working("stale, unanswered");
    play(
        "stale, unanswered",
        &mut panel,
        vec![
            (1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE),
            (1100, need_end("stale"), "no-pointer", Kind::Working, "The window changed while you were deciding. Looking again."),
            (1200, Input::Approve, "", Kind::Working, "*"),
            (1300, Input::Dismiss, "", Kind::Working, "*"),
        ],
    );
    // a second question replaces the first, pointer and all
    let mut panel = working("two questions");
    play("two questions", &mut panel, vec![(1000, ask_click(), "pointer(520 250 80 30)", Kind::YourTurn, CLICK_NOTE), (1100, ask_password(), "no-pointer, pointer(120 280 300 24)", Kind::YourTurn, PASSWORD_NOTE)]);
}

#[test]
fn where_the_window_sits_and_how_it_listens() {
    let mut panel = Panel::new();
    let drop = |panel: &mut Panel, x: f64, screen_w: f64| {
        assert!(panel.step(0, Input::Drag { x, screen_w }).is_empty());
        panel.view().corner
    };
    for (x, corner) in [(100.0, Corner::TopLeft), (359.0, Corner::TopLeft), (360.0, Corner::TopCentre), (720.0, Corner::TopCentre), (1080.0, Corner::TopCentre), (1081.0, Corner::TopRight), (1440.0, Corner::TopRight), (-50.0, Corner::TopLeft), (5000.0, Corner::TopRight)] {
        assert_eq!(drop(&mut panel, x, 1440.0), corner, "dropped at {x} of 1440");
    }
    // a drop that says nothing about the screen leaves the window where it was
    assert_eq!((drop(&mut panel, 10.0, 0.0), drop(&mut panel, f64::NAN, 1440.0)), (Corner::TopRight, Corner::TopRight));

    assert_eq!((panel.view().mode, panel.view().placeholder), (Mode::Typing, "What should I do?"));
    assert!(panel.step(10, Input::ToggleVoiceTyping).is_empty());
    assert_eq!((panel.view().mode, panel.view().placeholder), (Mode::Voice, "Listening"));
    // what was heard comes in as a text like any other
    play("voice", &mut panel, vec![(20, submit("press 4"), "start(press 4)", Kind::Working, "*")]);
    assert!(panel.step(30, Input::ToggleVoiceTyping).is_empty());
    assert_eq!((panel.view().mode, panel.view().placeholder), (Mode::Typing, "Add an instruction"));

    // three speeds: only the pause after each action
    assert_eq!((Speed::Deliberate.pace_ms(), Speed::Balanced.pace_ms(), Speed::Fast.pace_ms()), (1000, 300, 0));
    assert_eq!((Speed::Deliberate.label(), Speed::Balanced.label(), Speed::Fast.label()), ("Deliberate", "Balanced", "Fast"));
    assert!(panel.step(40, Input::Speed(Speed::Deliberate)).is_empty());
    assert_eq!((panel.view().speed, panel.pace_ms()), (Speed::Deliberate, 1000));
}

/// Relaxed limits are said in the window for as long as they are, whatever else it shows; nothing else changes.
#[test]
fn the_mark_for_relaxed_limits() {
    let mut panel = Panel::new();
    assert_eq!(panel.view().mark, "", "not relaxed unless the window is told so");
    let before = panel.view();
    assert!(panel.step(0, Input::Limits { relaxed: true }).is_empty());
    let view = panel.view();
    assert_eq!((view.mark, view.kind, view.title.as_str(), view.note.as_str()), ("Relaxed limits", Kind::Idle, words::READY, ""));
    assert_eq!(desksteer::panel::View { mark: "", ..view }, before, "the mark is all that changed");
    // through a task, a question and the end of it
    play(
        "relaxed",
        &mut panel,
        vec![(10, submit("sign in"), "start(sign in)", Kind::Working, "*"), (20, ask_password(), "pointer(120 280 300 24)", Kind::YourTurn, "*"), (30, Input::Continue, "answer(proceed), no-pointer", Kind::Working, "*")],
    );
    assert_eq!(panel.view().mark, words::RELAXED_MARK);
    panel.step(40, end("done", Some("signed in")));
    assert_eq!((panel.view().kind, panel.view().mark), (Kind::Done, words::RELAXED_MARK));
    // put away, the pill has the title only; the view still carries the mark
    panel.step(50, Input::ToggleWindow);
    assert_eq!((panel.view().kind, panel.view().mark), (Kind::Minimised, words::RELAXED_MARK));
    assert!(panel.step(60, Input::Limits { relaxed: false }).is_empty());
    assert_eq!(panel.view().mark, "");
}

#[test]
fn a_task_this_window_did_not_start() {
    table("adopted", vec![(0, Input::Turn, "", Kind::Working, "Looking at the window."), (10, Input::Stop, "stop", Kind::Working, "*")]);
    table("adopted at a question", vec![(0, ask_key(), "", Kind::YourTurn, KEY_NOTE), (10, Input::Dismiss, "answer(decline)", Kind::Working, "Not sent.")]);
}

/// The loop's needs and its "need" events give the same question.
#[test]
fn a_need_as_the_window_asks_it() {
    let need = Need { kind: "confirm", line: Some("click #ae".to_string()), name: "Send".to_string(), frame: Json::parse(r#"{"x": 520, "y": 250.5, "w": 80, "h": 30}"#).unwrap(), pid: Json::Int(510), window_id: Json::Int(3), app: Json::from("Notes"), controls: None };
    let ask = Ask::of(&need);
    assert_eq!(ask, Ask { kind: AskKind::Click, line: Some("click #ae".to_string()), name: "Send".to_string(), frame: Some(Frame { x: 520.0, y: 250.5, w: 80.0, h: 30.0 }), controls: Vec::new() });
    assert_eq!(Input::from_event("need", &need.to_json()), Some(Input::Need(ask)));
    let key = Need { controls: Some(vec!["Send".to_string()]), frame: Json::Null, name: "return".to_string(), ..need.clone() };
    assert_eq!((Ask::of(&key).kind, Ask::of(&key).frame, Ask::of(&key).controls.len()), (AskKind::Key, None, 1));
    assert_eq!(Input::from_event("need", &key.to_json()), Some(Input::Need(Ask::of(&key))));
    let password = Need { kind: "password", line: None, name: String::new(), ..need.clone() };
    assert_eq!(Ask::of(&password).kind, AskKind::Password);
    assert_eq!(Input::from_event("need", &password.to_json()), Some(Input::Need(Ask::of(&password))));
    // a password field without a name, a control without one, a frame the Driver did not give
    let mut panel = working("no name");
    panel.step(1000, Input::Need(Ask::of(&password)));
    assert_eq!(panel.view().note, "Enter the password yourself, then press Continue. It is never typed for you.");
    let unnamed = Need { name: String::new(), frame: Json::parse(r#"{"x": 1}"#).unwrap(), ..need };
    let effects = panel.step(2000, Input::Need(Ask::of(&unnamed)));
    assert_eq!((panel.view().note.as_str(), panel.view().pointer, effects), ("Allow this click? It may send, delete or pay.", None, vec![Effect::HidePointer]));
    // the other events
    let event = |kind: &str, data: &str| Input::from_event(kind, &Json::parse(data).unwrap());
    assert_eq!(event("turn", r#"{"turn": 1, "read_ms": 3.0, "elements": 7}"#), Some(Input::Turn));
    assert_eq!(event("command", r#"{"line": "click #af", "kind": "click", "args": [], "hit": "button \"7\""}"#), Some(clicked()));
    assert_eq!(event("need_end", r#"{"need": "password", "answer": "stale", "waited_ms": 9.5}"#), Some(Input::NeedEnd { answer: "stale".to_string(), password: true }));
    assert_eq!(event("said", r#"{"turn": 2, "text": "press 5"}"#), Some(Input::Said { text: "press 5".to_string() }));
    assert_eq!(event("end", r#"{"stop": "done", "done_said": "ok", "actions": 1}"#), Some(end("done", Some("ok"))));
    assert_eq!(event("end", r#"{"stop": "turns", "done_said": null}"#), Some(end("turns", None)));
    assert_eq!(event("end", r#"{"stop": "fail", "done_said": null, "fail_said": "the file is gone", "actions": 2}"#), Some(gave_up(Some("the file is gone"))));
    assert_eq!(event("end", r#"{"stop": "done", "done_said": "ok", "fail_said": null}"#), Some(end("done", Some("ok"))));
    assert_eq!((event("hold", "{}"), event("hold_end", "{}"), event("reply", "{}"), event("something else", "{}")), (Some(Input::Hold), Some(Input::HoldEnd), Some(Input::Reply), None));
}

/// Every run the loop's tests record, played to the window as its events came: whatever the order, the window ends
/// without a pointer, without a hold and without a task, and it asked whenever the loop did.
#[test]
fn the_loops_recorded_runs_play_through() {
    let expected = common::expected();
    let Some(Json::Obj(scenarios)) = expected.get("scenarios") else { panic!("expected.json has no scenarios") };
    assert!(scenarios.len() >= 53);
    let mut asked = 0;
    for (name, record) in scenarios {
        let mut panel = Panel::new();
        let mut at = 0;
        let mut hold = false;
        let mut pointer = false;
        assert_eq!(panel.step(at, submit("the task")), [Effect::StartTask("the task".to_string())]);
        for event in record.get("events").unwrap().items() {
            at += 100;
            let kind = event.str_at("event").unwrap();
            let input = Input::from_event(kind, event).unwrap_or_else(|| panic!("{name}: no input for the event {kind}"));
            let was_asking = panel.view().kind == Kind::YourTurn;
            for effect in panel.step(at, input) {
                match effect {
                    Effect::Hold(on) => hold = on,
                    Effect::ShowPointer { .. } => pointer = true,
                    Effect::HidePointer => pointer = false,
                    other => panic!("{name}: {other:?} from the loop's {kind} alone"),
                }
            }
            let view = panel.view();
            match kind {
                "need" => {
                    asked += 1;
                    assert_eq!((view.kind, view.buttons.len(), view.pointer.is_some()), (Kind::YourTurn, 2, pointer), "{name}");
                    assert_eq!(pointer, event.get("frame").is_some_and(Json::truthy), "{name}: a pointer where the need has a frame");
                }
                "need_end" => assert!(was_asking && view.kind != Kind::YourTurn && !pointer, "{name}: the question is over"),
                // (in these records nobody answers through the window: a hold after a yes finds the question still shown)
                "hold" => assert_eq!(view.kind, if was_asking { Kind::YourTurn } else { Kind::Paused }, "{name}"),
                "end" => {
                    let want = match event.str_at("stop") {
                        Some("done") => Kind::Done,
                        Some("stopped") => Kind::Stopped,
                        _ => Kind::Failed,
                    };
                    assert_eq!((view.kind, view.busy, view.pointer.is_some(), pointer, hold), (want, false, false, false, false), "{name}");
                }
                _ => {}
            }
        }
        assert!(!panel.view().busy, "{name}: the run ended");
    }
    assert!(asked >= 30, "the recorded runs ask often enough to mean something: {asked}");
}

/// Every text a person reads comes from one place.
#[test]
fn the_words_are_in_one_place() {
    assert_eq!((words::READY, words::WORKING, words::PAUSED, words::YOUR_TURN, words::DONE, words::STOPPED, words::FAILED), ("Ready", "Working", "Paused", "Your turn", "Done", "Stopped", "Could not finish"));
    assert_eq!((words::STOP, words::APPROVE, words::DISMISS, words::CONTINUE, words::SKIP), ("Stop", "Approve", "Dismiss", "Continue", "Skip"));
    assert_eq!(words::sent("click", Some("button \"Send\""), "click #ae"), "Clicked button \"Send\".");
    assert_eq!(words::key("return", &[], false), "Allow the Return key?");
    assert_eq!((HOLD_MS, ESC_MS, REST_MS, OWN_ACTION_MS), (700, 1000, 4000, 150));
}

/// What the shell finds out by itself: something is to be set before a task can run, or the task that was asked for
/// could not be started. Neither loses the text the person entered.
#[test]
fn set_up_and_not_started() {
    let mut panel = Panel::new();
    assert!(panel.step(0, Input::Setup(Some("set this".into()))).is_empty());
    let view = panel.view();
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str(), view.busy, view.buttons.len()), (Kind::Setup, words::SETUP, "set this", false, 0));
    assert_eq!(panel.deadline(), None, "it stays until it is set");
    // told again with other words; told that nothing is to be set any more
    panel.step(10, Input::Setup(Some("set that".into())));
    assert_eq!(panel.view().note, "set that");
    panel.step(20, Input::Setup(None));
    assert_eq!(panel.view().kind, Kind::Idle);
    assert!(panel.step(30, Input::Setup(None)).is_empty() && panel.view().kind == Kind::Idle);

    // a task is asked for and cannot be started: the text comes back, with what was added while it was starting
    assert_eq!(panel.step(100, Input::Submit("add 7 and 8".into())), [Effect::StartTask("add 7 and 8".into())]);
    assert_eq!(panel.step(110, Input::Submit("then clear".into())), [Effect::Say("then clear".into())]);
    let refused = Input::NotStarted { text: "Desksteer cannot work in Notes yet.".into(), instruction: "add 7 and 8".into(), setup: false };
    assert_eq!(panel.step(200, refused.clone()), [Effect::Draft("add 7 and 8 then clear".into())]);
    let view = panel.view();
    assert_eq!((view.kind, view.title.as_str(), view.note.as_str(), view.busy, view.waiting), (Kind::Failed, words::NOT_STARTED, "Desksteer cannot work in Notes yet.", false, 0));
    // it comes once: a second report without a task that is starting is nothing
    assert!(panel.step(210, refused).is_empty());
    // while a task runs, being told what to set changes nothing; it is told again when the next task is refused
    panel.step(300, Input::Submit("again".into()));
    assert!(panel.step(310, Input::Setup(Some("set this".into()))).is_empty());
    assert_eq!(panel.view().kind, Kind::Working);
    let effects = panel.step(400, Input::NotStarted { text: "set this".into(), instruction: "again".into(), setup: true });
    assert_eq!(effects, [Effect::Draft("again".into())]);
    assert_eq!((panel.view().kind, panel.view().title), (Kind::Setup, words::SETUP.to_string()));
    // a hold that was on when the start failed is let go with it
    let mut panel = Panel::new();
    panel.own_action_ms = 0;
    panel.step(0, Input::Submit("go".into()));
    assert_eq!(panel.step(10, Input::Activity), [Effect::Hold(true)]);
    let effects = panel.step(20, Input::NotStarted { text: "no".into(), instruction: "go".into(), setup: false });
    assert_eq!(effects, [Effect::Draft("go".into()), Effect::Hold(false)]);
    // every word of the set-up page and of a refusal is in one place
    assert_eq!(words::cannot_work_in("Notes"), "Desksteer cannot work in Notes yet.");
    assert_eq!(words::cannot_work_in(""), "Desksteer cannot work in this app yet.");
}
