//! The line that says what is different since the start of the task: the same reads give the same entries and the
//! same text as in the Python prototype (`fixtures/expected.py`, COMPARE), and the fake Driver's windows are taken
//! apart the same way.

mod common;

use common::{expected, fake_driver, log_file, secret, window_of};
use desksteer::compare::{Node, Views};
use desksteer::driver::Win;
use desksteer::json::Json;

/// The entries as expected.py writes them: `up` is -1 at the top.
fn as_json(nodes: &[Node]) -> Json {
    Json::arr(nodes.iter().map(|n| {
        Json::obj([
            ("kind", Json::from(n.kind.as_str())),
            ("name", Json::from(n.name.as_str())),
            ("value", Json::from(n.value.as_str())),
            ("up", Json::Int(n.up.map_or(-1, |up| up as i64))),
            ("anchor", Json::from(n.anchor.as_str())),
        ])
    }))
}

#[test]
fn reads_compare_as_in_the_prototype() {
    let want = expected();
    let cases = want.get("compare").expect("expected.json has the comparisons").items();
    assert_eq!(cases.len(), 10);
    let entry = Json::parse(r#"{"pid": 1, "window_id": 2, "bounds": {"x": 0, "y": 0, "width": 800, "height": 600}}"#).unwrap();
    let mut lines = 0;
    for case in cases {
        let name = case.str_at("name").unwrap();
        let mut views = Views::new();
        for (i, read) in case.get("reads").unwrap().items().iter().enumerate() {
            // the strings that are hidden everywhere, as they are known at this read
            let hidden: Vec<String> = read.get("hidden").unwrap().items().iter().map(Json::py_str).collect();
            let mut win = Win::new(&entry, &hidden).unwrap();
            win.md = read.str_at("tree").unwrap().to_string();
            win.els = read.get("elements").unwrap().items().to_vec();
            let (title, nodes) = win.nodes();
            assert_eq!(title, read.str_at("title").unwrap(), "{name}: the title of read {i}");
            for (at, (got, want)) in as_json(&nodes).items().iter().zip(read.get("nodes").unwrap().items()).enumerate() {
                assert_eq!(got.dumps(false), want.dumps(false), "{name}: entry {at} of read {i}");
            }
            assert_eq!(nodes.len(), read.get("nodes").unwrap().items().len(), "{name}: the number of entries of read {i}");
            let line = views.line(&title, nodes, &hidden);
            assert_eq!(line, read.str_at("line").unwrap(), "{name}: the line of read {i}");
            lines += !line.is_empty() as usize;
        }
    }
    assert!(lines >= 25, "the cases say enough to mean something: {lines}");
}

/// The fake Driver's windows: the entries the prototype makes of the same read, and nothing in them that is hidden.
#[test]
fn the_fake_windows_are_taken_apart_as_in_the_prototype() {
    let want = expected();
    let log = log_file("compare-windows");
    let mut drv = fake_driver(&log);
    for id in ["4242:77", "510:3", "620:9"] {
        let mut win = window_of(&mut drv, Some(id));
        win.observe(&mut drv, true).unwrap();
        let (title, nodes) = win.nodes();
        let facts = want.get("nodes").and_then(|n| n.get(id)).unwrap_or_else(|| panic!("expected.json has no entries for {id}")).items();
        assert_eq!(title, facts[0].py_str(), "{id}");
        assert_eq!(as_json(&nodes).dumps(false), facts[1].dumps(false), "{id}");
        let text = as_json(&nodes).dumps(false);
        for s in secret() {
            assert!(!text.contains(&s), "{id}: the entries contain {s}");
        }
        // a second read of a window nobody touched is no change
        let mut views = Views::new();
        assert_eq!(views.line(&title, nodes, &win.hidden), "");
        win.observe(&mut drv, true).unwrap();
        let (title, nodes) = win.nodes();
        assert_eq!(views.line(&title, nodes, &win.hidden), "Since the start of the task: no change in the window's elements", "{id}");
    }
    drv.close();
    let _ = std::fs::remove_file(&log);
}
