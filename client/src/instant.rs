//! Requests that need no model: a short list of phrases that say exactly one command.
//!
//! "scroll down" is the command `scroll 500 500 0 600` whatever the window shows, so asking a model for it only costs
//! time. [`line`] turns such a request into one command line of the model's own language ([`crate::grammar`]); the
//! loop then treats the line as it treats a line the model wrote (the policy, the steps that are the user's, a hold,
//! stop), sends no request and ends the task after it. Anything this module does not know for certain goes to the
//! model as before: it returns `None`, it never guesses.
//!
//! What is understood, in English and in Chinese:
//!
//! ```text
//! scroll down | scroll up            also "a little", "a lot", "page down", "page up"
//! 向下滚动 | 向上滚动                   also 往下滚, 往上滚, 下一页, 上一页, 一点, 很多
//! press KEY                          a key or a combination the window's policy sends: press cmd+a, press escape; 按 cmd+a
//! type "text"                        only with the text in quotes: type "hello"; 输入 "你好"
//! ```
//!
//! A leading "please" or 请 and the punctuation at the end do not count. "press send" is not a key: it goes to the
//! model, which may find the button.

use crate::grammar::{self, Arg, Kind, Parsed};
use crate::policy::{Key, Policy};

/// Pixels of one scroll: the plain one, "a little" and "a lot".
pub const STEP: i64 = 600;
pub const SMALL: i64 = 200;
pub const LARGE: i64 = 1200;

const DOWN: [&str; 9] = ["scroll down", "page down", "scroll further down", "向下滚动", "往下滚动", "往下滚", "向下滚", "下一页", "向下翻页"];
const UP: [&str; 9] = ["scroll up", "page up", "scroll back up", "向上滚动", "往上滚动", "往上滚", "向上滚", "上一页", "向上翻页"];
const LITTLE: [&str; 6] = ["a little", "a bit", "slightly", "一点点", "一点", "一些"];
const LOT: [&str; 4] = ["a lot", "much", "很多", "多一点"];
const PRESS: [&str; 3] = ["press ", "按下", "按"];
const MODIFIERS: [&str; 8] = ["cmd", "command", "meta", "ctrl", "control", "alt", "option", "shift"];
const TYPE: [&str; 3] = ["type ", "输入", "键入"];
const POLITE: [&str; 4] = ["please ", "请你", "请", "麻烦"];
const END: [char; 10] = ['.', '!', '?', ',', '。', '！', '？', '，', ' ', '\u{3000}'];
const QUOTES: [(char, char); 4] = [('"', '"'), ('\u{201c}', '\u{201d}'), ('\u{300c}', '\u{300d}'), ('\'', '\'')];

/// `s` after one of `starts` (upper and lower case are the same), when it begins with one.
pub(crate) fn after<'a>(s: &'a str, starts: &[&str]) -> Option<&'a str> {
    starts.iter().find_map(|p| s.get(..p.len()).filter(|head| head.eq_ignore_ascii_case(p)).map(|_| &s[p.len()..]))
}

/// The request without the polite start and the punctuation at its end.
pub(crate) fn core(request: &str) -> &str {
    let mut s = request.trim();
    while let Some(rest) = after(s, &POLITE) {
        s = rest.trim_start();
    }
    s.trim_end_matches(END)
}

/// `s` without one of `words` at its end (and the space or 的 before it), when it ends with one.
fn without<'a>(s: &'a str, words: &[&str]) -> Option<&'a str> {
    words.iter().find_map(|w| s.strip_suffix(w)).map(|rest| rest.trim_end().trim_end_matches('的').trim_end())
}

pub(crate) fn scroll(s: &str) -> Option<String> {
    let s = s.to_lowercase();
    let (s, by) = match (without(&s, &LITTLE), without(&s, &LOT)) {
        (Some(rest), _) => (rest, SMALL),
        (_, Some(rest)) => (rest, LARGE),
        _ => (s.as_str(), STEP),
    };
    let dy = if DOWN.contains(&s) {
        by
    } else if UP.contains(&s) {
        -by
    } else {
        return None;
    };
    Some(format!("scroll 500 500 0 {dy}"))
}

/// A key or a combination that the policy of the window sends. Every part has to be a key the command language
/// names or one letter or digit, and the last one a key: "press send" is a button, and goes to the model.
fn press(s: &str, policy: &Policy) -> Option<String> {
    let key = after(s, &PRESS)?.trim().to_lowercase();
    let parts: Vec<&str> = key.split('+').collect();
    let named = |part: &&str| grammar::is_key(part) || (part.len() == 1 && part.chars().all(|c| c.is_ascii_alphanumeric()));
    if !parts.iter().all(named) || MODIFIERS.contains(parts.last()?) {
        return None;
    }
    let made = format!("press {key}");
    // asked with the name the grammar gives the combination, which is the one the policy knows
    match grammar::parse(&made) {
        Some(Parsed::Command(c)) if c.kind == Kind::Press => match c.args.first() {
            Some(Arg::Text(combo)) if matches!(policy.key(combo), Key::Send { .. }) => Some(made),
            _ => None,
        },
        _ => None,
    }
}

/// A text in quotes, as it was written. Without quotes "type a letter to Ann" would be typed instead of done.
fn typed(s: &str) -> Option<String> {
    let rest = after(s, &TYPE)?.trim();
    let text = QUOTES.iter().find_map(|(open, close)| rest.strip_prefix(*open)?.strip_suffix(*close))?;
    // only a text the command language writes in one pair of quotes, on one line
    (!text.is_empty() && !text.contains(['"', '\\', '\n', '\r'])).then(|| format!("type \"{text}\""))
}

/// The command line that `request` says in a window with this policy, or `None` when it is not one of the phrases
/// above.
///
/// The line is one the grammar reads as a scroll, a key or a text. Whether it is sent is still decided where every
/// line is decided: by the policy, and by the steps that are the user's.
pub fn line(request: &str, policy: &Policy) -> Option<String> {
    let s = core(request);
    let made = scroll(s).or_else(|| press(s, policy)).or_else(|| typed(s))?;
    // nothing leaves this module that the grammar does not read as the one command it was meant to be
    match grammar::parse(&made) {
        Some(Parsed::Command(c)) if matches!(c.kind, Kind::Scroll | Kind::Press | Kind::Type) => Some(made),
        _ => None,
    }
}
