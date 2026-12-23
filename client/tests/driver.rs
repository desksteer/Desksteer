//! The Driver client against the fake Driver (`fixtures/fake_driver.py`): a child process that speaks the same JSON-RPC
//! over stdio and answers from a canned, invented calculator window. The real Driver is never started here.

mod common;

use std::path::Path;

use common::{call_lines, expected, fake_driver, fake_driver_cmd, fake_found, log_file, machine, secret};
use desksteer::agent_loop::execute;
use desksteer::driver::{bundled_driver, child_env, failed, find_driver, hide, is_secure, kind_of, parse_machine_ids, Driver, Found, Win};
use desksteer::grammar::{parse, Command, Kind, Parsed};
use desksteer::json::Json;
use desksteer::policy::policy_for;

fn start(test: &str) -> (Driver, std::path::PathBuf) {
    let log = log_file(test);
    (fake_driver(&log), log)
}

fn command(line: &str) -> Command {
    match parse(line) {
        Some(Parsed::Command(c)) => c,
        other => panic!("{line} is not a command: {other:?}"),
    }
}

#[test]
fn windows_are_listed() {
    let (mut drv, log) = start("windows");
    let ws = drv.windows().unwrap();
    // the menu-bar extra (layer 25) is not a window a task can be given
    let ids: Vec<String> = ws.iter().map(|w| format!("{}:{}", w.get("pid").unwrap().py_str(), w.get("window_id").unwrap().py_str())).collect();
    assert_eq!(ids, ["4242:77", "4242:78", "510:3", "620:9"]);
    let listed: Vec<String> = desksteer::cli::list_windows(&mut drv).unwrap().iter().map(|w| w.dumps(false)).collect();
    assert_eq!(
        listed,
        [
            r#"{"pid": 4242, "window_id": 77, "app": "Calculator", "title": "Calculator", "width": 240, "height": 400}"#,
            r#"{"pid": 510, "window_id": 3, "app": "Notes", "title": "Shopping list", "width": 600, "height": 500}"#,
            r#"{"pid": 620, "window_id": 9, "app": "Forms", "title": "Sign-up", "width": 600, "height": 500}"#,
        ],
        "windows too small to work in are left out"
    );
    assert_eq!(call_lines(&log), ["list_windows {}", "list_windows {}"]);
    drv.close();
    let _ = std::fs::remove_file(&log);
}

#[test]
fn a_window_is_read() {
    let (mut drv, log) = start("read");
    let mut win = Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    let (jpeg, w, h, _ms) = win.observe(&mut drv, true).unwrap();
    assert_eq!(jpeg.as_deref(), Some(&b"\xff\xd8 not a real picture \xff\xd9"[..]));
    assert_eq!((w, h), (Json::Int(240), Json::Int(400)));
    assert_eq!((win.sid.py_str().as_str(), win.els.len()), ("s1", 24));

    // the element rows the model gets: exactly the text the Python prototype makes from the same read
    let want = expected();
    let facts = want.get("window").unwrap();
    let rows = win.rows();
    assert_eq!(rows, facts.str_at("rows").unwrap());
    assert_eq!(
        rows.lines().take(3).collect::<Vec<_>>(),
        ["text \"0\"", "#af button \"7\" 146 338", "#ag button \"8\" 396 338"],
        "the first rows: the display, then the keys; the window itself is not a row"
    );
    // title-bar buttons (#ab, #ac) and the menu bar (#ak, #al) are hidden from the rows
    for hidden in ["#ab", "#ac", "#ak", "#al", "close button", "minimize button", "File"] {
        assert!(!rows.contains(hidden), "{hidden} is in the rows");
    }
    assert!(rows.contains("#aj button \"Clear\" (disabled) 146 488"));
    assert!(rows.contains("#am button \"History\" (not visible, scroll)"));
    assert!(rows.contains("#an text \"Serial number\" = \"[hidden]\""), "a serial number is not shown");
    // the machine's serial number and hardware UUID are hidden wherever they stand: in a name made from a row's
    // cells, in a cell that has only a value, in a value next to a name, in a text without an id; and a name that is
    // cut to length keeps no piece of them
    for row in [
        "#ar row \"About Unit [hidden]\" 500 725",
        "#at text \"Unit [hidden]\" 625 725",
        "text \"Hardware UUID [hidden]\"",
        "#au text \"Build\" = \"[hidden]-b2\" 500 788",
        "#av row \"About this invented calculator and its maker [hi\" 500 850",
        "#ax text \"[hidden]\" 812 850",
    ] {
        assert!(rows.lines().any(|r| r == row), "the rows lack: {row}");
    }
    for s in secret() {
        assert!(!rows.contains(&s), "{s} is in the rows");
    }

    // names, kinds, menu-bar membership, centres and hit testing: the same answers as the prototype
    let names: Vec<Json> = win.els.iter().map(|e| Json::arr([e.get("element_index").unwrap().clone(), Json::from(win.name_of(e)), Json::from(kind_of(e)), Json::Bool(win.in_menubar(Some(e)))])).collect();
    assert_eq!(Json::Arr(names).dumps(false), facts.get("names").unwrap().dumps(false));
    let centres: Vec<Json> = win.els.iter().map(|e| Json::arr([e.get("element_index").unwrap().clone(), win.centre(e).map_or(Json::Null, |(x, y)| Json::arr([Json::Float(x), Json::Float(y)]))])).collect();
    assert_eq!(Json::Arr(centres).dumps(false), facts.get("centres").unwrap().dumps(false));
    for hit in facts.get("hits").unwrap().items() {
        let (gx, gy) = (hit.items()[0].as_f64().unwrap(), hit.items()[1].as_f64().unwrap());
        let got = win.hit(gx / 1000.0 * 240.0, gy / 1000.0 * 400.0).map_or(Json::Null, |e| e.get("element_index").unwrap().clone());
        assert_eq!(got, hit.items()[2], "the element under {gx} {gy}");
    }
    assert_eq!(win.hit(35.0, 135.0).and_then(|e| e.str_at("title")), Some("7"));
    assert!(!win.has_text_input());

    // what changed since the read, in one line, without ids, action lists and menu-bar rows
    assert_eq!(win.diff(&mut drv).unwrap(), "no change");
    drv.call("click", win.target([("x", Json::Int(1)), ("y", Json::Int(1))])).unwrap();
    assert_eq!(win.diff(&mut drv).unwrap(), "~ AXStaticText = \"1\"; ~ [19] AXStaticText = \"Unit [hidden]\"");
    assert_eq!(win.diff(&mut drv).unwrap(), facts.str_at("diff").unwrap());

    // a read without a picture keeps the size of the last picture
    let (jpeg, w, h, _) = win.observe(&mut drv, false).unwrap();
    assert_eq!((jpeg, w, h, win.sid.py_str().as_str()), (None, Json::Int(240), Json::Int(400), "s2"));
    assert!(win.rows().starts_with("text \"1\"\n"));
    assert_eq!(
        call_lines(&log),
        [
            "list_windows {}",
            r#"get_window_state {"pid": 4242, "window_id": 77, "tree_format": "both", "max_elements": 400, "screenshot_format": "jpeg", "screenshot_quality": 70}"#,
            r#"get_window_state {"pid": 4242, "window_id": 77, "since": "s1", "include_screenshot": false, "max_elements": 400}"#,
            r#"click {"pid": 4242, "window_id": 77, "x": 1, "y": 1}"#,
            r#"get_window_state {"pid": 4242, "window_id": 77, "since": "s1", "include_screenshot": false, "max_elements": 400}"#,
            r#"get_window_state {"pid": 4242, "window_id": 77, "since": "s1", "include_screenshot": false, "max_elements": 400}"#,
            r#"get_window_state {"pid": 4242, "window_id": 77, "tree_format": "both", "max_elements": 400, "include_screenshot": false}"#,
        ]
    );
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// The lookup of the machine's identifiers failed (nothing to hide by value): the rows named "serial" are hidden all
/// the same, and nothing else is. This is also the proof that the fake window really shows the invented identifiers.
#[test]
fn without_the_identifiers_only_rows_named_serial_are_hidden() {
    let log = log_file("nothing-hidden");
    let mut drv = Driver::with_hidden(Some(&fake_driver_cmd(&log)), Vec::new()).unwrap();
    let mut win = Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    win.observe(&mut drv, true).unwrap();
    let want = expected();
    let facts = want.get("window_nothing_hidden").unwrap();
    let (rows, ids) = (win.rows(), machine());
    assert_eq!(rows, facts.str_at("rows").unwrap());
    assert!(rows.contains("#an text \"Serial number\" = \"[hidden]\"") && !rows.contains("QX-0000-TEST"));
    assert!(rows.contains(&format!("#ar row \"About Unit {}\"", ids[0])) && rows.contains(&format!("text \"Hardware UUID {}\"", ids[1])));
    let names: Vec<Json> = win.els.iter().map(|e| Json::arr([e.get("element_index").unwrap().clone(), Json::from(win.name_of(e)), Json::from(kind_of(e)), Json::Bool(win.in_menubar(Some(e)))])).collect();
    assert_eq!(Json::Arr(names).dumps(false), facts.get("names").unwrap().dumps(false));
    drv.call("click", win.target([("x", Json::Int(1)), ("y", Json::Int(1))])).unwrap();
    assert_eq!(win.diff(&mut drv).unwrap(), facts.str_at("diff").unwrap());
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// What a password field holds is in no text made from a read: not as a value, not as a name, not in the changes of
/// the window, and not where another element repeats it. The same texts as the prototype makes.
#[test]
fn what_a_password_field_holds_is_never_read_out() {
    let (mut drv, log) = start("password-fields");
    let mut win = common::window_of(&mut drv, Some("510:3"));
    win.observe(&mut drv, true).unwrap();
    let want = expected();
    let facts = want.get("note").unwrap();
    let (rows, password) = (win.rows(), common::password());
    assert_eq!(rows, facts.str_at("rows").unwrap());
    // by subrole and by role; a field that is not a password field keeps its value
    for row in ["#ab field \"Account\" = \"sam@example.org\" 283 104", "#ac field \"Password\" = \"[hidden]\" 283 184", "#ad securetextfield \"\" = \"[hidden]\" 283 264"] {
        assert!(rows.lines().any(|r| r == row), "the rows lack: {row}");
    }
    // the fake window does hold the values: the long one is hidden wherever it turns up from now on
    assert!(win.els.iter().any(|e| e.str_at("value") == Some(password.as_str())) && win.els.iter().any(|e| e.str_at("value") == Some("~7~")));
    assert_eq!(Json::arr(win.hidden.iter().map(|h| Json::from(h.as_str()))).dumps(false), facts.get("hidden").unwrap().dumps(false));
    assert!(win.hidden.contains(&password) && !win.hidden.iter().any(|h| h == "~7~"), "a value of fewer than {} characters is hidden where it stands only", desksteer::driver::SECRET_MIN);
    let names: Vec<Json> = win.els.iter().map(|e| Json::arr([e.get("element_index").unwrap().clone(), Json::from(win.name_of(e)), Json::Bool(is_secure(Some(e)))])).collect();
    assert_eq!(Json::Arr(names).dumps(false), facts.get("names").unwrap().dumps(false));
    assert_eq!(win.name_of(win.el(3).unwrap()), "", "a password field without a label has no name: its value is not one");
    assert!(!is_secure(None) && !is_secure(win.el(1)) && is_secure(win.el(2)) && is_secure(win.el(3)));
    // The window changes, and the field holds another value from the next read on (the user entered one). The loop
    // asks for the changes, reads the window, and only then makes the line: the new value is hidden in it as well,
    // also where a row without an id repeats it. A line made before the read could not know it.
    drv.call("click", win.target([("x", Json::Int(1)), ("y", Json::Int(1))])).unwrap();
    let next = want.str_at("new_password").unwrap();
    let since = win.since(&mut drv).unwrap();
    let early = win.changes(since.as_ref());
    assert_eq!(early, facts.str_at("diff_before_the_read").unwrap());
    assert!(early.contains(&format!("last entry {next}")) && early.contains("~ [2] AXTextField \"Password\" = \"[hidden]\""));
    win.observe(&mut drv, false).unwrap();
    let diff = win.changes(since.as_ref());
    assert_eq!(diff, facts.str_at("diff").unwrap());
    assert!(diff.contains("~ [3] AXSecureTextField = \"[hidden]\"") && diff.contains("last entry [hidden]"));
    assert_eq!(Json::arr(win.hidden.iter().map(|h| Json::from(h.as_str()))).dumps(false), facts.get("hidden_after").unwrap().dumps(false));
    // a further read does not add the same value twice
    win.observe(&mut drv, false).unwrap();
    assert_eq!((win.hidden.iter().filter(|h| **h == password).count(), win.hidden.iter().filter(|h| *h == next).count()), (1, 1));
    for text in [&rows, &diff, &win.rows()] {
        assert!(!text.contains(&password) && !text.contains(&password[..6]) && !text.contains(next) && !text.contains("~7~"));
    }
    // an answer that reports changes has no word on the cursor (FOCUS SIGNAL in the sources)
    assert!(win.focused(since.as_ref()).is_none() && win.focused(None).is_none());
    // a row that says it is a password field loses its value even when its number is not one of the last read
    win.els.clear();
    assert_eq!(win.changes(since.as_ref()), "~ AXStaticText = \"1 steps\"; ~ [2] AXTextField \"Password\" = \"[hidden]\"; ~ [3] AXSecureTextField = \"[hidden]\"; + AXStaticText = \"last entry [hidden]\"");
    win.hidden.clear();
    assert_eq!(win.changes(since.as_ref()), format!("~ AXStaticText = \"1 steps\"; ~ [2] AXTextField \"Password\" = \"{next}\"; ~ [3] AXSecureTextField = \"[hidden]\"; + AXStaticText = \"last entry {next}\""));
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// Reading the identifiers from the lookup's output, and replacing them: the same answers as the prototype.
#[test]
fn machine_identifiers_are_read_and_hidden_as_in_the_prototype() {
    let want = expected();
    let cases = want.get("machine_ids").unwrap().items();
    assert_eq!(cases.len(), 9);
    for case in cases {
        let text = case.items()[0].as_str().unwrap();
        assert_eq!(Json::arr(parse_machine_ids(text).into_iter().map(Json::from)).dumps(false), case.items()[1].dumps(false), "lookup output: {text:?}");
    }
    assert_eq!(parse_machine_ids(cases[0].items()[0].as_str().unwrap()), machine());
    let cases = want.get("hide").unwrap().items();
    assert_eq!(cases.len(), 7);
    for case in cases {
        let text = case.items()[0].as_str().unwrap();
        assert_eq!(hide(text, &machine()), case.items()[1].as_str().unwrap(), "text: {text:?}");
    }
}

#[test]
fn clicks_by_element_and_by_position() {
    let (mut drv, log) = start("clicks");
    let mut win = Win::new(&drv.windows().unwrap()[0], &drv.hidden).unwrap();
    win.observe(&mut drv, true).unwrap();
    let policy = policy_for("com.apple.calculator");
    let click = Command { kind: Kind::Click, args: vec![] };
    let double = Command { kind: Kind::Double, args: vec![] };
    let mut run = |c: &Command, token: Option<i64>| execute(&mut drv, &win, &policy, c, 240.0, 400.0, token).unwrap();

    // by element: the token names the read and the element
    assert_eq!(run(&click, Some(5)), (String::new(), "button \"7\"".to_string()));
    assert_eq!(run(&double, Some(8)), (String::new(), "button \"Equals\"".to_string()));
    // by position: grid coordinates become window pixels, and the feedback names what is under the point
    assert_eq!(run(&command("click 146 338"), None), (String::new(), "button \"7\"".to_string()));
    assert_eq!(run(&command("double 500 30"), None), (String::new(), "no listed element (plain area)".to_string()));
    // an element that takes no accessibility action is clicked at its centre instead
    assert_eq!(run(&click, Some(12)), (String::new(), "button \"History\"".to_string()));
    // not sent at all: an id that is not in the list, a point outside the screenshot, a title-bar button
    assert_eq!(run(&click, Some(99)), ("no such element in this turn's list".to_string(), String::new()));
    assert_eq!(run(&command("click 1000.5 10"), None), ("click 1000.5 10: outside the screenshot".to_string(), String::new()));
    assert_eq!(run(&click, Some(1)).0, "the window's close, minimise and full-screen buttons are not available");
    assert_eq!(run(&command("click 58 35"), None).0, "the window's close, minimise and full-screen buttons are not available");
    // keys, scrolling
    assert_eq!(run(&command("press cmd+c"), None), (String::new(), String::new()));
    assert_eq!(run(&command("press enter"), None), (String::new(), String::new()));
    assert_eq!(run(&command("scroll 500 500 0 -260"), None), (String::new(), String::new()));
    assert_eq!(run(&command("scroll 500 500 2400 100"), None), (String::new(), String::new()));
    assert_eq!(run(&command("scroll 500 1001 0 10"), None).0, "scroll: outside the screenshot");
    assert_eq!(
        call_lines(&log)[2..],
        [
            r#"click {"element_token": "s1:5", "post_action_wait": "none"}"#,
            r#"double_click {"element_token": "s1:8", "post_action_wait": "none"}"#,
            r#"click {"pid": 4242, "window_id": 77, "x": 35, "y": 135, "post_action_wait": "none"}"#,
            r#"double_click {"pid": 4242, "window_id": 77, "x": 120, "y": 12, "post_action_wait": "none"}"#,
            r#"click {"element_token": "s1:12", "post_action_wait": "none"}"#,
            r#"click {"pid": 4242, "window_id": 77, "x": 35, "y": 495, "post_action_wait": "none"}"#,
            r#"hotkey {"pid": 4242, "window_id": 77, "keys": ["cmd", "c"], "post_action_wait": "none"}"#,
            r#"press_key {"pid": 4242, "window_id": 77, "key": "return", "post_action_wait": "none"}"#,
            r#"scroll {"pid": 4242, "window_id": 77, "x": 120, "y": 200, "direction": "up", "amount": 3}"#,
            r#"scroll {"pid": 4242, "window_id": 77, "x": 120, "y": 200, "direction": "right", "amount": 10}"#,
        ]
    );
    drv.close();
    let _ = std::fs::remove_file(&log);
}

#[test]
fn failing_calls_come_back_as_reasons() {
    let (mut drv, log) = start("failing");
    // a tool the Driver does not have: a JSON-RPC error, kept as the Driver wrote it
    let (sc, img, _) = drv.call("no_such_tool", Json::obj([("x", Json::Int(1))])).unwrap();
    assert_eq!(sc.dumps(false), r#"{"error": "{\"message\": \"unknown tool: no_such_tool\", \"code\": -32602, \"data\": {\"tool\": \"no_such_tool\"}}"}"#);
    assert_eq!(img, None);
    assert_eq!(failed(&sc), r#"{"message": "unknown tool: no_such_tool", "code": -32602, "data": {"tool": "no_such_tool"}}"#);
    // a tool that reports an error in its result
    let (sc, _, _) = drv.call("launch_app", Json::obj([("bundle_id", Json::from("org.example.missing"))])).unwrap();
    assert_eq!(sc.dumps(false), r#"{"text": "no app with the bundle id org.example.missing", "error": "no app with the bundle id org.example.missing"}"#);
    assert_eq!(failed(&sc), "no app with the bundle id org.example.missing");
    // a refusal with a code and a reason
    let (sc, _, _) = drv.call("type_text", Json::obj([("text", Json::from("x"))])).unwrap();
    assert_eq!(failed(&sc), "no_focused_text_input: no text field has the focus");
    // the conversation goes on after a failed call
    let (sc, _, _) = drv.call("bring_to_front", Json::empty()).unwrap();
    assert_eq!(failed(&sc), "");

    // a window that cannot be read
    let small = drv.windows().unwrap().remove(1);
    let mut win = Win::new(&small, &drv.hidden).unwrap();
    assert_eq!(win.observe(&mut drv, true).err().as_deref(), Some(r#"window read failed: {"code": "window_not_found", "reason": "no window with this id"}"#));
    assert!(Win::new(&Json::obj([("pid", Json::Int(1))]), &[]).is_err(), "a window entry without an id");
    // a window that is there and whose controls the Driver cannot get at: the error is the Driver's own sentence
    let log2 = common::log_file("driver-unreadable");
    let mut drv2 = desksteer::driver::Driver::with_hidden(Some(&format!("{} --unreadable 1", common::fake_driver_cmd(&log2))), common::machine()).unwrap();
    let mut win = Win::new(&drv2.windows().unwrap()[0], &drv2.hidden).unwrap();
    let said = win.observe(&mut drv2, true).unwrap_err();
    assert!(said.starts_with("window read failed: degraded: ax_window_unresolved: window_id 77 exists") && said.chars().count() <= 260, "{said}");
    assert!(win.observe(&mut drv2, true).is_ok(), "the next read is a read");
    drv2.close();
    let _ = std::fs::remove_file(&log2);
    drv.close();
    drv.close();
    assert!(drv.call("list_windows", Json::empty()).is_err(), "a closed Driver cannot be called");
    let _ = std::fs::remove_file(&log);
}

#[test]
fn a_driver_that_does_not_start_or_goes_away() {
    let gone = Driver::new(Some("python3 -c pass")).err().unwrap();
    assert_eq!(gone, "the Driver connection closed (is Cua Driver installed, and does DESKSTEER_DRIVER_CMD point at it?)");
    let missing = Driver::new(Some("/nonexistent/desksteer-test-driver mcp")).err().unwrap();
    assert!(missing.starts_with("cannot start the Driver (/nonexistent/desksteer-test-driver): "), "{missing}");
    assert!(Driver::new(Some("python3 'unclosed")).is_err());
    let noise = Driver::new(Some("python3 -c \"print('this is not JSON', flush=True)\"")).err().unwrap();
    assert!(noise.starts_with("the Driver sent a line that is not JSON"), "{noise}");
}

/// Where the Driver is looked for: a named command, then the copy inside the app the program is in, then the one in
/// the Applications folder. Every path here is made up, and nothing is started.
#[test]
fn where_the_driver_is_looked_for() {
    use desksteer::driver::Kind;
    let words = |all: &[&str]| all.iter().map(|word| word.to_string()).collect::<Vec<_>>();
    let all_there = |_: &Path| true;
    let none_there = |_: &Path| false;
    let app = Path::new("/Applications/Desksteer.app/Contents/MacOS/desksteer-app");
    let inside = "/Applications/Desksteer.app/Contents/Helpers/CuaDriver.app/Contents/MacOS/cua-driver";
    let installed = "/Applications/CuaDriver.app/Contents/MacOS/cua-driver";
    let embedded = |driver: &str| Found { kind: Kind::Embedded, args: words(&[driver, "mcp", "--direct", "--embedded", "--legacy-mcp", "--host-bundle-id", "com.desksteer.app"]), there: true };
    let standalone = |there: bool| Found { kind: Kind::Standalone, args: words(&[installed, "mcp", "--legacy-mcp"]), there };

    // a named command is used as it is, wherever the program runs: a whole command line, read as a shell reads it
    let named = find_driver(Some("ssh 'test account@host.example.test' '/Applications/Cua Driver.app/Contents/MacOS/cua-driver' mcp"), Some(app), &all_there);
    assert_eq!(named, Ok(Found { kind: Kind::Custom, args: words(&["ssh", "test account@host.example.test", "/Applications/Cua Driver.app/Contents/MacOS/cua-driver", "mcp"]), there: true }));
    assert_eq!(find_driver(Some(""), Some(app), &all_there), Err("the Driver command is empty".to_string()));
    assert_eq!(find_driver(Some("python3 'unclosed"), Some(app), &all_there), Err("cannot read the Driver command: no closing quotation".to_string()));

    // the program is in an app that carries the Driver: that copy, embedded, for the window and for the command line
    assert_eq!(find_driver(None, Some(app), &all_there), Ok(embedded(inside)));
    assert_eq!(find_driver(None, Some(Path::new("/Applications/Desksteer.app/Contents/Helpers/desksteer")), &all_there), Ok(embedded(inside)));
    // a path with spaces is one word of the command
    let spaced = Path::new("/Volumes/My Disk/Desk steer.app/Contents/MacOS/desksteer-app");
    let found = find_driver(None, Some(spaced), &all_there).unwrap();
    assert_eq!(found, embedded("/Volumes/My Disk/Desk steer.app/Contents/Helpers/CuaDriver.app/Contents/MacOS/cua-driver"));
    assert_eq!(found.args.len(), 7);
    // only that file is asked for: the app's copy when it is there, whatever else is
    let only_inside = |path: &Path| path == Path::new(inside);
    assert_eq!(find_driver(None, Some(app), &only_inside), Ok(embedded(inside)));

    // an app without the Driver inside, or a program that is in no app: the Driver in the Applications folder, as before
    let only_installed = |path: &Path| path == Path::new(installed);
    assert_eq!(find_driver(None, Some(app), &only_installed), Ok(standalone(true)));
    for outside in ["/usr/local/bin/desksteer", "/work/client/target/debug/desksteer-app", "/work/Contents/MacOS/desksteer", "/work/Desksteer.app/Contents/Resources/desksteer", "/work/Desksteer.app/MacOS/desksteer", "desksteer"] {
        assert_eq!(bundled_driver(Path::new(outside)), None, "{outside}");
        assert_eq!(find_driver(None, Some(Path::new(outside)), &all_there), Ok(standalone(true)), "{outside}");
    }
    assert_eq!(find_driver(None, None, &all_there), Ok(standalone(true)));
    // neither is there: the same command, and the word that it is missing
    assert_eq!(find_driver(None, Some(app), &none_there), Ok(standalone(false)));
    assert_eq!(bundled_driver(app).as_deref(), Some(Path::new(inside)));
}

/// What a Driver is started with besides its arguments: never telemetry or update checks, and for the one inside the
/// app the word that it is embedded.
#[test]
fn the_environment_a_driver_is_started_with() {
    use desksteer::driver::Kind;
    let quiet = [("CUA_TELEMETRY_ENABLED", "0"), ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "0"), ("CUA_DRIVER_RS_UPDATE_CHECK", "0")];
    assert_eq!(child_env(Kind::Standalone), quiet);
    assert_eq!(child_env(Kind::Custom), quiet);
    let embedded = child_env(Kind::Embedded);
    assert!(embedded.contains(&("CUA_DRIVER_EMBEDDED", "1")) && quiet.iter().all(|pair| embedded.contains(pair)) && embedded.len() == 4);
    assert_eq!((Kind::Custom.name(), Kind::Embedded.name(), Kind::Standalone.name()), ("custom", "embedded", "standalone"));

    // started as the embedded kind, the fake Driver finds that word in its environment and answers as an embedded
    // Driver does; started as any other kind it does not
    let log = log_file("driver-embedded");
    let mut drv = Driver::start(&fake_found(&log, "", Kind::Embedded), machine()).unwrap();
    let (answer, _, _) = drv.call("check_permissions", Json::empty()).unwrap();
    assert_eq!(drv.kind, Kind::Embedded);
    assert_eq!(answer.get("source").map(|source| (source.str_at("attribution"), source.get("embedded"))), Some((Some("host"), Some(&Json::Bool(true)))));
    drv.close();
    for kind in [Kind::Standalone, Kind::Custom] {
        let mut drv = Driver::start(&fake_found(&log, "", kind), machine()).unwrap();
        let (answer, _, _) = drv.call("check_permissions", Json::empty()).unwrap();
        assert!(drv.kind == kind && answer.get("source").is_none(), "{kind:?}");
        drv.close();
    }
    let _ = std::fs::remove_file(&log);
}

/// The Driver's word on where the cursor is: read from an answer to `since` as the prototype reads it, and never
/// taken for a change of the window.
#[test]
fn the_focused_element_of_an_unchanged_read() {
    let log = log_file("driver-focus");
    let mut drv = fake_driver(&log);
    let entry = drv.windows().unwrap().into_iter().find(|w| w.get("window_id") == Some(&Json::Int(9))).unwrap();
    let mut win = Win::new(&entry, &drv.hidden).unwrap();
    win.observe(&mut drv, true).unwrap();
    let want = expected();
    let facts = want.get("focus").unwrap().items();
    assert!(facts.len() >= 20);
    for fact in facts {
        let (answer, index, line) = (&fact.items()[0], &fact.items()[1], fact.items()[2].as_str().unwrap());
        let answer = (*answer != Json::Null).then_some(answer);
        let got = win.focused(answer).and_then(|e| e.get("element_index")).cloned().unwrap_or(Json::Null);
        assert_eq!(&got, index, "the focused element of {}", answer.map(|a| a.dumps(false)).unwrap_or_default());
        assert_eq!(win.changes(answer), line, "the changes of {}", answer.map(|a| a.dumps(false)).unwrap_or_default());
    }
    // the row the Driver sends for a password field: the element, and nothing of what the field holds
    let row = Json::parse(r#"{"since_status": "no_change", "focused_element": "[3] AXTextField \"Passcode\""}"#).unwrap();
    let e = win.focused(Some(&row)).expect("the password field");
    assert!(desksteer::driver::is_secure(Some(e)));
    drv.close();
    let _ = std::fs::remove_file(&log);
}
