//! The safety policy: what may be clicked, typed and pressed in which app.

mod common;

use desksteer::agent_loop::target;
use desksteer::driver::Win;
use desksteer::grammar::{parse, Arg, Command, Kind, Parsed};
use desksteer::json::Json;
use desksteer::policy::{edit_combos, for_task, is_file_name, policy_for, says_consequences, FileKey, Key, Limits, NoEntry, Policy, CONFIRM_PARTS, CONFIRM_WORDS};

/// A window with a few invented elements; no Driver is involved.
fn window() -> Win {
    let mut win = Win::new(&Json::parse(r#"{"pid": 1, "window_id": 2, "app_name": "Example", "bounds": {"x": 0, "y": 0, "width": 400, "height": 300}}"#).unwrap(), &[]).unwrap();
    win.els = Json::parse(
        r#"[
        {"element_index": 0, "role": "AXWindow", "title": "Example"},
        {"element_index": 1, "role": "AXButton", "subrole": "AXCloseButton", "parent_index": 0},
        {"element_index": 2, "role": "AXButton", "subrole": "AXMinimizeButton", "parent_index": 0},
        {"element_index": 3, "role": "AXButton", "subrole": "AXFullScreenButton", "parent_index": 0},
        {"element_index": 4, "role": "AXButton", "subrole": "AXZoomButton", "parent_index": 0},
        {"element_index": 5, "role": "AXMenuBar", "parent_index": 0},
        {"element_index": 6, "role": "AXMenuBarItem", "title": "File", "parent_index": 5},
        {"element_index": 7, "role": "AXMenuItem", "title": "Quit", "parent_index": 6},
        {"element_index": 8, "role": "AXButton", "title": "Save", "parent_index": 0},
        {"element_index": 9, "role": "AXButton", "title": "Back", "parent_index": 0},
        {"element_index": 10, "role": "AXRow", "parent_index": 0},
        {"element_index": 11, "role": "AXStaticText", "value": "Wi-Fi", "parent_index": 10},
        {"element_index": 12, "role": "AXRow", "parent_index": 0},
        {"element_index": 13, "role": "AXStaticText", "value": "Displays", "parent_index": 12},
        {"element_index": 14, "role": "AXCheckBox", "title": "Dark mode", "parent_index": 0},
        {"element_index": 15, "role": "AXTextField", "placeholder": "Search", "parent_index": 0},
        {"element_index": 16, "role": "AXButton", "title": "Sign In…", "parent_index": 0}
    ]"#,
    )
    .unwrap()
    .items()
    .to_vec();
    win
}

const APPS: [&str; 5] = ["com.apple.calculator", "com.apple.TextEdit", "com.apple.finder", "com.apple.systempreferences", "org.example.other"];
const TITLE_BAR: &str = "the window's close, minimise and full-screen buttons are not available";
const MENU_BAR: &str = "the menu bar is not available";

#[test]
fn title_bar_buttons_and_the_menu_bar_are_refused_in_every_app() {
    let win = window();
    for app in APPS {
        let policy = policy_for(app);
        for i in 1..=4 {
            assert_eq!(policy.click(&win, win.el(i)), TITLE_BAR, "{app}: element {i}");
        }
        for i in 5..=7 {
            assert_eq!(policy.click(&win, win.el(i)), MENU_BAR, "{app}: element {i}");
        }
        assert_eq!(policy.click(&win, None), "", "{app}: an empty area may be clicked");
        assert_eq!(policy.click(&win, win.el(0)), "", "{app}: the window itself");
    }
}

#[test]
fn clicks_per_app() {
    let win = window();
    for app in ["com.apple.calculator", "com.apple.TextEdit", "com.apple.finder", "org.example.other"] {
        let policy = policy_for(app);
        for i in 8..=16 {
            assert_eq!(policy.click(&win, win.el(i)), "", "{app}: element {i}");
        }
        assert_eq!(policy.typing(), "");
        assert!(!policy.read_only);
    }
    // read-only: rows and texts to navigate, the named navigation buttons, nothing else
    let settings = policy_for("com.apple.systempreferences");
    assert!(settings.read_only);
    assert_eq!(settings.typing(), "read-only: typing is not available here");
    assert_eq!(settings.click(&win, win.el(8)), "read-only: button controls cannot be clicked");
    assert_eq!(settings.click(&win, win.el(9)), "", "a navigation button");
    assert_eq!(settings.click(&win, win.el(12)), "", "a row");
    assert_eq!(settings.click(&win, win.el(13)), "", "a text");
    assert_eq!(settings.click(&win, win.el(14)), "read-only: checkbox controls cannot be clicked");
    assert_eq!(settings.click(&win, win.el(15)), "read-only: field controls cannot be clicked");
    // blocked by name, whatever the role: the row is named after its cells
    assert_eq!(settings.click(&win, win.el(10)), "this element is not available");
    assert_eq!(settings.click(&win, win.el(11)), "this element is not available");
    assert_eq!(settings.click(&win, win.el(16)), "this element is not available");
    assert!(policy_for("com.apple.calculator").keys_as_text);
    assert!(!policy_for("com.apple.TextEdit").keys_as_text);
}

fn send(key: &str, mods: &[&'static str]) -> Key {
    Key::Send { key: key.to_string(), mods: mods.to_vec() }
}

fn refuse(why: &str) -> Key {
    Key::Refuse(why.to_string())
}

#[test]
fn keys_per_app() {
    let calculator = policy_for("com.apple.calculator");
    assert_eq!(calculator.key("Meta+c"), send("c", &["cmd"]));
    assert_eq!(calculator.key("Meta+v"), refuse("cmd+v is not available"));
    assert_eq!(calculator.key("Meta+q"), refuse("cmd+q is not available"));
    assert_eq!(calculator.key("Enter"), send("return", &[]));
    assert_eq!(calculator.key("Shift+8"), send("8", &["shift"]), "shift with a character is typing");
    assert_eq!(calculator.key("Shift+ArrowUp"), refuse("shift+up is not available"));

    let textedit = policy_for("com.apple.TextEdit");
    assert_eq!(textedit.key("Meta+b"), send("b", &["cmd"]));
    assert_eq!(textedit.key("Meta+s"), send("s", &["cmd"]));
    assert_eq!(textedit.key("Shift+Meta+z"), send("z", &["shift", "cmd"]), "modifiers are sent in the order written");
    assert_eq!(textedit.key("Alt+Shift+ArrowLeft"), send("left", &["option", "shift"]));
    assert_eq!(textedit.key("Meta+q"), refuse("cmd+q is not available"));
    assert_eq!(textedit.key("Meta+w"), refuse("cmd+w is not available"));
    assert_eq!(textedit.key("Meta+Backspace"), refuse("cmd+delete is not available"));
    assert_eq!(textedit.key("Control+c"), refuse("ctrl+c is not available"));

    let finder = policy_for("com.apple.finder");
    assert_eq!(finder.key("Meta+Backspace"), send("delete", &["cmd"]));
    assert_eq!(finder.key("Meta+Delete"), send("delete", &["cmd"]));
    assert_eq!(finder.key("Meta+Shift+n"), send("n", &["cmd", "shift"]));
    assert_eq!(finder.key("Meta+ArrowDown"), send("down", &["cmd"]));
    assert_eq!(finder.key("Meta+s"), refuse("cmd+s is not available"));
    assert_eq!(finder.key("Meta+Alt+Escape"), refuse("cmd+option+escape is not available"));

    // the keys that do something to files, in the window that lists files only
    let press = |line: &str| match desksteer::grammar::parse(line) {
        Some(desksteer::grammar::Parsed::Command(c)) => c,
        other => panic!("{line}: {other:?}"),
    };
    for (line, does) in [("press cmd+backspace", Some(FileKey::Trash)), ("press cmd+delete", Some(FileKey::Trash)), ("press cmd+down", Some(FileKey::Open)), ("press cmd+o", Some(FileKey::Open)), ("press cmd+up", None), ("press shift+down", None), ("press down", None), ("press backspace", None)] {
        assert_eq!(finder.file_key(&press(line)), does, "{line}");
        assert_eq!(policy_for("org.example.other").file_key(&press(line)), None, "{line}");
    }
    assert!(for_task("com.apple.finder", Limits::Relaxed).unwrap().files, "it is how the app works, not a limit");
    for (name, file) in [("a.log", true), ("clip.mp4", true), ("my notes.txt ", true), ("notes", false), ("v1.2", false), (".hidden", false), ("a.", false), ("St. Louis trip", false), ("a.verylongext", false), ("", false)] {
        assert_eq!(is_file_name(name), file, "{name}");
    }

    let settings = policy_for("com.apple.systempreferences");
    assert_eq!(settings.key("ArrowDown"), send("down", &[]));
    assert_eq!(settings.key("Tab"), send("tab", &[]));
    assert_eq!(settings.key("Escape"), send("escape", &[]));
    for key in ["Enter", " ", "a", "Meta+a", "Shift+Tab", "Backspace"] {
        assert_eq!(settings.key(key), refuse("read-only: only arrow keys, tab and escape work here"), "{key}");
    }

    let other = policy_for("org.example.other");
    assert_eq!(other.key("Meta+a"), send("a", &["cmd"]));
    assert_eq!(other.key("Meta+Shift+ArrowRight"), send("right", &["cmd", "shift"]));
    assert_eq!(other.key("Delete"), send("forwarddelete", &[]));
    assert_eq!(other.key("Backspace"), send("delete", &[]));
    assert_eq!(other.key("Meta+b"), refuse("cmd+b is not available"));
    assert_eq!(other.key("Cmd+a"), refuse("unknown modifier in Cmd+a"));
    assert_eq!(other.key("a+b"), refuse("unknown modifier in a+b"));
    assert_eq!(other.key("+"), send("+", &[]));
}

/// The same questions put to the Python prototype's policy (answers in expected.json): every key in a list for every
/// app, and a click on every element of the fake Driver's window.
#[test]
fn answers_match_the_prototype() {
    let want = common::expected();
    for app in APPS {
        let policy = policy_for(app);
        let keys = want.get("keys").and_then(|k| k.get(app)).unwrap().items();
        assert_eq!(keys.len(), 39);
        for case in keys {
            let combo = case.items()[0].as_str().unwrap();
            let got = match policy.key(combo) {
                Key::Send { key, mods } => Json::arr([Json::from("key"), Json::from(key), Json::arr(mods.into_iter().map(Json::from))]),
                Key::Refuse(why) => Json::arr([Json::from("refuse"), Json::from(why)]),
            };
            assert_eq!(got.dumps(false), case.items()[1].dumps(false), "{app}: {combo:?}");
        }
        assert_eq!(policy.typing(), want.get("typing").and_then(|t| t.str_at(app)).unwrap());
    }
    let log = common::log_file("policy");
    let mut drv = common::fake_driver(&log);
    let mut win = Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    win.observe(&mut drv, true).unwrap();
    for app in APPS {
        let policy = policy_for(app);
        let clicks = want.get("window").and_then(|w| w.get("clicks")).and_then(|c| c.get(app)).unwrap().items();
        assert_eq!(clicks.len(), 25);
        for case in clicks {
            let e = case.items()[0].as_i64().and_then(|i| win.el(i));
            assert_eq!(policy.click(&win, e), case.items()[1].as_str().unwrap(), "{app}: element {}", case.items()[0].py_str());
        }
    }
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// Which names make a click consequential: a listed word on its own, whatever the case, not a word that only contains
/// one. The same answers as the prototype gives for the same names.
#[test]
fn names_that_ask_for_a_confirmation() {
    for name in ["Send", "send\u{2026}", "SEND", "Re-send", "Resend later", "Order #2", "Submit order", "x.post(y)", "\u{53d1}\u{9001}\u{90ae}\u{4ef6}"] {
        assert!(says_consequences(name), "{name:?} asks");
    }
    // inside another word, next to a digit, or a letter that only looks like one: not the listed word
    for name in ["Postpone", "Border style", "Design notes", "resends", "Repay", "Deleted items", "order2", "3confirm", "Compose", "\u{17f}end", "\u{212a}onfirm", ""] {
        assert!(!says_consequences(name), "{name:?} does not ask");
    }
    // a signature asks; entering or leaving an account does not, however it is spelled
    for name in ["Sign", "Sign document", "Sign and send", "SIGN", "Sign off", "Sign in to send", "Sign-", "Move to Trash", "Discard changes", "Share\u{2026}", "\u{79fb}\u{5230}\u{5e9f}\u{7eb8}\u{7bd3}", "\u{5171}\u{4eab}"] {
        assert!(says_consequences(name), "{name:?} asks");
    }
    for name in ["Sign in", "Sign In\u{2026}", "sign-in", "SIGN  UP", "Sign on", "Sign out", "Sign\u{a0}in", "Signed in", "Sign in-app", "Trashcan", "Shared", "Discarded"] {
        assert!(!says_consequences(name), "{name:?} does not ask");
    }
    for word in CONFIRM_WORDS {
        assert!(says_consequences(word) && says_consequences(&word.to_uppercase()) && says_consequences(&format!("({word})")), "{word}");
        assert!(!says_consequences(&format!("x{word}")) && !says_consequences(&format!("{word}x")) && !says_consequences(&format!("{word}7")), "{word}");
    }
    for part in CONFIRM_PARTS {
        assert!(says_consequences(part) && says_consequences(&format!("\u{7acb}\u{5373}{part}\u{5427}")), "{part}");
    }
    let want = common::expected();
    let cases = want.get("confirm_names").unwrap().items();
    assert_eq!(cases.len(), 66);
    for case in cases {
        let name = case.items()[0].as_str().unwrap();
        assert_eq!(Json::Bool(says_consequences(name)), case.items()[1], "{name:?}");
    }
}

/// What puts characters into the field that has the cursor: typed text, a printable key, a paste. The same answers as
/// the prototype gives for every key of the list in every app.
#[test]
fn commands_that_enter_text() {
    let press = |key: &str| Command { kind: Kind::Press, args: vec![Arg::Text(key.to_string())] };
    let policy = policy_for("org.example.other");
    for key in ["a", "A", "7", "Shift+a", "space", "Meta+v", "\u{e9}"] {
        assert!(policy.enters_text(&press(key)), "{key} enters text");
    }
    for key in ["Enter", "Tab", "Backspace", "Escape", "Meta+a", "Meta+c", "Meta+Shift+v", "up"] {
        assert!(!policy.enters_text(&press(key)), "{key} enters no text");
    }
    assert!(policy.enters_text(&Command { kind: Kind::Type, args: vec![Arg::Text("x".into())] }));
    assert!(!policy.enters_text(&Command { kind: Kind::Click, args: vec![Arg::Num(1.0), Arg::Num(2.0)] }));
    let want = common::expected();
    for app in APPS {
        let policy = policy_for(app);
        let cases = want.get("enters_text").and_then(|k| k.get(app)).unwrap().items();
        assert_eq!(cases.len(), 40);
        for case in cases {
            let key = case.items()[0].as_str().unwrap();
            let c = if key == "type" { Command { kind: Kind::Type, args: vec![Arg::Text("x".into())] } } else { press(key) };
            assert_eq!(Json::Bool(policy.enters_text(&c)), case.items()[1], "{app}: {key:?}");
        }
    }
}

/// The fake Driver's second window: which element a click would land on, and which control it would operate. The
/// same answers as the prototype gives.
#[test]
fn controls_with_consequences() {
    let log = common::log_file("policy-note");
    let mut drv = common::fake_driver(&log);
    let mut win = common::window_of(&mut drv, Some("510:3"));
    win.observe(&mut drv, true).unwrap();
    let policy = policy_for("");
    assert!(!policy.confirm, "confirmations are off unless they are switched on");
    assert!(Policy { confirm: true, ..policy_for("com.apple.TextEdit") }.confirm);
    let index = |e: Option<&Json>| e.and_then(|e| e.get("element_index")).cloned().unwrap_or(Json::Null);
    let want = common::expected();
    let facts = want.get("note").unwrap();
    let cases = facts.get("consequential").unwrap().items();
    assert_eq!(cases.len(), win.els.len());
    for case in cases {
        let e = case.items()[0].as_i64().and_then(|i| win.el(i));
        assert_eq!(index(policy.consequential(&win, e)), case.items()[1], "element {}", case.items()[0].py_str());
    }
    // the picture inside "Pay now" operates the button; a text field and a password field only take the cursor
    assert_eq!(index(policy.consequential(&win, win.el(10))), Json::Int(9));
    assert!(policy.consequential(&win, win.el(14)).is_none() && policy.consequential(&win, win.el(2)).is_none() && policy.consequential(&win, None).is_none());
    let cases = facts.get("targets").unwrap().items();
    assert_eq!(cases.len(), 7);
    for case in cases {
        let line = case.items()[0].as_str().unwrap();
        let Some(Parsed::Command(c)) = parse(line) else { panic!("{line} is not a command") };
        assert_eq!(index(target(&win, &c, 600.0, 500.0, None)), case.items()[1], "{line}");
    }
    // where a click puts the cursor: text fields (a password field is one), not buttons or texts
    let cursor: Vec<i64> = win.els.iter().filter(|e| desksteer::policy::takes_text(e)).filter_map(|e| e.get("element_index").and_then(Json::as_i64)).collect();
    assert_eq!(cursor, [1, 2, 3, 14]);
    let click = Command { kind: Kind::Click, args: Vec::new() };
    assert_eq!(index(target(&win, &click, 600.0, 500.0, Some(4))), Json::Int(4));
    assert!(target(&win, &click, 600.0, 500.0, Some(99)).is_none());
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// Keys that may submit, and what moves the cursor: the same answers as the prototype gives, for every key and text
/// of a list, in several windows of the fake Driver under several apps' rules.
#[test]
fn keys_that_wait_for_a_yes_and_what_moves_the_cursor() {
    use desksteer::policy::{text_fields, text_moves};
    let want = common::expected();
    let facts = want.get("keys_and_cursor").unwrap();
    let cases = facts.get("text_moves").unwrap().items();
    assert_eq!(cases.len(), 12);
    for case in cases {
        let text = case.items()[0].as_str().unwrap();
        let got = Json::arr([false, true].map(|area| Json::arr([Json::Bool(text_moves(text, area).0), Json::Bool(text_moves(text, area).1)])));
        assert_eq!(got.dumps(false), case.items()[1].dumps(false), "{text:?}");
    }
    // a tab moves the cursor everywhere; a line break does not in a text field of several lines; at the end nothing follows
    assert_eq!((text_moves("a\tb", true), text_moves("a\nb", false), text_moves("a\nb", true), text_moves("a\n", false)), ((true, true), (true, true), (false, false), (false, true)));
    let places = facts.get("places").unwrap().items();
    assert_eq!(places.len(), 6);
    for place in places {
        let (bundle, window) = (place.str_at("bundle").unwrap(), place.str_at("window"));
        let log = common::log_file("policy-keys");
        let mut drv = common::fake_driver(&log);
        let mut win = common::window_of(&mut drv, window);
        win.observe(&mut drv, true).unwrap();
        let policy = common::rules_of(bundle, place.get("allow"), true);
        let about = format!("{bundle} in {window:?}");
        let fields = Json::arr(text_fields(&win).into_iter().map(|f| Json::arr(f.into_iter().map(Json::from))));
        assert_eq!(fields.dumps(false), place.get("fields").unwrap().dumps(false), "{about}");
        assert_eq!(Json::arr(policy.asking(&win).into_iter().map(Json::from)).dumps(false), place.get("asking").unwrap().dumps(false), "{about}");
        let command = |case: &Json| {
            let kind = if case.items()[0].as_str() == Some("type") { Kind::Type } else { Kind::Press };
            Command { kind, args: vec![Arg::Text(case.items()[1].as_str().unwrap().to_string())] }
        };
        let cases = place.get("needs").unwrap().items();
        assert_eq!(cases.len(), 27);
        for case in cases {
            let c = command(case);
            let got = Json::arr([false, true].map(|area| match policy.key_need(&win, &c, area) {
                Some((name, controls)) => Json::arr([Json::from(name), Json::arr(controls.into_iter().map(Json::from))]),
                None => Json::Null,
            }));
            assert_eq!(got.dumps(false), case.items()[2].dumps(false), "{about}: {}", case.dumps(false));
        }
        for case in place.get("leaves").unwrap().items() {
            let c = command(case);
            let got = Json::arr([false, true].map(|area| Json::Bool(policy.leaves_field(&c, area))));
            assert_eq!(got.dumps(false), case.items()[2].dumps(false), "{about}: {}", case.dumps(false));
        }
        drv.close();
        let _ = std::fs::remove_file(&log);
    }
    // confirmations off: the policy answers the same; it is the loop that does not ask
    assert!(!policy_for("org.example.notes").confirm);
}

/// For a plain Enter only the words for sending and paying count: a toolbar's Share or Delete is not what Enter presses.
#[test]
fn enter_counts_only_controls_that_send_or_pay() {
    use desksteer::policy::{says_consequences, says_submits};
    for name in ["Send", "Re-send", "Submit order", "Pay now", "Post", "Confirm", "\u{53d1}\u{9001}", "\u{652f}\u{4ed8}"] {
        assert!(says_submits(name), "{name}");
    }
    for name in ["Share", "Delete note\u{2026}", "Move to Trash", "Discard", "Remove", "Sign", "Postpone", "\u{5206}\u{4eab}", "\u{5220}\u{9664}"] {
        assert!(!says_submits(name), "{name}");
    }
    for name in ["Share", "Delete note\u{2026}", "Move to Trash", "Discard", "Remove", "Sign"] {
        assert!(says_consequences(name), "a click on {name} still asks");
    }
}

/// The policy a task of the window gets, by the `limits` setting: a read-only app, a normal app and an app
/// without a policy of its own.
#[test]
fn the_policy_for_a_task_under_both_settings() {
    let win = window();
    let (settings, calculator, other) = ("com.apple.systempreferences", "com.apple.calculator", "org.example.other");
    assert_eq!(Limits::default(), Limits::Standard);
    assert_eq!((Limits::parse("standard"), Limits::parse(" Relaxed "), Limits::parse("off"), Limits::parse("")), (Some(Limits::Standard), Some(Limits::Relaxed), None, None));
    assert_eq!((Limits::Standard.name(), Limits::Relaxed.name()), ("standard", "relaxed"));

    // standard: the app's own policy, and a consequential click waits for a yes
    let policy = for_task(settings, Limits::Standard).unwrap();
    assert!(policy.read_only && policy.confirm && !policy.blocked.is_empty() && !policy.nav_buttons.is_empty());
    assert_eq!(policy.click(&win, win.el(14)), "read-only: checkbox controls cannot be clicked");
    assert_eq!(policy.click(&win, win.el(11)), "this element is not available", "Wi-Fi is one of the blocked names");
    assert_eq!(policy.click(&win, win.el(9)), "", "Back only navigates");
    let policy = for_task(calculator, Limits::Standard).unwrap();
    assert!(!policy.read_only && policy.confirm && policy.keys_as_text);
    assert_eq!(policy.combos, policy_for(calculator).combos);
    // standard: no policy of its own, no task
    assert_eq!(for_task(other, Limits::Standard).err(), Some(NoEntry));
    assert_eq!(for_task("", Limits::Standard).err(), Some(NoEntry));

    // relaxed: a read-only app is not read-only, no name is blocked, nothing waits for a yes
    let policy = for_task(settings, Limits::Relaxed).unwrap();
    assert!(!policy.read_only && !policy.confirm && policy.blocked.is_empty() && policy.nav_buttons.is_empty());
    assert_eq!(policy.combos, policy_for(settings).combos);
    for i in [8, 9, 11, 14, 15, 16] {
        assert_eq!(policy.click(&win, win.el(i)), "", "element {i}");
    }
    // relaxed: what makes an app work stays
    let policy = for_task(calculator, Limits::Relaxed).unwrap();
    assert!(policy.keys_as_text && !policy.read_only && !policy.confirm);
    assert_eq!(policy.combos, policy_for(calculator).combos);
    assert_eq!(policy.combos.iter().map(String::as_str).collect::<Vec<_>>(), ["cmd+c"]);
    // relaxed: an app without a policy of its own gets the default one
    for app in [other, ""] {
        let policy = for_task(app, Limits::Relaxed).unwrap();
        assert!(!policy.keys_as_text && !policy.read_only && !policy.confirm && policy.blocked.is_empty(), "{app:?}");
        assert_eq!(policy.combos, edit_combos(), "{app:?}");
    }

    // relaxed or not, in every app: no title-bar button, no menu bar
    for app in APPS {
        for limits in [Limits::Standard, Limits::Relaxed] {
            let Ok(policy) = for_task(app, limits) else { continue };
            for i in 1..=4 {
                assert_eq!(policy.click(&win, win.el(i)), TITLE_BAR, "{app} {limits:?}: element {i}");
            }
            for i in 5..=7 {
                assert_eq!(policy.click(&win, win.el(i)), MENU_BAR, "{app} {limits:?}: element {i}");
            }
        }
    }
}
