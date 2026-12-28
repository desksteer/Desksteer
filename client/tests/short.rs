//! One short question before the loop ([`desksteer::short`]): the texts that are sent, and what the loop does with
//! each kind of reply (the fake Driver's preferences window, and a fake endpoint with canned replies).

mod common;

use desksteer::agent_loop::{run_task_with, Hooks, TaskResult};
use desksteer::driver::Driver;
use desksteer::json::Json;
use desksteer::policy::{policy_for, Policy, OPENS, TRASHED};
use desksteer::short;

const PREFS: &str = "730:12";
const REQUEST: &str = "Turn on Night Mode";

fn fixture() -> Json {
    Json::parse(&std::fs::read_to_string(common::fixture("short.json")).unwrap()).unwrap()
}

#[test]
fn the_texts_are_the_ones_the_questions_were_written_with() {
    // short.json is written by the program the questions were tried out with
    let f = fixture();
    assert_eq!(Some(short::SYSTEM), f.str_at("system"));
    assert_eq!(Some(short::ACT), f.str_at("act"));
    assert_eq!(Some(short::DONE), f.str_at("done"));
    let rows = f.str_at("rows").unwrap();
    assert_eq!(Some(short::user_text("Notes", "All Notes", rows, REQUEST, &[], short::ACT).as_str()), f.str_at("act_text"));
    assert_eq!(Some(short::user_text("", "All Notes", rows, REQUEST, &[], short::ACT).as_str()), f.str_at("act_text_no_app"));
    let extra = [short::carried("click #ab"), "Since the start of the task: changed: checkbox \"Night Mode\": \"0\" -> \"1\"".to_string()];
    assert_eq!(Some(short::user_text("Notes", "All Notes", rows, REQUEST, &extra, short::DONE).as_str()), f.str_at("done_text"));
    let limits = f.get("limits").unwrap();
    assert_eq!((limits.get("act").and_then(Json::as_i64), limits.get("done").and_then(Json::as_i64)), (Some(short::ACT_TOKENS), Some(short::DONE_TOKENS)));
}

/// What one run left behind.
struct Ran {
    /// the events as short texts
    events: Vec<String>,
    out: TaskResult,
    /// the Driver calls that act
    acted: Vec<String>,
    /// the bodies of the requests the endpoint got
    bodies: Vec<Json>,
}

impl Ran {
    /// The text of request `n`'s user message.
    fn text(&self, n: usize) -> String {
        let content = self.bodies[n].get("messages").unwrap().items()[1].get("content").unwrap().items();
        content.iter().find_map(|part| part.str_at("text")).unwrap().to_string()
    }

    fn system(&self, n: usize) -> &str {
        self.bodies[n].get("messages").unwrap().items()[0].str_at("content").unwrap()
    }

    /// Whether request `n` is a short one: no picture, one line, the short system prompt.
    fn is_short(&self, n: usize) -> bool {
        let content = self.bodies[n].get("messages").unwrap().items()[1].get("content").unwrap().items();
        let one_line = self.bodies[n].get("stop").is_some_and(|stop| stop.items().len() == 1 && stop.items()[0].as_str() == Some("\n"));
        content.len() == 1 && one_line && self.system(n) == short::SYSTEM
    }
}

/// One task in the preferences window with the short question on. `how`: "" or "stuck" (nothing changes there).
fn run_in(test: &str, how: &str, request: &str, replies: &[&str], hooks: Hooks) -> Ran {
    run_titled(test, how, request, replies, hooks, None)
}

/// [`run_in`] with the titles the window may show.
fn run_titled(test: &str, how: &str, request: &str, replies: &[&str], hooks: Hooks, titles: Option<&[String]>) -> Ran {
    run_under(&policy_for("org.example.lamp"), test, how, request, replies, hooks, titles)
}

/// [`run_titled`] under another app's policy.
fn run_under(policy: &Policy, test: &str, how: &str, request: &str, replies: &[&str], hooks: Hooks, titles: Option<&[String]>) -> Ran {
    let log = common::log_file(test);
    let endpoint = common::Endpoint::serve(replies.iter().map(|text| common::sse_reply(text, 7)).collect());
    let mut drv = Driver::with_hidden(Some(&format!("{} --prefs {how}", common::fake_driver_cmd(&log))), common::machine()).expect("the fake Driver starts");
    let mut win = common::window_of(&mut drv, Some(PREFS));
    let mut eng = common::engine(&endpoint);
    let mut events = Vec::new();
    let mut on_event = |kind: &str, data: &Json| {
        events.push(match kind {
            "command" => format!("command {} [{}]", data.str_at("line").unwrap_or(""), data.str_at("kind").unwrap_or("")),
            "short" => format!("short {:?} command={}", data.str_at("said").unwrap_or(""), data.get("command").is_some_and(Json::truthy)),
            "check" => format!("check {}", data.get("done").map(Json::py_str).unwrap_or_default()),
            "shown" => format!("shown {}", data.get("change").is_some_and(Json::truthy)),
            "end" => format!("end {} short={}", data.str_at("stop").unwrap_or(""), data.get("short").is_some_and(Json::truthy)),
            other => other.to_string(),
        });
    };
    let out = run_task_with(&mut eng, &mut drv, &mut win, policy, request, titles, &mut on_event, &|| false, None, hooks).unwrap();
    drv.close();
    let acted = common::call_lines(&log).into_iter().filter(|l| ["scroll", "press_key", "hotkey", "type_text", "click"].iter().any(|tool| l.starts_with(tool))).collect();
    let _ = std::fs::remove_file(&log);
    let bodies = endpoint.requests().iter().map(|r| Json::parse_bytes(&r.body).expect("a JSON body")).collect();
    Ran { events, out, acted, bodies }
}

fn run(test: &str, how: &str, request: &str, replies: &[&str]) -> Ran {
    run_in(test, how, request, replies, Hooks { short: true, ..Hooks::default() })
}

#[test]
fn a_click_on_a_checkbox_is_asked_about_once_and_a_yes_ends_the_task() {
    let ran = run("short-checkbox", "", REQUEST, &["click #ab", "yes"]);
    assert_eq!(ran.events, ["turn", "short \"click #ab\" command=true", "command click #ab [click]", "reply", "turn", "check True", "end done short=true"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.refused, ran.out.short, ran.out.instant), ("done", 1, 0, true, false));
    assert!(ran.out.first_action_ms.is_some());
    assert_eq!(ran.acted.len(), 1, "{:?}", ran.acted);
    assert!(ran.acted[0].starts_with("click ") && ran.acted[0].contains(":1\""), "{:?}", ran.acted);
    // two requests, both short: the question with the window as it was, the check with the window as it is
    assert_eq!(ran.bodies.len(), 2);
    assert!(ran.is_short(0) && ran.is_short(1));
    assert_eq!(ran.bodies[0].get("max_tokens").and_then(Json::as_i64), Some(short::ACT_TOKENS));
    assert_eq!(ran.bodies[1].get("max_tokens").and_then(Json::as_i64), Some(short::DONE_TOKENS));
    let rows = "text \"Appearance\"\n#ab checkbox \"Night Mode\" = \"0\" 200 233\n#ac field \"Font size\" 200 373\n#ad button \"Reset\" 150 550";
    assert_eq!(ran.text(0), short::user_text("Lamp", "Preferences", rows, REQUEST, &[], short::ACT));
    let after = rows.replace("= \"0\"", "= \"1\"");
    let extra = [short::carried("click #ab"), "Since the start of the task: changed: checkbox \"Night Mode\": \"0\" -> \"1\"".to_string()];
    assert_eq!(ran.text(1), short::user_text("Lamp", "Preferences", &after, REQUEST, &extra, short::DONE));
    // the record: the first turn holds the line and what the short question said, the second the check
    assert_eq!(ran.out.n_turns, 2);
    assert_eq!(ran.out.turns[0].str_at("raw"), Some("click #ab"));
    assert_eq!(ran.out.turns[0].get("short").and_then(|s| s.str_at("said")), Some("click #ab"));
    assert!(ran.out.turns[1].get("check").is_some_and(Json::truthy));
    assert_eq!(ran.out.turns[1].str_at("said"), Some("yes"));
}

#[test]
fn a_no_hands_the_task_to_the_loop() {
    // the click changed nothing: the check says no, and the same turn goes on with the long request
    let ran = run("short-no", "stuck", REQUEST, &["click #ab", "no", "fail \"the checkbox does not react\"\n"]);
    assert_eq!(ran.events, ["turn", "short \"click #ab\" command=true", "command click #ab [click]", "reply", "turn", "check False", "command fail \"the checkbox does not react\" [fail]", "reply", "end fail short=false"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("fail", 1, false));
    assert_eq!(ran.bodies.len(), 3);
    assert!(ran.is_short(0) && ran.is_short(1) && !ran.is_short(2));
    // the loop is told what was sent and what has not changed
    let long = ran.text(2);
    assert!(long.contains("click #ab") && long.contains("Since the start of the task: no change in the window's elements"), "{long}");
    assert!(ran.text(1).contains("Command carried out: click #ab\nSince the start of the task: no change in the window's elements\nQuestion: "));
    // the second turn's record holds both: what the check said and the long reply
    assert_eq!(ran.out.turns[1].get("check").and_then(|c| c.str_at("said")), Some("no"));
    assert!(ran.out.turns[1].str_at("raw").is_some_and(|raw| raw.starts_with("fail ")));
}

#[test]
fn a_check_that_says_neither_goes_to_the_loop_too() {
    let ran = run("short-unsure", "", REQUEST, &["click #ab", "maybe", "done \"Night Mode is on\"\n"]);
    assert!(ran.events.contains(&"check ".to_string()) || ran.events.contains(&"check None".to_string()) || ran.events.contains(&"check null".to_string()), "{:?}", ran.events);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("done", 1, false));
    assert_eq!(ran.out.done_said.as_deref(), Some("Night Mode is on"));
    assert_eq!(ran.bodies.len(), 3);
}

#[test]
fn a_click_on_a_button_is_done_when_the_window_shows_a_change() {
    let ran = run("short-button", "", "Click Reset", &["click #ad"]);
    assert_eq!(ran.events, ["turn", "short \"click #ad\" command=true", "command click #ad [click]", "reply", "shown true", "end done short=true"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short, ran.out.n_turns), ("done", 1, true, 1));
    assert_eq!(ran.bodies.len(), 1);
    assert_eq!(ran.acted.len(), 1, "{:?}", ran.acted);
}

#[test]
fn a_click_or_a_key_the_window_does_not_show_goes_to_the_loop() {
    // a click on a row that was selected already, a delete key with nothing selected: sent, but nothing is done
    for (i, (request, said, line)) in [("Open the selected folder", "click #ad", "click #ad"), ("Move all files to the Trash", "press backspace", "press backspace"), ("Undo the last change", "press cmd+z", "press cmd+z")].into_iter().enumerate() {
        let ran = run(&format!("short-nothing-{i}"), "stuck", request, &[said, "fail \"nothing happened\"\n"]);
        assert_eq!(ran.events[3..], ["reply", "shown false", "turn", "command fail \"nothing happened\" [fail]", "reply", "end fail short=false"], "{said}");
        assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("fail", 1, false), "{said}");
        assert_eq!(ran.acted.len(), 1, "it is not sent a second time: {:?}", ran.acted);
        // the loop is told what was sent and that nothing changed
        assert!(ran.is_short(0) && !ran.is_short(1));
        let long = ran.text(1);
        assert!(long.contains(line) && long.contains("no change in the window's elements"), "{long}");
        assert_eq!(ran.out.turns[0].get("shown").and_then(|s| s.get("change")).map(Json::truthy), Some(false), "{said}");
    }
}

#[test]
fn a_click_that_may_only_have_selected_something_goes_to_the_loop() {
    // the field is no control to press: a value elsewhere is different after the click, and nothing appeared
    let ran = run("short-selected", "", "Open the Font size settings", &["click #ac", "fail \"there is no such page\"\n"]);
    assert_eq!(ran.events[3..5], ["reply", "shown false"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("fail", 1, false));
    assert!(!ran.is_short(1));
}

/// The Driver's answers after a click on a row: a selection, a pane that opened, nothing.
#[test]
fn what_appears_or_goes_away() {
    let log = common::log_file("short-comes");
    let mut drv = Driver::with_hidden(Some(&format!("{} --prefs", common::fake_driver_cmd(&log))), common::machine()).expect("the fake Driver starts");
    let win = common::window_of(&mut drv, Some(PREFS));
    let says = |diff: &str| win.comes_or_goes(Some(&Json::obj([("since_status", Json::from("diff")), ("tree_diff", Json::from(diff))])));
    assert!(!says("3 changes\n  ~ AXStaticText = \"1 of 3 selected\"\n  ~ [73] AXButton (Share)\n  ~ [74] AXButton (Tags)"));
    assert!(says("2 changes\n  ~ [0] AXWindow \"Displays\"\n  + [71] AXMenuButton (Settings)"));
    assert!(says("1 change\n  - [52] AXTextField = \"leave.txt\""));
    // the menu bar follows the selection, a value that starts with a sign is a value, and the first line is a count
    assert!(!says("1 change\n  + [9] AXMenuBarItem \"Edit\"\n  ~ AXStaticText = \"+ 5\""));
    assert!(!says("+ 1 change"));
    assert!(!says("") && !win.comes_or_goes(None));
    drv.close();
    let _ = std::fs::remove_file(&log);
}

#[test]
fn a_key_the_window_shows_is_done() {
    let ran = run("short-key", "", "Undo the last change", &["press cmd+z"]);
    assert_eq!(ran.events, ["turn", "short \"press cmd+z\" command=true", "command press cmd+z [press]", "reply", "shown true", "end done short=true"]);
    assert_eq!(ran.bodies.len(), 1);
}

#[test]
fn enter_is_asked_about() {
    // the window shows a change, and it is not the one the request asked for: the loop goes on, and knows what was sent
    let ran = run("short-enter", "", "Open the selected folder", &["press enter", "no", "fail \"it is being renamed\"\n"]);
    assert_eq!(ran.events[2..6], ["command press enter [press]", "reply", "turn", "check False"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("fail", 1, false));
    assert!(ran.is_short(1) && !ran.is_short(2));
    let ran = run("short-enter-yes", "", "Press Enter", &["press enter", "yes"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("done", 1, true));
}

/// One task of the loop in a window that lists the files a.log (#ae) and b.log (#af) and the folder archive (#ag).
fn run_files(test: &str, bundle: &str, confirm: bool, replies: &[&str]) -> Ran {
    let policy = Policy { confirm, ..policy_for(bundle) };
    run_under(&policy, test, "files", "Move a.log to the Trash", replies, Hooks::default(), None)
}

const FINDER: &str = "com.apple.finder";

#[test]
fn a_second_trash_key_needs_a_new_selection() {
    // the app selects the next item by itself: the second key would take a file nobody named
    for (i, again) in ["press cmd+backspace\n", "press cmd+delete\n", "scroll 500 500 0 100\npress cmd+backspace\n", "click #ad\npress cmd+backspace\n"].iter().enumerate() {
        let ran = run_files(&format!("files-twice-{i}"), FINDER, false, &["click #ae\npress cmd+backspace\n", again, "done \"a.log is in the Trash\"\n"]);
        assert_eq!((ran.out.stop.as_str(), ran.out.refused), ("done", 1), "{again:?}");
        assert_eq!(ran.acted.iter().filter(|l| l.starts_with("hotkey") || l.starts_with("press_key")).count(), 1, "{again:?}: {:?}", ran.acted);
        assert!(ran.text(2).contains(&format!("({TRASHED})")), "{}", ran.text(2));
    }
    // in one reply too, and with nothing selected before the first one
    let ran = run_files("files-twice-one-reply", FINDER, false, &["press cmd+backspace\npress cmd+backspace\n", "done \"it is gone\"\n"]);
    assert_eq!((ran.out.actions, ran.out.refused), (1, 1));
    // a refusal comes before the question to the person: nobody is asked about a key that is not sent. The first
    // one is asked about, and without an answer it is declined; so the second is the first, and is asked about too.
    let ran = run_files("files-twice-confirm", FINDER, true, &["click #ae\npress cmd+backspace\n", "press cmd+backspace\n", "fail \"declined\"\n"]);
    assert_eq!((ran.events.iter().filter(|e| *e == "need").count(), ran.out.refused), (2, 2), "{:?}", ran.events);
}

#[test]
fn a_new_selection_frees_the_trash_key() {
    for (i, again) in ["click #af\npress cmd+backspace\n", "press down\npress cmd+backspace\n", "press cmd+a\npress cmd+backspace\n"].iter().enumerate() {
        let ran = run_files(&format!("files-next-{i}"), FINDER, false, &["click #ae\npress cmd+backspace\n", again, "done \"both are in the Trash\"\n"]);
        assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.refused), ("done", 4, 0), "{again:?}");
    }
}

#[test]
fn an_open_key_is_not_sent_after_a_click_on_a_file() {
    for (i, keys) in ["cmd+down", "cmd+o"].iter().enumerate() {
        let ran = run_files(&format!("files-open-{i}"), FINDER, false, &[&format!("click #ae\npress {keys}\n"), "press shift+down\n", &format!("press {keys}\n"), "done \"two are selected\"\n"]);
        assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.refused), ("done", 2, 2), "{keys}");
        assert!(ran.text(1).contains(&format!("({OPENS})")), "{}", ran.text(1));
        // a folder is opened in the same window, and what the person selected is the person's
        let ran = run_files(&format!("files-folder-{i}"), FINDER, false, &[&format!("press {keys}\nclick #ag\npress {keys}\n"), "done \"archive is open\"\n"]);
        assert_eq!((ran.out.actions, ran.out.refused), (3, 0), "{keys}");
        // a double click opens a file
        let ran = run_files(&format!("files-double-{i}"), FINDER, false, &["double #ae\n", "done \"it is open\"\n"]);
        assert_eq!((ran.out.actions, ran.out.refused), (1, 0));
    }
}

#[test]
fn a_save_is_done_when_it_was_sent() {
    // the window need not show it
    let ran = run("short-save", "stuck", "Save this", &["press cmd+s"]);
    assert_eq!(ran.events.last().map(String::as_str), Some("end done short=true"));
    assert!(ran.events.iter().all(|e| !e.starts_with("shown")), "{:?}", ran.events);
    assert_eq!((ran.bodies.len(), ran.acted.len()), (1, 1));
}

#[test]
fn select_all_and_copy_are_a_first_step() {
    // the window shows a change after it, and that is still not the end: the loop goes on, and knows what was sent
    for (i, keys) in short::FIRST.iter().enumerate() {
        let ran = run(&format!("short-first-{i}"), "", "Delete all the text", &[&format!("press {keys}"), "press backspace\n", "done \"it is empty\"\n"]);
        assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short), ("done", 2, false), "{keys}");
        assert!(ran.text(1).contains(&format!("press {keys}")), "{}", ran.text(1));
        assert!(ran.events.iter().all(|e| !e.starts_with("shown")), "{keys}: {:?}", ran.events);
    }
}

#[test]
fn a_decline_ends_the_task_and_nothing_is_sent() {
    let ran = run("short-decline", "", "Click the Export button", &["decline"]);
    assert_eq!(ran.events, ["turn", "short \"decline\" command=false", "end fail short=true"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.refused, ran.out.short, ran.out.n_turns), ("fail", 0, 0, true, 1));
    assert_eq!(ran.out.fail_said.as_deref(), Some(short::NOT_HERE));
    assert!(ran.acted.is_empty(), "{:?}", ran.acted);
    assert_eq!(ran.bodies.len(), 1);
    assert_eq!(ran.out.turns[0].str_at("said"), Some("decline"));
}

#[test]
fn a_window_that_shows_another_title_ends_the_task() {
    // the window may show "Reports" only, and it shows "Preferences": the short way ends like the loop does
    let titles = ["Reports".to_string()];
    let ran = run_titled("short-left", "", "Click Reset", &["click #ad"], Hooks { short: true, ..Hooks::default() }, Some(&titles));
    assert_eq!((ran.out.stop.as_str(), ran.out.short), ("left: the window shows 'Preferences'", false));
    let titles = ["Reports".to_string(), "Preferences".to_string()];
    let ran = run_titled("short-stayed", "", "Click Reset", &["click #ad"], Hooks { short: true, ..Hooks::default() }, Some(&titles));
    assert_eq!((ran.out.stop.as_str(), ran.out.short), ("done", true));
}

#[test]
fn text_for_a_field_is_typed_and_asked_about() {
    let ran = run("short-type", "", "Enter 14 into Font size", &["type #ac \"14\"", "yes"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.short), ("done", true));
    assert_eq!(ran.events.last().map(String::as_str), Some("end done short=true"));
    // the field is clicked, then the text goes in
    assert_eq!(ran.acted.len(), 2, "{:?}", ran.acted);
    assert!(ran.acted[0].starts_with("click ") && ran.acted[1].starts_with("type_text ") && ran.acted[1].contains("\"14\""), "{:?}", ran.acted);
    assert_eq!(ran.bodies.len(), 2);
    let check = ran.text(1);
    assert!(check.contains("Command carried out: type #ac \"14\"\nSince the start of the task: changed: field \"Font size\": \"\" -> \"14\"\n"), "{check}");
}

#[test]
fn a_scroll_is_done_when_it_was_sent() {
    let ran = run("short-scroll", "", "Show me what is further down", &["scroll down"]);
    assert_eq!(ran.events, ["turn", "short \"scroll down\" command=true", "command scroll 500 500 0 600 [scroll]", "reply", "end done short=true"]);
    assert_eq!(ran.bodies.len(), 1);
    assert!(ran.acted.len() == 1 && ran.acted[0].starts_with("scroll "), "{:?}", ran.acted);
}

#[test]
fn every_other_reply_goes_to_the_loop() {
    // not one command, or not in form: the long request follows in the same turn, and nothing was sent before it
    // (the loop's own second turn is where the model says that the task is done)
    for (i, said) in ["steps", "decline it", "ask", "open Mail", "answer two", "click the checkbox", "click #ab and then Reset", "I think it is #ab"].iter().enumerate() {
        let ran = run(&format!("short-other-{i}"), "", REQUEST, &[said, "click #ab\n", "done \"it is on\"\n"]);
        assert_eq!(ran.events[..2], ["turn".to_string(), format!("short {said:?} command=false")], "{said}");
        assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.short, ran.out.n_turns), ("done", 1, false, 2), "{said}");
        assert_eq!(ran.bodies.len(), 3, "{said}");
        assert!(ran.is_short(0) && !ran.is_short(1) && !ran.is_short(2), "{said}");
        assert!(ran.events.iter().all(|e| !e.starts_with("check")), "{said}: {:?}", ran.events);
        assert_eq!(ran.out.turns[0].get("short").and_then(|s| s.str_at("said")), Some(*said), "{said}");
        assert_eq!(ran.events.last().map(String::as_str), Some("end done short=false"), "{said}");
    }
}

#[test]
fn a_line_the_policy_refuses_is_not_sent_and_the_loop_goes_on() {
    // cmd+q is a combination this window's policy does not send: the loop is told so, like after a line of a long reply
    let ran = run("short-refused", "", "Quit the app", &["press cmd+q", "fail \"quitting is not allowed here\"\n"]);
    assert_eq!((ran.out.stop.as_str(), ran.out.actions, ran.out.refused, ran.out.short), ("fail", 0, 1, false));
    assert!(ran.acted.is_empty(), "{:?}", ran.acted);
    assert_eq!(ran.bodies.len(), 2);
    assert!(!ran.is_short(1));
    assert!(ran.text(1).contains("press cmd+q"), "{}", ran.text(1));
}

#[test]
fn without_the_hook_nothing_short_is_asked() {
    let ran = run_in("short-off", "", REQUEST, &["click #ab\n", "done \"it is on\"\n"], Hooks::default());
    assert_eq!(ran.bodies.len(), 2);
    assert!(!ran.is_short(0) && !ran.is_short(1));
    assert!(ran.events.iter().all(|e| !e.starts_with("short") && !e.starts_with("check")), "{:?}", ran.events);
    assert_eq!(ran.events.last().map(String::as_str), Some("end done short=false"));
    assert!(!ran.out.short);
}

#[test]
fn an_instant_task_is_not_asked() {
    let hooks = Hooks { short: true, instant: Some("scroll 500 500 0 600".to_string()), ..Hooks::default() };
    let ran = run_in("short-instant", "", "scroll down", &[], hooks);
    assert!(ran.bodies.is_empty());
    assert_eq!((ran.out.stop.as_str(), ran.out.instant, ran.out.short), ("done", true, false));
}

/// Opt-in: how the reader takes a file of replies. `DESKSTEER_SHORT_REPLIES` names a file with one JSON object per
/// line whose member "raw" is a reply to the first question; the test prints how many are read as each form and the
/// replies that are not read at all.
///
/// ```sh
/// DESKSTEER_SHORT_REPLIES=replies.jsonl cargo test --test short -- --ignored --nocapture a_file_of_replies
/// ```
#[test]
#[ignore = "needs a file of replies"]
fn a_file_of_replies() {
    let path = std::env::var("DESKSTEER_SHORT_REPLIES").expect("DESKSTEER_SHORT_REPLIES names the file");
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut unread = Vec::new();
    let mut no_command = Vec::new();
    for line in std::fs::read_to_string(&path).unwrap().lines().filter(|l| !l.trim().is_empty()) {
        let rec = Json::parse(line).expect("a JSON line");
        let Some(raw) = rec.str_at("raw") else { continue };
        if rec.str_at("q").is_some_and(|q| q != "act") {
            continue;
        }
        let form = match short::read(raw) {
            Some(act) => {
                let one_command = matches!(act, short::Act::Click(_) | short::Act::Type(..) | short::Act::Press(_) | short::Act::Scroll { .. });
                if one_command && short::command(&act).is_none() {
                    no_command.push(raw.to_string());
                }
                match act {
                    short::Act::Click(_) => "click",
                    short::Act::Type(..) => "type",
                    short::Act::Press(_) => "press",
                    short::Act::Scroll { .. } => "scroll",
                    short::Act::Open(_) => "open",
                    short::Act::Answer(_) => "answer",
                    short::Act::Ask => "ask",
                    short::Act::Decline => "decline",
                    short::Act::Steps => "steps",
                }
            }
            None => {
                unread.push(raw.to_string());
                "(not read)"
            }
        };
        *counts.entry(form).or_default() += 1;
    }
    println!("{counts:?}");
    println!("read as a command the language cannot write: {no_command:?}");
    println!("not read: {unread:?}");
}
