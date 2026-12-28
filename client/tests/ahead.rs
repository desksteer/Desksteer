//! A first reply that was asked for before the task began (`agent_loop::read_ahead`, `Hooks::ahead`): when it is used,
//! when it is dropped, and that its lines go the way the lines of any reply go. Against the fake Driver and a fake
//! endpoint on a local port.

mod common;

use std::cell::Cell;

use common::{calls, engine, fake_driver_with, log_file, rules_of, sse_reply, window_of, Endpoint};
use desksteer::agent_loop::{read_ahead, run_task_with, Answer, Hooks, Need, TaskResult};
use desksteer::driver::{Driver, Win};
use desksteer::json::Json;

struct Ran {
    out: TaskResult,
    /// "ahead true", "need confirm", "command click #ae [click]"
    events: Vec<String>,
    requests: Vec<String>,
    /// what reached the desktop, in order: the tool's name
    acted: Vec<String>,
    /// the element references that were used
    tokens: Vec<String>,
}

/// Ask ahead, let `between` happen, then run the task with what was kept.
fn run(test: &str, window: Option<&str>, bundle: &str, replies: &[&str], between: impl Fn(&mut Driver, &mut Win), hooks: Hooks, answer: Answer) -> Ran {
    let log = log_file(test);
    let endpoint = Endpoint::serve(replies.iter().map(|r| sse_reply(r, 7)).collect());
    let mut drv = fake_driver_with(&log, None, None);
    let mut win = window_of(&mut drv, window);
    let mut eng = engine(&endpoint);
    let ahead = read_ahead(&mut eng, &mut drv, &mut win, "the task", &|| true);
    assert!(ahead.is_some());
    let acting = |log: &std::path::Path| -> Vec<String> {
        calls(log).iter().map(|c| c.str_at("tool").unwrap_or("").to_string()).filter(|t| !matches!(t.as_str(), "list_windows" | "get_window_state")).collect()
    };
    assert!(acting(&log).is_empty(), "asking ahead only reads");
    between(&mut drv, &mut win);
    let before = acting(&log).len();
    let mut events = Vec::new();
    let mut on_event = |kind: &str, data: &Json| match kind {
        "ahead" => events.push(format!("ahead {}", data.get("used").is_some_and(Json::truthy))),
        "need" => events.push(format!("need {}", data.str_at("need").unwrap_or(""))),
        "command" => events.push(format!("command {} [{}]", data.str_at("line").unwrap_or(""), data.str_at("kind").unwrap_or(""))),
        _ => {}
    };
    let mut on_need = |_: &Need| answer;
    let policy = rules_of(bundle, None, true);
    let out = run_task_with(&mut eng, &mut drv, &mut win, &policy, "the task", None, &mut on_event, &|| false, Some(&mut on_need), Hooks { ahead, ..hooks }).unwrap();
    drv.close();
    let acted = acting(&log).split_off(before);
    let tokens = calls(&log).iter().filter_map(|c| c.get("args")?.str_at("element_token").map(str::to_string)).collect();
    let _ = std::fs::remove_file(&log);
    Ran { tokens, out, events, requests: endpoint.requests().iter().map(|r| String::from_utf8_lossy(&r.body).into_owned()).collect(), acted }
}

const CALCULATOR: &str = "com.apple.calculator";
const TEXTEDIT: &str = "com.apple.TextEdit";

#[test]
fn it_is_the_first_turn_when_the_window_is_the_same() {
    let ran = run("ahead-same", None, CALCULATOR, &["click #af\nclick #ag\n", "done \"2\"\n"], |_, _| {}, Hooks::default(), Answer::Decline);
    assert_eq!(ran.events, ["ahead true", "command click #af [click]", "command click #ag [click]", "command done \"2\" [done]"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.n_turns, ran.out.ahead), ("done", 2, 2, true));
    assert_eq!((ran.requests.len(), ran.acted.len()), (2, 2), "each click counts at the first try");
    // the question whether anything changed was a read of its own: its id is the one that counts
    assert_eq!(ran.tokens, ["n1:5", "n1:6"]);
    // the second turn knows what the first one did, and nothing is said about changes before the first
    assert!(ran.requests[1].contains("click #af") && !ran.requests[1].contains("after turn 0"));
    // the record says that the reply was asked for ahead, and how long it took then
    assert!(ran.out.turns[0].get("ahead").is_some_and(Json::truthy) && ran.out.turns[0].has("first_token_ms"));
    assert!(ran.out.turns[1].get("ahead").is_none());
}

#[test]
fn it_is_dropped_when_the_window_has_changed() {
    let between = |drv: &mut Driver, win: &mut Win| drop(drv.call("press_key", win.target([("key", Json::from("5"))])).unwrap());
    let ran = run("ahead-changed", None, CALCULATOR, &["click #ag\n", "click #af\n", "done\n"], between, Hooks::default(), Answer::Decline);
    assert_eq!(ran.events, ["ahead false", "command click #af [click]", "command done [done]"]);
    assert_eq!((ran.requests.len(), ran.acted.len(), ran.out.ahead), (3, 1, false));
    assert_eq!(ran.out.stop, "done");
}

/// An instruction that was given in between is not known to the reply; a request that is one command needs none.
#[test]
fn it_is_dropped_for_an_instruction_and_for_an_instant_task() {
    let mut said = Some("use the other one".to_string());
    let mut inbox = || said.take();
    let ran = run("ahead-said", None, CALCULATOR, &["click #ag\n", "click #af\n", "done\n"], |_, _| {}, Hooks { inbox: Some(&mut inbox), ..Hooks::default() }, Answer::Decline);
    assert_eq!((ran.requests.len(), ran.acted.len(), ran.out.ahead), (3, 1, false));
    assert!(ran.requests[1].contains("the user says: use the other one"));
    let ran = run("ahead-instant", None, CALCULATOR, &["click #ag\n"], |_, _| {}, Hooks { instant: Some("scroll 500 500 0 600".into()), ..Hooks::default() }, Answer::Decline);
    assert_eq!((ran.requests.len(), ran.acted, ran.out.instant, ran.out.ahead), (1, vec!["scroll".to_string()], true, false));
}

/// The steps that are the user's stay theirs: a click with consequences waits for its own yes, a password is not typed.
#[test]
fn its_lines_have_no_rights_of_their_own() {
    let ran = run("ahead-confirm", Some("620:9"), TEXTEDIT, &["click #ae\nclick #af\n", "fail \"no\"\n"], |_, _| {}, Hooks::default(), Answer::Decline);
    assert_eq!(ran.events[..2], ["ahead true", "need confirm"]);
    assert!(ran.acted.is_empty(), "{:?}", ran.acted);
    let ran = run("ahead-password", Some("510:3"), TEXTEDIT, &["type #ac \"invented\"\n", "fail \"no\"\n"], |_, _| {}, Hooks::default(), Answer::Decline);
    assert_eq!((ran.events[0].as_str(), ran.events.iter().filter(|e| *e == "need password").count()), ("ahead true", 1), "{:?}", ran.events);
    assert!(!ran.acted.contains(&"type_text".to_string()), "{:?}", ran.acted);
    assert!(!ran.out.turns[0].dumps(false).contains("invented"), "what the model wanted to type is not kept");
}

/// Once the words are not wanted any more nothing is sent, and a reply that is on its way is dropped.
#[test]
fn it_ends_when_it_is_not_wanted() {
    let log = log_file("ahead-unwanted");
    let endpoint = Endpoint::serve(vec![sse_reply("click #af\nclick #ag\nclick #ah\n", 4)]);
    let mut drv = fake_driver_with(&log, None, None);
    let mut win = window_of(&mut drv, None);
    let mut eng = engine(&endpoint);
    assert!(read_ahead(&mut eng, &mut drv, &mut win, "the task", &|| false).is_none());
    assert_eq!(endpoint.requests().len(), 0);
    let asked = Cell::new(0);
    let wanted = || {
        asked.set(asked.get() + 1);
        asked.get() < 3
    };
    assert!(read_ahead(&mut eng, &mut drv, &mut win, "the task", &wanted).is_none());
    assert_eq!((endpoint.requests().len(), eng.drops), (1, 1));
    drv.close();
    let _ = std::fs::remove_file(&log);
}
