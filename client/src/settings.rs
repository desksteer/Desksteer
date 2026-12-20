//! The app's settings: one JSON file that the person writes. The app reads it and never writes it, and it holds no
//! secret: a key is named by the file it is in or by an environment variable.
//!
//! ```json
//! {
//!   "endpoint": "http://127.0.0.1:8000/v1",
//!   "model": "the name your endpoint serves",
//!   "api_key_file": "~/.config/desksteer/key",
//!   "speed": "fast",
//!   "shortcut": "control+space",
//!   "voice_language": "en-US"
//! }
//! ```
//!
//! `endpoint`, `model` and the key are the command line's engine options: what the file leaves out is taken from the
//! same environment variables (`DESKSTEER_ENDPOINT`, `DESKSTEER_MODEL`, `DESKSTEER_API_KEY`). `api_key_env` names
//! another variable instead of a file. `speed` is "deliberate", "balanced" or "fast"; `shortcut` shows and hides the
//! window from anywhere. `voice_language` is the language voice listens for (left out: the system's language).

use std::path::{Path, PathBuf};

use crate::json::Json;
use crate::panel::{words, Speed};

/// The folder of the settings file, under the home folder.
pub const FOLDER: &str = "Library/Application Support/Desksteer";
pub const FILE: &str = "settings.json";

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
    let settings = Settings { endpoint: text_at("endpoint")?, model: text_at("model")?, api_key_file: text_at("api_key_file")?, api_key_env: text_at("api_key_env")?, speed, shortcut, voice_language };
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
        assert!(load(Some(&file)).unwrap_err().contains("with \"endpoint\" and \"model\""), "a file that is not there");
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
}
