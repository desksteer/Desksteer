//! Acting while the person is still speaking: which words are a whole first step that can be taken back.
//!
//! "scroll down and then click Reports" has a first step that is complete long before the sentence is. [`first`] finds
//! such a step in the words heard so far, and only two kinds of it:
//!
//! ```text
//! scroll down | scroll up      with everything [`crate::instant`] understands about them
//! switch to Mail               also 切换到 Mail: an app that has a window open, which then comes to the front
//! ```
//!
//! Both change what is seen and nothing else, and saying the opposite takes them back. A click, a key and a text are
//! never taken from here: they wait until the person has finished and said yes, as before.
//!
//! What was heard may still change. A step counts as said when a word that joins sentences stands behind it and
//! something follows ("scroll down and then cl..."), or when it is all that was said and the person has paused
//! (`paused`). Words that are not exactly one of the steps above are no step: nothing is guessed here.

use crate::instant;

/// A step that is taken while the person is still speaking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// the command line of the scroll
    Scroll(String),
    /// the name of the app whose window comes to the front, as it was said
    Switch(String),
}

/// A step, and the words that said it, as [`squeeze`] writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub step: Step,
    pub words: String,
}

/// Longer ones first: the first that fits is taken.
const JOINS: [&str; 5] = [" and after that ", " and then ", " after that ", " then ", " and "];
const JOINS_ZH: [&str; 7] = ["然后再", "然后", "接着", "之后再", "之后", "并且", "再"];
const SWITCH: [&str; 6] = ["switch over to ", "switch to ", "切换到", "切换至", "切到", "换到"];
/// Characters of an app's name.
const NAME_MAX: usize = 40;

/// Letters and digits in lower case, and nothing else: a recogniser changes capitals, commas and spaces while it
/// listens, and the words are still the same words.
pub fn squeeze(said: &str) -> String {
    said.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What follows `words` (squeezed) at the start of `said`, without a word that joins the two ("and then"). `None`: `said` does not begin with them (any more).
pub fn rest_after<'a>(said: &'a str, words: &str) -> Option<&'a str> {
    after(said, words).map(|rest| if words.is_empty() { rest } else { unjoined(rest) })
}

/// The words up to the end of a step `found` at the start of what follows `done`, squeezed: with the words that join.
pub fn up_to(said: &str, done: &str, found: &Found) -> Option<String> {
    let rest = after(rest_after(said, done)?, &found.words)?;
    Some(squeeze(&said[..said.len() - rest.len()]))
}

fn after<'a>(said: &'a str, words: &str) -> Option<&'a str> {
    let mut wanted = words.chars();
    let mut at = 0;
    let mut last = ' ';
    let mut left = wanted.clone().count();
    for (i, c) in said.char_indices() {
        if left == 0 {
            break;
        }
        at = i + c.len_utf8();
        if c.is_alphanumeric() {
            last = c;
            for low in c.to_lowercase() {
                if wanted.next() != Some(low) {
                    return None;
                }
                left -= 1;
            }
        }
    }
    let rest = &said[at..];
    // "then" has become "thence": the words are other words now
    let goes_on = last.is_ascii_alphanumeric() && rest.starts_with(|c: char| c.is_ascii_alphanumeric());
    (left == 0 && !goes_on).then_some(rest)
}

/// `rest` without the words at its start that only join it to what came before.
fn unjoined(rest: &str) -> &str {
    let bare = |s: &'_ str| s.len() - s.trim_start_matches(|c: char| c.is_whitespace() || ",.;:!?，。、；：！？".contains(c)).len();
    let mut rest = &rest[bare(rest)..];
    loop {
        let english = JOINS.iter().map(|j| j.trim()).find(|j| instant::after(rest, &[j]).is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphanumeric())));
        let Some(join) = english.or_else(|| JOINS_ZH.into_iter().find(|j| rest.starts_with(j))) else { return rest };
        rest = &rest[join.len()..];
        rest = &rest[bare(rest)..];
    }
}

/// `words` as one whole step.
fn step(words: &str) -> Option<Step> {
    let s = instant::core(words);
    if let Some(line) = instant::scroll(s) {
        return Some(Step::Scroll(line));
    }
    let name = instant::after(s, &SWITCH)?.trim();
    let name = name.strip_suffix(" app").or_else(|| name.strip_suffix("应用")).unwrap_or(name).trim_end();
    (!name.is_empty() && name.chars().count() <= NAME_MAX).then(|| Step::Switch(name.to_string()))
}

/// Where the first word that joins sentences begins and ends.
fn join(said: &str) -> Option<(usize, usize)> {
    let lower = said.to_ascii_lowercase(); // the same length, byte for byte
    let of = |joins: &[&str]| joins.iter().filter_map(|j| lower.find(j).map(|i| (i, i + j.len()))).min_by_key(|(from, to)| (*from, usize::MAX - to));
    [of(&JOINS), of(&JOINS_ZH)].into_iter().flatten().min_by_key(|(from, _)| *from)
}

/// The step that `said` begins with. `paused`: the person has stopped for a moment, so that words without anything
/// behind them may be a whole step.
pub fn first(said: &str, paused: bool) -> Option<Found> {
    let found = |step, words: &str| Found { step, words: squeeze(words) };
    if let Some((from, to)) = join(said) {
        if said[to..].contains(char::is_alphanumeric) {
            return step(&said[..from]).map(|s| found(s, &said[..from]));
        }
    }
    if !paused {
        return None;
    }
    step(said).map(|s| found(s, said))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scroll(dy: i64) -> Step {
        Step::Scroll(format!("scroll 500 500 0 {dy}"))
    }

    #[test]
    fn a_first_step_is_whole_when_something_follows() {
        for (said, wanted, rest) in [
            ("scroll down and then click Reports", scroll(600), "click Reports"),
            ("Please scroll up a little, then open it", scroll(-200), "open it"),
            ("scroll down and f", scroll(600), "f"),
            ("向下滚动，然后点保存", scroll(600), "点保存"),
            ("往下滚一点再点保存", scroll(200), "点保存"),
            ("Switch to Text Edit and then type hello", Step::Switch("Text Edit".into()), "type hello"),
            ("切换到 Safari 然后刷新", Step::Switch("Safari".into()), "刷新"),
        ] {
            let found = first(said, false).unwrap_or_else(|| panic!("{said:?}"));
            assert_eq!(found.step, wanted, "{said:?}");
            assert_eq!(rest_after(said, &found.words), Some(rest), "{said:?}");
        }
    }

    #[test]
    fn nothing_else_is_a_step() {
        for said in [
            "scroll down", // nothing follows yet
            "scroll down and",
            "scroll down and then ",
            "scroll down to the end and click Save",
            "don't scroll down and click Save",
            "click Save and then scroll down",
            "press cmd+a and then press delete",
            "type \"hello\" and then press enter",
            "delete the file and then close the window",
            "open Mail and write to Ann",
            "switch to and then",
            "删除文件然后关闭窗口",
            "",
        ] {
            assert_eq!(first(said, false), None, "{said:?}");
        }
        for said in ["press enter", "click Save", "close the window", "delete", "scroll", "switch to", "scroll down and"] {
            assert_eq!(first(said, true), None, "{said:?}, after a pause");
        }
    }

    #[test]
    fn a_pause_makes_a_whole_utterance_a_step() {
        assert_eq!(first("Scroll down.", true), Some(Found { step: scroll(600), words: "scrolldown".into() }));
        assert_eq!(first("切换到 Notes 应用", true).unwrap().step, Step::Switch("Notes".into()));
    }

    #[test]
    fn one_step_after_another() {
        let said = "Switch to Notes, then scroll down and then click Save";
        let one = first(said, false).unwrap();
        let done = up_to(said, "", &one).unwrap();
        assert_eq!((done.as_str(), rest_after(said, &done)), ("switchtonotes", Some("scroll down and then click Save")));
        let two = first(rest_after(said, &done).unwrap(), false).unwrap();
        let done = up_to(said, &done, &two).unwrap();
        assert_eq!((done.as_str(), rest_after(said, &done)), ("switchtonotesthenscrolldown", Some("click Save")));
    }

    #[test]
    fn the_same_words_written_in_another_way() {
        assert_eq!(rest_after("Scroll down, and then: click Save", "scrolldown"), Some("click Save"));
        assert_eq!(rest_after("scroll down and", "scrolldown"), Some(""));
        assert_eq!(rest_after("scroll down Andrew's list", "scrolldown"), Some("Andrew's list"));
        assert_eq!(rest_after("scroll down", "scrolldown"), Some(""));
        assert_eq!(rest_after("scroll downwards", "scrolldown"), None);
        assert_eq!(rest_after("scroll town and then", "scrolldown"), None);
        assert_eq!(rest_after("scroll", "scrolldown"), None);
        assert_eq!(rest_after("click Save", ""), Some("click Save"));
        // an opening quote belongs to what follows
        assert_eq!(rest_after("scroll down and \"x\"", "scrolldown"), Some("\"x\""));
    }
}
