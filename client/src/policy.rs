//! What the client refuses to send, whatever the model writes.
//!
//! The limits live here, in code, and are checked before a command reaches the desktop:
//!
//!   * every action carries the task window's process id and window id, so it cannot land in another app;
//!   * menu bar items and the window's close, minimise and full-screen buttons are never clickable;
//!   * key combinations come from a short list per app; anything else is refused;
//!   * a read-only policy (System Settings) allows navigation rows and a few named buttons only, and no typing.
//!
//! A refused command is logged and reported back to the model as feedback; it is never sent.
//!
//! Port of `prototype/desksteer/policy.py`: the same rules per app and the same refusal texts.

use std::collections::BTreeSet;

use crate::driver::{kind_of, Win, WINDOW_BUTTONS};
use crate::json::Json;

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
}

impl Default for Policy {
    fn default() -> Policy {
        Policy { combos: edit_combos(), read_only: false, nav_buttons: &[], blocked: &[], keys_as_text: false }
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

/// The policy of an app. Apps without an entry get the default: editing combinations only, no menu bar.
pub fn policy_for(bundle_id: &str) -> Policy {
    match bundle_id {
        "com.apple.calculator" => Policy { combos: set(&["cmd+c"]), keys_as_text: true, ..Policy::default() },
        "com.apple.TextEdit" => {
            let mut combos = edit_combos();
            combos.extend(set(&["cmd+b", "cmd+i", "cmd+u"]));
            Policy { combos, ..Policy::default() }
        }
        "com.apple.finder" => Policy {
            combos: set(&["cmd+shift+n", "cmd+delete", "cmd+d", "cmd+a", "cmd+c", "cmd+v", "cmd+z", "cmd+down", "cmd+up", "cmd+o", "shift+up", "shift+down"]),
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
        _ => Policy::default(),
    }
}
