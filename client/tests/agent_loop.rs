//! The turn loop against the fake Driver (`fixtures/fake_driver.py`) and a fake endpoint on a local port.

mod common;

use common::{expected, run_scenario};
use desksteer::json::Json;

fn end_of(ran: &common::Ran) -> &Json {
    ran.events.last().expect("an end event")
}

/// The request text of turn `n` (from 1), as the model would have seen it.
fn prompt(ran: &common::Ran, n: usize) -> &str {
    &ran.prompts[n - 1]
}

#[test]
fn a_full_task_two_turns_then_done() {
    let ran = run_scenario("full");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command type \"7+8=\" [type]",
            "reply 1",
            "turn 2",
            "command click #ai [click]",
            "command click 146 338 [click]",
            "command click #am [click]",
            "reply 2",
            "turn 3",
            "command done \"the display shows 15\" [done]",
            "reply 3",
            "end done",
        ]
    );
    assert_eq!(end_of(&ran).dumps(false), r#"{"event": "end", "stop": "done", "done_said": "the display shows 15", "fail_said": null, "actions": 4, "refused": 0, "first_action_ms": "ms", "wall_ms": "ms"}"#);
    assert_eq!((ran.result.stop.as_str(), ran.result.n_turns, ran.result.actions, ran.result.refused), ("done", 3, 4, 0));
    assert_eq!(ran.result.done_said.as_deref(), Some("the display shows 15"));
    // the calculator takes typed text as key presses; the click by id goes to the element, the click by position to
    // the point, and the element that takes no action is clicked at its centre
    let sent: Vec<String> = ran.calls.iter().filter(|c| !matches!(c.str_at("tool"), Some("list_windows" | "get_window_state"))).map(|c| c.dumps(false)).collect();
    assert_eq!(
        sent,
        [
            r#"{"tool": "type_text", "args": {"pid": 4242, "window_id": 77, "text": "7+8=", "post_action_wait": "none"}}"#,
            r#"{"tool": "press_key", "args": {"pid": 4242, "window_id": 77, "key": "7", "modifiers": [], "post_action_wait": "none"}}"#,
            r#"{"tool": "press_key", "args": {"pid": 4242, "window_id": 77, "key": "=", "modifiers": ["shift"], "post_action_wait": "none"}}"#,
            r#"{"tool": "press_key", "args": {"pid": 4242, "window_id": 77, "key": "8", "modifiers": [], "post_action_wait": "none"}}"#,
            r#"{"tool": "press_key", "args": {"pid": 4242, "window_id": 77, "key": "=", "modifiers": [], "post_action_wait": "none"}}"#,
            r#"{"tool": "click", "args": {"element_token": "s2:8", "post_action_wait": "none"}}"#,
            r#"{"tool": "click", "args": {"pid": 4242, "window_id": 77, "x": 35, "y": 135, "post_action_wait": "none"}}"#,
            r#"{"tool": "click", "args": {"element_token": "s2:12", "post_action_wait": "none"}}"#,
            r#"{"tool": "click", "args": {"pid": 4242, "window_id": 77, "x": 35, "y": 495, "post_action_wait": "none"}}"#,
        ]
    );
    // the first turn has nothing to report; later turns carry the confirmed commands and the feedback
    assert!(prompt(&ran, 1).starts_with("Task: add 7 and 8\nScreenshot: 240x400 pixels.\nElements (id, kind, label, centre X Y):\ntext \"0\"\n#af button \"7\" 146 338\n"));
    assert!(prompt(&ran, 1).ends_with("Confirmed commands:\nnone\nFeedback:\nnone\nTurn 1 of 10. Reply with command lines only."));
    assert!(prompt(&ran, 3).ends_with(
        "Confirmed commands:\ntype \"7+8=\"\nclick #ai (button \"Equals\")\nclick 146 338 (button \"7\")\nclick #am (button \"History\")\n\
         Feedback:\nafter turn 1, changes in the window: ~ AXStaticText = \"4\"; ~ [19] AXStaticText = \"Unit [hidden]\"\nclick #ai -> button \"Equals\"\nclick 146 338 -> button \"7\"\n\
         click #am -> button \"History\"\nafter turn 2, changes in the window: ~ AXStaticText = \"7\"; ~ [19] AXStaticText = \"Unit [hidden]\"\n\
         Since the start of the task: no longer shown: text \"0\"; newly shown: text \"7\"\nTurn 3 of 10. Reply with command lines only."
    ));
}

/// The texts that teach the model are the prototype's, byte for byte.
#[test]
fn the_prompts_are_the_prototypes() {
    use desksteer::grammar::{system_prompt, user_text};
    let want = expected();
    assert_eq!(system_prompt(6), want.str_at("system_prompt_6").unwrap());
    let texts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (hist, fb) = (texts(&["click #af"; 14]), (0..10).map(|i| format!("fb {i}")).collect::<Vec<_>>());
    assert_eq!(user_text("add 7 and 8", "240", "400", &hist, &fb, 3, 10, "#af button \"7\" 146 338", &[], ""), want.str_at("user_text").unwrap());
    assert_eq!(user_text("t", "1", "2", &[], &[], 1, 10, "", &[], ""), want.str_at("user_text_first_turn").unwrap());
    let since = "Since the start of the task: newly shown: row \"a.txt\"";
    assert_eq!(user_text("t", "1", "2", &[], &texts(&["fb"]), 2, 10, "", &texts(&["the user says: x"]), since), want.str_at("user_text_since").unwrap());
    assert!(want.str_at("user_text_since").unwrap().ends_with("\nFeedback:\nthe user says: x\nfb\nSince the start of the task: newly shown: row \"a.txt\"\nTurn 2 of 10. Reply with command lines only."));
}

/// The model says it cannot complete the task: `fail` in a turn of its own ends it as NOT completed, with the reason.
#[test]
fn fail_ends_the_task_as_not_completed() {
    let ran = run_scenario("fail");
    assert_eq!(
        ran.outline(),
        ["turn 1", "command click #af [click]", "reply 1", "turn 2", "command fail \"the window has no percent key\" [fail]", "reply 2", "end fail"],
        "what follows fail in the reply is not read"
    );
    assert_eq!(
        end_of(&ran).dumps(false),
        r#"{"event": "end", "stop": "fail", "done_said": null, "fail_said": "the window has no percent key", "actions": 1, "refused": 0, "first_action_ms": "ms", "wall_ms": "ms"}"#
    );
    assert_eq!((ran.result.stop.as_str(), ran.result.n_turns, ran.result.actions), ("fail", 2, 1));
    assert_eq!((ran.result.done_said.as_deref(), ran.result.fail_said.as_deref()), (None, Some("the window has no percent key")));
    assert_eq!(sent(&ran), ["click s1:5"], "nothing is sent after fail");
    let kinds: Vec<&str> = ran.result.turns[1].get("cmds").unwrap().items().iter().map(|c| c.str_at("kind").unwrap()).collect();
    assert_eq!(kinds, ["fail"]);

    // the tool-call spelling, after a wait (which is not an action), in the first turn
    let ran = run_scenario("fail_toolcall");
    assert_eq!(ran.outline(), ["turn 1", "command wait 1 [wait]", "command fail \"not possible in this window\" [fail]", "reply 1", "end fail"]);
    assert_eq!((ran.result.stop.as_str(), ran.result.fail_said.as_deref(), ran.result.actions), ("fail", Some("not possible in this window"), 0));

    // a reason without quotes
    let ran = run_scenario("fail_unquoted");
    assert_eq!((ran.result.stop.as_str(), ran.result.fail_said.as_deref(), ran.result.n_turns), ("fail", Some("this window is read-only"), 1));
    assert!(sent(&ran).is_empty());
}

/// Like done, fail counts only alone in a turn: after an action the model has not seen the result yet.
#[test]
fn fail_after_an_action_in_the_same_turn_is_ignored() {
    let ran = run_scenario("fail_after_action");
    assert_eq!(ran.outline(), ["turn 1", "command click #af [click]", "command click #ag [click]", "reply 1", "turn 2", "command done \"7 is pressed\" [done]", "reply 2", "end done"]);
    let kinds: Vec<&str> = ran.result.turns[0].get("cmds").unwrap().items().iter().map(|c| c.str_at("kind").unwrap()).collect();
    assert_eq!(kinds, ["click", "fail_ignored", "click"]);
    assert!(prompt(&ran, 2).contains("\nfail ignored: write fail alone in a new turn, after checking the fresh screenshot\n"));
    assert_eq!((ran.result.stop.as_str(), ran.result.done_said.as_deref(), ran.result.fail_said.as_deref()), ("done", Some("7 is pressed"), None));
}

/// From the second read on the model gets one line with everything that is different from the start of the task,
/// directly before the turn line.
#[test]
fn the_line_that_compares_with_the_start_of_the_task() {
    let ran = run_scenario("full");
    assert!(!prompt(&ran, 1).contains("Since the start"), "the first turn has nothing to compare with");
    let lines = |n: usize| prompt(&ran, n).split('\n').map(str::to_string).collect::<Vec<_>>();
    let (second, third) = (lines(2), lines(3));
    // the calculator shows the number of actions it received; nothing else in the window changed
    assert_eq!(second[second.len() - 2..], ["Since the start of the task: no longer shown: text \"0\"; newly shown: text \"4\"", "Turn 2 of 10. Reply with command lines only."]);
    assert_eq!(third[third.len() - 2..], ["Since the start of the task: no longer shown: text \"0\"; newly shown: text \"7\"", "Turn 3 of 10. Reply with command lines only."]);
    assert_eq!(prompt(&ran, 3).matches("Since the start of the task").count(), 1);
    // a turn in which nothing changed says so
    let ran = run_scenario("turns");
    assert!(prompt(&ran, 2).ends_with("\nSince the start of the task: no change in the window's elements\nTurn 2 of 10. Reply with command lines only."));
    // the system prompt names the command and explains the line
    let system = Json::parse(&ran.bodies[0]).unwrap().get("messages").unwrap().items()[0].str_at("content").unwrap().to_string();
    assert_eq!(system, expected().str_at("system_prompt_6").unwrap(), "the system prompt of a run is the prototype's, byte for byte");
    assert!(system.contains("\nfail \"reason\"        the task is not complete and you cannot complete it\n"));
    assert!(system.contains("the line \"Since the start of the task\" lists what is different"));
}

#[test]
fn refused_commands_are_not_sent_and_are_fed_back() {
    let ran = run_scenario("refused");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command press cmd+q [reject]",
            "command click #ab [reject]",
            "command click #al [reject]",
            "command click 40 30 [reject]",
            "command click 1200 5 [reject]",
            "command scroll 500 500 0 300 [scroll]",
            "reply 1",
            "turn 2",
            "command click #zz [reject]",
            "command click #ag [click]",
            "command press cmd+c [press]",
            "reply 2",
            "turn 3",
            "command done [done]",
            "reply 3",
            "end done",
        ]
    );
    let why: Vec<&str> = ran.events.iter().filter_map(|e| e.str_at("why")).collect();
    assert_eq!(
        why,
        [
            "cmd+q is not available",
            "the window's close, minimise and full-screen buttons are not available",
            "the menu bar is not available",
            "the window's close, minimise and full-screen buttons are not available",
            "click 1200 5: outside the screenshot",
            "no such element in this turn's list",
        ]
    );
    // nothing that was refused reached the Driver
    let sent: Vec<&str> = ran.calls.iter().filter_map(|c| c.str_at("tool")).filter(|t| !matches!(*t, "list_windows" | "get_window_state")).collect();
    assert_eq!(sent, ["scroll", "click", "hotkey"]);
    assert_eq!((ran.result.actions, ran.result.refused), (3, 6));
    // the model is told what was refused and why
    for line in [
        "not sent: press cmd+q (cmd+q is not available)",
        "not sent: click #ab (the window's close, minimise and full-screen buttons are not available)",
        "not sent: click #al (the menu bar is not available)",
        "not sent: click 40 30 (the window's close, minimise and full-screen buttons are not available)",
        "not sent: click 1200 5 (click 1200 5: outside the screenshot)",
    ] {
        assert!(prompt(&ran, 2).contains(line), "turn 2 lacks: {line}");
    }
    // `type #ag` without text clicks and reports the missing text; done after an action in the same turn does not count
    assert!(prompt(&ran, 3).contains("rejected: type #ag (type: needs quoted text)"));
    assert!(prompt(&ran, 3).contains("done ignored: write done alone in a new turn, after checking the fresh screenshot"));
    let kinds: Vec<&str> = ran.result.turns[1].get("cmds").unwrap().items().iter().filter_map(|c| c.str_at("kind")).collect();
    assert_eq!(kinds, ["reject", "click", "reject", "press", "done_ignored"]);
}

#[test]
fn at_most_six_commands_per_turn() {
    let ran = run_scenario("limit");
    let outline = ran.outline();
    assert_eq!(outline[..8], ["turn 1", "command click #af [click]", "command click #ag [click]", "command click #ah [click]", "command click #ai [click]", "command double #af [double]", "command click #ag [click]", "reply 1"]);
    let turn = &ran.result.turns[0];
    assert_eq!((turn.get("cut"), turn.get("lines")), (Some(&Json::Bool(true)), Some(&Json::Int(6))));
    assert_eq!(turn.get("cmds").unwrap().items().len(), 6);
    assert_eq!(ran.drops, 1, "the reply was dropped once the limit was reached");
    // the seventh and eighth line of the reply were never sent to the Driver
    let clicks = ran.calls.iter().filter(|c| matches!(c.str_at("tool"), Some("click" | "double_click"))).count();
    assert_eq!(clicks, 6);
    assert!(prompt(&ran, 2).contains("Confirmed commands:\nclick #af (button \"7\")\nclick #ag (button \"8\")\nclick #ah (button \"Add\")\nclick #ai (button \"Equals\")\ndouble #af (button \"7\")\nclick #ag (button \"8\")\nFeedback:"));
    // a turn without a command is reported to the model, and the task goes on
    assert!(prompt(&ran, 4).contains("turn 3: no command was executed"));
    assert_eq!((ran.result.stop.as_str(), ran.result.n_turns), ("done", 4));
}

#[test]
fn the_stop_flag_stops_before_the_next_command() {
    let ran = run_scenario("stop");
    assert_eq!(ran.outline(), ["turn 1", "command click #af [click]", "reply 1", "end stopped"]);
    let rows: Vec<String> = ran.result.turns[0].get("cmds").unwrap().items().iter().map(|c| common::norm(c).dumps(false)).collect();
    assert_eq!(
        rows,
        [
            r#"{"line": "click #af", "kind": "click", "args": [], "hit": "button \"7\""}"#,
            r#"{"line": "click #ag", "kind": "not_sent", "why": "stopped"}"#,
            r#"{"line": "click #ah", "kind": "not_sent", "why": "stopped"}"#,
        ]
    );
    let clicks = ran.calls.iter().filter(|c| c.str_at("tool") == Some("click")).count();
    assert_eq!(clicks, 1, "nothing is sent to the desktop after the stop");
    assert_eq!((ran.result.stop.as_str(), ran.result.actions, ran.result.done_said.as_deref()), ("stopped", 1, None));
    // the window is not read again either
    assert_eq!(ran.calls.last().and_then(|c| c.str_at("tool")), Some("click"));
}

#[test]
fn the_stop_flag_is_asked_before_the_first_turn() {
    let log = common::log_file("stop-first");
    let endpoint = common::Endpoint::serve(vec![]);
    let mut drv = common::fake_driver(&log);
    let mut win = desksteer::driver::Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    let mut eng = common::engine(&endpoint);
    let mut kinds = Vec::new();
    let out = desksteer::agent_loop::run_task(&mut eng, &mut drv, &mut win, &desksteer::policy::policy_for(""), "anything", None, &mut |kind, _| kinds.push(kind.to_string()), &|| true, None).unwrap();
    assert_eq!((out.stop.as_str(), out.n_turns), ("stopped", 0));
    assert_eq!(kinds, ["end"]);
    assert!(endpoint.requests().is_empty(), "no request is sent");
    assert_eq!(common::call_lines(&log), ["list_windows {}", "list_windows {}"], "the window is not read");
    let _ = std::fs::remove_file(&log);
}

/// Every scenario, compared with what the Python prototype's loop does with the same replies and the same fake
/// Driver: the events, the text sent to the model in every turn, the tool calls with their arguments, the records.
#[test]
fn scenarios_run_as_in_the_prototype() {
    let expected = expected();
    let names = [
        "full",
        "refused",
        "limit",
        "stop",
        "toolcalls",
        "read_only",
        "turns",
        "type_into",
        "type_into_read_only",
        "type_into_stop",
        "toolcall_rejected",
        "about",
        "password_by_id",
        "password_click_then_type",
        "password_stop",
        "password_default",
        "confirm_approved",
        "confirm_declined",
        "confirm_off",
        "confirm_words",
        "confirm_default",
        "confirm_stop_flag",
        "confirm_type_pair",
        "untargeted_unknown",
        "untargeted_after_tab",
        "untargeted_page_change",
        "untargeted_moves",
        "untargeted_no_password_field",
        "enter_single_line",
        "enter_text_area",
        "enter_no_asking_control",
        "enter_typed",
        "keys_cmd",
        "keys_cmd_not_allowed",
        "keys_confirm_off",
        "stale_moved",
        "stale_nudged",
        "stale_renamed",
        "stale_retitled",
        "stale_key",
        "stale_password_gone",
        "stale_closed",
        "hold_before_turn",
        "hold_mid_reply",
        "hold_stop",
        "hold_stop_first",
        "hold_after_yes",
        "hold_password_pair",
        "hold_cursor",
        "said",
        "said_hidden",
        "said_password",
        "paced",
        "focus_password",
        "focus_ordinary",
        "focus_other",
        "hold_again",
        "said_kept",
        "fail",
        "fail_after_action",
        "fail_toolcall",
        "fail_unquoted",
    ];
    let known = match expected.get("scenarios") {
        Some(Json::Obj(pairs)) => pairs.len(),
        _ => 0,
    };
    assert_eq!(names.len(), known, "every scenario of expected.json is run");
    for name in names {
        let ran = run_scenario(name);
        // whatever the scenario: the machine's identifiers and what the password fields hold (all invented here) are
        // in no request to the model
        for (i, body) in ran.bodies.iter().enumerate() {
            for s in common::secret() {
                assert!(!body.contains(&s), "{name}: request {} contains {s}", i + 1);
            }
        }
        let ran = ran.record();
        let want = expected.get("scenarios").and_then(|s| s.get(name)).unwrap_or_else(|| panic!("expected.json has no {name}"));
        assert_eq!(ran.has("asked"), want.has("asked"), "{name}: asked");
        assert_eq!(ran.has("clock"), want.has("clock"), "{name}: clock");
        for part in ["events", "prompts", "calls", "turns", "result", "drops", "asked", "clock"] {
            let (Some(got), Some(want)) = (ran.get(part), want.get(part)) else { continue };
            if let (Json::Arr(got), Json::Arr(want)) = (got, want) {
                for (i, (g, w)) in got.iter().zip(want).enumerate() {
                    assert_eq!(g.dumps(false), w.dumps(false), "{name}: {part}[{i}]");
                }
                assert_eq!(got.len(), want.len(), "{name}: number of {part}");
            } else {
                assert_eq!(got.dumps(false), want.dumps(false), "{name}: {part}");
            }
        }
    }
}

/// The tool calls the Driver got, without the window reads: `click s1:5`, `type_text 4`, `press_key 4`.
fn sent(ran: &common::Ran) -> Vec<String> {
    ran.calls
        .iter()
        .filter(|c| !matches!(c.str_at("tool"), Some("list_windows" | "get_window_state")))
        .map(|c| {
            let args = c.get("args").unwrap();
            let what = ["element_token", "text", "key"].iter().find_map(|k| args.str_at(k)).unwrap_or("");
            format!("{} {}", c.str_at("tool").unwrap(), what)
        })
        .collect()
}

/// `type #id "text"`: when the click on the element is refused or fails, the text is not typed.
#[test]
fn text_is_typed_only_after_its_click_was_sent() {
    let ran = run_scenario("type_into");
    assert_eq!(
        ran.outline()[..12],
        [
            "turn 1",
            // a title-bar button: refused by the policy
            "command click #ab [reject]",
            "command type \"one\" [reject]",
            // an id that is not in the list
            "command click #zz [reject]",
            "command type \"two\" [reject]",
            // the Driver could not click the element
            "command click #AY [reject]",
            "command type \"three\" [reject]",
            // the click was sent: the text is typed
            "command click #af [click]",
            "command type \"4\" [type]",
            "command click #ag [click]",
            "command click #ay [reject]",
            "command type \"six\" [reject]",
        ]
    );
    // the Driver got the clicks that were allowed and the one text whose click was sent: no "one", "two", "three", "six", "7"
    assert_eq!(sent(&ran), ["click s1:24", "click s1:5", "type_text 4", "press_key 4", "click s1:6", "click s1:24"]);
    let rows: Vec<String> = ran.result.turns[0].get("cmds").unwrap().items().iter().map(|c| common::norm(c).dumps(false)).collect();
    assert_eq!(
        rows[..2],
        [
            r#"{"line": "click #ab", "kind": "reject", "args": [], "why": "the window's close, minimise and full-screen buttons are not available"}"#,
            r#"{"line": "type \"one\"", "kind": "reject", "args": ["one"], "why": "not typed: the click on #ab was not sent"}"#,
        ]
    );
    // each pair counted as one command: six lines made twelve rows, and the seventh line was cut off
    let turn = &ran.result.turns[0];
    assert_eq!((turn.get("cut"), turn.get("lines"), turn.get("cmds").unwrap().items().len()), (Some(&Json::Bool(true)), Some(&Json::Int(6)), 12));
    // the refused click is counted, the text that went with it is not counted again
    assert_eq!((ran.result.actions, ran.result.refused), (3, 5));
    // the model reads the click's refusal, then that the text was not typed
    let fb = prompt(&ran, 3);
    assert!(fb.contains(
        "not sent: click #ab (the window's close, minimise and full-screen buttons are not available)\n\
         not sent: type \"7\" (not typed: the click on #ab was not sent)\n"
    ));
    assert!(prompt(&ran, 2).contains(
        "click #ay -> button \"Stuck\"\nnot sent: click #ay (no_action: the element takes no press action)\n\
         not sent: type \"six\" (not typed: the click on #ay was not sent)\n"
    ));
    assert!(prompt(&ran, 2).contains("Confirmed commands:\nclick #af (button \"7\")\ntype \"4\"\nclick #ag (button \"8\")\nFeedback:"));

    // a read-only window: the click on a row is sent and the typing is refused as before; a refused click stops the text
    let ran = run_scenario("type_into_read_only");
    let why: Vec<&str> = ran.events.iter().filter_map(|e| e.str_at("why")).collect();
    assert_eq!(why, ["read-only: typing is not available here", "read-only: button controls cannot be clicked", "not typed: the click on #af was not sent"]);
    assert_eq!(sent(&ran), ["click s1:17"]);

    // the user stops the task between two pairs: neither the click nor the text of the second pair is sent
    let ran = run_scenario("type_into_stop");
    assert_eq!(ran.outline(), ["turn 1", "command click #af [click]", "command type \"4\" [type]", "reply 1", "end stopped"]);
    assert_eq!(sent(&ran), ["click s1:5", "type_text 4", "press_key 4"]);
    let rows: Vec<String> = ran.result.turns[0].get("cmds").unwrap().items()[2..].iter().map(|c| common::norm(c).dumps(false)).collect();
    assert_eq!(rows, [r#"{"line": "click #ag", "kind": "not_sent", "why": "stopped"}"#, r#"{"line": "type \"5\"", "kind": "not_sent", "why": "stopped"}"#]);
}

/// A tool call that parses to a rejection is fed back like a rejected plain line.
#[test]
fn a_rejected_tool_call_reads_like_a_rejected_line() {
    let ran = run_scenario("toolcall_rejected");
    // the same key written as a tool call and as a plain line: the same feedback; a value over several lines is put on one
    assert!(prompt(&ran, 2).contains(
        "Feedback:\nrejected: press + (press: needs KEY)\nrejected: press + (press: needs KEY)\nrejected: press a+b+c+d+e f (press: needs KEY)\n"
    ));
    let rows: Vec<String> = ran.result.turns[0].get("cmds").unwrap().items()[..3].iter().map(|c| common::norm(c).dumps(false)).collect();
    assert_eq!(
        rows,
        [
            r#"{"line": "press +", "kind": "reject", "why": "press: needs KEY"}"#,
            r#"{"line": "press +", "kind": "reject", "why": "press: needs KEY"}"#,
            r#"{"line": "press a+b+c+d+e f", "kind": "reject", "why": "press: needs KEY"}"#,
        ]
    );
    assert!(sent(&ran).is_empty(), "nothing was sent to the Driver");
    assert_eq!(run_scenario("toolcalls").prompts[1].matches("rejected: press + (press: needs KEY)\n").count(), 1);
}

/// The machine's serial number and hardware UUID never reach the model: not in rows, names made from cells, values,
/// window changes, hit names, and not in the task or in lines the model wrote itself.
#[test]
fn the_machine_identifiers_never_reach_the_model() {
    let ran = run_scenario("about");
    let ids = common::machine();
    assert_eq!(ran.bodies.len(), 3);
    for body in &ran.bodies {
        for s in common::secret() {
            assert!(!body.contains(&s), "a request contains {s}");
        }
    }
    // the window does show them, and the Driver was sent what the model asked to type: only the model's side is cleaned
    assert!(ran.calls.iter().any(|c| c.str_at("tool") == Some("type_text") && c.get("args").unwrap().str_at("text") == Some(ids[0].as_str())));
    assert!(prompt(&ran, 1).starts_with("Task: check that the unit [hidden] ([hidden]) is shown\n"));
    for row in ["#ar row \"About Unit [hidden]\" 500 725", "#at text \"Unit [hidden]\" 625 725", "text \"Hardware UUID [hidden]\"", "#au text \"Build\" = \"[hidden]-b2\" 500 788", "#an text \"Serial number\" = \"[hidden]\" 500 600"] {
        assert!(prompt(&ran, 1).lines().any(|r| r == row), "turn 1 lacks the row: {row}");
    }
    for line in [
        // hit names, by id and by position
        "click #ar -> row \"About Unit [hidden]\"",
        "click 500 713 -> text \"Unit [hidden]\"",
        "click #ax -> text \"[hidden]\"",
        // what changed in the window
        "after turn 1, changes in the window: ~ AXStaticText = \"6\"; ~ [19] AXStaticText = \"Unit [hidden]\"",
    ] {
        assert!(prompt(&ran, 2).lines().any(|r| r == line), "turn 2 lacks: {line}");
    }
    for line in [
        // the model's own lines, where they are repeated to it (cut to length after the identifiers are replaced)
        "type \"[hidden]\"",
        "type [hidden]",
        "not sent: type \"[hidden] and more\" (no_focused_text_input: no text field has the focus)",
        "not sent: type \"[hidden]\" (not typed: the click on #ay was not sent)",
        "rejected: press [hidden]+a+b+c+d (press: needs KEY)",
    ] {
        assert!(prompt(&ran, 3).lines().any(|r| r == line), "turn 3 lacks: {line}");
    }
    // what the user is shown is not rewritten
    assert_eq!(ran.result.done_said.as_deref(), Some(format!("the unit {} is shown", ids[0]).as_str()));
}

#[test]
fn the_task_ends_when_the_turns_run_out() {
    let ran = run_scenario("turns");
    assert_eq!((ran.result.stop.as_str(), ran.result.n_turns, ran.result.done_said.as_deref()), ("turns", 10, None));
    assert_eq!(ran.prompts.len(), 10);
    assert!(prompt(&ran, 10).ends_with("Turn 10 of 10. Reply with command lines only."));
    assert_eq!(ran.outline().last().map(String::as_str), Some("end turns"));
}

#[test]
fn an_endpoint_error_ends_the_task() {
    let log = common::log_file("endpoint-error");
    let endpoint = common::Endpoint::serve(vec![common::sse_reply("click #af\n", 5), common::Reply::Status(500, "out of memory")]);
    let mut drv = common::fake_driver(&log);
    let mut win = desksteer::driver::Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    let mut eng = common::engine(&endpoint);
    let (mut kinds, mut ended) = (Vec::new(), None);
    let mut on_event = |kind: &str, data: &desksteer::json::Json| {
        kinds.push(kind.to_string());
        if kind == "end" {
            ended = Some(data.clone());
        }
    };
    let out = desksteer::agent_loop::run_task(&mut eng, &mut drv, &mut win, &desksteer::policy::policy_for(""), "press 7", None, &mut on_event, &|| false, None).unwrap();
    assert_eq!(kinds, ["turn", "command", "reply", "turn", "end"]);
    // the end event says what went wrong, so that the window can tell the person which side it was
    let ended = ended.unwrap();
    assert_eq!((ended.str_at("stop"), ended.str_at("error")), (Some("error"), Some("endpoint HTTP 500: out of memory")));
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions), ("error", 2, 1));
    assert_eq!(out.turns[1].dumps(false), r#"{"turn": 2, "error": "endpoint HTTP 500: out of memory"}"#);
    let _ = std::fs::remove_file(&log);
}

/// A window that is there and that the Driver cannot read (a browser whose window macOS does not let the app
/// control answered like this): the read is tried again, and then the task ends saying so, with the Driver's own
/// sentence. It used to end as "the window is gone", which it was not.
#[test]
fn a_window_that_cannot_be_read() {
    use desksteer::agent_loop::{run_task, READS};
    let run = |test: &str, unreadable: usize, replies: Vec<common::Reply>| {
        let log = common::log_file(test);
        let endpoint = common::Endpoint::serve(replies);
        let cmd = format!("{} --unreadable {unreadable}", common::fake_driver_cmd(&log));
        let mut drv = desksteer::driver::Driver::with_hidden(Some(&cmd), common::machine()).unwrap();
        let mut win = desksteer::driver::Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
        let mut eng = common::engine(&endpoint);
        let (mut kinds, mut ended) = (Vec::new(), None);
        let mut on_event = |kind: &str, data: &desksteer::json::Json| {
            kinds.push(kind.to_string());
            if kind == "end" {
                ended = Some(data.clone());
            }
        };
        let out = run_task(&mut eng, &mut drv, &mut win, &desksteer::policy::policy_for(""), "press 7", None, &mut on_event, &|| false, None).unwrap();
        let reads = common::calls(&log).iter().filter(|c| c.str_at("tool") == Some("get_window_state")).count();
        let _ = std::fs::remove_file(&log);
        (out, kinds, ended.unwrap(), reads, endpoint.requests().len())
    };
    // never readable: as many reads as there are tries, nothing is sent to the model or to the desktop
    let (out, kinds, ended, reads, requests) = run("unreadable", 99, vec![]);
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions), ("unreadable", 0, 0));
    assert_eq!((kinds, reads, requests), (vec!["end".to_string()], READS, 0));
    let said = ended.str_at("error").unwrap();
    assert!(said.starts_with("ax_window_unresolved: window_id 77 exists") && !said.contains("Calculator"), "{said}");
    // and the window's sentence is the one for this, not the one for a window that is gone
    let shown = desksteer::panel::words::failed(ended.str_at("stop").unwrap(), ended.str_at("error"));
    assert!(shown.starts_with("The window is there, but Desksteer could not read what is in it") && shown.contains("Cua Driver says: ax_window_unresolved"), "{shown}");
    // readable at the second try (an app that was just brought forward): the task goes on as if nothing had been
    let (out, kinds, ended, reads, requests) = run("unreadable-once", 1, vec![common::sse_reply("done \"nothing to do\"\n", 5)]);
    assert_eq!((out.stop.as_str(), out.n_turns, requests), ("done", 1, 1), "{kinds:?}");
    assert!(reads >= 2 && ended.get("error").is_none());
}

/// The check after every turn: a window of another app, or the task window gone or showing another title, ends the
/// task. The same cases are put to the Python prototype's watch (answers in expected.json).
#[test]
fn the_watch_after_a_turn() {
    use desksteer::agent_loop::watch;
    use desksteer::driver::Win;
    let log = common::log_file("watch");
    let mut drv = common::fake_driver(&log);
    let ws = drv.windows().unwrap();
    let win = Win::new(&ws[0], &drv.hidden).unwrap();
    let mut moved = Win::new(&ws[0], &drv.hidden).unwrap();
    moved.wid = Json::Int(5);
    let pair = |app: &str, title: &str| (Json::from(app), Json::from(title));
    let base: Vec<(Json, Json)> = ws.iter().map(|w| (w.get("app_name").unwrap().clone(), w.get("title").unwrap().clone())).collect();
    let only_mine = vec![pair("Calculator", "Calculator"), pair("Calculator", "")];
    let titles = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let got = [
        ("nothing new", watch(&mut drv, &win, &base, None).unwrap()),
        ("a window of another app", watch(&mut drv, &win, &only_mine, None).unwrap()),
        ("the task window is gone", watch(&mut drv, &moved, &base, None).unwrap()),
        ("an allowed title", watch(&mut drv, &win, &base, Some(&titles(&["Calculator", "Untitled"]))).unwrap()),
        ("another title", watch(&mut drv, &win, &base, Some(&titles(&["Untitled"]))).unwrap()),
    ];
    assert_eq!(got[1].1, "outside: a window of Notes appeared");
    assert_eq!(got[2].1, "window_gone");
    assert_eq!(got[4].1, "left: the window shows 'Calculator'");
    let want = expected();
    for (case, answer) in &got {
        assert_eq!(Some(answer.as_str()), want.get("watch").and_then(|w| w.str_at(case)), "{case}");
    }
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// The calls that act on the desktop, as `tool {arguments}` lines.
fn acted(ran: &common::Ran) -> Vec<String> {
    ran.calls.iter().filter(|c| !matches!(c.str_at("tool"), Some("list_windows" | "get_window_state"))).map(|c| format!("{} {}", c.str_at("tool").unwrap(), c.get("args").unwrap().dumps(false))).collect()
}

/// Text for a password field is never sent: the click that puts the cursor there is, then the task waits for the user.
#[test]
fn a_password_is_entered_by_the_user() {
    let ran = run_scenario("password_by_id");
    let password = common::password();
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command click #ac [click]",
            "need password \"Password\"",
            "need_end proceed",
            "reply 1",
            "turn 2",
            "command press Enter [press]",
            "reply 2",
            "turn 3",
            "command done \"signed in\" [done]",
            "reply 3",
            "end done",
        ]
    );
    // the Driver got the click and, a turn later, the key: no text, and not the `click #ae` that followed in the reply
    assert_eq!(
        acted(&ran),
        [r#"click {"element_token": "s1:2", "post_action_wait": "none"}"#, r#"press_key {"pid": 510, "window_id": 3, "key": "return", "post_action_wait": "none"}"#]
    );
    // the need says which field, where it is on the screen, and in which window
    assert_eq!(
        ran.events[2].dumps(false),
        r#"{"event": "need", "need": "password", "name": "Password", "frame": {"x": 520, "y": 160, "w": 300, "h": 24}, "window": {"pid": 510, "window_id": 3, "app": "Notes"}}"#
    );
    assert_eq!(ran.events[3].dumps(false), r#"{"event": "need_end", "need": "password", "answer": "proceed", "waited_ms": "ms"}"#);
    // the model had the password (the scenario's reply types it): it is in no record, no event and no later request
    assert!(common::scenario("password_by_id").get("replies").unwrap().items()[0].as_str().unwrap().contains("{password}"));
    let rows: Vec<String> = ran.result.turns[0].get("cmds").unwrap().items().iter().map(|c| common::norm(c).dumps(false)).collect();
    assert_eq!(
        rows,
        [
            r#"{"line": "click #ac", "kind": "click", "args": [], "hit": "field \"Password\""}"#,
            r#"{"line": "type \"[hidden]\"", "kind": "need", "need": "password", "answer": "proceed", "waited_ms": "ms"}"#,
        ]
    );
    let everything = format!("{}{}{}", Json::arr(ran.events.iter().cloned()).dumps(false), Json::arr(ran.result.turns.iter().cloned()).dumps(false), ran.bodies.join(""));
    assert!(!everything.contains(&password) && !everything.contains(&password[..6]));
    // one request had been sent when the user was asked, and the window is read again afterwards
    let asked = ran.asked.as_ref().unwrap();
    assert_eq!((asked.len(), asked[0].get("requests").and_then(Json::as_i64)), (1, Some(1)));
    let at = asked[0].get("calls").and_then(Json::as_i64).unwrap() as usize;
    assert_eq!(ran.calls[at - 1].str_at("tool"), Some("click"));
    // after the user's yes the window is read again without a picture: the password field has to be there still
    assert_eq!(ran.calls[at].dumps(false), r#"{"tool": "get_window_state", "args": {"pid": 510, "window_id": 3, "tree_format": "both", "max_elements": 400, "include_screenshot": false}}"#);
    assert_eq!(ran.calls[at + 1].str_at("tool"), Some("list_windows"), "the check after the turn");
    // then a fresh read; what changed is asked for against the read the model saw, not against the check
    assert_eq!(ran.calls[at + 2].get("args").unwrap().str_at("since"), Some("s1"));
    assert_eq!(ran.calls[at + 3].get("args").unwrap().str_at("screenshot_format"), Some("jpeg"));
    assert!(prompt(&ran, 2).contains("\nFeedback:\nclick #ac -> field \"Password\"\nthe user entered the password themselves\n"));
    assert!(prompt(&ran, 2).lines().any(|r| r == "#ac field \"Password\" = \"[hidden]\" 283 184"));
    assert_eq!((ran.result.actions, ran.result.refused, ran.drops), (2, 0, 1));
    assert!(ran.result.waited_ms.is_some());
}

/// Typed text, a tool call, a printable key and a paste all go where the cursor is: after a click on a password field
/// every one of them is the user's. Keys that enter nothing are sent. A click on a button or on a plain area leaves
/// the cursor where it was; a click on another text field moves it.
#[test]
fn text_after_a_click_on_a_password_field() {
    let ran = run_scenario("password_click_then_type");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command click 283 184 [click]",
            "need password \"Password\"",
            "need_end proceed",
            "reply 1",
            "turn 2",
            "need password \"Password\"",
            "need_end decline",
            "reply 2",
            "turn 3",
            "command press Backspace [press]",
            "command click #ag [click]",
            "command click 990 990 [click]",
            "need password \"Password\"",
            "need_end decline",
            "reply 3",
            "turn 4",
            "command click #ab [click]",
            "command type \"sam\" [type]",
            "command press a [press]",
            "reply 4",
            "turn 5",
            "command done [done]",
            "reply 5",
            "end done",
        ]
    );
    assert_eq!(
        acted(&ran),
        [
            r#"click {"pid": 510, "window_id": 3, "x": 170, "y": 92, "post_action_wait": "none"}"#,
            r#"press_key {"pid": 510, "window_id": 3, "key": "delete", "post_action_wait": "none"}"#,
            r#"click {"element_token": "s4:6", "post_action_wait": "none"}"#,
            r#"click {"pid": 510, "window_id": 3, "x": 594, "y": 495, "post_action_wait": "none"}"#,
            r#"click {"element_token": "s5:1", "post_action_wait": "none"}"#,
            r#"type_text {"pid": 510, "window_id": 3, "text": "sam", "post_action_wait": "none"}"#,
            r#"press_key {"pid": 510, "window_id": 3, "key": "a", "post_action_wait": "none"}"#,
        ]
    );
    assert!(prompt(&ran, 3).contains("\nthe user did not enter the password\n"));
    // a turn in which the user was asked is not reported as a turn without a command
    assert!(!prompt(&ran, 3).contains("no command was executed"));
    assert_eq!(ran.result.turns[2].get("cmds").unwrap().items()[3].str_at("line"), Some("press [hidden]"));
    assert_eq!((ran.result.actions, ran.result.refused), (7, 2));

    // without a callback nobody can enter it: declined, nothing typed
    let ran = run_scenario("password_default");
    assert_eq!(acted(&ran), [r#"click {"element_token": "s1:2", "post_action_wait": "none"}"#]);
    assert_eq!(ran.outline()[2..4], ["need password \"Password\"", "need_end decline"]);
    assert!(prompt(&ran, 2).contains("\nthe user did not enter the password\n"));

    // the user stops the task instead: it ends there
    let ran = run_scenario("password_stop");
    assert_eq!(ran.outline(), ["turn 1", "command click #ad [click]", "need password \"\"", "need_end stop", "reply 1", "end stopped"]);
    assert_eq!(common::norm(&ran.result.turns[0].get("cmds").unwrap().items()[1]).dumps(false), r#"{"line": "type \"[hidden]\"", "kind": "not_sent", "why": "stopped", "need": "password", "answer": "stop", "waited_ms": "ms"}"#);
    assert_eq!((ran.result.stop.as_str(), ran.prompts.len()), ("stopped", 1));
}

/// With confirmations on, a click on a control that sends, deletes, pays or publishes waits for the user's yes.
#[test]
fn a_consequential_click_waits_for_a_yes() {
    let ran = run_scenario("confirm_approved");
    assert_eq!(
        ran.outline(),
        ["turn 1", "need confirm \"Send\"", "need_end proceed", "command click #ae [click]", "reply 1", "turn 2", "command done \"sent\" [done]", "reply 2", "end done"]
    );
    assert_eq!(
        ran.events[1].dumps(false),
        r#"{"event": "need", "need": "confirm", "line": "click #ae", "name": "Send", "frame": {"x": 520, "y": 250, "w": 80, "h": 30}, "window": {"pid": 510, "window_id": 3, "app": "Notes"}}"#
    );
    // the click is sent against the read made after the yes (the second read: the window is what the user was shown);
    // the reply ended at the question (`click #ag` is not run)
    assert_eq!(acted(&ran), [r#"click {"element_token": "s2:4", "post_action_wait": "none"}"#]);
    assert_eq!(
        common::norm(&ran.result.turns[0].get("cmds").unwrap().items()[0]).dumps(false),
        r#"{"line": "click #ae", "kind": "click", "args": [], "hit": "button \"Send\"", "need": "confirm", "answer": "proceed", "waited_ms": "ms"}"#
    );
    assert!(prompt(&ran, 2).contains("Confirmed commands:\nclick #ae (button \"Send\")\nFeedback:\nclick #ae -> button \"Send\"\n"));
    assert_eq!((ran.result.actions, ran.result.refused), (1, 0));

    // a no: nothing is sent, the model is told, and it counts as refused. By id and by position, click and double click.
    let ran = run_scenario("confirm_declined");
    assert!(acted(&ran).is_empty());
    assert_eq!(ran.outline()[1..4], ["need confirm \"Send\"", "need_end decline", "command click #ae [reject]"]);
    assert_eq!(ran.outline()[6..9], ["need confirm \"Delete note\u{2026}\"", "need_end decline", "command double 275 370 [reject]"]);
    assert!(prompt(&ran, 2).contains("\nFeedback:\nnot sent: click #ae (the user declined)\n"));
    assert!(prompt(&ran, 3).contains("\nnot sent: double 275 370 (the user declined)\n"));
    assert_eq!((ran.result.actions, ran.result.refused, ran.result.first_action_ms), (0, 2, None));

    // no callback: the same no
    let ran = run_scenario("confirm_default");
    assert!(acted(&ran).is_empty());
    assert_eq!(ran.outline()[1..4], ["need confirm \"Delete note\u{2026}\"", "need_end decline", "command click #af [reject]"]);

    // `type #id "text"` on such a control: the reply stops at the click, the text is not typed
    let ran = run_scenario("confirm_type_pair");
    assert_eq!(acted(&ran), [r#"click {"element_token": "s2:4", "post_action_wait": "none"}"#]);
    assert!(prompt(&ran, 2).contains("\nnot sent: type \"hello\" (not typed: the turn stopped at a click the user has to confirm)\n"));
}

/// Confirmations are off unless the policy switches them on: the loop then behaves as it did before they existed.
#[test]
fn confirmations_are_off_by_default() {
    let ran = run_scenario("confirm_off");
    assert_eq!(
        ran.outline(),
        ["turn 1", "command click #ae [click]", "command click #ag [click]", "reply 1", "turn 2", "command done \"sent\" [done]", "reply 2", "end done"]
    );
    assert_eq!(acted(&ran).len(), 2);
    // nobody was asked: no time is reported for it, in the end event or in the result
    assert_eq!(end_of(&ran).dumps(false), r#"{"event": "end", "stop": "done", "done_said": "sent", "fail_said": null, "actions": 2, "refused": 0, "first_action_ms": "ms", "wall_ms": "ms"}"#);
    assert_eq!((ran.result.waited_ms, ran.drops), (None, 0));
    assert!(!Json::arr(ran.result.turns.iter().cloned()).dumps(false).contains("need"));
}

/// Which names ask. A listed word on its own does ("Resend later": resend is in the list); a word that only contains
/// one does not ("Postpone", "Border style", "Design notes"). A click on a button's picture asks for the button, a
/// name in Chinese asks, a text that is not a button asks too ("Order summary"); a text field never does.
#[test]
fn which_controls_ask() {
    let ran = run_scenario("confirm_words");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command click #ag [click]",
            "command click #an [click]",
            "command click #al [click]",
            "command click #ao [click]",
            "need confirm \"Resend later\"",
            "need_end proceed",
            "command click #ah [click]",
            "reply 1",
            "turn 2",
            "need confirm \"Pay now\"",
            "need_end decline",
            "command click 208 450 [reject]",
            "reply 2",
            "turn 3",
            "need confirm \"\u{53d1}\u{9001}\u{90ae}\u{4ef6}\"",
            "need_end proceed",
            "command click #ai [click]",
            "reply 3",
            "turn 4",
            "need confirm \"Order summary\"",
            "need_end stop",
            "reply 4",
            "end stopped",
        ]
    );
    let clicked: Vec<String> = acted(&ran).iter().map(|c| c.split('"').nth(3).unwrap_or("").to_string()).collect();
    // the two clicks the user allowed are sent against the read made after each yes
    assert_eq!(clicked, ["s1:6", "s1:13", "s1:11", "s1:14", "s2:7", "s5:8"]);
    assert_eq!((ran.result.stop.as_str(), ran.result.actions, ran.result.refused), ("stopped", 6, 1));
}

const NOT_KNOWN: &str = "this window has a password field and the cursor's place is not known: click the field you mean first";

/// A window with a password field, and the client does not know where the cursor is: text without a target is not
/// sent, nobody is asked, and the model is told to click the field it means. What it wanted to enter may be the
/// password, so it is in no event, no record and no later request.
#[test]
fn text_without_a_target_waits_for_a_click_on_a_field() {
    let ran = run_scenario("untargeted_unknown");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command type \"[hidden]\" [reject]",
            "command press [hidden] [reject]",
            "command press [hidden] [reject]",
            "command press Backspace [press]",
            "command click #ab [click]",
            "command type \"sam\" [type]",
            "reply 1",
            "turn 2",
            "command press b [press]",
            "command click #ad [click]",
            "need password \"Passcode\"",
            "need_end proceed",
            "reply 2",
            "turn 3",
            "command done [done]",
            "reply 3",
            "end done",
        ]
    );
    assert_eq!(
        acted(&ran),
        [
            r#"press_key {"pid": 620, "window_id": 9, "key": "delete", "post_action_wait": "none"}"#,
            r#"click {"element_token": "s1:1", "post_action_wait": "none"}"#,
            r#"type_text {"pid": 620, "window_id": 9, "text": "sam", "post_action_wait": "none"}"#,
            r#"press_key {"pid": 620, "window_id": 9, "key": "b", "post_action_wait": "none"}"#,
            r#"click {"element_token": "s2:3", "post_action_wait": "none"}"#,
        ]
    );
    assert_eq!(ran.events[1].dumps(false), format!(r#"{{"event": "command", "line": "type \"[hidden]\"", "kind": "reject", "why": "{NOT_KNOWN}"}}"#));
    for line in [format!("not sent: type \"[hidden]\" ({NOT_KNOWN})"), format!("not sent: press [hidden] ({NOT_KNOWN})")] {
        assert!(prompt(&ran, 2).lines().any(|r| r == line), "turn 2 lacks: {line}");
    }
    // the first reply typed the password without a target: the reply is not kept, and the text is nowhere
    assert!(common::scenario("untargeted_unknown").get("replies").unwrap().items()[0].as_str().unwrap().starts_with("type \"{password}\""));
    assert_eq!((ran.result.turns[0].str_at("raw"), ran.result.turns[1].str_at("raw"), ran.result.turns[2].str_at("raw")), (Some("[hidden]"), Some("[hidden]"), Some("done\n")));
    let password = common::password();
    let everything = format!("{}{}{}", Json::arr(ran.events.iter().cloned()).dumps(false), Json::arr(ran.result.turns.iter().cloned()).dumps(false), ran.bodies.join(""));
    assert!(!everything.contains(&password) && !everything.contains(&password[..6]));
    assert_eq!((ran.result.actions, ran.result.refused), (5, 3));
    // only the click on the password field asked the user
    assert_eq!(ran.asked.as_ref().map(Vec::len), Some(1));
}

/// What makes the cursor's place unknown again: Tab, Enter outside a text field of several lines, a click on a label,
/// text that carries a tab, and a window that lists other text fields than at the read before.
#[test]
fn the_cursors_place_is_lost_and_found() {
    let refused = |ran: &common::Ran| ran.outline().iter().filter(|l| l.ends_with("[reject]")).count();
    let ran = run_scenario("untargeted_after_tab");
    assert_eq!(
        ran.outline()[1..14],
        [
            "command click #ab [click]",
            "command type \"sam\" [type]",
            "command press Tab [press]",
            "command type \"[hidden]\" [reject]",
            "command press Shift+Tab [press]",
            "command press [hidden] [reject]",
            "reply 1",
            "turn 2",
            "command click #ac [click]",
            "command type \"hello\" [type]",
            "command press Enter [press]",
            "command type \"second line\" [type]",
            "command click #ab [click]",
        ]
    );
    // turn 3, after Enter in the field of one line: plain text, `type #id` on a label, a tool call: none is sent
    assert_eq!(ran.outline()[17..21], ["command type \"[hidden]\" [reject]", "command click #af [click]", "command type \"[hidden]\" [reject]", "command type \"[hidden]\" [reject]"]);
    assert_eq!((refused(&ran), ran.result.refused, ran.asked.as_ref().map(Vec::len)), (5, 5, Some(0)));
    let typed: Vec<String> = acted(&ran).into_iter().filter(|c| c.starts_with("type_text")).collect();
    assert_eq!(typed.len(), 3, "sam, hello, second line: {typed:?}");

    // the window lists one more text field after the scroll: unknown from that read on, known again after a click
    let ran = run_scenario("untargeted_page_change");
    assert_eq!(ran.outline()[1..5], ["command click #ab [click]", "command type \"sam\" [type]", "command scroll 500 500 0 300 [scroll]", "command type \"more\" [type]"]);
    assert_eq!(ran.outline()[7..10], ["command type \"[hidden]\" [reject]", "command click #ah [click]", "command type \"SAVE10\" [type]"]);
    // the read after that lists the same fields: the place is still known
    assert_eq!(ran.outline()[12], "command type \"!\" [type]");
    assert_eq!(refused(&ran), 1);

    // text with a tab in it would go on in the next field; a click on a label is no target
    let ran = run_scenario("untargeted_moves");
    let why: Vec<&str> = ran.events.iter().filter_map(|e| e.str_at("why")).collect();
    let moves = "this window has a password field and the text has a tab or a line break, which moves the cursor: type one field at a time";
    assert_eq!(why, [moves, NOT_KNOWN, NOT_KNOWN, moves]);
    let typed: Vec<String> = ran.calls.iter().filter(|c| c.str_at("tool") == Some("type_text")).map(|c| c.get("args").unwrap().str_at("text").unwrap().to_string()).collect();
    assert_eq!(typed, ["sam\t", "a\nb"]);
    let password = common::password();
    assert!(!format!("{}{}", Json::arr(ran.events.iter().cloned()).dumps(false), Json::arr(ran.result.turns.iter().cloned()).dumps(false)).contains(&password));

    // a window without a password field: nothing of this applies
    let ran = run_scenario("untargeted_no_password_field");
    assert_eq!((refused(&ran), ran.result.actions, ran.result.refused), (0, 5, 0));
}

/// With confirmations on, a key that may press a control a click would be asked about waits for a yes: Enter outside
/// a text field of several lines (pressed, or typed as a line break), and cmd+return and cmd+delete always.
#[test]
fn keys_that_submit_wait_for_a_yes() {
    let ran = run_scenario("enter_single_line");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "command click #ab [click]",
            "command type \"sam\" [type]",
            "need confirm \"return\"",
            "need_end proceed",
            "command press Enter [press]",
            "reply 1",
            "turn 2",
            "need confirm \"return\"",
            "need_end decline",
            "command press Enter [reject]",
            "reply 2",
            "turn 3",
            "command done [done]",
            "reply 3",
            "end done",
        ]
    );
    // the need names the key and up to three controls that send or pay (not "Delete note…"); there is no frame to point at
    assert_eq!(
        ran.events[3].dumps(false),
        "{\"event\": \"need\", \"need\": \"confirm\", \"line\": \"press Enter\", \"name\": \"return\", \"frame\": null, \"window\": {\"pid\": 510, \"window_id\": 3, \"app\": \"Notes\"}, \
         \"controls\": [\"Send\", \"Resend later\", \"\u{53d1}\u{9001}\u{90ae}\u{4ef6}\"]}"
    );
    assert_eq!(ran.events[10].dumps(false), r#"{"event": "command", "line": "press Enter", "kind": "reject", "args": ["Enter"], "why": "the user declined", "need": "confirm", "answer": "decline", "waited_ms": "ms"}"#);
    assert!(prompt(&ran, 3).contains("\nnot sent: press Enter (the user declined)\n"));
    assert_eq!(acted(&ran).iter().filter(|c| c.starts_with("press_key")).count(), 1, "one Enter was sent, after the yes");
    assert_eq!((ran.result.actions, ran.result.refused), (3, 1));

    // a line break typed into a field of one line is an Enter: the whole text waits
    let ran = run_scenario("enter_typed");
    assert_eq!(ran.outline()[2..5], ["need confirm \"return\"", "need_end decline", "command type \"sam\\n\" [reject]"]);
    assert_eq!(ran.outline()[8..11], ["need confirm \"return\"", "need_end proceed", "command type \"sam\\n\" [type]"]);
    assert_eq!(acted(&ran).last().map(String::as_str), Some(r#"type_text {"pid": 510, "window_id": 3, "text": "sam\n", "post_action_wait": "none"}"#));

    // in a text field of several lines Enter is a new line, and where no such control shows it presses nothing
    for name in ["enter_text_area", "enter_no_asking_control"] {
        let ran = run_scenario(name);
        assert!(!ran.outline().iter().any(|l| l.starts_with("need")), "{name}");
        assert!(acted(&ran).iter().any(|c| c.starts_with("press_key") && c.contains("\"return\"")), "{name}: Enter was sent");
        assert_eq!(ran.result.refused, 0, "{name}");
    }

    // cmd+return and cmd+delete: always, when the app's key list has them at all
    let ran = run_scenario("keys_cmd");
    assert_eq!(
        ran.outline(),
        [
            "turn 1",
            "need confirm \"cmd+return\"",
            "need_end proceed",
            "command press cmd+Enter [press]",
            "reply 1",
            "turn 2",
            "need confirm \"cmd+delete\"",
            "need_end decline",
            "command press cmd+Backspace [reject]",
            "reply 2",
            "turn 3",
            "need confirm \"cmd+delete\"",
            "need_end stop",
            "reply 3",
            "end stopped",
        ]
    );
    assert_eq!(ran.events[1].get("controls").map(|c| c.dumps(false)).as_deref(), Some("[]"));
    assert_eq!(acted(&ran), [r#"hotkey {"pid": 620, "window_id": 9, "keys": ["cmd", "return"], "post_action_wait": "none"}"#]);
    let ran = run_scenario("keys_cmd_not_allowed");
    assert_eq!(ran.outline()[1..4], ["command press cmd+Enter [reject]", "command press cmd+Backspace [reject]", "command press Shift+Enter [press]"]);

    // confirmations off: every one of these keys is sent as before
    let ran = run_scenario("keys_confirm_off");
    assert!(!ran.outline().iter().any(|l| l.starts_with("need")));
    assert_eq!((ran.result.actions, ran.result.refused, ran.result.waited_ms), (4, 0, None));
}

/// A run in the fake Driver's second window with confirmations on, for the tests that need their own callback.
fn run_notes(test: &str, replies: Vec<common::Reply>, should_stop: &dyn Fn() -> bool, on_need: &mut dyn FnMut(&desksteer::agent_loop::Need, &common::Endpoint, &std::path::Path) -> desksteer::agent_loop::Answer) -> (Vec<Json>, desksteer::agent_loop::TaskResult, Vec<String>, u32) {
    let log = common::log_file(test);
    let endpoint = common::Endpoint::serve(replies);
    let mut drv = common::fake_driver(&log);
    let mut win = common::window_of(&mut drv, Some("510:3"));
    let mut eng = common::engine(&endpoint);
    let policy = desksteer::policy::Policy { confirm: true, ..desksteer::policy::policy_for("org.example.notes") };
    let mut events = Vec::new();
    let mut ask_user = |need: &desksteer::agent_loop::Need| on_need(need, &endpoint, &log);
    let out = desksteer::agent_loop::run_task(
        &mut eng,
        &mut drv,
        &mut win,
        &policy,
        "send the note",
        None,
        &mut |kind, data| {
            let mut event = Json::obj([("event", Json::from(kind))]);
            if let Json::Obj(pairs) = data {
                pairs.iter().for_each(|(k, v)| event.set(k, v.clone()));
            }
            events.push(event);
        },
        should_stop,
        Some(&mut ask_user),
    )
    .unwrap();
    drv.close();
    let calls = common::call_lines(&log);
    let _ = std::fs::remove_file(&log);
    (events, out, calls, eng.drops)
}

fn kinds(events: &[Json]) -> Vec<&str> {
    events.iter().filter_map(|e| e.str_at("event")).collect()
}

/// While the user is asked no request to the model is open: the connection is closed before the callback is called,
/// even when the model is still writing. Nothing was sent to the desktop for the command in question either.
#[test]
fn no_request_is_open_while_the_user_is_asked() {
    use common::{delta, sse_reply, Reply};
    // the model keeps the reply open after its second line: only the client can end it
    let open_ended = Reply::Sse { pieces: vec![delta("click #ae\n").into_bytes(), delta("click #ag\n").into_bytes()], pause_ms: 300, finish: false };
    let mut at_need = None;
    let (events, out, calls, drops) = run_notes("need-hang-up", vec![open_ended, sse_reply("done\n", 5)], &|| false, &mut |need, endpoint, log| {
        at_need = Some((need.to_json().dumps(false), endpoint.wait_hung_up(1), endpoint.requests().len(), common::call_lines(log)));
        desksteer::agent_loop::Answer::Proceed
    });
    let (need, hung_up, requests, calls_then) = at_need.expect("the user was asked");
    assert_eq!(need, r#"{"need": "confirm", "line": "click #ae", "name": "Send", "frame": {"x": 520, "y": 250, "w": 80, "h": 30}, "window": {"pid": 510, "window_id": 3, "app": "Notes"}}"#);
    assert!(hung_up, "the connection to the model was closed before the user was asked");
    assert_eq!((requests, drops), (1, 1));
    assert!(!calls_then.iter().any(|c| c.starts_with("click")), "nothing was clicked before the yes");
    assert_eq!(kinds(&events), ["turn", "need", "need_end", "command", "reply", "turn", "command", "reply", "end"]);
    // after the yes: the window is read again, then the click, the check after the turn, a fresh read; the second
    // line of the reply was never run
    let after: Vec<&str> = calls[calls_then.len()..].iter().map(|c| c.split(' ').next().unwrap()).collect();
    assert_eq!(after[..5], ["get_window_state", "click", "list_windows", "get_window_state", "get_window_state"]);
    assert_eq!(calls.iter().filter(|c| c.starts_with("click")).count(), 1);
    assert_eq!((out.stop.as_str(), out.actions), ("done", 1));
}

/// The time the user takes is not the task's: it counts neither against the time limit nor in the time to the first
/// action, and it is reported on its own.
#[test]
fn waiting_for_the_user_is_off_the_clock() {
    use common::sse_reply;
    let pause = 1000.0;
    let started = std::time::Instant::now();
    let (events, out, _, _) = run_notes("need-clock", vec![sse_reply("click #ae\n", 5), sse_reply("done\n", 5)], &|| false, &mut |_, _, _| {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        desksteer::agent_loop::Answer::Proceed
    });
    let total = started.elapsed().as_secs_f64() * 1000.0;
    let waited = out.waited_ms.expect("the wait is reported");
    assert!(waited >= pause, "waited {waited} ms");
    // the click was the first action, and it came after the wait
    let first = out.first_action_ms.expect("the click was sent");
    assert!(out.wall_ms + waited <= total + 1.0, "wall {} + waited {waited} > total {total}", out.wall_ms);
    assert!(first <= out.wall_ms && first + waited <= total + 1.0, "first action at {first} ms of {total} with {waited} waited");
    let end = events.last().unwrap();
    assert_eq!((end.num_at("waited_ms"), end.num_at("wall_ms"), end.num_at("first_action_ms")), (Some(waited), Some(out.wall_ms), Some(first)));
    let need_end = events.iter().find(|e| e.str_at("event") == Some("need_end")).unwrap();
    assert_eq!(need_end.num_at("waited_ms"), Some(waited));
    assert_eq!(out.turns[0].get("cmds").unwrap().items()[0].num_at("waited_ms"), Some(waited));
}

/// The stop flag is raised while the user is asked (the window's stop button, a signal): whatever the answer, nothing
/// more is sent.
#[test]
fn a_stop_while_the_user_is_asked_wins_over_the_answer() {
    use common::sse_reply;
    let stopped = std::cell::Cell::new(false);
    let (events, out, calls, _) = run_notes("need-stop", vec![sse_reply("click #ae\n", 5), sse_reply("done\n", 5)], &|| stopped.get(), &mut |_, _, _| {
        stopped.set(true);
        desksteer::agent_loop::Answer::Proceed
    });
    assert_eq!(kinds(&events), ["turn", "need", "need_end", "reply", "end"]);
    assert_eq!(events[2].str_at("answer"), Some("stop"));
    assert!(!calls.iter().any(|c| c.starts_with("click")), "the click was not sent");
    assert_eq!((out.stop.as_str(), out.actions, out.n_turns), ("stopped", 0, 1));
    assert_eq!(common::norm(&out.turns[0].get("cmds").unwrap().items()[0]).dumps(false), r#"{"line": "click #ae", "kind": "not_sent", "why": "stopped", "need": "confirm", "answer": "stop", "waited_ms": "ms"}"#);
}
