//! What the client refuses to send, whatever the model writes.
//!
//! The limits live here, in code, and are checked before a command reaches the desktop:
//!
//!   * every action carries the task window's process id and window id, so it cannot land in another app;
//!   * menu bar items and the window's close, minimise and full-screen buttons are never clickable;
//!   * key combinations come from a short list per app; anything else is refused;
//!   * a read-only policy (System Settings) allows navigation rows and a few named buttons only, and no typing;
//!   * text is never sent into a password field: the user is asked to enter it (see `agent_loop`);
//!   * in a window that has a password field, text is not sent while the client does not know where the cursor is;
//!   * with `confirm` on, a click on a control whose name says it sends, deletes, pays or publishes waits for the
//!     user's yes, and so does a key that may press such a control;
//!   * in a window that lists files, the key that moves the selected item to the Trash is sent once for one
//!     selection, and the keys that open an item are not sent after a click on a file (see `agent_loop`).
//!
//! A refused command is logged and reported back to the model as feedback; it is never sent.
//!
//! The window can be told to relax the limits that are an app's own ([`Limits`], [`for_task`]): which apps a task
//! may start in, the read-only rule, the names that are never clickable, the question before a consequential click.
//! It is a setting for testing, and off unless the person switches it on. What is not an app's own limit holds
//! either way: one window, no menu bar, no title-bar buttons, and a password is the person's to enter.
//!
//! Port of `prototype/desksteer/policy.py`: the same rules per app and the same refusal texts.

use std::collections::BTreeSet;

use crate::driver::{is_secure, kind_of, Win, WINDOW_BUTTONS};
use crate::grammar::{Arg, Command, Kind};
use crate::json::{first_truthy, Json};

const NAV: [&str; 8] = ["up", "down", "left", "right", "pageup", "pagedown", "home", "end"];
const READ_ROLES: [&str; 12] =
    ["AXRow", "AXStaticText", "AXOutline", "AXCell", "AXGroup", "AXScrollArea", "AXWindow", "AXImage", "AXSplitGroup", "AXList", "AXTable", "AXHeading"];
/// the order modifiers are written in a combination's name
const MOD_ORDER: [&str; 4] = ["cmd", "ctrl", "option", "shift"];

fn modifier(key: &str) -> Option<&'static str> {
    Some(match key {
        "Meta" => "cmd",
        "Control" => "ctrl",
        "Alt" => "option",
        "Shift" => "shift",
        _ => return None,
    })
}

fn key_name(key: &str) -> String {
    match key {
        "Enter" => "return",
        "Escape" => "escape",
        "Backspace" => "delete",
        "Delete" => "forwarddelete",
        "Tab" => "tab",
        " " => "space",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        "Home" => "home",
        "End" => "end",
        other => return other.to_lowercase(),
    }
    .to_string()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// The editing combinations every app gets unless its policy says otherwise.
pub fn edit_combos() -> BTreeSet<String> {
    let mut combos = set(&["cmd+a", "cmd+c", "cmd+v", "cmd+x", "cmd+z", "cmd+s", "cmd+shift+z"]);
    for m in ["shift", "cmd", "option", "cmd+shift", "option+shift"] {
        combos.extend(NAV.iter().map(|k| format!("{m}+{k}")));
    }
    combos
}

/// What [`Policy::key`] decided about a key or a combination.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    /// send this key with these modifiers (Driver names)
    Send { key: String, mods: Vec<&'static str> },
    Refuse(String),
}

/// A click on a control with one of these words in its name is consequential. A Latin word counts where no ASCII
/// letter or digit stands directly before or after it ("Send…" and "Re-send" count, "Postpone" and "Border" do not);
/// upper and lower case are the same.
pub const CONFIRM_WORDS: [&str; 18] =
    ["send", "resend", "submit", "delete", "remove", "erase", "pay", "buy", "purchase", "order", "publish", "post", "confirm", "sign", "transfer", "trash", "discard", "share"];
/// These count wherever they stand in the name: their script writes no spaces between words.
pub const CONFIRM_PARTS: [&str; 14] = ["发送", "提交", "删除", "移除", "支付", "购买", "下单", "发布", "确认", "转账", "废纸篓", "丢弃", "分享", "共享"];
/// A click there only places the cursor.
const TEXT_ROLES: [&str; 5] = ["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXSecureTextField"];
const CONTROL_ROLES: [&str; 7] = ["AXButton", "AXLink", "AXMenuItem", "AXMenuButton", "AXPopUpButton", "AXCheckBox", "AXRadioButton"];

/// A control's name has one of the words above.
pub fn says_consequences(name: &str) -> bool {
    let lower = name.to_ascii_lowercase(); // ASCII letters only: the byte positions stay those of `name`
    let bytes = lower.as_bytes();
    let apart = |b: Option<&u8>| !b.is_some_and(u8::is_ascii_alphanumeric);
    // "sign" is a signature, not an account: "Sign in", "sign-up", "Sign on", "Sign out" do not count. Between the
    // two words: spaces (the no-break space too, two bytes) or hyphens.
    let account = |rest: &[u8]| {
        let mut gap = 0;
        while let Some(n) = match &rest[gap..] {
            [b' ' | b'-', ..] => Some(1),
            [0xC2, 0xA0, ..] => Some(2),
            _ => None,
        } {
            gap += n;
        }
        gap > 0 && ["in", "up", "on", "out"].iter().any(|w| rest[gap..].starts_with(w.as_bytes()) && apart(rest.get(gap + w.len())))
    };
    let counts = |w: &str, i: usize| apart(i.checked_sub(1).and_then(|j| bytes.get(j))) && apart(bytes.get(i + w.len())) && !(w == "sign" && account(&bytes[i + w.len()..]));
    CONFIRM_WORDS.iter().any(|w| lower.match_indices(w).any(|(i, _)| counts(w, i))) || CONFIRM_PARTS.iter().any(|k| name.contains(k))
}

/// What a plain Enter may press is a form's main button, so for Enter only the words for sending and paying count.
/// A toolbar's Share or Delete button is not what Enter presses, and counting it would ask at every Enter in almost
/// every window.
pub const SUBMIT_WORDS: [&str; 11] = ["send", "resend", "submit", "pay", "buy", "purchase", "order", "publish", "post", "confirm", "transfer"];
pub const SUBMIT_PARTS: [&str; 8] = ["发送", "提交", "支付", "购买", "下单", "发布", "确认", "转账"];

/// A control's name has one of the words for sending or paying.
pub fn says_submits(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let apart = |b: Option<&u8>| !b.is_some_and(u8::is_ascii_alphanumeric);
    let counts = |w: &str, i: usize| apart(i.checked_sub(1).and_then(|j| bytes.get(j))) && apart(bytes.get(i + w.len()));
    SUBMIT_WORDS.iter().any(|w| lower.match_indices(w).any(|(i, _)| counts(w, i))) || SUBMIT_PARTS.iter().any(|k| name.contains(k))
}

/// A text field of several lines: Enter is a new line there.
pub const AREA: &str = "AXTextArea";
const ENTER: [&str; 2] = ["return", "enter"];
/// Why text without a target is not sent in a window that has a password field.
pub const NOT_KNOWN: &str = "this window has a password field and the cursor's place is not known: click the field you mean first";
pub const MOVES_ON: &str = "this window has a password field and the text has a tab or a line break, which moves the cursor: type one field at a time";

/// The text fields of the last read, without what they hold: when the list differs between two reads, a new page or
/// sheet is showing.
pub fn text_fields(win: &Win) -> Vec<Vec<String>> {
    let text = |e: &Json, k: &str| first_truthy(&[e.get(k)]).map(Json::py_str).unwrap_or_default();
    let mut fields: Vec<Vec<String>> =
        win.els.iter().filter(|e| takes_text(e) || is_secure(Some(e))).map(|e| ["role", "subrole", "label", "title", "description", "placeholder"].iter().map(|k| text(e, k)).collect()).collect();
    fields.sort();
    fields
}

/// Typed text that moves the cursor itself: a tab, or a line break outside a text field of several lines.
/// -> (text follows such a character, the text has such a character)
pub fn text_moves(text: &str, area: bool) -> (bool, bool) {
    let mark = |c: char| c == '\t' || (!area && (c == '\n' || c == '\r'));
    (text.trim_end_matches(mark).chars().any(mark), text.chars().any(mark))
}

/// An element a click puts the cursor in.
pub fn takes_text(e: &Json) -> bool {
    e.str_at("role").is_some_and(|role| TEXT_ROLES.contains(&role))
}

#[derive(Clone, Debug)]
pub struct Policy {
    pub combos: BTreeSet<String>,
    pub read_only: bool,
    /// in a read-only policy: buttons that only navigate (matched as lower-case substrings)
    pub nav_buttons: &'static [&'static str],
    /// element names that are never clickable (lower-case substrings)
    pub blocked: &'static [&'static str],
    /// the window takes keyboard input without a text field: send typed text as key presses
    pub keys_as_text: bool,
    /// ask the user before a click on a control whose name is in the list above, and before a key that may press one
    pub confirm: bool,
    /// the window lists files: two keys do more there than a model expects ([`Policy::file_key`])
    pub files: bool,
}

/// What a key does to the files of a window that lists files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKey {
    /// cmd+delete: what is selected goes to the Trash, and the app selects the next item by itself
    Trash,
    /// cmd+down, cmd+o: what is selected is opened, a file in another app
    Open,
}

/// Why a second cmd+delete is not sent when nothing was selected since the first one.
pub const TRASHED: &str = "this key was sent already, and what is selected now was not chosen by you: if one more item has to go, click it first";
/// Why cmd+down and cmd+o are not sent after a click on a file.
pub const OPENS: &str = "this key opens the selected file in another app; to select one more item press shift+down; to open the file, double click it";

/// A name with a file's extension: a dot that is not the first character, then one to eight ASCII letters and digits
/// with at least one letter ("a.log", "clip.mp4"; not "notes", "v1.2", ".hidden").
pub fn is_file_name(name: &str) -> bool {
    name.trim().rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) && ext.bytes().any(|b| b.is_ascii_alphabetic()))
}

impl Default for Policy {
    fn default() -> Policy {
        Policy { combos: edit_combos(), read_only: false, nav_buttons: &[], blocked: &[], keys_as_text: false, confirm: false, files: false }
    }
}

impl Policy {
    /// "" when a click on element `e` (None = an empty area) may be sent, else the reason it is refused.
    pub fn click(&self, win: &Win, e: Option<&Json>) -> String {
        if win.in_menubar(e) {
            return "the menu bar is not available".into();
        }
        let Some(e) = e else { return String::new() };
        if e.str_at("subrole").is_some_and(|s| WINDOW_BUTTONS.contains(&s)) {
            return "the window's close, minimise and full-screen buttons are not available".into();
        }
        let (role, name) = (e.str_at("role").unwrap_or(""), win.name_of(e).to_lowercase());
        if self.blocked.iter().any(|k| name.contains(k)) {
            return "this element is not available".into();
        }
        if !self.read_only || READ_ROLES.contains(&role) {
            return String::new();
        }
        if role == "AXButton" && self.nav_buttons.iter().any(|k| name.contains(k)) {
            return String::new();
        }
        format!("read-only: {} controls cannot be clicked", kind_of(e))
    }

    /// The control a click on `e` would operate, when its name says the click has consequences: `e` itself (text
    /// fields and the window excepted), or a button, link or menu item `e` sits in (a click on a button's picture or
    /// label).
    pub fn consequential<'a>(&self, win: &'a Win, e: Option<&'a Json>) -> Option<&'a Json> {
        let (mut x, mut first) = (e, true);
        while let Some(el) = x {
            let role = el.str_at("role").unwrap_or("");
            let counts = if first { !TEXT_ROLES.contains(&role) && role != "AXWindow" && !is_secure(Some(el)) } else { CONTROL_ROLES.contains(&role) };
            if counts && says_consequences(&win.name_of(el)) {
                return Some(el);
            }
            x = win.parent(el);
            first = false;
        }
        None
    }

    /// A command that puts characters into the field that has the cursor: typed text, a printable key, a paste.
    pub fn enters_text(&self, c: &Command) -> bool {
        match c.kind {
            Kind::Type => self.typing().is_empty(),
            Kind::Press => match self.key(c.args.first().map_or("", Arg::text)) {
                Key::Send { key, mods } => (mods.iter().all(|m| *m == "shift") && (key.chars().count() == 1 || key == "space")) || (key == "v" && mods == ["cmd"]),
                Key::Refuse(_) => false,
            },
            _ => false,
        }
    }

    /// A sent command after which the cursor may be in another field: Tab, Enter (a plain Enter in a text field of
    /// several lines is a new line), typed text with a tab or such a line break.
    pub fn leaves_field(&self, c: &Command, area: bool) -> bool {
        match c.kind {
            Kind::Type => text_moves(c.args.first().map_or("", Arg::text), area).1,
            Kind::Press => match self.key(c.args.first().map_or("", Arg::text)) {
                Key::Send { key, mods } => key == "tab" || (ENTER.contains(&key.as_str()) && !(area && mods.is_empty())),
                Key::Refuse(_) => false,
            },
            _ => false,
        }
    }

    /// The names of the controls in the window that send or pay: what a plain Enter may press.
    pub fn asking(&self, win: &Win) -> Vec<String> {
        let control = |e: &&Json| e.str_at("role").is_some_and(|role| CONTROL_ROLES.contains(&role));
        win.els.iter().filter(control).filter(|e| self.click(win, Some(e)).is_empty()).map(|e| win.name_of(e)).filter(|name| says_submits(name)).collect()
    }

    /// A key that may send, submit or delete -> (the key's name, the names of up to three controls it may press).
    /// cmd+return and cmd+delete always ask, when the app's key list allows them at all. A plain Enter, pressed or
    /// typed as a line break, asks outside a text field of several lines when the window shows a control that sends
    /// or pays.
    pub fn key_need(&self, win: &Win, c: &Command, area: bool) -> Option<(String, Vec<String>)> {
        let (key, mods) = match c.kind {
            Kind::Type => {
                let text = c.args.first().map_or("", Arg::text);
                if !self.typing().is_empty() || area || !text.contains(['\n', '\r']) {
                    return None;
                }
                ("return".to_string(), Vec::new())
            }
            Kind::Press => match self.key(c.args.first().map_or("", Arg::text)) {
                Key::Send { key, mods } => (key, mods),
                Key::Refuse(_) => return None,
            },
            _ => return None,
        };
        if mods == ["cmd"] && (ENTER.contains(&key.as_str()) || key == "delete") {
            return Some((format!("cmd+{key}"), Vec::new()));
        }
        if mods.is_empty() && ENTER.contains(&key.as_str()) && !area {
            let mut names = self.asking(win);
            names.truncate(3);
            return if names.is_empty() { None } else { Some((key, names)) };
        }
        None
    }

    /// What a key press does to the files of a window that lists files (`None`: another key, another window, or a
    /// key that would be refused).
    pub fn file_key(&self, c: &Command) -> Option<FileKey> {
        if !self.files || c.kind != Kind::Press {
            return None;
        }
        match self.key(c.args.first().map_or("", Arg::text)) {
            Key::Send { key, mods } if mods == ["cmd"] => match key.as_str() {
                "delete" => Some(FileKey::Trash),
                "down" | "o" => Some(FileKey::Open),
                _ => None,
            },
            _ => None,
        }
    }

    /// "" when typing may be sent.
    pub fn typing(&self) -> String {
        if self.read_only { "read-only: typing is not available here" } else { "" }.to_string()
    }

    /// A key or combination as the grammar writes it ("Meta+a") -> the Driver's key and modifiers, or a refusal.
    pub fn key(&self, combo: &str) -> Key {
        let parts: Vec<&str> = if combo == "+" { vec!["+"] } else { combo.split('+').collect() };
        let (last, before) = parts.split_last().expect("split gives at least one part");
        let mods: Vec<&'static str> = before.iter().filter_map(|p| modifier(p)).collect();
        if mods.len() != before.len() {
            return Key::Refuse(format!("unknown modifier in {combo}"));
        }
        let mut k = key_name(last);
        if k == "forwarddelete" && !mods.is_empty() {
            k = "delete".to_string();
        }
        if self.read_only {
            return if mods.is_empty() && (NAV.contains(&k.as_str()) || k == "tab" || k == "escape") {
                Key::Send { key: k, mods }
            } else {
                Key::Refuse("read-only: only arrow keys, tab and escape work here".into())
            };
        }
        let only_shift = mods == ["shift"];
        if (!mods.is_empty() && !only_shift) || (only_shift && NAV.contains(&k.as_str())) {
            let mut sorted = mods.clone();
            sorted.sort_by_key(|m| MOD_ORDER.iter().position(|o| o == m));
            let name = sorted.iter().copied().chain([k.as_str()]).collect::<Vec<_>>().join("+");
            if !self.combos.contains(&name) {
                return Key::Refuse(format!("{name} is not available"));
            }
        }
        Key::Send { key: k, mods }
    }
}

/// How much of the per-app limits the window applies: the `limits` member of the settings file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Limits {
    /// a task starts only in an app with a policy of its own, under that policy, and a consequential click waits
    /// for the person's yes
    #[default]
    Standard,
    /// for testing: a task starts in any app, and the app's own limits are off
    Relaxed,
}

impl Limits {
    /// The word the settings file has for it.
    pub fn name(self) -> &'static str {
        match self {
            Limits::Standard => "standard",
            Limits::Relaxed => "relaxed",
        }
    }

    /// From the word of the settings file (upper and lower case are the same).
    pub fn parse(word: &str) -> Option<Limits> {
        [Limits::Standard, Limits::Relaxed].into_iter().find(|limits| limits.name().eq_ignore_ascii_case(word.trim()))
    }
}

/// No policy was written for the app, and the limits are not relaxed: a task is not started there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoEntry;

/// The policy the window gives a task in the app `bundle_id`.
///
/// Standard: the app's own policy, with the question before a consequential click switched on; an app without a
/// policy of its own is refused.
///
/// Relaxed: any app. What makes an app work stays (its key combinations, typing as key presses); what limits it
/// goes: nothing is read-only, no name is blocked, and no click or key waits for a yes. An app without a policy of
/// its own gets the default one. The rules that are not in a [`Policy`] are not touched by this: a password field
/// is still the person's to type into.
pub fn for_task(bundle_id: &str, limits: Limits) -> Result<Policy, NoEntry> {
    match limits {
        Limits::Standard => entry(bundle_id).map(|policy| Policy { confirm: true, ..policy }).ok_or(NoEntry),
        Limits::Relaxed => Ok(Policy { read_only: false, nav_buttons: &[], blocked: &[], confirm: false, ..policy_for(bundle_id) }),
    }
}

/// The policy of an app. Apps without an entry get the default: editing combinations only, no menu bar.
pub fn policy_for(bundle_id: &str) -> Policy {
    entry(bundle_id).unwrap_or_default()
}

/// The policy written for an app (`None`: there is none, and [`policy_for`] gives the default).
pub fn entry(bundle_id: &str) -> Option<Policy> {
    Some(match bundle_id {
        "com.apple.calculator" => Policy { combos: set(&["cmd+c"]), keys_as_text: true, ..Policy::default() },
        "com.apple.TextEdit" => {
            let mut combos = edit_combos();
            combos.extend(set(&["cmd+b", "cmd+i", "cmd+u"]));
            Policy { combos, ..Policy::default() }
        }
        "com.apple.finder" => Policy {
            combos: set(&["cmd+shift+n", "cmd+delete", "cmd+d", "cmd+a", "cmd+c", "cmd+v", "cmd+z", "cmd+down", "cmd+up", "cmd+o", "shift+up", "shift+down"]),
            files: true,
            ..Policy::default()
        },
        "com.apple.systempreferences" => Policy {
            read_only: true,
            nav_buttons: &["关于本机", "后退", "返回", "前进", "back", "forward", "about"],
            blocked: &[
                "apple account", "apple账户", "apple 账户", "sign in", "登录", "icloud", "wallet", "钱包", "privacy", "隐私与安全",
                "password", "登录密码", "users & groups", "用户与群组", "internet accounts", "互联网账户", "game center",
                "wi\u{2011}fi", "wi-fi", "bluetooth", "蓝牙", "network", "网络", "screen time", "屏幕时间",
            ],
            ..Policy::default()
        },
        _ => return None,
    })
}
