//! The safety policy: what may be clicked, typed and pressed in which app.

mod common;

use desksteer::driver::{Driver, Win};
use desksteer::json::Json;
use desksteer::policy::{policy_for, Key};

/// A window with a few invented elements; no Driver is involved.
fn window() -> Win {
    let mut win = Win::new(&Json::parse(r#"{"pid": 1, "window_id": 2, "app_name": "Example", "bounds": {"x": 0, "y": 0, "width": 400, "height": 300}}"#).unwrap()).unwrap();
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
    let mut drv = Driver::new(Some(&common::fake_driver_cmd(&log))).unwrap();
    let mut win = Win::new(&drv.windows().unwrap()[0]).unwrap();
    win.observe(&mut drv, true).unwrap();
    for app in APPS {
        let policy = policy_for(app);
        let clicks = want.get("window").and_then(|w| w.get("clicks")).and_then(|c| c.get(app)).unwrap().items();
        assert_eq!(clicks.len(), 17);
        for case in clicks {
            let e = case.items()[0].as_i64().and_then(|i| win.el(i));
            assert_eq!(policy.click(&win, e), case.items()[1].as_str().unwrap(), "{app}: element {}", case.items()[0].py_str());
        }
    }
    drv.close();
    let _ = std::fs::remove_file(&log);
}
