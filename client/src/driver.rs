//! Cua Driver (https://github.com/trycua/cua, MIT) over MCP on stdio: window reads, element rows for the model, hit testing.
//!
//! Where the Driver is looked for ([`find_driver`]): `DESKSTEER_DRIVER_CMD` when it is set (a whole command, for example
//! with an ssh prefix to reach a test account); else the copy inside the app the running program is in (release builds
//! carry an unmodified Cua Driver at `Contents/Helpers/CuaDriver.app`); else the app in the Applications folder.
//!
//! The copy inside the app is started embedded: it runs in the one process started here, without a service of its own,
//! it never asks for a permission itself, and macOS counts Accessibility and Screen Recording for the program that
//! started it. The two permissions are then the app's own. The Driver in the Applications folder has them itself.
//!
//! Telemetry and update checks of the Driver are switched off for the processes started here.
//!
//! The machine's hardware serial number and hardware UUID are read once when the Driver is started (`ioreg`, read-only)
//! and replaced by "[hidden]" in every text made here for the model: element rows, names, values, window changes.
//!
//! The value of a password field (role or subrole `AXSecureTextField`) is treated the same way: it is never a name,
//! never a value in a row or in a window change, and every value seen in a read joins the strings that are replaced
//! everywhere.
//!
//! Port of `prototype/desksteer/driver.py`: the same tool calls with the same arguments, the same element rows.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use crate::compare::Node;
use crate::json::{first_truthy, py_eq, Json};
use crate::text::{b64_decode, digit, head, is_space, is_word, lstrip, round, round1, strip};

/// The Driver's program in the Applications folder.
pub const INSTALLED: &str = "/Applications/CuaDriver.app/Contents/MacOS/cua-driver";
/// The Driver's program inside an app that carries it, from that app's `Contents` folder.
pub const BUNDLED: &str = "Helpers/CuaDriver.app/Contents/MacOS/cua-driver";
/// What the installed Driver is started with to speak MCP on stdio.
pub const STANDALONE_ARGS: [&str; 2] = ["mcp", "--legacy-mcp"];
/// What the Driver inside the app is started with: the same conversation, in this one process, for the app as host.
pub const EMBEDDED_ARGS: [&str; 6] = ["mcp", "--direct", "--embedded", "--legacy-mcp", "--host-bundle-id", HOST_BUNDLE_ID];
/// The app's bundle id: the host an embedded Driver is told it works for.
pub const HOST_BUNDLE_ID: &str = "com.desksteer.app";
/// What tells the Driver, besides its arguments, that it is embedded.
const EMBEDDED_ENV: (&str, &str) = ("CUA_DRIVER_EMBEDDED", "1");
const QUIET: [(&str, &str); 3] = [("CUA_TELEMETRY_ENABLED", "0"), ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "0"), ("CUA_DRIVER_RS_UPDATE_CHECK", "0")];
pub const MAX_ROWS: usize = 150;
/// title-bar buttons: unnamed in the tree, never offered
pub const WINDOW_BUTTONS: [&str; 4] = ["AXCloseButton", "AXMinimizeButton", "AXFullScreenButton", "AXZoomButton"];
/// left-to-right mark: some labels carry it, the model never sees it
const LRM: char = '\u{200e}';
/// What the model reads in place of a string that never goes to it.
pub const HIDDEN: &str = "[hidden]";
/// A password field: on macOS a text field with this subrole.
pub const SECURE: &str = "AXSecureTextField";
/// A password field's value shorter than this is hidden where it stands, but not searched for in other text.
pub const SECRET_MIN: usize = 4;
/// Rows of an answer to `since` that are not changes.
const FOCUS_ROWS: [&str; 2] = ["focused element is", "no change since"];
/// The hardware serial number and the hardware UUID, as `ioreg` names them.
const MACHINE_IDS: [&str; 2] = ["IOPlatformSerialNumber", "IOPlatformUUID"];
const IOREG: &str = "/usr/sbin/ioreg";

/// Element ids are two letters: numeric ids collide with digit labels.
pub fn code_of(i: u64) -> String {
    let letter = |n: u64| u32::try_from(97 + n).ok().and_then(char::from_u32).unwrap_or('?');
    [letter(i / 26), letter(i % 26)].iter().collect()
}

pub fn index_of(code: &str) -> i64 {
    let mut c = code.chars().map(|c| c as i64 - 97);
    c.next().unwrap_or(0) * 26 + c.next().unwrap_or(0)
}

fn kind_of_role(role: &str) -> String {
    match role {
        "AXStaticText" => "text".into(),
        "AXTextArea" => "textarea".into(),
        "AXTextField" => "field".into(),
        "AXCheckBox" => "checkbox".into(),
        "AXPopUpButton" => "popup".into(),
        "AXMenuButton" => "menubutton".into(),
        "AXRadioButton" => "radio".into(),
        "AXSlider" => "slider".into(),
        "AXImage" => "image".into(),
        "AXRow" => "row".into(),
        "AXCell" => "cell".into(),
        "AXButton" => "button".into(),
        "AXLink" => "link".into(),
        other => other.chars().skip(2).collect::<String>().to_lowercase(),
    }
}

/// The short word for an element's role that the model sees ("button", "field", ...).
pub fn kind_of(e: &Json) -> String {
    kind_of_role(&first_truthy(&[e.get("role")]).map(Json::py_str).unwrap_or_default())
}

/// Split a command line into words the way a POSIX shell does (quotes and backslashes; no expansion of any kind).
pub fn shell_split(cmd: &str) -> Result<Vec<String>, String> {
    let (mut out, mut word, mut in_word) = (Vec::new(), String::new(), false);
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {
                if in_word {
                    out.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\\' => {
                word.push(chars.next().ok_or("no escaped character")?);
                in_word = true;
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next().ok_or("no closing quotation")? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next().ok_or("no closing quotation")? {
                        '"' => break,
                        '\\' => match chars.next().ok_or("no closing quotation")? {
                            c @ ('"' | '\\') => word.push(c),
                            c => {
                                word.push('\\');
                                word.push(c);
                            }
                        },
                        c => word.push(c),
                    }
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(word);
    }
    Ok(out)
}

/// A password field.
pub fn is_secure(e: Option<&Json>) -> bool {
    e.is_some_and(|e| e.str_at("role") == Some(SECURE) || e.str_at("subrole") == Some(SECURE))
}

/// The identifiers in the output of `ioreg -rd1 -c IOPlatformExpertDevice`. Very short values are left out: they would
/// hide ordinary text.
pub fn parse_machine_ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in MACHINE_IDS {
        // re.search(r'"KEY" = "([^"]*)"', text)
        let value = text.split_once(&format!("\"{key}\" = \"")).and_then(|(_, rest)| rest.split_once('"')).map(|(value, _)| value);
        if let Some(value) = value.filter(|v| v.chars().count() >= 6) {
            out.push(value.to_string());
        }
    }
    out
}

/// This machine's hardware serial number and hardware UUID, read once at start-up; empty when they cannot be read
/// (the rows named "serial" are hidden all the same).
pub fn machine_ids() -> Vec<String> {
    machine_ids_from(IOREG)
}

/// [`machine_ids`] with the program to ask: tests name one that does not exist.
pub fn machine_ids_from(program: &str) -> Vec<String> {
    match Command::new(program).args(["-rd1", "-c", "IOPlatformExpertDevice"]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
        Ok(out) => parse_machine_ids(&String::from_utf8_lossy(&out.stdout)),
        Err(_) => Vec::new(),
    }
}

/// How the error of a window read that got an answer, but no read, begins; and how it goes on when the answer was
/// the Driver's own sentence about a window whose controls it could not read.
pub const READ_FAILED: &str = "window read failed: ";
pub const DEGRADED: &str = "degraded: ";

/// `s` with every exact occurrence of a hidden string replaced: these strings never go to the model.
pub fn hide(s: &str, hidden: &[String]) -> String {
    let mut s = s.to_string();
    for x in hidden.iter().filter(|x| !x.is_empty()) {
        s = s.replace(x.as_str(), HIDDEN);
    }
    s
}

/// Which Driver is used, and so whose the two permissions are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// a command that was named (`DESKSTEER_DRIVER_CMD`, or by the caller): it may reach anywhere
    Custom,
    /// the Driver inside the app, in the one process started here: the permissions are those of the program that
    /// started it
    Embedded,
    /// the Driver in the Applications folder: the permissions are its own
    Standalone,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Custom => "custom",
            Kind::Embedded => "embedded",
            Kind::Standalone => "standalone",
        }
    }
}

/// The Driver that was found: how it is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    /// the command, word by word: the program, then its arguments. A path is one word, with its spaces.
    pub args: Vec<String>,
    /// the program is there (a named command is not looked at: it counts as there)
    pub there: bool,
}

/// The Driver inside the app that `program` is in: for `<X>.app/Contents/MacOS/<name>` and
/// `<X>.app/Contents/Helpers/<name>` it is `<X>.app/Contents/Helpers/CuaDriver.app/Contents/MacOS/cua-driver`.
/// `None`: the program is not in an app.
pub fn bundled_driver(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    let contents = folder.parent()?;
    let app = contents.parent()?;
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|n| n == name);
    let in_app = (named(folder, "MacOS") || named(folder, "Helpers")) && named(contents, "Contents") && app.extension().is_some_and(|e| e == "app");
    in_app.then(|| contents.join(BUNDLED))
}

/// Where the Driver is, from what is given and nothing else: `named` is the value of `DESKSTEER_DRIVER_CMD` when it is
/// set (read as a shell reads a command line), `program` the path of the running program, `exists` says whether a
/// file is there. The order: the named command; the Driver inside the app the program is in, when it is there; the
/// Driver in the Applications folder, there or not.
pub fn find_driver(named: Option<&str>, program: Option<&Path>, exists: &dyn Fn(&Path) -> bool) -> Result<Found, String> {
    let words = |program: &Path, args: &[&str]| std::iter::once(program.display().to_string()).chain(args.iter().map(|arg| arg.to_string())).collect();
    if let Some(cmd) = named {
        let args = shell_split(cmd).map_err(|e| format!("cannot read the Driver command: {e}"))?;
        return if args.is_empty() { Err("the Driver command is empty".to_string()) } else { Ok(Found { kind: Kind::Custom, args, there: true }) };
    }
    Ok(match program.and_then(bundled_driver).filter(|inside| exists(inside)) {
        Some(inside) => Found { kind: Kind::Embedded, args: words(&inside, &EMBEDDED_ARGS), there: true },
        None => Found { kind: Kind::Standalone, args: words(Path::new(INSTALLED), &STANDALONE_ARGS), there: exists(Path::new(INSTALLED)) },
    })
}

/// [`find_driver`] for this process: `cmd` (when it is not empty) stands for `DESKSTEER_DRIVER_CMD`.
pub fn driver_here(cmd: Option<&str>) -> Result<Found, String> {
    let named = match cmd {
        Some(c) if !c.is_empty() => Some(c.to_string()),
        _ => std::env::var("DESKSTEER_DRIVER_CMD").ok(),
    };
    // the program as the system knows it, with links followed: a link to the program elsewhere still finds its app
    let program = std::env::current_exe().ok().map(|p| p.canonicalize().unwrap_or(p));
    find_driver(named.as_deref(), program.as_deref(), &|path| path.is_file())
}

/// What is set in the environment of a Driver of this kind, on top of what the process started here inherits:
/// telemetry and update checks off for every kind, and for the embedded one the word that it is embedded.
pub fn child_env(kind: Kind) -> Vec<(&'static str, &'static str)> {
    let mut env = QUIET.to_vec();
    if kind == Kind::Embedded {
        env.push(EMBEDDED_ENV);
    }
    env
}

/// The Driver process and the JSON-RPC conversation with it.
pub struct Driver {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    n: i64,
    /// strings that never go to the model: this machine's hardware serial number and hardware UUID
    pub hidden: Vec<String>,
    /// which Driver this is
    pub kind: Kind,
}

impl Driver {
    /// Start the Driver. `cmd` overrides `DESKSTEER_DRIVER_CMD`, which overrides the Driver inside the app and the
    /// installed one ([`driver_here`]). The machine's serial number and hardware UUID are read here, once.
    pub fn new(cmd: Option<&str>) -> Result<Driver, String> {
        Driver::with_hidden(cmd, machine_ids())
    }

    /// [`Driver::new`] with the strings to hide given instead of read from the machine.
    pub fn with_hidden(cmd: Option<&str>, hidden: Vec<String>) -> Result<Driver, String> {
        Driver::start(&driver_here(cmd)?, hidden)
    }

    /// Start the Driver that was found, with the environment of its kind ([`child_env`]).
    pub fn start(found: &Found, hidden: Vec<String>) -> Result<Driver, String> {
        let (program, args) = found.args.split_first().ok_or("the Driver command is empty")?;
        let mut child = Command::new(program)
            .args(args)
            .envs(child_env(found.kind))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start the Driver ({program}): {e}"))?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take().map(BufReader::new));
        let mut drv = Driver { child, stdin, stdout: stdout.ok_or("the Driver has no output")?, n: 0, hidden, kind: found.kind };
        let client = Json::obj([("name", Json::from("desksteer")), ("version", Json::from("0"))]);
        drv.rpc("initialize", Json::obj([("protocolVersion", Json::from("2025-06-18")), ("capabilities", Json::empty()), ("clientInfo", client)]))?;
        drv.send(&Json::obj([("jsonrpc", Json::from("2.0")), ("method", Json::from("notifications/initialized")), ("params", Json::empty())]))?;
        Ok(drv)
    }

    fn send(&mut self, m: &Json) -> Result<(), String> {
        let closed = "the Driver connection closed (is Cua Driver installed, and does DESKSTEER_DRIVER_CMD point at it?)";
        let stdin = self.stdin.as_mut().ok_or(closed)?;
        stdin.write_all((m.dumps(true) + "\n").as_bytes()).and_then(|_| stdin.flush()).map_err(|_| closed.to_string())
    }

    fn rpc(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.n += 1;
        self.send(&Json::obj([("jsonrpc", Json::from("2.0")), ("id", Json::Int(self.n)), ("method", Json::from(method)), ("params", params)]))?;
        loop {
            let mut line = String::new();
            let got = self.stdout.read_line(&mut line).map_err(|e| format!("cannot read from the Driver: {e}"))?;
            if got == 0 {
                return Err("the Driver connection closed (is Cua Driver installed, and does DESKSTEER_DRIVER_CMD point at it?)".into());
            }
            let d = Json::parse(&line).map_err(|e| format!("the Driver sent a line that is not JSON: {e}"))?;
            if py_eq(d.get("id"), Some(&Json::Int(self.n))) {
                return Ok(d);
            }
        }
    }

    /// One tool call -> (structured result, first image, ms). A refusal or tool error comes back as `{"code": ...}`
    /// or `{"error": ...}`; `Err` means the conversation with the Driver itself broke.
    pub fn call(&mut self, tool: &str, args: Json) -> Result<(Json, Option<Vec<u8>>, f64), String> {
        let t = Instant::now();
        let d = self.rpc("tools/call", Json::obj([("name", Json::from(tool)), ("arguments", args)]))?;
        let ms = round1(t.elapsed().as_secs_f64() * 1000.0);
        let r = match d.get("result") {
            Some(r) if *r != Json::Null => r,
            _ => {
                let error = d.get("error").unwrap_or(&Json::Null).dumps(true);
                return Ok((Json::obj([("error", Json::from(head(&error, 300)))]), None, ms));
            }
        };
        let content = r.get("content").map(Json::items).unwrap_or_default();
        let img = content.iter().find(|c| c.str_at("type") == Some("image")).map(|c| b64_decode(c.str_at("data").unwrap_or("")));
        let mut sc = match r.get("structuredContent") {
            Some(sc) if *sc != Json::Null => sc.clone(),
            _ => {
                let texts: Vec<&str> = content.iter().filter(|c| c.str_at("type") == Some("text")).map(|c| c.str_at("text").unwrap_or("")).collect();
                Json::obj([("text", Json::from(head(&texts.join(" "), 600)))])
            }
        };
        if r.get("isError").is_some_and(Json::truthy) && !sc.has("code") {
            let text = sc.get("text").cloned().unwrap_or(Json::from("tool error"));
            sc.set("error", text);
        }
        Ok((sc, img, ms))
    }

    /// The normal application windows (layer 0).
    pub fn windows(&mut self) -> Result<Vec<Json>, String> {
        let (sc, _, _) = self.call("list_windows", Json::empty())?;
        Ok(sc.get("windows").map(Json::items).unwrap_or_default().iter().filter(|w| py_eq(w.get("layer"), Some(&Json::Int(0)))).cloned().collect())
    }

    /// Close the Driver's input and wait for it to leave; after five seconds it is killed.
    pub fn close(&mut self) {
        if self.stdin.take().is_none() {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.close();
    }
}

/// "" when the Driver sent the action, else a short reason.
pub fn failed(sc: &Json) -> String {
    if let Some(error) = sc.get("error") {
        return head(&error.py_str(), 160).to_string();
    }
    if sc.str_at("effect") == Some("refused") || (sc.has("code") && !sc.has("delivery")) {
        let why = first_truthy(&[sc.get("escalation").and_then(|e| e.get("reason")), sc.get("reason"), sc.get("summary")]).map(Json::py_str).unwrap_or_default();
        let code = sc.get("code").map_or("refused".to_string(), Json::py_str);
        return format!("{}: {}", code, head(&why, 160)).trim_matches([':', ' ']).to_string();
    }
    String::new()
}

/// One line of the Driver's tree diff, without ids and action lists.
fn clean(s: &str) -> String {
    // re.sub(r"\s*\[(?:id=|actions=|help=|custom_actions=)[^\]]*\]", "", s.strip())
    let s = strip(s);
    let mut kept = String::with_capacity(s.len());
    let mut at = 0;
    while at < s.len() {
        let rest = &s[at..];
        let bracket = lstrip(rest);
        let tagged = ["[id=", "[actions=", "[help=", "[custom_actions="].iter().any(|p| bracket.starts_with(p));
        match bracket.find(']') {
            Some(close) if tagged => at = s.len() - bracket.len() + close + 1,
            _ => {
                let c = rest.chars().next().unwrap_or(' ');
                kept.push(c);
                at += c.len_utf8();
            }
        }
    }
    // re.sub(r"\s+", " ", ...)[:120]
    let mut out = String::with_capacity(kept.len());
    let mut in_space = false;
    for c in kept.chars().filter(|c| *c != LRM) {
        if is_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    head(&out, 120).to_string()
}

/// One row of the Driver's tree text.
struct Row<'a> {
    depth: usize,
    idx: Option<u64>,
    role: &'a str,
    title: Option<&'a str>,
    desc: Option<&'a str>,
    value: Option<&'a str>,
    attrs: &'a str,
}

/// `((?:[^"\\]|\\.)*)"` after an opening quote: (the text up to the closing quote, what follows it)
fn quoted(s: &str) -> Option<(&str, &str)> {
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Some((&s[..i], &s[i + 1..])),
            '\\' => match it.next() {
                Some((_, next)) if next != '\n' => {}
                _ => return None,
            },
            _ => {}
        }
    }
    None
}

/// `^(\s*)- (?:\[(\d+)\] )?(AX\w+)(?: "(title)")?(?: \((description)\))?(?: = "(value)")?(?: \[(attributes)\])?`
fn parse_row(line: &str) -> Option<Row<'_>> {
    let rest = lstrip(line);
    let depth = line[..line.len() - rest.len()].chars().count();
    let mut rest = rest.strip_prefix("- ")?;
    let mut idx = None;
    if let Some(r) = rest.strip_prefix('[') {
        let digits: Vec<u32> = r.chars().map_while(digit).collect();
        let n: usize = r.chars().take(digits.len()).map(char::len_utf8).sum();
        if let (true, Some(after)) = (n > 0, r[n..].strip_prefix("] ")) {
            idx = Some(digits.iter().fold(0u64, |v, d| v.saturating_mul(10).saturating_add(*d as u64)));
            rest = after;
        }
    }
    let n: usize = rest.strip_prefix("AX")?.chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum();
    if n == 0 {
        return None;
    }
    let role = &rest[..2 + n];
    let mut rest = &rest[2 + n..];
    let (mut title, mut desc, mut value, mut attrs) = (None, None, None, "");
    if let Some((t, after)) = rest.strip_prefix(" \"").and_then(quoted) {
        title = Some(t);
        rest = after;
    }
    if let Some((d, after)) = rest.strip_prefix(" (").and_then(|r| r.split_once(')')) {
        desc = Some(d);
        rest = after;
    }
    if let Some((v, after)) = rest.strip_prefix(" = \"").and_then(quoted) {
        value = Some(v);
        rest = after;
    }
    if let Some((a, _)) = rest.strip_prefix(" [").and_then(|r| r.rsplit_once(']')) {
        attrs = a;
    }
    Some(Row { depth, idx, role, title, desc, value, attrs })
}

fn num(v: Option<&Json>) -> f64 {
    v.and_then(Json::as_f64).unwrap_or(0.0)
}

/// One application window: what the model sees of it and how points map to its elements.
pub struct Win {
    pub pid: Json,
    pub wid: Json,
    pub app_name: Json,
    /// snapshot id of the last read (null before the first one)
    pub sid: Json,
    /// snapshot id of the read that `since` compares with: the last one with a picture
    pub base: Json,
    pub els: Vec<Json>,
    pub md: String,
    pub bounds: Json,
    /// screenshot width and height in pixels, as the Driver reported them
    pub size: (Json, Json),
    /// strings that never go to the model: the Driver's, then what password fields held in the reads so far
    pub hidden: Vec<String>,
    /// the names of the fields of the Driver's answer to the last read, as it came (for `doctor`)
    pub answer_keys: Vec<String>,
}

impl Win {
    /// `w` is one entry of [`Driver::windows`], `hidden` that Driver's list of strings that never go to the model.
    pub fn new(w: &Json, hidden: &[String]) -> Result<Win, String> {
        let need = |k: &str| w.get(k).cloned().ok_or(format!("the window entry has no {k}"));
        Ok(Win {
            pid: need("pid")?,
            wid: need("window_id")?,
            app_name: w.get("app_name").cloned().unwrap_or(Json::Null),
            sid: Json::Null,
            base: Json::Null,
            els: Vec::new(),
            md: String::new(),
            bounds: need("bounds")?,
            size: (Json::Int(0), Json::Int(0)),
            hidden: hidden.to_vec(),
            answer_keys: Vec::new(),
        })
    }

    /// Arguments of a tool call aimed at this window: its process id and window id first, then `more`.
    pub fn target<const N: usize>(&self, more: [(&str, Json); N]) -> Json {
        let mut pairs = vec![("pid".to_string(), self.pid.clone()), ("window_id".to_string(), self.wid.clone())];
        pairs.extend(more.into_iter().map(|(k, v)| (k.to_string(), v)));
        Json::Obj(pairs)
    }

    /// One Driver read: screenshot (JPEG) + elements + tree. -> (jpeg, width, height, ms)
    pub fn observe(&mut self, drv: &mut Driver, image: bool) -> Result<(Option<Vec<u8>>, Json, Json, f64), String> {
        let mut a = self.target([("tree_format", Json::from("both")), ("max_elements", Json::Int(400))]);
        if image {
            a.set("screenshot_format", Json::from("jpeg"));
            a.set("screenshot_quality", Json::Int(70));
        } else {
            a.set("include_screenshot", Json::Bool(false));
        }
        let (sc, img, ms) = drv.call("get_window_state", a)?;
        self.answer_keys = match &sc {
            Json::Obj(pairs) => pairs.iter().map(|(key, _)| key.clone()).collect(),
            _ => Vec::new(),
        };
        let Some(sid) = sc.get("snapshot_id") else {
            // a Driver that could not read the window's controls says why in a sentence of its own
            // ("degraded_reason"), which names no text of the window: the person can be told it. Any other answer
            // is kept as it came, for the record only.
            let why = match sc.str_at("degraded_reason").filter(|why| !why.trim().is_empty()) {
                Some(why) => format!("{DEGRADED}{}", hide(why, &self.hidden)),
                None => sc.dumps(false),
            };
            return Err(format!("{READ_FAILED}{}", head(&why, 240)));
        };
        self.sid = sid.clone();
        self.els = first_truthy(&[sc.get("elements")]).map(Json::items).unwrap_or_default().to_vec();
        self.md = first_truthy(&[sc.get("tree_markdown")]).map(Json::py_str).unwrap_or_default();
        for e in &self.els {
            // what a password field holds is hidden from now on, wherever it turns up
            if let Some(v) = first_truthy(&[e.get("value")]).filter(|_| is_secure(Some(e))).map(Json::py_str) {
                if v.chars().count() >= SECRET_MIN && !self.hidden.contains(&v) {
                    self.hidden.push(v);
                }
            }
        }
        if let Some(b) = first_truthy(&[sc.get("window_bounds")]) {
            let pick = |long: &str, short: &str| b.get(long).or(b.get(short)).cloned().unwrap_or(Json::Null);
            self.bounds = Json::obj([("x", pick("x", "x")), ("y", pick("y", "y")), ("width", pick("width", "w")), ("height", pick("height", "h"))]);
        }
        if image && img.as_ref().is_some_and(|i| !i.is_empty()) {
            // the Python reads both keys without a default; a read with an image and no size counts as a failed read here
            let side = |k: &str| sc.get(k).cloned().ok_or(format!("window read failed: no {k}"));
            self.size = (side("screenshot_width")?, side("screenshot_height")?);
        }
        if image {
            self.base = self.sid.clone();
        }
        Ok((if image { img } else { None }, self.size.0.clone(), self.size.1.clone(), ms))
    }

    /// Read the window again without a picture, to see whether it is still what the user was shown. The next `since`
    /// still compares with the read before this one, so that what changed in between is not lost to the model.
    /// `Ok(false)`: the window could not be read. `Err`: the conversation with the Driver broke.
    pub fn check(&mut self, drv: &mut Driver) -> Result<bool, String> {
        match self.observe(drv, false) {
            Ok(_) => Ok(true),
            Err(e) if e.starts_with("window read failed") => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// What changed since the last read, in the Driver's words (tree only).
    pub fn diff(&self, drv: &mut Driver) -> Result<String, String> {
        Ok(self.changes(self.since(drv)?.as_ref()))
    }

    /// Ask the Driver what changed since the last read (`None` before the first read); `changes` makes the line of it.
    pub fn since(&self, drv: &mut Driver) -> Result<Option<Json>, String> {
        if !self.base.truthy() {
            return Ok(None);
        }
        let (sc, _, _) = drv.call("get_window_state", self.target([("since", self.base.clone()), ("include_screenshot", Json::Bool(false)), ("max_elements", Json::Int(400))]))?;
        Ok(Some(sc))
    }

    /// The Driver's answer to `since` in one line. The loop makes the line after the next read, so that what a
    /// password field holds by then (the user may just have entered it) is hidden in it as well.
    pub fn changes(&self, sc: Option<&Json>) -> String {
        let Some(sc) = sc else { return String::new() };
        let d = first_truthy(&[sc.get("tree_diff")]).map(Json::py_str).unwrap_or_default();
        let change = |x: &&str| !strip(x).is_empty() && !x.contains("AXMenuBar") && !FOCUS_ROWS.iter().any(|f| strip(x).starts_with(f));
        let rows: Vec<String> = d.split('\n').skip(1).filter(change).map(|x| clean(&hide(&self.no_secret(x), &self.hidden))).collect();
        if rows.is_empty() {
            if matches!(sc.str_at("since_status"), Some("diff" | "no_change")) { "no change" } else { "" }.to_string()
        } else {
            head(&rows.iter().filter(|r| !r.is_empty()).map(String::as_str).collect::<Vec<_>>().join("; "), 400).to_string()
        }
    }

    /// The answer to `since` says that nothing at all is different: the elements of the last read are the window as it
    /// is, with the same numbers. The Driver counts that answer as a read of its own and takes no element reference of
    /// the read before any more, so its id is the one to use from now on. `false`: something is different, or the
    /// answer does not say, and the window has to be read again.
    pub fn still(&mut self, sc: Option<&Json>) -> bool {
        let Some(sc) = sc else { return false };
        let rows = first_truthy(&[sc.get("tree_diff")]).map(Json::py_str).unwrap_or_default();
        let same = match sc.str_at("since_status") {
            Some("no_change") => true,
            Some("diff") => rows.split('\n').skip(1).all(|row| strip(row).is_empty()),
            _ => false,
        };
        if let Some(id) = sc.get("snapshot_id").filter(|id| same && id.truthy()) {
            self.sid = id.clone();
        }
        same
    }

    /// Whether an answer to `since` names an element that appeared or went away (a row that starts with + or -), and
    /// not only values that are different. Selecting a row changes values (a count in the status line, a button that
    /// can be used now); opening something brings other elements.
    pub fn comes_or_goes(&self, sc: Option<&Json>) -> bool {
        let d = sc.and_then(|sc| first_truthy(&[sc.get("tree_diff")])).map(Json::py_str).unwrap_or_default();
        d.split('\n').skip(1).map(strip).any(|row| (row.starts_with("+ ") || row.starts_with("- ")) && !row.contains("AXMenuBar"))
    }

    /// FOCUS SIGNAL: where the cursor is, in the Driver's own words. An answer to `since` that reports no change names
    /// the focused element: `focused_element`, a row like `[9] AXTextField "Password"` (the same row follows
    /// "focused element is" in `tree_diff`). -> that element of the last read, or `None`: the answer does not say (it
    /// never does when something changed), or the row does not fit the last read any more.
    pub fn focused(&self, since: Option<&Json>) -> Option<&Json> {
        let sc = since?;
        let diff;
        let row = match sc.get("focused_element") {
            Some(Json::Str(row)) => row.as_str(),
            _ if sc.str_at("since_status") == Some("no_change") => {
                // re.search(r"focused element is (\[\d+\][^\n]*)", tree_diff)
                const SAYS: &str = "focused element is ";
                diff = first_truthy(&[sc.get("tree_diff")]).map(Json::py_str).unwrap_or_default();
                let numbered = |rest: &str| rest.strip_prefix('[').is_some_and(|r| r.find(']').is_some_and(|n| n > 0 && r[..n].bytes().all(|b| b.is_ascii_digit())));
                let at = diff.match_indices(SAYS).map(|(i, _)| i + SAYS.len()).find(|&i| numbered(&diff[i..]))?;
                diff[at..].split('\n').next().unwrap_or("")
            }
            _ => return None,
        };
        // re.match(r"\s*\[(\d+)\]\s+(\w+)", row)
        let rest = lstrip(row).strip_prefix('[')?;
        let (index, rest) = rest.split_once(']')?;
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) || rest.len() == lstrip(rest).len() {
            return None;
        }
        let rest = lstrip(rest);
        let role = &rest[..rest.char_indices().find(|(_, c)| !is_word(*c)).map_or(rest.len(), |(i, _)| i)];
        let e = self.el(index.parse().ok()?)?;
        (!role.is_empty() && e.str_at("role") == Some(role)).then_some(e)
    }

    /// A text of the Driver's, line by line, as it may be shown: without what a password field holds, and without the
    /// strings that are hidden everywhere.
    pub fn masked(&self, text: &str) -> String {
        text.split('\n').map(|row| hide(&self.no_secret(row), &self.hidden)).collect::<Vec<_>>().join("\n")
    }

    /// A row of a window change without its value when the row is a password field: one of the last read, or by its role.
    fn no_secret(&self, row: &str) -> String {
        // re.search(r"\[(\d+)\]", row): the first number in square brackets
        let mut index = None;
        for (i, _) in row.match_indices('[') {
            let digits: Vec<u32> = row[i + 1..].chars().map_while(digit).collect();
            let after = row[i + 1..].chars().nth(digits.len());
            if !digits.is_empty() && after == Some(']') {
                index = Some(digits.iter().try_fold(0i64, |n, d| n.checked_mul(10)?.checked_add(*d as i64)));
                break;
            }
        }
        if !row.contains(SECURE) && !is_secure(index.flatten().and_then(|i| self.el(i))) {
            return row.to_string();
        }
        // re.sub(r' = "(?:[^"\\]|\\.)*"', ' = "[hidden]"', row)
        const OPEN: &str = " = \"";
        let (mut out, mut rest) = (String::new(), row);
        while let Some(i) = rest.find(OPEN) {
            match quoted(&rest[i + OPEN.len()..]) {
                Some((_, after)) => {
                    out.push_str(&rest[..i]);
                    out.push_str(OPEN);
                    out.push_str(HIDDEN);
                    out.push('"');
                    rest = after;
                }
                None => {
                    out.push_str(&rest[..i + 1]);
                    rest = &rest[i + 1..];
                }
            }
        }
        out + rest
    }

    /// The element with this index in the last read.
    pub fn el(&self, i: i64) -> Option<&Json> {
        self.els.iter().find(|e| py_eq(e.get("element_index"), Some(&Json::Int(i))))
    }

    /// The element `e` sits in, if it is in the last read.
    pub fn parent(&self, e: &Json) -> Option<&Json> {
        let p = e.get("parent_index").filter(|p| **p != Json::Null)?;
        self.els.iter().find(|x| py_eq(x.get("element_index"), Some(p)))
    }

    pub fn in_menubar(&self, e: Option<&Json>) -> bool {
        let mut e = e;
        // the walk is bounded so that a malformed tree (a parent loop) cannot hang the client
        for _ in 0..=self.els.len() {
            let Some(cur) = e else { return false };
            if cur.get("role").map(Json::py_str).unwrap_or_default().starts_with("AXMenuBar") {
                return true;
            }
            e = self.parent(cur);
        }
        false
    }

    /// The element's name as the model may see it (hidden strings are replaced before anything is cut to length).
    pub fn name_of(&self, e: &Json) -> String {
        // what a password field holds is never its name
        let value = if is_secure(Some(e)) { None } else { e.get("value") };
        let named = first_truthy(&[e.get("label"), e.get("title"), e.get("description"), value, e.get("placeholder")]);
        let n = match named {
            Some(n) => n.py_str(),
            None if matches!(e.str_at("role"), Some("AXRow") | Some("AXCell")) => {
                let cells: Vec<String> = self
                    .els
                    .iter()
                    .filter(|c| py_eq(c.get("parent_index"), e.get("element_index")))
                    .map(|c| first_truthy(&[c.get("label"), c.get("value")]).map(Json::py_str).unwrap_or_default())
                    .collect();
                head(&hide(&cells.join(" "), &self.hidden), 60).to_string()
            }
            None => String::new(),
        };
        strip(&hide(&n, &self.hidden).replace(LRM, "")).to_string()
    }

    /// Centre of an element in window-screenshot pixels.
    pub fn centre(&self, e: &Json) -> Option<(f64, f64)> {
        let f = first_truthy(&[e.get("frame")])?;
        if !self.bounds.get("width").is_some_and(Json::truthy) {
            return None;
        }
        Some((f.num_at("x")? + f.num_at("w")? / 2.0 - self.bounds.num_at("x")?, f.num_at("y")? + f.num_at("h")? / 2.0 - self.bounds.num_at("y")?))
    }

    /// Deepest listed element under a window-local point.
    pub fn hit(&self, px: f64, py: f64) -> Option<&Json> {
        let (sx, sy) = (px + num(self.bounds.get("x")), py + num(self.bounds.get("y")));
        let mut best: Option<&Json> = None;
        for e in &self.els {
            let Some(f) = first_truthy(&[e.get("frame")]) else { continue };
            let (x, y, w, h) = (num(f.get("x")), num(f.get("y")), num(f.get("w")), num(f.get("h")));
            let inside = x <= sx && sx <= x + w && y <= sy && sy <= y + h;
            if inside && e.str_at("role") != Some("AXWindow") && best.is_none_or(|b| num(e.get("depth")) >= num(b.get("depth"))) {
                best = Some(e);
            }
        }
        best
    }

    pub fn has_text_input(&self) -> bool {
        self.els.iter().any(|e| matches!(e.str_at("role"), Some("AXTextArea") | Some("AXTextField") | Some("AXComboBox") | Some("AXSearchField")))
    }

    /// The last read as the comparison with the start of the task takes it (see [`crate::compare`]): the window's
    /// title, and one entry per row of the tree. The menu bar is left out. Hidden strings are replaced before
    /// anything is cut to length; a serial number and what a password field holds are never a value.
    pub fn nodes(&self) -> (String, Vec<Node>) {
        let mut out: Vec<Node> = Vec::new();
        // the entries the current row sits in: (depth, place in `out`)
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut skip_depth: Option<usize> = None;
        let mut title = String::new();
        for line in self.md.split('\n') {
            // a line that is no row is also a further line of a value with line breaks
            let Some(m) = parse_row(line) else { continue };
            if skip_depth.is_some_and(|d| m.depth > d) {
                continue;
            }
            skip_depth = None;
            if m.role.starts_with("AXMenuBar") {
                skip_depth = Some(m.depth);
                continue;
            }
            let mut name = [m.title, m.desc].into_iter().flatten().find(|s| !s.is_empty()).unwrap_or("").to_string();
            let mut value = m.value.unwrap_or("").to_string();
            let e = m.idx.and_then(|i| i64::try_from(i).ok()).and_then(|i| self.el(i));
            if let Some(e) = e {
                // a listed element: its own fields are complete (the tree cuts a value at its first line break)
                if let Some(named) = first_truthy(&[e.get("label"), e.get("title"), e.get("description")]) {
                    name = named.py_str();
                }
                if let Some(v) = e.get("value").filter(|v| **v != Json::Null) {
                    value = v.py_str();
                }
            }
            let name = head(strip(&hide(&name, &self.hidden).replace(LRM, "")), 60).to_string();
            let mut value = hide(&value, &self.hidden).replace(LRM, "");
            if name.contains("序列号") || name.to_lowercase().contains("serial") {
                value = HIDDEN.to_string(); // hardware serial numbers never go to the model
            }
            if !value.is_empty() && (m.role == SECURE || is_secure(e)) {
                value = HIDDEN.to_string(); // nor does what a password field holds
            }
            if m.role == "AXWindow" && title.is_empty() {
                title = name.clone();
            }
            while stack.last().is_some_and(|(depth, _)| *depth >= m.depth) {
                stack.pop();
            }
            let up = stack.last().map(|(_, at)| *at);
            let value = if value == name { String::new() } else { value };
            out.push(Node { kind: kind_of_role(m.role), name, value, up, anchor: String::new() });
            stack.push((m.depth, out.len() - 1));
        }
        // a row or cell without a name of its own is named by the first text in it
        for i in 0..out.len() {
            let text = if out[i].name.is_empty() { out[i].value.clone() } else { out[i].name.clone() };
            let mut up = out[i].up.filter(|_| !text.is_empty());
            while let Some(at) = up.filter(|at| matches!(out[*at].kind.as_str(), "row" | "cell") && out[*at].name.is_empty()) {
                out[at].name = head(&text, 60).to_string();
                up = out[at].up;
            }
        }
        for i in 0..out.len() {
            let mut up = out[i].up;
            while let Some(at) = up.filter(|at| out[*at].name.is_empty()) {
                up = out[at].up;
            }
            out[i].anchor = up.map(|at| out[at].name.clone()).unwrap_or_default();
        }
        (title, out)
    }

    /// Element list for the model: ids for actionable rows, plain text rows for what can only be read; the menu bar
    /// and the window's title-bar buttons are left out.
    pub fn rows(&self) -> String {
        let (w, h) = if self.size.0.truthy() { (num(Some(&self.size.0)), num(Some(&self.size.1))) } else { (num(self.bounds.get("width")), num(self.bounds.get("height"))) };
        let mut out: Vec<String> = Vec::new();
        let mut skip_depth: Option<usize> = None;
        for line in self.md.split('\n') {
            let Some(m) = parse_row(line) else { continue };
            if skip_depth.is_some_and(|d| m.depth > d) {
                continue;
            }
            skip_depth = None;
            if m.role.starts_with("AXMenuBar") {
                skip_depth = Some(m.depth);
                continue;
            }
            let mut name = hide([m.title, m.desc].into_iter().flatten().find(|s| !s.is_empty()).unwrap_or(""), &self.hidden).replace(LRM, "");
            if name.is_empty() {
                // re.search(r'placeholder="([^"]*)"', attrs)
                if let Some(ph) = m.attrs.split_once("placeholder=\"").and_then(|(_, r)| r.split_once('"')) {
                    name = hide(ph.0, &self.hidden);
                }
            }
            let mut val = hide(m.value.unwrap_or(""), &self.hidden).replace(LRM, "");
            let Some(idx) = m.idx else {
                if m.role == "AXStaticText" && !val.is_empty() {
                    out.push(format!("text \"{}\"", head(&val, 80)));
                }
                continue;
            };
            let e = i64::try_from(idx).ok().and_then(|i| self.el(i));
            if e.is_some_and(|e| e.str_at("subrole").is_some_and(|s| WINDOW_BUTTONS.contains(&s))) {
                continue;
            }
            if let (Some(e), true) = (e, name.is_empty()) {
                name = self.name_of(e);
            }
            if ["AXWindow", "AXToolbar", "AXGroup", "AXScrollArea", "AXOutline", "AXSplitGroup"].contains(&m.role) && val.is_empty() {
                continue;
            }
            let c = e.and_then(|e| self.centre(e)).filter(|_| w != 0.0 && h != 0.0);
            let pos = match c {
                Some((cx, cy)) if !(0.0 <= cx && cx <= w && 0.0 <= cy && cy <= h) => " (not visible, scroll)".to_string(),
                Some((cx, cy)) => format!(" {} {}", round(cx / w * 1000.0), round(cy / h * 1000.0)),
                None => String::new(),
            };
            if name.to_lowercase().contains("serial") || name.contains("序列号") {
                val = HIDDEN.to_string(); // hardware serial numbers never go to the model
            }
            if !val.is_empty() && is_secure(e) {
                val = HIDDEN.to_string(); // nor does what a password field holds
            }
            out.push(format!(
                "#{} {} \"{}\"{}{}{}",
                code_of(idx),
                kind_of_role(m.role),
                head(&name, 48),
                if !val.is_empty() && val != name { format!(" = \"{}\"", head(&val, 80)) } else { String::new() },
                if m.attrs.contains("enabled=false") { " (disabled)" } else { "" },
                pos
            ));
        }
        out.truncate(MAX_ROWS);
        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_codes() {
        assert_eq!(code_of(0), "aa");
        assert_eq!(code_of(27), "bb");
        assert_eq!(code_of(399), "pj");
        assert_eq!(index_of("aa"), 0);
        assert_eq!(index_of("pj"), 399);
    }

    #[test]
    fn shell_words() {
        assert_eq!(shell_split("a  b\tc").unwrap(), ["a", "b", "c"]);
        assert_eq!(shell_split("python3 'my script.py' --log \"a \\\"b\\\" \\x\" c\\ d ''").unwrap(), ["python3", "my script.py", "--log", "a \"b\" \\x", "c d", ""]);
        assert!(shell_split("a 'b").is_err());
        assert!(shell_split("a \\").is_err());
        assert!(shell_split("").unwrap().is_empty());
    }

    #[test]
    fn tree_rows() {
        let m = parse_row("    - [12] AXButton \"Save \\\"all\\\"\" (toolbar button) = \"on\" [actions=AXPress enabled=false]").unwrap();
        assert_eq!((m.depth, m.idx, m.role), (4, Some(12), "AXButton"));
        assert_eq!((m.title, m.desc, m.value, m.attrs), (Some("Save \\\"all\\\""), Some("toolbar button"), Some("on"), "actions=AXPress enabled=false"));
        let m = parse_row("- AXStaticText = \"0\"").unwrap();
        assert_eq!((m.depth, m.idx, m.role, m.title, m.value), (0, None, "AXStaticText", None, Some("0")));
        let m = parse_row("- [3] AXTextField [placeholder=\"Search\"] trailing").unwrap();
        assert_eq!((m.idx, m.attrs), (Some(3), "placeholder=\"Search\""));
        let m = parse_row("- [4] AXButton \"unclosed").unwrap();
        assert_eq!((m.role, m.title), ("AXButton", None));
        assert!(parse_row("- [5]AXButton").is_none());
        assert!(parse_row("* [5] AXButton").is_none());
        assert!(parse_row("- Button").is_none());
    }

    #[test]
    fn diff_rows_are_cleaned() {
        assert_eq!(clean("  ~ [4] AXStaticText = \"15\" [id=display] [actions=AXPress, AXShowMenu]  "), "~ [4] AXStaticText = \"15\"");
        assert_eq!(clean("+ AXButton \"a\u{200e}\"   [help=More  info] end [x=1]"), "+ AXButton \"a\" end [x=1]");
        assert_eq!(clean("a [id=unclosed"), "a [id=unclosed");
    }

    #[test]
    fn machine_identifiers() {
        let out = "+-o Root  <class IOPlatformExpertDevice>\n    {\n      \"IOPlatformUUID\" = \"11111111-AAAA-4BBB-8CCC-222222222222\"\n      \"serial-number\" = <00>\n      \"IOPlatformSerialNumber\" = \"INVENTED0001\"\n    }\n";
        assert_eq!(parse_machine_ids(out), ["INVENTED0001", "11111111-AAAA-4BBB-8CCC-222222222222"]);
        assert_eq!(parse_machine_ids("\"IOPlatformSerialNumber\" = \"0\"\n\"IOPlatformUUID\" = \"\""), Vec::<String>::new(), "too short to hide");
        assert_eq!(parse_machine_ids("\"IOPlatformSerialNumber\" = \"INVENTED0001"), Vec::<String>::new(), "no closing quote");
        assert_eq!(parse_machine_ids(""), Vec::<String>::new());
        // the lookup fails: nothing to hide by value, and no error
        assert_eq!(machine_ids_from("/nonexistent/desksteer-test-ioreg"), Vec::<String>::new());
    }

    /// The real lookup on the machine that runs the tests. Only the shape is checked, and no message here may ever
    /// carry a value: the identifiers of this machine are not to be printed anywhere.
    #[test]
    fn the_lookup_on_this_machine() {
        let ids = machine_ids();
        assert!(ids.len() <= 2);
        assert!(ids.iter().all(|x| x.chars().count() >= 6));
        if std::path::Path::new(IOREG).exists() {
            assert!(!ids.is_empty(), "the lookup program is there, and no identifier was read");
        }
    }

    #[test]
    fn hidden_strings() {
        let hidden = ["INVENTED0001".to_string(), String::new(), "11111111-AAAA".to_string()];
        assert_eq!(hide("unit INVENTED0001, id 11111111-AAAA-4BBB, again INVENTED0001", &hidden), "unit [hidden], id [hidden]-4BBB, again [hidden]");
        assert_eq!(hide("INVENTED000 invented0001", &hidden), "INVENTED000 invented0001", "exact occurrences only");
        assert_eq!(hide("nothing", &[]), "nothing");
    }

    #[test]
    fn failure_reasons() {
        let f = |s: &str| failed(&Json::parse(s).unwrap());
        assert_eq!(f(r#"{"effect": "sent", "delivery": "ax"}"#), "");
        assert_eq!(f(r#"{"code": "ok", "delivery": "event"}"#), "");
        assert_eq!(f(r#"{"error": "boom"}"#), "boom");
        assert_eq!(f(r#"{"effect": "refused"}"#), "refused");
        assert_eq!(f(r#"{"code": "no_focused_text_input", "reason": "nothing takes text"}"#), "no_focused_text_input: nothing takes text");
        assert_eq!(f(r#"{"code": "blocked", "escalation": {"reason": "needs the user"}, "reason": "other"}"#), "blocked: needs the user");
        assert_eq!(f(r#"{"effect": "refused", "summary": "not now"}"#), "refused: not now");
    }
}
