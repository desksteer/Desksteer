//! What is different in the window compared with the start of the task, in one line for the model.
//!
//! The Driver's own answer to "what changed" covers one turn. A model that is about to write done needs the whole
//! task: what the window showed at the start and no longer shows, what is new, and which values are different. This
//! module makes that line from two reads of the element tree ([`crate::driver::Win::nodes`]):
//!
//! ```text
//! Since the start of the task: no longer shown: row "a.txt"; newly shown: row "b.txt"; changed: checkbox "Notify me": "0" -> "1"
//! ```
//!
//! An element that is gone or new is named alone, without what is inside it. Each list names at most [`MAX_ITEMS`]
//! elements and counts the rest. A long value keeps its start and its end.
//!
//! A window can show more than one view in a task (a folder, then a folder inside it). Views are told apart by the
//! window's title, and each is compared with its own first read: entering a folder is not reported as "every file is
//! gone".
//!
//! The line cannot show everything: whether a file was saved, for example, is not in the element tree.
//!
//! Port of `prototype/desksteer/compare.py`. The line goes to the model: the same reads give the same text in both.

use std::collections::HashMap;

use crate::driver::hide;
use crate::text::head;

/// Elements named in each of the three lists; the rest is counted.
pub const MAX_ITEMS: usize = 8;
/// A name or a value longer than this is shown as its start, " ... " and its end.
pub const VALUE_MAX: usize = 160;
const VALUE_HEAD: usize = 80;
const VALUE_TAIL: usize = 70;
/// Characters of a window title in the line.
pub const TITLE_MAX: usize = 40;
pub const NO_CHANGE: &str = "no change in the window's elements";
/// Kinds whose value changes while they stay the same element.
const TAKES_VALUE: [&str; 6] = ["textarea", "field", "checkbox", "radio", "slider", "popup"];

/// One row of the element tree, as the comparison takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// the short word for the role: "button", "row", "text", ...
    pub kind: String,
    pub name: String,
    /// empty when the element has none, and when it only repeats the name
    pub value: String,
    /// the place in the list of the entry this one sits in (`None` at the top)
    pub up: Option<usize>,
    /// the name of the nearest named entry above this one
    pub anchor: String,
}

/// A name or a value on one line, between double quotes.
fn short(v: &str) -> String {
    let v = v.replace('\\', "\\\\").replace('\n', "\\n").replace('"', "'");
    let n = v.chars().count();
    if n <= VALUE_MAX {
        return v;
    }
    let tail = v.char_indices().nth(n - VALUE_TAIL).map_or("", |(i, _)| &v[i..]);
    format!("{} ... {}", head(&v, VALUE_HEAD), tail)
}

fn say(n: &Node) -> String {
    if n.name.is_empty() {
        return format!("{} \"{}\"", n.kind, short(&n.value));
    }
    let value = if n.value.is_empty() { String::new() } else { format!(" = \"{}\"", short(&n.value)) };
    format!("{} \"{}\"{}", n.kind, short(&n.name), value)
}

/// What makes two entries of two reads equal.
fn sig(n: &Node) -> (&str, &str, &str, &str) {
    (&n.kind, &n.name, &n.value, &n.anchor)
}

/// What makes two entries the same element, whatever its value.
fn key(n: &Node) -> (&str, &str, &str) {
    (&n.kind, &n.name, &n.anchor)
}

/// The entries of `a` that `b` has no equal of, each counted once; not the window itself, not entries without name
/// and value, and nothing inside an entry that is already in the answer.
fn only_in<'a>(a: &'a [Node], b: &[Node]) -> Vec<&'a Node> {
    let mut left: HashMap<(&str, &str, &str, &str), usize> = HashMap::new();
    for n in b {
        *left.entry(sig(n)).or_insert(0) += 1;
    }
    // in the answer, or inside an entry that is
    let mut covered = vec![false; a.len()];
    let mut out = Vec::new();
    for (i, n) in a.iter().enumerate() {
        if n.up.is_some_and(|up| covered.get(up).copied().unwrap_or(false)) {
            covered[i] = true;
            continue;
        }
        if n.kind == "window" || (n.name.is_empty() && n.value.is_empty()) {
            continue;
        }
        if let Some(count) = left.get_mut(&sig(n)).filter(|count| **count > 0) {
            *count -= 1;
            continue;
        }
        covered[i] = true;
        out.push(n);
    }
    out
}

/// What `now` shows differently from `base` (two lists of [`crate::driver::Win::nodes`]), without the "Since ..." head.
pub fn cumulative(base: &[Node], now: &[Node]) -> String {
    let (mut lost, mut new) = (only_in(base, now), only_in(now, base));
    let mut changed: Vec<String> = Vec::new();
    // one gone and one new that are the same element with another value: a change
    for g in lost.clone() {
        let same: Vec<&Node> = new.iter().copied().filter(|n| key(n) == key(g)).collect();
        let one_each = lost.iter().filter(|n| key(n) == key(g)).count() == 1 && same.len() == 1;
        if !one_each || (g.name.is_empty() && !TAKES_VALUE.contains(&g.kind.as_str())) {
            continue;
        }
        let name = if g.name.is_empty() { String::new() } else { format!(" \"{}\"", short(&g.name)) };
        changed.push(format!("{}{}: \"{}\" -> \"{}\"", g.kind, name, short(&g.value), short(&same[0].value)));
        lost.retain(|n| !std::ptr::eq(*n, g));
        new.retain(|n| !std::ptr::eq(*n, same[0]));
    }
    let part = |title: &str, items: Vec<String>| {
        let more = if items.len() > MAX_ITEMS { format!(", and {} more", items.len() - MAX_ITEMS) } else { String::new() };
        format!("{title}: {}{more}", items[..items.len().min(MAX_ITEMS)].join(", "))
    };
    let mut parts: Vec<String> = Vec::new();
    if !lost.is_empty() {
        parts.push(part("no longer shown", lost.iter().map(|n| say(n)).collect()));
    }
    if !new.is_empty() {
        parts.push(part("newly shown", new.iter().map(|n| say(n)).collect()));
    }
    if !changed.is_empty() {
        parts.push(part("changed", changed));
    }
    if parts.is_empty() {
        NO_CHANGE.to_string()
    } else {
        parts.join("; ")
    }
}

/// What each view of the window showed when the task first saw it.
#[derive(Default)]
pub struct Views {
    /// the title of the task's first view
    first: Option<String>,
    /// title -> the entries of that view's first read
    seen: HashMap<String, Vec<Node>>,
}

impl Views {
    pub fn new() -> Views {
        Views::default()
    }

    /// Empty at the first read of a view (it is kept to compare with); from its second read on, the line for the model.
    ///
    /// `hidden`: the strings that never go to the model, as they are known by now. A first read can be older than
    /// one of them (what a password field holds joins them when it is first seen), so what was kept is gone through
    /// again before the comparison: nothing of it can come back in the line, whole or cut.
    pub fn line(&mut self, title: &str, nodes: Vec<Node>, hidden: &[String]) -> String {
        let first = self.first.get_or_insert_with(|| title.to_string()).clone();
        let Some(base) = self.seen.get_mut(title) else {
            self.seen.insert(title.to_string(), nodes);
            return String::new();
        };
        if !hidden.is_empty() {
            for n in base.iter_mut() {
                (n.name, n.value, n.anchor) = (hide(&n.name, hidden), hide(&n.value, hidden), hide(&n.anchor, hidden));
            }
        }
        let since = if title == first { "Since the start of the task: ".to_string() } else { format!("Since \"{}\" was first shown in this task: ", head(title, TITLE_MAX)) };
        since + &cumulative(base, &nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Win;
    use crate::json::Json;

    /// A window that was read as this tree, with these listed elements (JSON).
    fn win(tree: &str, elements: &str) -> Win {
        let entry = Json::parse(r#"{"pid": 1, "window_id": 2, "bounds": {"x": 0, "y": 0, "width": 800, "height": 600}}"#).unwrap();
        let mut win = Win::new(&entry, &[]).unwrap();
        win.md = tree.to_string();
        win.els = Json::parse(elements).unwrap().items().to_vec();
        win
    }

    /// A file list: a side bar, then one row per file (a cell with the name in a text field, a cell with the kind),
    /// and the menu bar.
    fn files(names: &[&str], title: &str) -> Win {
        let mut tree = format!("- [0] AXWindow \"{title}\"\n  - [1] AXSplitGroup\n    - [2] AXOutline \"sidebar\"\n      - [3] AXRow\n        - [4] AXCell\n          - AXStaticText = \"Desktop\"\n    - [5] AXOutline \"list view\"\n");
        let mut elements = Vec::new();
        for (n, name) in names.iter().enumerate() {
            let i = 6 + 4 * n;
            tree += &format!("      - [{i}] AXRow\n        - [{}] AXCell\n          - [{}] AXTextField = \"{name}\"\n        - [{}] AXCell\n          - AXStaticText = \"Plain Text Document\"\n", i + 1, i + 2, i + 3);
            elements.push(format!("{{\"element_index\": {}, \"role\": \"AXTextField\", \"value\": \"{name}\"}}", i + 2));
        }
        tree += "  - [90] AXMenuBar\n    - [91] AXMenuBarItem \"File\"\n";
        win(&tree, &format!("[{}]", elements.join(", ")))
    }

    fn nodes(w: &Win) -> Vec<Node> {
        w.nodes().1
    }

    /// A document window: one text area with this value. The tree cuts a value at its first line break; the listed
    /// element has all of it.
    fn document(value: &str) -> Win {
        let first = value.split('\n').next().unwrap_or("");
        let tree = format!("- [0] AXWindow \"note.txt\"\n  - [1] AXScrollArea\n    - [2] AXTextArea = \"{first}\"\n");
        let element = Json::obj([("element_index", Json::Int(2)), ("role", Json::from("AXTextArea")), ("value", Json::from(value))]);
        win(&tree, &Json::arr([element]).dumps(false))
    }

    const THREE: [&str; 3] = ["part1.tmp", "part2.tmp", "whole.txt"];

    #[test]
    fn the_tree_as_the_comparison_takes_it() {
        let (title, base) = files(&THREE, "Reports").nodes();
        assert_eq!(title, "Reports", "the title is read from the window's row");
        assert!(!base.iter().any(|n| n.name.contains("File") || n.value.contains("File")), "the menu bar is left out");
        let rows: Vec<&str> = base.iter().filter(|n| n.kind == "row").map(|n| n.name.as_str()).collect();
        assert_eq!(rows, ["Desktop", "part1.tmp", "part2.tmp", "whole.txt"], "a row is named by the first text in it");
        let field = base.iter().find(|n| n.kind == "field").unwrap();
        assert_eq!((field.name.as_str(), field.value.as_str(), field.anchor.as_str()), ("", "part1.tmp", "part1.tmp"), "the anchor is the nearest named entry above");
        assert_eq!(base[0].up, None);
        assert_eq!(base[1].up, Some(0));
    }

    #[test]
    fn files_gone_and_new() {
        let base = nodes(&files(&THREE, "Reports"));
        assert_eq!(cumulative(&base, &nodes(&files(&THREE, "Reports"))), "no change in the window's elements");
        // one item per file, nothing of what was inside the rows
        assert_eq!(cumulative(&base, &nodes(&files(&["whole.txt"], "Reports"))), "no longer shown: row \"part1.tmp\", row \"part2.tmp\"");
        assert_eq!(cumulative(&base, &nodes(&files(&[], "Reports"))), "no longer shown: row \"part1.tmp\", row \"part2.tmp\", row \"whole.txt\"");
        let more = ["part1.tmp", "part2.tmp", "whole.txt", "untitled folder"];
        assert_eq!(cumulative(&base, &nodes(&files(&more, "Reports"))), "newly shown: row \"untitled folder\"");
        // a second element with the same name counts
        let twice = ["part1.tmp", "part2.tmp", "whole.txt", "whole.txt"];
        assert_eq!(cumulative(&base, &nodes(&files(&twice, "Reports"))), "newly shown: row \"whole.txt\"");
        // gone and new in one line
        assert_eq!(cumulative(&base, &nodes(&files(&["part1.tmp", "whole.txt", "copy.txt"], "Reports"))), "no longer shown: row \"part2.tmp\"; newly shown: row \"copy.txt\"");
    }

    #[test]
    fn more_than_eight_are_counted() {
        let many: Vec<String> = (0..12).map(|i| format!("f{i}.txt")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let line = cumulative(&nodes(&files(&many, "Reports")), &nodes(&files(&[], "Reports")));
        assert_eq!(
            line,
            "no longer shown: row \"f0.txt\", row \"f1.txt\", row \"f2.txt\", row \"f3.txt\", row \"f4.txt\", row \"f5.txt\", row \"f6.txt\", row \"f7.txt\", and 4 more"
        );
        let nine: Vec<&str> = many[..9].to_vec();
        assert!(cumulative(&nodes(&files(&[], "Reports")), &nodes(&files(&nine, "Reports"))).ends_with("row \"f7.txt\", and 1 more"));
        assert!(cumulative(&nodes(&files(&[], "Reports")), &nodes(&files(&many[..8], "Reports"))).ends_with("row \"f7.txt\""), "eight are all named");
    }

    #[test]
    fn a_text_area_with_line_breaks() {
        let (a, b) = (document("Hello Mia,\nThe printer is fixed.\n"), document("Hello Mia,\nThe printer is fixed.\n\nThanks, Omar"));
        // old and new value in full, line breaks written out
        assert_eq!(cumulative(&nodes(&a), &nodes(&b)), "changed: textarea: \"Hello Mia,\\nThe printer is fixed.\\n\" -> \"Hello Mia,\\nThe printer is fixed.\\n\\nThanks, Omar\"");
        // quotes and backslashes cannot end the value early
        let (a, b) = (document("say \"hi\""), document("path C:\\tmp"));
        assert_eq!(cumulative(&nodes(&a), &nodes(&b)), "changed: textarea: \"say 'hi'\" -> \"path C:\\\\tmp\"");
    }

    #[test]
    fn a_long_value_keeps_its_start_and_its_end() {
        let long = "x".repeat(300);
        let line = cumulative(&nodes(&document(&long)), &nodes(&document(&format!("{long}\nlast line"))));
        let cut = format!("{} ... {}", "x".repeat(80), "x".repeat(70));
        let cut_new = format!("{} ... {}\\nlast line", "x".repeat(80), "x".repeat(59));
        assert_eq!(line, format!("changed: textarea: \"{cut}\" -> \"{cut_new}\""));
        assert_eq!(short(&"é".repeat(160)), "é".repeat(160), "the limit is in characters");
        assert_eq!(short(&"é".repeat(161)).chars().count(), 80 + 5 + 70);
    }

    #[test]
    fn a_calculator_display() {
        let button = r#"[{"element_index": 1, "role": "AXButton", "label": "7"}]"#;
        let a = win("- [0] AXWindow \"Calculator\"\n  - AXStaticText = \"0\"\n  - [1] AXButton \"7\"\n", button);
        let b = win("- [0] AXWindow \"Calculator\"\n  - AXStaticText = \"84+3\"\n  - AXStaticText = \"87\"\n  - [1] AXButton \"7\"\n", button);
        // the old text is gone, the new texts are shown, the buttons are not mentioned
        assert_eq!(cumulative(&nodes(&a), &nodes(&b)), "no longer shown: text \"0\"; newly shown: text \"84+3\", text \"87\"");
    }

    #[test]
    fn a_named_control_with_another_value_is_a_change() {
        let tree = |v: &str| format!("- [0] AXWindow \"w\"\n  - [1] AXCheckBox \"Notify me\" = \"{v}\"\n");
        let element = |v: &str| format!("[{{\"element_index\": 1, \"role\": \"AXCheckBox\", \"label\": \"Notify me\", \"value\": \"{v}\"}}]");
        let (a, b) = (win(&tree("0"), &element("0")), win(&tree("1"), &element("1")));
        assert_eq!(cumulative(&nodes(&a), &nodes(&b)), "changed: checkbox \"Notify me\": \"0\" -> \"1\"");
        // a value that is a number in the Driver's answer reads the same
        let b = win(&tree("1"), r#"[{"element_index": 1, "role": "AXCheckBox", "label": "Notify me", "value": 1}]"#);
        assert_eq!(cumulative(&nodes(&a), &nodes(&b)), "changed: checkbox \"Notify me\": \"0\" -> \"1\"");
        // two controls of one name: which became which is not known, so they are not paired
        let two = |v: &str, w: &str| win(&format!("- [0] AXWindow \"w\"\n  - AXCheckBox \"On\" = \"{v}\"\n  - AXCheckBox \"On\" = \"{w}\"\n"), "[]");
        assert_eq!(cumulative(&nodes(&two("0", "0")), &nodes(&two("1", "1"))), "no longer shown: checkbox \"On\" = \"0\", checkbox \"On\" = \"0\"; newly shown: checkbox \"On\" = \"1\", checkbox \"On\" = \"1\"");
    }

    #[test]
    fn serial_numbers_and_passwords_are_never_values() {
        let serial = win(
            "- [0] AXWindow \"About\"\n  - [1] AXStaticText \"Serial number\" = \"INVENTED0001\"\n  - [2] AXStaticText \"序列号\" = \"INVENTED0002\"\n",
            r#"[{"element_index": 1, "role": "AXStaticText", "label": "Serial number", "value": "INVENTED0001"}, {"element_index": 2, "role": "AXStaticText", "label": "序列号", "value": "INVENTED0002"}]"#,
        );
        let text = format!("{:?}", serial.nodes());
        assert!(!text.contains("INVENTED"), "a row named as a serial number has no value");
        assert_eq!(serial.nodes().1[1].value, "[hidden]");
        // what a password field holds: hidden whether the field is told by its role or by its subrole, listed or not
        let form = |a: &str, b: &str| {
            win(
                &format!("- [0] AXWindow \"Sign in\"\n  - [1] AXTextField \"Password\" = \"{a}\"\n  - AXSecureTextField \"PIN\" = \"{b}\"\n"),
                &format!("[{{\"element_index\": 1, \"role\": \"AXTextField\", \"subrole\": \"AXSecureTextField\", \"title\": \"Password\", \"value\": \"{a}\"}}]"),
            )
        };
        let (empty, filled, other) = (form("", ""), form("invented-one", "4321"), form("invented-two", "8765"));
        assert!(!format!("{:?}", filled.nodes()).contains("invented") && !format!("{:?}", filled.nodes()).contains("4321"));
        assert_eq!(cumulative(&nodes(&empty), &nodes(&filled)), "changed: field \"Password\": \"\" -> \"[hidden]\", securetextfield \"PIN\": \"\" -> \"[hidden]\"");
        assert_eq!(cumulative(&nodes(&filled), &nodes(&other)), "no change in the window's elements", "one hidden value is like another");
        // the strings the client hides everywhere are replaced before a name or a value is cut to length: a cut
        // through one of them would leave a piece of it
        let mut w = document(&format!("{}INVENTED0003{}", "y".repeat(75), "z".repeat(100)));
        w.hidden = vec!["INVENTED0003".to_string()];
        let line = cumulative(&nodes(&document("")), &nodes(&w));
        assert_eq!(line, format!("newly shown: textarea \"{}[hidd ... {}\"", "y".repeat(75), "z".repeat(70)));
    }

    #[test]
    fn each_view_is_compared_with_its_own_first_read() {
        let mut views = Views::new();
        let read = |views: &mut Views, w: Win| {
            let (title, nodes) = w.nodes();
            views.line(&title, nodes, &w.hidden)
        };
        assert_eq!(read(&mut views, files(&["rules.txt"], "Reports")), "", "the first read has nothing to compare with");
        assert_eq!(read(&mut views, files(&["rules.txt"], "Reports")), "Since the start of the task: no change in the window's elements");
        // the window shows a folder inside the first one: that is not "every file is gone"
        assert_eq!(read(&mut views, files(&["spam.txt"], "inbox")), "");
        assert_eq!(read(&mut views, files(&["spam.txt"], "inbox")), "Since \"inbox\" was first shown in this task: no change in the window's elements");
        assert_eq!(read(&mut views, files(&[], "inbox")), "Since \"inbox\" was first shown in this task: no longer shown: row \"spam.txt\"");
        // back in the first view: compared with the start of the task again
        assert_eq!(read(&mut views, files(&["rules.txt", "new.txt"], "Reports")), "Since the start of the task: newly shown: row \"new.txt\"");
        let long = "a very long window title that goes on and on and on";
        assert_eq!(read(&mut views, files(&[], long)), "");
        assert_eq!(read(&mut views, files(&[], long)), format!("Since \"{}\" was first shown in this task: no change in the window's elements", &long[..40]));
    }

    /// A text the window showed before the client knew it was to be hidden (a password field held it later): the
    /// first read still has it, and the line must not bring any of it back.
    #[test]
    fn what_became_hidden_after_the_first_read() {
        let mut views = Views::new();
        let text = format!("{}INVENTED0005{}", "w".repeat(75), "v".repeat(100));
        let (title, nodes) = document(&text).nodes();
        assert_eq!(views.line(&title, nodes, &[]), "");
        let mut later = document(&format!("{text}!"));
        later.hidden = vec!["INVENTED0005".to_string()];
        let (title, nodes) = later.nodes();
        let line = views.line(&title, nodes, &later.hidden);
        assert_eq!(line, format!("Since the start of the task: changed: textarea: \"{0}[hidd ... {1}\" -> \"{0}[hidd ... {2}!\"", "w".repeat(75), "v".repeat(70), "v".repeat(69)));
    }
}
