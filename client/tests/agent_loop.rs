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
    assert_eq!(end_of(&ran).dumps(false), r#"{"event": "end", "stop": "done", "done_said": "the display shows 15", "actions": 4, "refused": 0, "first_action_ms": "ms", "wall_ms": "ms"}"#);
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
         click #am -> button \"History\"\nafter turn 2, changes in the window: ~ AXStaticText = \"7\"; ~ [19] AXStaticText = \"Unit [hidden]\"\nTurn 3 of 10. Reply with command lines only."
    ));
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
    let out = desksteer::agent_loop::run_task(&mut eng, &mut drv, &mut win, &desksteer::policy::policy_for(""), "anything", None, &mut |kind, _| kinds.push(kind.to_string()), &|| true).unwrap();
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
    let names = ["full", "refused", "limit", "stop", "toolcalls", "read_only", "turns", "type_into", "type_into_read_only", "type_into_stop", "toolcall_rejected", "about"];
    let known = match expected.get("scenarios") {
        Some(Json::Obj(pairs)) => pairs.len(),
        _ => 0,
    };
    assert_eq!(names.len(), known, "every scenario of expected.json is run");
    for name in names {
        let ran = run_scenario(name);
        // whatever the scenario: the machine's identifiers (invented here) are in no request to the model
        for (i, body) in ran.bodies.iter().enumerate() {
            for s in common::secret() {
                assert!(!body.contains(&s), "{name}: request {} contains {s}", i + 1);
            }
        }
        let ran = ran.record();
        let want = expected.get("scenarios").and_then(|s| s.get(name)).unwrap_or_else(|| panic!("expected.json has no {name}"));
        for part in ["events", "prompts", "calls", "turns", "result", "drops"] {
            let (got, want) = (ran.get(part).unwrap(), want.get(part).unwrap());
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
    let mut kinds = Vec::new();
    let out = desksteer::agent_loop::run_task(&mut eng, &mut drv, &mut win, &desksteer::policy::policy_for(""), "press 7", None, &mut |kind, _| kinds.push(kind.to_string()), &|| false).unwrap();
    assert_eq!(kinds, ["turn", "command", "reply", "turn", "end"]);
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions), ("error", 2, 1));
    assert_eq!(out.turns[1].dumps(false), r#"{"turn": 2, "error": "endpoint HTTP 500: out of memory"}"#);
    let _ = std::fs::remove_file(&log);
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
