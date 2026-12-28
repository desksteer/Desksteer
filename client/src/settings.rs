//! The app's settings: one JSON file. A person may write it by hand; the set-up page writes three of its members,
//! `endpoint`, `model` and `limits`, and leaves every other member as it stands ([`save`]). The file holds no secret: a key
//! is named by the file it is in or by an environment variable, and a key that is entered in the set-up page goes
//! to the system's keychain ([`crate::keys`]), never into this file.
//!
//! ```json
//! {
//!   "endpoint": "http://127.0.0.1:8000/v1",
//!   "model": "the name your endpoint serves",
//!   "api_key_file": "~/.config/desksteer/key",
//!   "speed": "fast",
//!   "shortcut": "control+space",
//!   "voice_language": "en-US",
//!   "voice_start": "after",
//!   "limits": "standard"
//! }
//! ```
//!
//! `endpoint`, `model` and the key are the command line's engine options: what the file leaves out is taken from the
//! same environment variables (`DESKSTEER_ENDPOINT`, `DESKSTEER_MODEL`, `DESKSTEER_API_KEY`). `api_key_env` names
//! another variable instead of a file. `speed` is "deliberate", "balanced" or "fast"; `shortcut` shows and hides the
//! window from anywhere. `voice_language` is the language voice listens for (left out: the system's language).
//! `voice_start` is "after" (also when it is left out: nothing begins before the person has said yes to the words) or
//! "early" ([`crate::voice`], rule 7). With "early" the picture of the window in front and the words go to the endpoint
//! while the words still wait for the yes, and also when the person then drops them.
//! `limits` is "standard" (also when it is left out) or "relaxed", the window's setting for testing
//! ([`crate::policy::Limits`]); the command-line program does not read it.

use std::path::{Path, PathBuf};

use crate::json::Json;
use crate::panel::{words, Speed};
use crate::policy::Limits;

/// The folder of the settings file, under the home folder.
pub const FOLDER: &str = "Library/Application Support/Desksteer";
pub const FILE: &str = "settings.json";
/// The hosted model: where it is served, and the name it is served under.
pub const HOSTED_ENDPOINT: &str = "https://api.desksteer.com/v1";
pub const HOSTED_MODEL: &str = "qwen/qwen4-35b-a3b";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub api_key_file: Option<String>,
    pub api_key_env: Option<String>,
    pub speed: Speed,
    pub shortcut: Shortcut,
    /// the language voice listens for, as a tag like "en-US" (`None`: the system's language)
    pub voice_language: Option<String>,
    /// what can be done while the person is still speaking is done then (`"voice_start": "early"`)
    pub voice_early: bool,
    /// how much of the per-app limits the window applies (left out: all of them)
    pub limits: Limits,
}

/// A key with modifiers, for the shortcut that shows and hides the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
    /// the key's name in lower case: a letter, a digit, "space", "return", "tab", "escape", "f1" to "f12"
    pub key: String,
}

/// The keys a shortcut can name, with the system's virtual key codes (the same on every keyboard layout for the
/// named keys; for letters and digits the place of the key on a US keyboard).
const KEYS: [(&str, u32); 53] = [
    ("a", 0), ("s", 1), ("d", 2), ("f", 3), ("h", 4), ("g", 5), ("z", 6), ("x", 7), ("c", 8), ("v", 9), ("b", 11), ("q", 12), ("w", 13),
    ("e", 14), ("r", 15), ("y", 16), ("t", 17), ("1", 18), ("2", 19), ("3", 20), ("4", 21), ("6", 22), ("5", 23), ("9", 25), ("7", 26),
    ("8", 28), ("0", 29), ("o", 31), ("u", 32), ("i", 34), ("p", 35), ("return", 36), ("l", 37), ("j", 38), ("k", 40), ("n", 45),
    ("m", 46), ("tab", 48), ("space", 49), ("escape", 53), ("f1", 122), ("f2", 120), ("f3", 99), ("f4", 118), ("f5", 96), ("f6", 97),
    ("f7", 98), ("f8", 100), ("f9", 101), ("f10", 109), ("f11", 103), ("f12", 111), ("delete", 51),
];

impl Default for Shortcut {
    /// Control+Space.
    fn default() -> Shortcut {
        Shortcut { control: true, option: false, shift: false, command: false, key: "space".to_string() }
    }
}

impl Shortcut {
    /// "control+space", "ctrl+option+d", "cmd+shift+f5": modifiers and one key, joined by "+", in any case. `None`
    /// for anything else, and for a key without Control, Option or Command (it would take the key away from typing).
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut s = Shortcut { control: false, option: false, shift: false, command: false, key: String::new() };
        for part in text.split('+').map(|p| p.trim().to_lowercase()) {
            match part.as_str() {
                "control" | "ctrl" => s.control = true,
                "option" | "opt" | "alt" => s.option = true,
                "shift" => s.shift = true,
                "command" | "cmd" => s.command = true,
                key if s.key.is_empty() && KEYS.iter().any(|(name, _)| *name == key) => s.key = key.to_string(),
                _ => return None,
            }
        }
        (!s.key.is_empty() && (s.control || s.option || s.command)).then_some(s)
    }

    /// The system's virtual key code of the key.
    pub fn key_code(&self) -> u32 {
        KEYS.iter().find(|(name, _)| *name == self.key).map_or(49, |(_, code)| *code)
    }

    /// The modifiers as the system's hot keys count them (Carbon: cmdKey, shiftKey, optionKey, controlKey).
    pub fn hot_key_modifiers(&self) -> u32 {
        (self.command as u32) << 8 | (self.shift as u32) << 9 | (self.option as u32) << 11 | (self.control as u32) << 12
    }

    /// "Control+Space".
    pub fn label(&self) -> String {
        let mut parts: Vec<String> = [(self.control, "Control"), (self.option, "Option"), (self.shift, "Shift"), (self.command, "Command")]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, name)| name.to_string())
            .collect();
        let mut key = self.key.clone();
        if let Some(first) = key.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        parts.push(key);
        parts.join("+")
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// Where the settings file is (`None`: there is no home folder).
pub fn default_path() -> Option<PathBuf> {
    home().map(|h| h.join(FOLDER).join(FILE))
}

/// The path as a person writes it: with `~` for the home folder.
pub fn shown(path: &Path) -> String {
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// `~/x` with the home folder in place of `~`.
fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// The settings in `text`, or what is wrong with it in a few words.
pub fn parse(text: &str) -> Result<Settings, String> {
    let json = Json::parse(text)?;
    if !matches!(json, Json::Obj(_)) {
        return Err(words::NOT_AN_OBJECT.to_string());
    }
    let text_at = |name: &str| match json.get(name) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(s)) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        Some(_) => Err(words::not_text(name)),
    };
    let speed = match text_at("speed")?.map(|s| s.to_lowercase()).as_deref() {
        None | Some("fast") => Speed::Fast,
        Some("balanced") => Speed::Balanced,
        Some("deliberate") => Speed::Deliberate,
        Some(_) => return Err(words::BAD_SPEED.to_string()),
    };
    let shortcut = match text_at("shortcut")? {
        None => Shortcut::default(),
        Some(s) => Shortcut::parse(&s).ok_or(words::BAD_SHORTCUT)?,
    };
    let voice_language = text_at("voice_language")?;
    // a language tag: letters and digits in parts joined by "-" or "_"
    let tag = |t: &String| (2..=35).contains(&t.len()) && t.split(['-', '_']).all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()));
    if voice_language.as_ref().is_some_and(|t| !tag(t)) {
        return Err(words::BAD_LANGUAGE.to_string());
    }
    let voice_early = match text_at("voice_start")?.as_deref() {
        None | Some("after") => false,
        Some("early") => true,
        Some(_) => return Err(words::BAD_VOICE_START.to_string()),
    };
    let limits = match text_at("limits")? {
        None => Limits::Standard,
        Some(word) => Limits::parse(&word).ok_or(words::BAD_LIMITS)?,
    };
    let settings =
        Settings { endpoint: text_at("endpoint")?, model: text_at("model")?, api_key_file: text_at("api_key_file")?, api_key_env: text_at("api_key_env")?, speed, shortcut, voice_language, voice_early, limits };
    if settings.api_key_file.is_some() && settings.api_key_env.is_some() {
        return Err(words::TWO_KEYS.to_string());
    }
    Ok(settings)
}

/// Read the settings file -> the settings, or a line for the person that says what to do.
pub fn load(path: Option<&Path>) -> Result<Settings, String> {
    let path = path.ok_or(words::NOT_READABLE)?;
    let name = shown(path);
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|why| words::bad_settings(&name, &why)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(words::no_settings(&name)),
        Err(_) => Err(words::bad_settings(&name, words::NOT_READABLE)),
    }
}

/// Where a string of JSON that starts at `at` (its opening quote) ends.
fn string_end(text: &[u8], at: usize) -> Option<usize> {
    let mut i = at + 1;
    loop {
        match text.get(i)? {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
}

/// Where a value of JSON that starts at `at` ends.
fn value_end(text: &[u8], at: usize) -> Option<usize> {
    let mut i = at;
    match text.get(at)? {
        b'"' => string_end(text, at),
        b'{' | b'[' => {
            let mut depth = 0usize;
            loop {
                match text.get(i)? {
                    b'"' => i = string_end(text, i)? - 1,
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
        _ => {
            while text.get(i).is_some_and(|c| !matches!(c, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')) {
                i += 1;
            }
            Some(i)
        }
    }
}

/// The members of the JSON object that `text` is, as they stand in the text: where the first one starts (or, in an
/// object without members, where one would), and for every member its name and the place of its value.
fn members(text: &str) -> Option<(usize, Vec<(String, std::ops::Range<usize>)>)> {
    let bytes = text.as_bytes();
    let skip = |mut i: usize| {
        while bytes.get(i).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        i
    };
    let open = skip(0);
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    let first = skip(open + 1);
    let (mut i, mut found) = (first, Vec::new());
    if bytes.get(i) == Some(&b'}') {
        return Some((open + 1, found));
    }
    loop {
        let name_end = string_end(bytes, i).filter(|_| bytes.get(i) == Some(&b'"'))?;
        let name = Json::parse(&text[i..name_end]).ok()?.as_str()?.to_string();
        i = skip(name_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip(i + 1);
        let end = value_end(bytes, i)?;
        found.push((name, i..end));
        i = skip(end);
        match bytes.get(i)? {
            b',' => i = skip(i + 1),
            b'}' => return Some((first, found)),
            _ => return None,
        }
    }
}

/// `text`, a settings file as a person wrote it, with `endpoint` and `model` set to these two values and nothing
/// else touched ([`with_values`]). `None`: the text is not a JSON object.
pub fn with_model(text: &str, endpoint: &str, model: &str) -> Option<String> {
    with_values(text, &[("endpoint", endpoint), ("model", model)])
}

/// [`with_model`], and `limits` as well, in the way that changes least of what the person wrote. A file that
/// already means these limits keeps its `limits` member as it is, there or not. Otherwise "relaxed" is written,
/// and "standard" is written over a `limits` member that is there: no member is added to say what a file without
/// it says already.
pub fn with_all(text: &str, endpoint: &str, model: &str, limits: Limits) -> Option<String> {
    let has_limits = members(text)?.1.iter().any(|(name, _)| name == "limits");
    let says_so = parse(text).is_ok_and(|settings| settings.limits == limits);
    let mut values = vec![("endpoint", endpoint), ("model", model)];
    if !says_so && (limits == Limits::Relaxed || has_limits) {
        values.push(("limits", limits.name()));
    }
    with_values(text, &values)
}

/// `text`, a settings file as a person wrote it, with the members named in `values` set to these texts and nothing
/// else touched: not another member, not the order, not the spacing. A member that is not there yet is put first,
/// set apart the way the first member is. `None`: the text is not a JSON object.
fn with_values(text: &str, values: &[(&str, &str)]) -> Option<String> {
    let (first, found) = members(text)?;
    // the space between the brace and the first member: what sets members apart in this file
    let lead_from = text[..first].rfind('{').map_or(first, |brace| brace + 1);
    let lead = if found.is_empty() { "" } else { &text[lead_from..first] };
    let mut out = text.to_string();
    let mut fresh = Vec::new();
    // from the back, so that the places further up stay where they are
    let mut places: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (name, value) in values {
        let written = Json::from(*value).dumps(false);
        let at: Vec<_> = found.iter().filter(|(n, _)| n == name).map(|(_, place)| place.clone()).collect();
        if at.is_empty() {
            fresh.push(format!("\"{name}\": {written}"));
        }
        places.extend(at.into_iter().map(|place| (place, written.clone())));
    }
    places.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
    for (place, written) in places {
        out.replace_range(place, &written);
    }
    if !fresh.is_empty() {
        let between = if lead.is_empty() { " " } else { lead };
        let added = if found.is_empty() { fresh.join(", ") } else { fresh.iter().map(|member| format!("{member},{between}")).collect() };
        out.insert_str(first, &added);
    }
    Some(out)
}

/// A settings file as the set-up page writes it when there is none: the two members, and `limits` only when they
/// are relaxed.
fn new_file(endpoint: &str, model: &str, limits: Limits) -> String {
    let relaxed = if limits == Limits::Relaxed { format!(",\n  \"limits\": \"{}\"", limits.name()) } else { String::new() };
    format!("{{\n  \"endpoint\": {},\n  \"model\": {}{relaxed}\n}}\n", Json::from(endpoint).dumps(false), Json::from(model).dumps(false))
}

/// Write `endpoint`, `model` and `limits` to the settings file, for the set-up page ([`with_all`]). The folder and
/// the file are made when they are missing. In a file that is there, every other member stays exactly as the
/// person wrote it. A file that is there and cannot be used is not written to: the `Err` says so, in a sentence
/// for the person.
pub fn save(path: Option<&Path>, endpoint: &str, model: &str, limits: Limits) -> Result<(), String> {
    let path = path.ok_or(words::NO_HOME)?;
    let name = shown(path);
    let (endpoint, model) = (endpoint.trim(), model.trim());
    let text = match std::fs::read_to_string(path) {
        Ok(text) => {
            parse(&text).map_err(|why| words::left_as_it_is(&name, &why))?;
            with_all(&text, endpoint, model, limits).ok_or_else(|| words::left_as_it_is(&name, words::NOT_AN_OBJECT))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => new_file(endpoint, model, limits),
        Err(_) => return Err(words::left_as_it_is(&name, words::NOT_READABLE)),
    };
    // what is about to be written is read once more: it must be a settings file with these values, or the file
    // stays as it is
    let wanted = |value: &str| Some(value.to_string()).filter(|v| !v.is_empty());
    if !parse(&text).is_ok_and(|s| s.endpoint == wanted(endpoint) && s.model == wanted(model) && s.limits == limits) {
        return Err(words::not_written(&name));
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|_| words::not_written(&name))?;
    }
    std::fs::write(path, text).map_err(|_| words::not_written(&name))
}

/// Write `voice_language` to the settings file, for the small window's menu, and touch nothing else in it.
pub fn save_voice_language(path: Option<&Path>, language: &str) -> Result<(), String> {
    save_one(path, "voice_language", language, |settings| Settings { voice_language: Some(language.to_string()), ..settings })
}

/// Write `voice_start` to the settings file, for the small window's menu, and touch nothing else in it.
pub fn save_voice_early(path: Option<&Path>, early: bool) -> Result<(), String> {
    save_one(path, "voice_start", if early { "early" } else { "after" }, |settings| Settings { voice_early: early, ..settings })
}

/// Write one member that is a text to the settings file and touch nothing else in it ([`with_values`]). The folder
/// and the file are made when they are missing: a file with this one member, which names no model yet. A file that is
/// there and cannot be used is not written to. `with`: the settings with the new value.
fn save_one(path: Option<&Path>, member: &str, value: &str, with: impl Fn(Settings) -> Settings) -> Result<(), String> {
    let path = path.ok_or(words::NO_HOME)?;
    let name = shown(path);
    let (text, before) = match std::fs::read_to_string(path) {
        Ok(text) => {
            let before = parse(&text).map_err(|why| words::left_as_it_is(&name, &why))?;
            (with_values(&text, &[(member, value)]).ok_or_else(|| words::left_as_it_is(&name, words::NOT_AN_OBJECT))?, before)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (format!("{{\n  \"{member}\": {}\n}}\n", Json::from(value).dumps(false)), parse("{}")?),
        Err(_) => return Err(words::left_as_it_is(&name, words::NOT_READABLE)),
    };
    // what is about to be written is read once more: the settings as they were, with this value, or nothing
    if parse(&text) != Ok(with(before)) {
        return Err(words::not_written(&name));
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|_| words::not_written(&name))?;
    }
    std::fs::write(path, text).map_err(|_| words::not_written(&name))
}

impl Settings {
    /// The key the settings name (`None`: they name none). It is read when a task starts and kept nowhere.
    pub fn api_key(&self) -> Result<Option<String>, &'static str> {
        if let Some(file) = &self.api_key_file {
            let key = std::fs::read_to_string(expand(file)).map_err(|_| words::NO_KEY_FILE)?;
            return Ok(Some(key.trim().to_string()));
        }
        match &self.api_key_env {
            Some(name) => std::env::var(name).map(Some).map_err(|_| words::NO_KEY_VARIABLE),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settings_file() {
        let s = parse(r#"{"endpoint": " http://127.0.0.1:8000/v1 ", "model": "m", "api_key_env": "A_KEY", "speed": "Balanced", "shortcut": "ctrl+option+D"}"#).unwrap();
        assert_eq!((s.endpoint.as_deref(), s.model.as_deref(), s.api_key_env.as_deref(), s.api_key_file.as_deref()), (Some("http://127.0.0.1:8000/v1"), Some("m"), Some("A_KEY"), None));
        assert_eq!((s.speed, s.shortcut.label().as_str(), s.shortcut.key_code()), (Speed::Balanced, "Control+Option+D", 2));
        // everything can be left out: the engine's own defaults and the environment apply
        let s = parse("{}").unwrap();
        assert_eq!((s.endpoint, s.model, s.speed, s.shortcut), (None, None, Speed::Fast, Shortcut::default()));
        assert_eq!(parse(r#"{"model": "", "speed": null}"#).unwrap().model, None);
        // what is wrong is said in the person's terms
        assert_eq!(parse("[]").unwrap_err(), words::NOT_AN_OBJECT);
        assert_eq!(parse(r#"{"model": 3}"#).unwrap_err(), "\"model\" is not a text");
        assert_eq!(parse(r#"{"speed": "slow"}"#).unwrap_err(), words::BAD_SPEED);
        assert_eq!(parse(r#"{"shortcut": "space"}"#).unwrap_err(), words::BAD_SHORTCUT);
        // the language voice listens for: a tag, or left out for the system's own
        assert_eq!(s.voice_language, None);
        for good in ["en-US", "de", "zh_Hans_CN", "es-419"] {
            assert_eq!(parse(&format!(r#"{{"voice_language": "{good}"}}"#)).unwrap().voice_language.as_deref(), Some(good));
        }
        for bad in ["e", "en US", "en--US", "-en", "en/US"] {
            assert_eq!(parse(&format!(r#"{{"voice_language": "{bad}"}}"#)).unwrap_err(), words::BAD_LANGUAGE, "{bad}");
        }
        assert_eq!(parse(r#"{"api_key_file": "a", "api_key_env": "B"}"#).unwrap_err(), words::TWO_KEYS);
        assert!(parse("{").is_err());
        // the limits: standard unless the file says "relaxed" in so many words
        assert_eq!(s.limits, Limits::Standard);
        for (written, limits) in [("standard", Limits::Standard), ("relaxed", Limits::Relaxed), (" Relaxed ", Limits::Relaxed), ("", Limits::Standard)] {
            assert_eq!(parse(&format!(r#"{{"limits": "{written}"}}"#)).unwrap().limits, limits, "{written:?}");
        }
        assert_eq!(parse(r#"{"limits": null}"#).unwrap().limits, Limits::Standard);
        for bad in ["off", "none", "relaxed!", "no limits"] {
            assert_eq!(parse(&format!(r#"{{"limits": "{bad}"}}"#)).unwrap_err(), words::BAD_LIMITS, "{bad}");
        }
        assert_eq!(parse(r#"{"limits": true}"#).unwrap_err(), "\"limits\" is not a text");
    }

    #[test]
    fn shortcuts() {
        let d = Shortcut::default();
        assert_eq!((d.label().as_str(), d.key_code(), d.hot_key_modifiers()), ("Control+Space", 49, 0x1000));
        let s = Shortcut::parse("Cmd + Shift + F5").unwrap();
        assert_eq!((s.label().as_str(), s.key_code(), s.hot_key_modifiers()), ("Shift+Command+F5", 96, 0x100 | 0x200));
        assert_eq!(Shortcut::parse("alt+return").unwrap().hot_key_modifiers(), 0x800);
        for bad in ["", "space", "shift+a", "ctrl", "ctrl+a+b", "ctrl+nothing", "ctrl++a", "hyper+a"] {
            assert_eq!(Shortcut::parse(bad), None, "{bad}");
        }
        // every key has its own code
        let mut codes: Vec<u32> = KEYS.iter().map(|(_, code)| *code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), KEYS.len());
    }

    #[test]
    fn the_file_and_the_key() {
        let dir = std::env::temp_dir().join(format!("desksteer-test-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, key) = (dir.join("settings.json"), dir.join("key"));
        assert!(load(Some(&file)).unwrap_err().starts_with("No model is set yet. Fill in \u{201c}Model\u{201d} on the set-up page and press Save, or write "), "a file that is not there");
        assert_eq!(load(None).unwrap_err(), words::NOT_READABLE);
        std::fs::write(&file, "{\"speed\": 1}").unwrap();
        assert!(load(Some(&file)).unwrap_err().ends_with("cannot be used: \"speed\" is not a text"));
        std::fs::write(&key, "  invented-key\n").unwrap();
        std::fs::write(&file, Json::obj([("model", Json::from("m")), ("api_key_file", Json::from(key.to_str().unwrap()))]).dumps(false)).unwrap();
        let s = load(Some(&file)).unwrap();
        assert_eq!(s.api_key(), Ok(Some("invented-key".to_string())));
        std::fs::remove_file(&key).unwrap();
        assert_eq!(s.api_key(), Err(words::NO_KEY_FILE));
        assert_eq!(parse(r#"{"api_key_env": "DESKSTEER_TEST_NO_SUCH_VARIABLE"}"#).unwrap().api_key(), Err(words::NO_KEY_VARIABLE));
        assert_eq!(parse("{}").unwrap().api_key(), Ok(None));
        let _ = std::fs::remove_dir_all(&dir);
        // the path is shown with ~ for the home folder
        if let Some(path) = default_path() {
            assert_eq!(shown(&path), format!("~/{FOLDER}/{FILE}"));
        }
    }

    /// The two members the set-up page sets, in a file as a person wrote it: nothing else changes.
    #[test]
    fn two_members_are_set_and_nothing_else_is_touched() {
        let (e, m) = ("https://models.example.test/v1", "new");
        // other members, their order and their spacing stay; a member further in that has one of the two names is not one of them
        let own = "{\n    \"speed\": \"balanced\",\n    \"endpoint\" : \"http://127.0.0.1:1/v1\",\n    \"shortcut\":\"option+space\",\n    \"extra\": {\"model\": \"not this one\", \"list\": [\"}\", \"\\\"model\\\": \\\"nor this\\\"\"]},\n    \"model\": \"old\"\n}\n";
        let written = with_model(own, e, "a \"new\" model").unwrap();
        assert_eq!(written, own.replace("http://127.0.0.1:1/v1", e).replace("\"model\": \"old\"", "\"model\": \"a \\\"new\\\" model\""));
        assert_eq!(parse(&written).map(|s| (s.endpoint, s.model, s.speed)), Ok((Some(e.to_string()), Some("a \"new\" model".to_string()), Speed::Balanced)));
        // a member that is not there yet is put first, set apart the way the file sets its members apart
        assert_eq!(with_model("{\n  \"speed\": \"fast\"\n}\n", e, m).unwrap(), format!("{{\n  \"endpoint\": \"{e}\",\n  \"model\": \"{m}\",\n  \"speed\": \"fast\"\n}}\n"));
        assert_eq!(with_model(r#"{"speed": "fast", "model": "old"}"#, e, m).unwrap(), format!(r#"{{"endpoint": "{e}", "speed": "fast", "model": "{m}"}}"#));
        assert_eq!(with_model("{}", e, m).unwrap(), format!(r#"{{"endpoint": "{e}", "model": "{m}"}}"#));
        assert_eq!(with_model(" { } ", e, m).unwrap(), format!(r#" {{"endpoint": "{e}", "model": "{m}" }} "#));
        // a value of another kind is replaced whole
        assert_eq!(with_model(r#"{"model": null, "endpoint": {"a": [1, 2]}}"#, e, m).unwrap(), format!(r#"{{"model": "{m}", "endpoint": "{e}"}}"#));
        // what is not a JSON object is not written into
        for bad in ["", "[]", "\"model\"", "{", "{\"model\": \"m\"", "{\"model\" \"m\"}", "{model: \"m\"}", "{\"model\": \"m\",}", "{\"model\": \"m\" \"x\": 1}"] {
            assert_eq!(with_model(bad, e, m), None, "{bad:?}");
        }
    }

    /// The third member the set-up page sets: written when the limits are relaxed, and never added to say
    /// "standard", which a file without it says already.
    #[test]
    fn the_limits_are_set_with_the_least_change() {
        let (e, m) = ("https://models.example.test/v1", "m");
        let plain = format!("{{\n  \"endpoint\": \"{e}\",\n  \"model\": \"{m}\",\n  \"speed\": \"fast\"\n}}\n");
        // no member, standard: the file is as it was
        assert_eq!(with_all(&plain, e, m, Limits::Standard).unwrap(), plain);
        // no member, relaxed: one member more, and nothing else
        let relaxed = with_all(&plain, e, m, Limits::Relaxed).unwrap();
        assert_eq!(relaxed, plain.replacen("{\n  ", "{\n  \"limits\": \"relaxed\",\n  ", 1));
        assert_eq!(parse(&relaxed).map(|s| (s.limits, s.speed, s.model)), Ok((Limits::Relaxed, Speed::Fast, Some(m.to_string()))));
        // saved again as it is: nothing changes
        assert_eq!(with_all(&relaxed, e, m, Limits::Relaxed).unwrap(), relaxed);
        // switched off again: the member stays where it is and says "standard"
        assert_eq!(with_all(&relaxed, e, m, Limits::Standard).unwrap(), relaxed.replace("\"relaxed\"", "\"standard\""));
        // a member the person wrote, in their own spelling, is left alone while it means the same
        let own = format!("{{\"model\": \"{m}\", \"limits\" :  \"Standard\", \"endpoint\": \"{e}\"}}");
        assert_eq!(with_all(&own, e, m, Limits::Standard).unwrap(), own);
        assert_eq!(with_all(&own, e, m, Limits::Relaxed).unwrap(), own.replace("\"Standard\"", "\"relaxed\""));
        let null = format!("{{\"limits\": null, \"model\": \"{m}\", \"endpoint\": \"{e}\"}}");
        assert_eq!(with_all(&null, e, m, Limits::Standard).unwrap(), null);
        assert_eq!(with_all(&null, e, m, Limits::Relaxed).unwrap(), null.replace("null", "\"relaxed\""));
        // an empty file of settings
        assert_eq!(with_all("{}", e, m, Limits::Relaxed).unwrap(), format!(r#"{{"endpoint": "{e}", "model": "{m}", "limits": "relaxed"}}"#));
        assert_eq!(with_all("[]", e, m, Limits::Relaxed), None);
    }

    /// Saving from the set-up page: the file and its folder are made when they are missing, a file that is there
    /// keeps everything else, and a file that cannot be used is left as it is.
    #[test]
    fn saving_the_two_members() {
        let dir = std::env::temp_dir().join(format!("desksteer-test-settings-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("a folder").join("settings.json");
        let name = shown(&file);
        assert_eq!(save(None, "http://127.0.0.1:8000/v1", "m", Limits::Standard), Err(words::NO_HOME.to_string()));
        // neither the folder nor the file is there
        assert_eq!(save(Some(&file), " http://127.0.0.1:8000/v1 ", " m\n", Limits::Standard), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"endpoint\": \"http://127.0.0.1:8000/v1\",\n  \"model\": \"m\"\n}\n");
        // the limits: relaxed is written, and standard afterwards is written over it
        assert_eq!(save(Some(&file), "http://127.0.0.1:8000/v1", "m", Limits::Relaxed), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"limits\": \"relaxed\",\n  \"endpoint\": \"http://127.0.0.1:8000/v1\",\n  \"model\": \"m\"\n}\n");
        assert_eq!(load(Some(&file)).unwrap().limits, Limits::Relaxed);
        assert_eq!(save(Some(&file), "http://127.0.0.1:8000/v1", "m", Limits::Standard), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"limits\": \"standard\",\n  \"endpoint\": \"http://127.0.0.1:8000/v1\",\n  \"model\": \"m\"\n}\n");
        // no file, and relaxed from the start
        std::fs::remove_file(&file).unwrap();
        assert_eq!(save(Some(&file), "http://127.0.0.1:8000/v1", "m", Limits::Relaxed), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"endpoint\": \"http://127.0.0.1:8000/v1\",\n  \"model\": \"m\",\n  \"limits\": \"relaxed\"\n}\n");
        // a file with more in it: the rest stays, to the letter
        let own = "{\"shortcut\": \"option+space\",\n \"model\": \"m\", \"api_key_env\":   \"INVENTED_KEY\", \"endpoint\": \"http://127.0.0.1:8000/v1\"}";
        std::fs::write(&file, own).unwrap();
        assert_eq!(save(Some(&file), "https://models.example.test/v1", "another", Limits::Standard), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), own.replace("\"m\"", "\"another\"").replace("http://127.0.0.1:8000/v1", "https://models.example.test/v1"));
        let read = load(Some(&file)).unwrap();
        assert_eq!((read.model.as_deref(), read.api_key_env.as_deref(), read.shortcut.label().as_str()), (Some("another"), Some("INVENTED_KEY"), "Option+Space"));
        // a file that cannot be used is not written to, and the sentence says why and what to do
        for (unusable, why) in
            [("{\"model\": \"m\", \"speed\": \"warp\"}", words::BAD_SPEED), ("[]", words::NOT_AN_OBJECT), ("{\"model\": 3}", "\"model\" is not a text"), ("{\"limits\": \"off\"}", words::BAD_LIMITS)]
        {
            std::fs::write(&file, unusable).unwrap();
            let said = save(Some(&file), "http://127.0.0.1:8000/v1", "m", Limits::Relaxed).unwrap_err();
            assert_eq!(said, format!("{name} was left as it is: {why}. Correct or remove the file, then press Save again."));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), unusable);
        }
        for not_json in ["", "{\"model\": \"m\"", "{\"model\": \"m\"} and more"] {
            std::fs::write(&file, not_json).unwrap();
            let said = save(Some(&file), "http://127.0.0.1:8000/v1", "m", Limits::Standard).unwrap_err();
            assert!(said.starts_with(&format!("{name} was left as it is: ")) && said.ends_with(". Correct or remove the file, then press Save again."), "{not_json:?}: {said}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), not_json);
        }
        // what is there cannot be read as a file at all: a folder of that name
        let folder = dir.join("settings.json");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(save(Some(&folder), "http://127.0.0.1:8000/v1", "m", Limits::Standard), Err(format!("{} was left as it is: {}. Correct or remove the file, then press Save again.", shown(&folder), words::NOT_READABLE)));
        assert!(folder.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The language voice listens for, as the menu writes it: this one member, and nothing else in the file changes.
    #[test]
    fn when_voice_begins() {
        assert!(!parse("{}").unwrap().voice_early && !parse(r#"{"voice_start": "after"}"#).unwrap().voice_early);
        assert!(parse(r#"{"voice_start": "early"}"#).unwrap().voice_early);
        assert_eq!(parse(r#"{"voice_start": "now"}"#).unwrap_err(), words::BAD_VOICE_START);
        // the menu writes this member and leaves the others alone
        let folder = std::env::temp_dir().join(format!("desksteer-voice-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE);
        std::fs::write(&file, r#"{"model": "m", "voice_language": "zh-CN"}"#).unwrap();
        let before = load(Some(&file)).unwrap();
        for early in [true, false] {
            assert_eq!(save_voice_early(Some(&file), early), Ok(()));
            assert_eq!(load(Some(&file)).unwrap(), Settings { voice_early: early, ..before.clone() });
        }
        std::fs::write(&file, "[]").unwrap();
        assert!(save_voice_early(Some(&file), true).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn saving_the_voice_language() {
        let dir = std::env::temp_dir().join(format!("desksteer-test-settings-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("a folder").join("settings.json");
        assert_eq!(save_voice_language(None, "zh-CN"), Err(words::NO_HOME.to_string()));
        // no file yet: one with this member; it names no model, which the window says as before
        assert_eq!(save_voice_language(Some(&file), "zh-CN"), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"voice_language\": \"zh-CN\"\n}\n");
        assert_eq!(load(Some(&file)).unwrap(), Settings { voice_language: Some("zh-CN".into()), ..parse("{}").unwrap() });
        // the member is there: its value changes, in place
        assert_eq!(save_voice_language(Some(&file), "en-US"), Ok(()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n  \"voice_language\": \"en-US\"\n}\n");
        // a file a person wrote, without the member: it is added, and every other character stays
        let written = "{ \"endpoint\": \"http://127.0.0.1:8000/v1\",   \"model\": \"m\", \"limits\": \"relaxed\", \"speed\": \"fast\",\n \"api_key_file\": \"~/k\" }\n";
        std::fs::write(&file, written).unwrap();
        let before = parse(written).unwrap();
        assert_eq!(save_voice_language(Some(&file), "zh-CN"), Ok(()));
        let after = std::fs::read_to_string(&file).unwrap();
        assert_eq!(after, written.replacen("{ ", "{ \"voice_language\": \"zh-CN\", ", 1));
        assert_eq!(parse(&after).unwrap(), Settings { voice_language: Some("zh-CN".into()), ..before });
        // a file that cannot be used is left as it is, and so is one that would not hold the language afterwards
        for unusable in ["[]", "{\"model\": 3}", "", "{\"voice_language\": \"en-US\", \"voice_language\": 4}"] {
            std::fs::write(&file, unusable).unwrap();
            assert!(save_voice_language(Some(&file), "zh-CN").is_err(), "{unusable:?}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), unusable);
        }
        std::fs::write(&file, "{}").unwrap();
        assert!(save_voice_language(Some(&file), "not a tag!").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
