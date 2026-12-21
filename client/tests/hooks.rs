//! What a window on the desktop needs from the loop: a yes that is bound to what the user was shown, a hold while the
//! user is using the computer, instructions during a task, and a pause after every action. Against the fake Driver
//! and a fake endpoint on a local port.

mod common;

use std::cell::Cell;
use std::time::{Duration, Instant};

use common::{expected, run_scenario, sse_reply};
use desksteer::agent_loop::{run_task_with, same_frame, Hooks, TaskResult};
use desksteer::json::Json;

fn prompt(ran: &common::Ran, n: usize) -> &str {
    &ran.prompts[n - 1]
}

/// What reached the desktop: `click {"element_token": "s2:4", ...}`.
fn acted(ran: &common::Ran) -> Vec<String> {
    ran.calls.iter().filter(|c| !matches!(c.str_at("tool"), Some("list_windows" | "get_window_state"))).map(|c| format!("{} {}", c.str_at("tool").unwrap(), c.get("args").unwrap().dumps(false))).collect()
}

/// The rows of turn `n` (from 1) without their clock readings.
fn rows(ran: &common::Ran, n: usize) -> Vec<String> {
    ran.result.turns[n - 1].get("cmds").unwrap().items().iter().map(|c| common::norm(c).dumps(false)).collect()
}

/// The window reads without a picture that are not a question about changes: the checks after a yes.
fn checks(ran: &common::Ran) -> usize {
    ran.calls.iter().filter(|c| c.get("args").is_some_and(|a| a.get("include_screenshot") == Some(&Json::Bool(false)) && !a.has("since"))).count()
}

const NOT_SENT: &str = "(the window changed while you were deciding: look again)";

/// A yes is for the control the user was shown, where it was, in the window as it was titled. When any of that is
/// different in the read after the yes, the click is not sent; the model is told and looks again.
#[test]
fn a_yes_is_for_what_the_user_was_shown() {
    // the Send button has moved by 40 points while the user decided
    let ran = run_scenario("stale_moved");
    assert_eq!(ran.outline()[1..4], ["need confirm \"Send\"", "need_end stale", "command click #ae [reject]"]);
    assert_eq!(
        rows(&ran, 1),
        [r#"{"line": "click #ae", "kind": "reject", "args": [], "why": "the window changed while you were deciding: look again", "need": "confirm", "answer": "stale", "waited_ms": "ms"}"#]
    );
    assert!(prompt(&ran, 2).contains(&format!("\nFeedback:\nnot sent: click #ae {NOT_SENT}\n")));
    // the model asks again in the next turn; the user is shown the button where it is now, says yes, and it is sent
    assert_eq!(ran.outline()[6..9], ["need confirm \"Send\"", "need_end proceed", "command click #ae [click]"]);
    let asked = ran.asked.as_ref().unwrap();
    let frame = |i: usize| asked[i].get("need").unwrap().get("frame").unwrap().dumps(false);
    assert_eq!((frame(0), frame(1)), (r#"{"x": 120, "y": 330, "w": 80, "h": 30}"#.to_string(), r#"{"x": 160, "y": 330, "w": 80, "h": 30}"#.to_string()));
    assert_eq!(acted(&ran), [r#"click {"element_token": "s4:4", "post_action_wait": "none"}"#]);
    assert_eq!((checks(&ran), ran.result.actions, ran.result.refused, ran.result.stop.as_str()), (2, 1, 1, "done"));

    // a point or two of difference is the same place
    let ran = run_scenario("stale_nudged");
    assert_eq!(ran.outline()[1..4], ["need confirm \"Send\"", "need_end proceed", "command click #ae [click]"]);
    assert_eq!((acted(&ran).len(), ran.result.refused), (1, 0));

    // another name, another window title: not what the user said yes to
    for (name, line) in [("stale_renamed", "double 100 490"), ("stale_retitled", "click #ae")] {
        let ran = run_scenario(name);
        assert_eq!(ran.outline()[2], "need_end stale", "{name}");
        assert!(acted(&ran).is_empty(), "{name}: nothing was sent");
        assert!(prompt(&ran, 2).contains(&format!("\nFeedback:\nnot sent: {line} {NOT_SENT}\n")), "{name}");
        assert_eq!((checks(&ran), ran.result.actions, ran.result.refused), (1, 0, 1), "{name}");
    }

    // a key: the yes is for the controls that were listed
    let ran = run_scenario("stale_key");
    assert_eq!(ran.outline()[2..5], ["need confirm \"return\"", "need_end stale", "command press Enter [reject]"]);
    let asked = ran.asked.as_ref().unwrap();
    let controls = |i: usize| asked[i].get("need").unwrap().get("controls").unwrap().dumps(false);
    assert_eq!((controls(0), controls(1)), (r#"["Send"]"#.to_string(), r#"["Send", "Pay"]"#.to_string()));
    assert_eq!(acted(&ran), [r#"click {"element_token": "s1:1", "post_action_wait": "none"}"#], "Enter was never pressed");
    // a no needs no second look at the window
    assert_eq!((checks(&ran), ran.result.refused), (1, 2));

    // the window cannot be read any more: nothing is sent, and the next read ends the task
    let ran = run_scenario("stale_closed");
    assert_eq!(ran.outline(), ["turn 1", "need confirm \"Send\"", "need_end stale", "command click #ae [reject]", "reply 1", &format!("end {}", ran.result.stop)]);
    assert!(ran.result.stop.starts_with("window_gone") && acted(&ran).is_empty());

    // what the model is told about changes is still measured from the read it saw, not from the check
    let ran = run_scenario("confirm_approved");
    let since: Vec<&str> = ran.calls.iter().filter_map(|c| c.get("args").unwrap().str_at("since")).collect();
    assert_eq!((checks(&ran), since), (1, vec!["s1"]));
    assert!(prompt(&ran, 2).contains("after turn 1, changes in the window: ~ AXStaticText = \"1 steps\""));
}

/// The user says the password is entered, and the field is not in the window any more: they typed it and pressed
/// Return. That is a yes like any other, and the model is told that the field has gone.
#[test]
fn a_password_field_that_is_gone() {
    let ran = run_scenario("stale_password_gone");
    assert_eq!(ran.outline()[1..4], ["command click #ad [click]", "need password \"Passcode\"", "need_end proceed"]);
    assert_eq!(rows(&ran, 1)[1], r#"{"line": "type \"[hidden]\"", "kind": "need", "need": "password", "answer": "proceed", "waited_ms": "ms"}"#);
    assert!(prompt(&ran, 2).contains("\nFeedback:\nclick #ad -> field \"Passcode\"\nthe user entered the password themselves; the field is no longer shown\n"));
    let listed = prompt(&ran, 2).split("\nConfirmed commands:").next().unwrap();
    assert!(!listed.contains("Passcode\" ="), "the next read has no such field");
    // the line that compares with the start of the task says so too, without what the field held
    assert!(prompt(&ran, 2).contains("\nSince the start of the task: no longer shown: text \"0 steps\", field \"Passcode\" = \"[hidden]\"; newly shown: text \"1 steps\"\nTurn 2 of 10."));
    assert_eq!((ran.result.actions, ran.result.refused, ran.result.stop.as_str()), (1, 0, "done"));
    // the field is still there in the usual case: the answer stays a yes
    let ran = run_scenario("password_by_id");
    assert_eq!((ran.outline()[3].as_str(), checks(&ran), ran.result.refused), ("need_end proceed", 1, 0));
}

/// While the user is using the computer nothing is sent. A hold before a turn delays the read; a hold in the middle
/// of a reply ends the reply, and the command that was next is not sent after the hold: the window is read again.
#[test]
fn nothing_is_sent_while_the_user_is_using_the_computer() {
    let ran = run_scenario("hold_before_turn");
    assert_eq!(ran.outline()[..4], ["hold", "hold_end", "turn 1", "command click #af [click]"]);
    assert_eq!(ran.events[0].dumps(false), r#"{"event": "hold", "turn": 1}"#);
    assert_eq!(ran.events[1].dumps(false), r#"{"event": "hold_end", "turn": 1, "held_ms": "ms"}"#);
    assert!(ran.result.held_ms.is_some() && ran.result.waited_ms.is_none());

    let ran = run_scenario("hold_mid_reply");
    assert_eq!(ran.outline()[..6], ["turn 1", "command click #af [click]", "hold", "hold_end", "reply 1", "turn 2"]);
    assert_eq!(
        rows(&ran, 1),
        [r#"{"line": "click #af", "kind": "click", "args": [], "hit": "button \"7\""}"#, r#"{"line": "click #ag", "kind": "not_sent", "why": "held", "held_ms": "ms"}"#]
    );
    // the reply was cut at the second line: the third never ran, and the request was dropped
    assert_eq!(ran.result.turns[0].str_at("raw"), Some("click #af\nclick #ag\n"));
    assert!(ran.drops >= 1);
    let fb = prompt(&ran, 2).split("Feedback:\n").nth(1).unwrap();
    assert!(fb.starts_with("click #af -> button \"7\"\nnot sent: click #ag (the user was using the computer: look again)\nafter turn 1, changes in the window: "), "{fb}");
    assert!(!fb.contains("no command was executed"));
    assert_eq!(acted(&ran).len(), 3, "the first click, then the two of the next turn");

    // a yes while the user is still using the computer: the loop waits, then looks at the window, then sends
    let ran = run_scenario("hold_after_yes");
    assert_eq!(ran.outline()[1..6], ["need confirm \"Send\"", "hold", "hold_end", "need_end proceed", "command click #ae [click]"]);
    assert_eq!(common::norm(ran.events.last().unwrap()).dumps(false), r#"{"event": "end", "stop": "done", "done_said": "sent", "fail_said": null, "actions": 1, "refused": 0, "first_action_ms": "ms", "wall_ms": "ms", "waited_ms": "ms", "held_ms": "ms"}"#);

    // after a hold the client does not know where the cursor is
    let ran = run_scenario("hold_cursor");
    assert_eq!(ran.outline()[4..8], ["hold", "hold_end", "turn 2", "command type \"[hidden]\" [reject]"]);
    assert!(prompt(&ran, 3).contains("not sent: type \"[hidden]\" (this window has a password field and the cursor's place is not known: click the field you mean first)"));
}

/// A hold at the click of `type #id "text"` on a password field: neither the click nor the text is sent, and the text
/// (the model had the password here) is in no record, no event and no later request.
#[test]
fn text_for_a_password_field_is_not_kept_when_a_hold_stops_it() {
    let ran = run_scenario("hold_password_pair");
    let password = common::password();
    assert!(common::scenario("hold_password_pair").get("replies").unwrap().items()[0].as_str().unwrap().contains("{password}"));
    assert_eq!(
        rows(&ran, 1),
        [r#"{"line": "click #ac", "kind": "not_sent", "why": "held", "held_ms": "ms"}"#, r#"{"line": "type \"[hidden]\"", "kind": "not_sent", "why": "held"}"#]
    );
    assert_eq!(ran.result.turns[0].str_at("raw"), Some("[hidden]"));
    assert!(acted(&ran).is_empty());
    let everything = format!("{}{}{}", Json::arr(ran.events.iter().cloned()).dumps(false), Json::arr(ran.result.turns.iter().cloned()).dumps(false), ran.bodies.join(""));
    assert!(!everything.contains(&password) && !everything.contains(&password[..6]));
}

/// The stop flag works during a hold, before the first turn and in the middle of a reply.
#[test]
fn the_stop_flag_ends_a_hold() {
    let ran = run_scenario("hold_stop_first");
    assert_eq!(ran.outline(), ["hold", "hold_end", "end stopped"]);
    assert!(ran.calls.iter().all(|c| c.str_at("tool") == Some("list_windows")), "the window was never read");
    assert_eq!((ran.result.n_turns, ran.prompts.len()), (0, 0));

    let ran = run_scenario("hold_stop");
    assert_eq!(ran.outline(), ["turn 1", "command click #af [click]", "hold", "hold_end", "reply 1", "end stopped"]);
    assert_eq!(acted(&ran).len(), 1);
}

/// One run on the calculator window with hooks; the events as they came, with their clock readings. `count` counts
/// the events of one kind as they come, for a stop flag that depends on them.
fn run_with(test: &str, replies: &[&str], should_stop: &dyn Fn() -> bool, hooks: Hooks, count: (&str, &Cell<usize>)) -> (Vec<Json>, TaskResult, Vec<String>) {
    let log = common::log_file(test);
    let endpoint = common::Endpoint::serve(replies.iter().map(|r| sse_reply(r, 5)).collect());
    let mut drv = common::fake_driver(&log);
    let mut win = common::window_of(&mut drv, None);
    let mut eng = common::engine(&endpoint);
    let policy = desksteer::policy::policy_for("com.apple.calculator");
    let mut events = Vec::new();
    let mut on_event = |kind: &str, data: &Json| {
        let mut event = Json::obj([("event", Json::from(kind))]);
        if let Json::Obj(pairs) = data {
            pairs.iter().for_each(|(k, v)| event.set(k, v.clone()));
        }
        events.push(event);
        if kind == count.0 {
            count.1.set(count.1.get() + 1);
        }
    };
    let out = run_task_with(&mut eng, &mut drv, &mut win, &policy, "press 4 and 5", None, &mut on_event, should_stop, None, hooks).unwrap();
    drv.close();
    let calls = common::call_lines(&log);
    let _ = std::fs::remove_file(&log);
    (events, out, calls)
}

/// The time on hold is not the task's: it counts neither against the time limit nor in the time to the first action,
/// and it is reported on its own.
#[test]
fn a_hold_is_off_the_clock() {
    let started = Instant::now();
    // the user is busy for 600 ms from the moment the loop first asks
    let asked: Cell<Option<Instant>> = Cell::new(None);
    let hold = || {
        let first = asked.get().unwrap_or_else(Instant::now);
        asked.set(Some(first));
        first.elapsed() < Duration::from_millis(600)
    };
    let (events, out, calls) = run_with("hold-clock", &["click #af\n", "done\n"], &|| false, Hooks { hold: Some(&hold), ..Hooks::default() }, ("command", &Cell::new(0)));
    let total = started.elapsed().as_secs_f64() * 1000.0;
    let held = out.held_ms.expect("the hold is reported");
    // the loop looks every 50 ms
    assert!((590.0..1500.0).contains(&held), "held {held} ms");
    let first = out.first_action_ms.expect("the click was sent");
    assert!(out.wall_ms + held <= total + 1.0, "wall {} + held {held} > total {total}", out.wall_ms);
    assert!(first + held <= total + 1.0 && first <= out.wall_ms, "first action at {first} ms of {total} with {held} held");
    assert_eq!(out.waited_ms, None);
    let end = events.last().unwrap();
    assert_eq!((end.num_at("held_ms"), end.num_at("wall_ms"), end.has("waited_ms")), (Some(held), Some(out.wall_ms), false));
    assert_eq!(events[1].num_at("held_ms"), Some(held));
    // nothing but the list of windows was asked for before the hold ended
    assert_eq!(calls.iter().filter(|c| c.starts_with("click")).count(), 1);
    assert_eq!((out.stop.as_str(), out.actions), ("done", 1));
}

/// A hold that never ends is ended by the stop flag, within a look or two.
#[test]
fn a_hold_without_end_can_be_stopped() {
    let started = Instant::now();
    let looks = Cell::new(0);
    let hold = || {
        looks.set(looks.get() + 1);
        true
    };
    // the stop comes once the loop has looked four times
    let (events, out, calls) = run_with("hold-forever", &["click #af\n"], &|| looks.get() >= 4, Hooks { hold: Some(&hold), ..Hooks::default() }, ("command", &Cell::new(0)));
    assert!(started.elapsed() < Duration::from_secs(5) && looks.get() == 4, "the loop came back after {} looks", looks.get());
    let kinds: Vec<&str> = events.iter().filter_map(|e| e.str_at("event")).collect();
    assert_eq!(kinds, ["hold", "hold_end", "end"]);
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions), ("stopped", 0, 0));
    assert!(calls.iter().all(|c| c.starts_with("list_windows")), "{calls:?}");
}

/// An instruction given during the task reaches the model as one feedback line of the next turn, and nothing else of
/// the request changes.
#[test]
fn an_instruction_during_the_task() {
    let ran = run_scenario("said");
    assert_eq!(ran.outline()[3..6], ["said \"now press 5 instead, then stop\"", "turn 2", "command click #ag [click]"]);
    assert_eq!(ran.events[3].dumps(false), r#"{"event": "said", "turn": 2, "text": "now press 5 instead, then stop"}"#);
    // nothing in turn 1; from turn 2 on the feedback starts with it (the line break and the spaces around it are one
    // space)
    assert!(!prompt(&ran, 1).contains("the user says"));
    for turn in [2, 3] {
        let fb = prompt(&ran, turn).split("Feedback:\n").nth(1).unwrap();
        assert!(fb.starts_with("the user says: now press 5 instead, then stop\nclick #af -> button \"7\"\n"), "turn {turn}: {fb}");
        assert_eq!(fb.matches("the user says: ").count(), 1);
    }
    // an instruction of spaces only is nothing
    assert_eq!(ran.events.iter().filter(|e| e.str_at("event") == Some("said")).count(), 1);
    assert_eq!((ran.result.turns[1].str_at("said"), ran.result.turns[0].has("said"), ran.result.turns[2].has("said")), (Some("now press 5 instead, then stop"), false, false));
    // the system prompt is the one of a run without instructions
    let system = |body: &str| Json::parse(body).unwrap().get("messages").unwrap().items()[0].clone();
    assert_eq!(system(&ran.bodies[1]), system(&run_scenario("full").bodies[0]));

    // the machine's identifiers are hidden in it like everywhere else, and it is cut to 300 characters
    let ran = run_scenario("said_hidden");
    let text = ran.events[0].str_at("text").unwrap();
    assert!(text.starts_with("my serial is [hidden] and the id is [hidden]; please press four"), "{text}");
    assert_eq!(text.chars().count(), 300);
    assert!(prompt(&ran, 1).contains(&format!("Feedback:\nthe user says: {text}\nTurn 1 of 10.")));
    for s in common::secret() {
        assert!(!format!("{}{}", ran.bodies.join(""), Json::arr(ran.events.iter().cloned()).dumps(false)).contains(&s));
    }

    // and so is what a password field of the window holds
    let ran = run_scenario("said_password");
    let said: Vec<&Json> = ran.events.iter().filter(|e| e.str_at("event") == Some("said")).collect();
    assert_eq!(said[0].str_at("text"), Some("use [hidden] to sign in"));
    assert!(!ran.bodies.join("").contains(&common::password()));
}

/// The pace is a pause after every action that was sent. It is the person's choice, not the task's time: it counts
/// neither against the time limit nor in the time to the first action, and it is reported on its own. Apart from that
/// the record is the one of a run without a pace.
#[test]
fn the_pace_is_a_pause_after_every_action() {
    let pace = 300.0;
    let started = Instant::now();
    let (events, out, calls) = run_with("pace", &["click #af\nclick #ag\nwait 1\n", "done\n"], &|| false, Hooks { pace_ms: 300, ..Hooks::default() }, ("command", &Cell::new(0)));
    let (plain_events, plain, plain_calls) = run_with("pace-none", &["click #af\nclick #ag\nwait 1\n", "done\n"], &|| false, Hooks::default(), ("command", &Cell::new(0)));
    let total = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(calls, plain_calls);
    let without = |e: &Json| match common::norm(e) {
        Json::Obj(pairs) => Json::Obj(pairs.into_iter().filter(|(k, _)| k != "paced_ms").collect()),
        other => other,
    };
    assert_eq!(events.iter().map(without).collect::<Vec<_>>(), plain_events.iter().map(common::norm).collect::<Vec<_>>());
    let first = out.first_action_ms.expect("a click was sent");
    let paced = out.paced_ms.expect("the pauses are reported");
    // two actions, two pauses (a wait is no action), none of it on the task's clock
    assert!((2.0 * pace..3.0 * pace).contains(&paced), "paused for {paced} ms");
    assert!(first < pace && out.wall_ms + paced <= total + 1.0, "first action at {first} ms, wall {} + paced {paced} of {total}", out.wall_ms);
    assert_eq!(events.last().unwrap().num_at("paced_ms"), Some(paced));
    assert_eq!((out.held_ms, out.waited_ms, out.actions, plain.actions, plain.paced_ms), (None, None, 2, 2, None));

    // the stop flag ends a pause
    let started = Instant::now();
    let commands = Cell::new(0);
    let (_, out, calls) = run_with("pace-stop", &["click #af\nclick #ag\n"], &|| commands.get() >= 1, Hooks { pace_ms: 20_000, ..Hooks::default() }, ("command", &commands));
    assert_eq!((out.actions, out.stop.as_str()), (1, "stopped"), "{calls:?}");
    assert!(started.elapsed() < Duration::from_secs(10), "the pause of 20 s was not sat out");
}

/// `same_frame` as in the prototype.
#[test]
fn frames_compare_as_in_the_prototype() {
    let facts = expected();
    let facts = facts.get("same_frame").unwrap().items();
    assert!(facts.len() >= 16);
    for fact in facts {
        let (a, b, want) = (&fact.items()[0], &fact.items()[1], fact.items()[2].truthy());
        assert_eq!(same_frame(a, b), want, "{} and {}", a.dumps(false), b.dumps(false));
    }
}

/// A turn that a hold cut short was the person's, not the model's: it does not count against the turn limit, and the
/// model is told how many turns there are now. What ends a task that is held in every reply: the stop flag and the
/// time limit, nothing else.
#[test]
fn a_turn_cut_by_a_hold_does_not_count() {
    let ran = run_scenario("hold_again");
    assert_eq!((ran.result.n_turns, ran.result.stop.as_str(), ran.result.actions), (4, "done", 0));
    let last_line = |n: usize| prompt(&ran, n).lines().last().unwrap().to_string();
    assert_eq!([last_line(1), last_line(2), last_line(3), last_line(4)], ["Turn 1 of 10. Reply with command lines only.", "Turn 2 of 11. Reply with command lines only.", "Turn 3 of 12. Reply with command lines only.", "Turn 4 of 13. Reply with command lines only."]);

    // held in every reply, for more replies than there are turns: the task goes on until it is stopped
    let turns = Cell::new(0);
    let looks = Cell::new(0);
    // each turn asks three times: before the turn (no), before its command (yes), and once while it waits (no)
    let hold = || {
        looks.set(looks.get() + 1);
        looks.get() % 3 == 2
    };
    let replies = vec!["click #af\n"; 14];
    let (events, out, calls) = run_with("hold-again", &replies, &|| turns.get() >= 13, Hooks { hold: Some(&hold), ..Hooks::default() }, ("reply", &turns));
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions), ("stopped", 13, 0), "13 turns, all of them held: more than the limit of 10");
    assert!(!calls.iter().any(|c| c.starts_with("click")));
    assert_eq!(events.iter().filter(|e| e.str_at("event") == Some("hold")).count(), 13);
}

/// What the person said stays at the head of the feedback while newer lines push older ones out; the last five stay.
#[test]
fn what_the_person_said_stays_in_the_feedback() {
    let ran = run_scenario("said_kept");
    let said = |n: usize| prompt(&ran, n).split("Feedback:\n").nth(1).unwrap().lines().take_while(|l| l.starts_with("the user says: ")).map(|l| l.rsplit(' ').next().unwrap()).collect::<Vec<_>>().join(" ");
    assert_eq!([said(1), said(2), said(5), said(6), said(7)], ["one", "one two", "one two three four five", "two three four five six", "two three four five six"]);
    // the rolling lines are still the last eight, after the lines that stay
    let fb: Vec<&str> = prompt(&ran, 7).split("Feedback:\n").nth(1).unwrap().lines().collect();
    // (after the feedback: the line that compares with the start of the task, then the turn line)
    assert_eq!((fb.len(), fb.iter().filter(|l| l.starts_with("the user says: ")).count()), (5 + 8 + 2, 5));
    assert!(fb[5].starts_with("after turn 5, changes in the window: ") && fb[12].starts_with("after turn 6, "), "{fb:?}");
    assert!(fb[13].starts_with("Since the start of the task: ") && fb[14].starts_with("Turn 7 of 10."), "{fb:?}");
}

/// The Driver's word on where the cursor is. The app puts it into the password field by itself: text without a
/// target raises the need and is never sent. In an ordinary field: the text is sent. On a button: no word on text.
#[test]
fn the_drivers_word_on_the_cursor() {
    let ran = run_scenario("focus_password");
    assert_eq!(ran.outline()[3..7], ["turn 2", "need password \"Passcode\"", "need_end proceed", "reply 2"]);
    assert_eq!(rows(&ran, 2), [r#"{"line": "type \"[hidden]\"", "kind": "need", "need": "password", "answer": "proceed", "waited_ms": "ms"}"#]);
    assert_eq!(ran.result.turns[1].str_at("raw"), Some("[hidden]"));
    assert!(acted(&ran).is_empty(), "nothing was typed: {:?}", acted(&ran));
    let everything = format!("{}{}{}", Json::arr(ran.events.iter().cloned()).dumps(false), Json::arr(ran.result.turns.iter().cloned()).dumps(false), ran.bodies.join(""));
    assert!(!everything.contains(&common::password()));
    // the unchanged read is told to the model as such, and the Driver's row about the focus is not a change
    assert!(prompt(&ran, 2).contains("\nFeedback:\nafter turn 1, changes in the window: no change\n"));
    assert!(!ran.prompts.join("").contains("focused element"));

    // without the Driver's word this text would be refused (the cursor's place is not known in a window with a
    // password field): see `untargeted_unknown`
    let ran = run_scenario("focus_ordinary");
    assert_eq!(acted(&ran), [r#"type_text {"pid": 620, "window_id": 9, "text": "sam", "post_action_wait": "none"}"#]);
    assert_eq!(ran.result.refused, 0);

    // a button has the focus: the place the client knew from its own click stays
    let ran = run_scenario("focus_other");
    assert_eq!(acted(&ran).len(), 2);
    assert_eq!((ran.outline()[7].as_str(), ran.result.refused), ("command type \"sam\" [type]", 0));
}
