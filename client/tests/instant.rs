//! Requests that are one command and need no model: which phrases count ([`desksteer::instant`]), and what the loop
//! does with such a line (the fake Driver, and a fake endpoint that must never be asked).

mod common;

use desksteer::agent_loop::{run_task_with, Answer, Hooks, Need, TaskResult};
use desksteer::instant::line;
use desksteer::json::Json;
use desksteer::policy::{policy_for, Policy};

fn calculator() -> Policy {
    policy_for("com.apple.calculator")
}

#[test]
fn phrases_that_are_one_command() {
    let p = calculator();
    for (said, command) in [
        ("scroll down", "scroll 500 500 0 600"),
        ("Scroll down.", "scroll 500 500 0 600"),
        ("please scroll up", "scroll 500 500 0 -600"),
        ("Please scroll up a little!", "scroll 500 500 0 -200"),
        ("scroll down a lot", "scroll 500 500 0 1200"),
        ("page down", "scroll 500 500 0 600"),
        ("向下滚动", "scroll 500 500 0 600"),
        ("请往下滚一点。", "scroll 500 500 0 200"),
        ("往上滚很多", "scroll 500 500 0 -1200"),
        ("上一页", "scroll 500 500 0 -600"),
        ("Press CMD+C", "press cmd+c"),
        ("press escape", "press escape"),
        ("press 7", "press 7"),
        ("按 enter", "press enter"),
        ("type \"Hello, World\"", "type \"Hello, World\""),
        ("Type \u{201c}24*17=\u{201d}", "type \"24*17=\""),
        ("输入 \u{300c}你好\u{300d}", "type \"你好\""),
        ("请输入\"7+8=\"", "type \"7+8=\""),
    ] {
        assert_eq!(line(said, &p).as_deref(), Some(command), "{said}");
    }
}

#[test]
fn everything_else_goes_to_the_model() {
    let p = calculator();
    // the combinations are the window's own: what the text editor sends, the calculator does not
    let editor = policy_for("com.apple.TextEdit");
    for (said, command) in [("press cmd+a", "press cmd+a"), ("按 cmd+z", "press cmd+z"), ("按下cmd+shift+z", "press cmd+shift+z"), ("press shift+down", "press shift+down")] {
        assert_eq!(line(said, &editor).as_deref(), Some(command), "{said}");
        assert_eq!(line(said, &p), None, "{said} in the calculator");
    }
    for said in [
        "",
        "scroll",
        "scroll down to the prices",
        "scroll down and click Buy",
        "add 7 and 8",
        "press",
        "press send",              // a button, not a key
        "press the equals button", // not a key either
        "press cmd+q",             // a combination this window's policy does not send
        "press cmd",               // a modifier alone
        "press cmd+hello",
        "按字母排序",              // "sort by letter" begins with the word for "press"
        "type hello",              // without quotes it may be a task: "type a letter to Ann"
        "type a letter to Ann",
        "type \"\"",
        "type \"a\" and press return",
        "type \"one\\two\"",
        "输入法设置",
        "向下滚动到价格",
    ] {
        assert_eq!(line(said, &p), None, "{said}");
    }
}

/// One instant line through the loop, in the fake window `window` with `policy`. Returns the events as short texts,
/// the result, the Driver calls that act, and how many requests the endpoint got.
fn run(test: &str, window: Option<&str>, policy: &Policy, instant: &str, should_stop: &dyn Fn() -> bool, answer: Option<Answer>) -> (Vec<String>, TaskResult, Vec<String>, usize) {
    let log = common::log_file(test);
    let endpoint = common::Endpoint::serve(Vec::new());
    let mut drv = common::fake_driver(&log);
    let mut win = common::window_of(&mut drv, window);
    let mut eng = common::engine(&endpoint);
    let mut events = Vec::new();
    let mut on_event = |kind: &str, data: &Json| {
        events.push(match kind {
            "command" => format!("command {} [{}]", data.str_at("line").unwrap_or(""), data.str_at("kind").unwrap_or("")),
            "need" => format!("need {}", data.str_at("need").unwrap_or("")),
            "need_end" => format!("need_end {}", data.str_at("answer").unwrap_or("")),
            "end" => format!("end {} instant={}", data.str_at("stop").unwrap_or(""), data.get("instant").is_some_and(Json::truthy)),
            other => other.to_string(),
        });
    };
    let mut on_need = |_: &Need| answer.expect("the test gave no answer for a need");
    let hooks = Hooks { instant: Some(instant.to_string()), ..Hooks::default() };
    let on_need: Option<&mut dyn FnMut(&Need) -> Answer> = if answer.is_some() { Some(&mut on_need) } else { None };
    let out = run_task_with(&mut eng, &mut drv, &mut win, policy, "the request as it was said", None, &mut on_event, should_stop, on_need, hooks).unwrap();
    drv.close();
    let acted = common::call_lines(&log).into_iter().filter(|l| ["scroll", "press_key", "type_text", "click"].iter().any(|tool| l.starts_with(tool))).collect();
    let _ = std::fs::remove_file(&log);
    (events, out, acted, endpoint.requests().len())
}

#[test]
fn an_instant_command_is_sent_without_a_request() {
    let p = calculator();
    let said = line("scroll down", &p).unwrap();
    let (events, out, acted, requests) = run("instant-scroll", None, &p, &said, &|| false, None);
    assert_eq!(events, ["turn", "command scroll 500 500 0 600 [scroll]", "reply", "end done instant=true"]);
    assert_eq!((out.stop.as_str(), out.n_turns, out.actions, out.refused, out.instant), ("done", 1, 1, 0, true));
    assert_eq!(out.done_said, None);
    assert!(out.first_action_ms.is_some());
    assert_eq!(acted.len(), 1, "{acted:?}");
    assert!(acted[0].starts_with("scroll "), "{acted:?}");
    assert_eq!(requests, 0, "the model was asked");
    // the turn's record says what the line was and that no reply stands behind it
    assert_eq!(out.turns[0].str_at("raw"), Some("scroll 500 500 0 600"));
    assert!(out.turns[0].get("instant").is_some_and(Json::truthy) && out.turns[0].get("first_token_ms").is_none());
}

#[test]
fn a_task_of_the_model_says_nothing_of_instant() {
    let ran = common::run_scenario("full");
    assert!(!ran.result.instant);
    assert!(ran.events.iter().all(|e| !e.has("instant")));
}

#[test]
fn a_line_the_policy_refuses_ends_the_task_and_nothing_is_sent() {
    // the session never hands such a line over (`line` asks the policy first); the loop refuses it all the same
    let (events, out, acted, requests) = run("instant-refused", None, &calculator(), "press cmd+q", &|| false, None);
    assert_eq!(events.last().map(String::as_str), Some("end refused instant=true"));
    assert_eq!((out.stop.as_str(), out.actions, out.refused, out.instant), ("refused", 0, 1, true));
    assert!(acted.is_empty(), "{acted:?}");
    assert_eq!(requests, 0);
}

#[test]
fn the_stop_flag_wins() {
    let (events, out, acted, requests) = run("instant-stopped", None, &calculator(), "scroll 500 500 0 600", &|| true, None);
    assert_eq!(events, ["end stopped instant=true"]);
    assert_eq!((out.stop.as_str(), out.actions), ("stopped", 0));
    assert!(acted.is_empty() && requests == 0);
}

#[test]
fn text_is_not_typed_into_a_window_with_a_password_field() {
    // the cursor's place is not known in the window with the password fields: as for a line of the model, the text
    // is not sent
    let p = common::rules_of("com.apple.Notes", None, true);
    let said = line("type \"hunter2\"", &p).unwrap();
    let (events, out, acted, requests) = run("instant-password", Some("510:3"), &p, &said, &|| false, Some(Answer::Proceed));
    assert_eq!(events.last().map(String::as_str), Some("end refused instant=true"));
    assert_eq!((out.stop.as_str(), out.actions), ("refused", 0));
    assert!(acted.is_empty(), "{acted:?}");
    assert_eq!(requests, 0);
}

#[test]
fn a_key_that_may_send_still_waits_for_a_yes() {
    // Return in the window with the "Send" button, confirmations on: the user is asked, as for a line of the model
    let p = common::rules_of("com.apple.Notes", None, true);
    let said = line("press return", &p).unwrap();
    let (events, out, acted, requests) = run("instant-confirm-no", Some("510:3"), &p, &said, &|| false, Some(Answer::Decline));
    assert!(events.contains(&"need confirm".to_string()) && events.contains(&"need_end decline".to_string()), "{events:?}");
    assert_eq!((out.stop.as_str(), out.actions), ("refused", 0));
    assert!(acted.is_empty() && requests == 0, "{acted:?}");

    let (events, out, acted, requests) = run("instant-confirm-yes", Some("510:3"), &p, &said, &|| false, Some(Answer::Proceed));
    assert!(events.contains(&"need confirm".to_string()) && events.contains(&"need_end proceed".to_string()), "{events:?}");
    assert_eq!((out.stop.as_str(), out.actions, out.instant), ("done", 1, true));
    assert_eq!(acted.len(), 1, "{acted:?}");
    assert!(acted[0].starts_with("press_key "), "{acted:?}");
    assert_eq!(requests, 0);
}
