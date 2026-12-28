//! Shared by the integration tests: a fake model endpoint on a local port, the command of the fake Driver, a stand-in
//! for the keychain, and the expected records made from the Python prototype (`tests/fixtures/expected.py`).
//!
//! Nothing here reaches a real Driver, a real endpoint or the system's keychain.
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desksteer::agent_loop::{run_task_with, Answer, Hooks, Need, TaskResult};
use desksteer::driver::{shell_split, Driver, Found, Kind, Win};
use desksteer::engine::Engine;
use desksteer::json::Json;
use desksteer::keys::KeyStore;
use desksteer::policy::{policy_for, Policy};

/// One canned answer of the fake endpoint.
pub enum Reply {
    /// HTTP 200 with a chunked body. Every piece is written and flushed on its own, `pause_ms` apart. With
    /// `finish: false` the body is left open and the server waits for the client to close the connection.
    Sse { pieces: Vec<Vec<u8>>, pause_ms: u64, finish: bool },
    /// an error status with a plain body
    Status(u16, &'static str),
}

#[derive(Clone, Debug)]
pub struct Request {
    /// which connection carried the request (counted from 1; connections that never send a request count too)
    pub connection: usize,
    pub head: String,
    pub body: Vec<u8>,
}

#[derive(Default)]
struct State {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<Request>>,
    connections: AtomicUsize,
    hung_up: AtomicUsize,
}

/// A model endpoint that answers each request with the next canned reply.
pub struct Endpoint {
    pub port: u16,
    state: Arc<State>,
}

impl Endpoint {
    pub fn serve(replies: Vec<Reply>) -> Endpoint {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let port = listener.local_addr().expect("local address").port();
        let state = Arc::new(State { replies: Mutex::new(replies.into()), ..State::default() });
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                let connection = state.connections.fetch_add(1, Ordering::SeqCst) + 1;
                std::thread::spawn(move || serve_connection(stream, connection, &state));
            }
        });
        Endpoint { port, state }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.state.requests.lock().unwrap().clone()
    }

    /// Wait until `n` replies were ended by the client closing the connection.
    pub fn wait_hung_up(&self, n: usize) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if self.state.hung_up.load(Ordering::SeqCst) >= n {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

/// head and body of one request, or None when the connection closes before a request arrives
fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some((head, body))
}

fn serve_connection(mut stream: TcpStream, connection: usize, state: &State) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    while let Some((head, body)) = read_request(&mut stream) {
        state.requests.lock().unwrap().push(Request { connection, head, body });
        let reply = state.replies.lock().unwrap().pop_front();
        match reply {
            None => {
                let _ = stream.write_all(b"HTTP/1.1 500 No Reply Left\r\nContent-Length: 0\r\n\r\n");
            }
            Some(Reply::Status(code, text)) => {
                let _ = write!(stream, "HTTP/1.1 {code} Canned\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{text}", text.len());
            }
            Some(Reply::Sse { pieces, pause_ms, finish }) => {
                let mut sent = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
                for piece in pieces {
                    sent = sent.and_then(|_| write!(stream, "{:x}\r\n", piece.len())).and_then(|_| stream.write_all(&piece)).and_then(|_| stream.write_all(b"\r\n"));
                    sent = sent.and_then(|_| stream.flush());
                    std::thread::sleep(Duration::from_millis(pause_ms.max(1)));
                }
                if finish && sent.is_ok() {
                    sent = stream.write_all(b"0\r\n\r\n");
                }
                if sent.is_err() {
                    state.hung_up.fetch_add(1, Ordering::SeqCst); // the client left while the reply was being written
                    return;
                }
                if !finish {
                    let mut byte = [0u8; 1];
                    match stream.read(&mut byte) {
                        Ok(0) => state.hung_up.fetch_add(1, Ordering::SeqCst),
                        Err(e) if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => state.hung_up.fetch_add(1, Ordering::SeqCst),
                        _ => 0,
                    };
                    return;
                }
            }
        }
    }
}

/// One server-sent event carrying a piece of the reply text.
pub fn delta(text: &str) -> String {
    let choice = Json::obj([("index", Json::Int(0)), ("delta", Json::obj([("content", Json::from(text))]))]);
    format!("data: {}\n\n", Json::obj([("choices", Json::arr([choice]))]).dumps(false))
}

pub const USAGE: &str = "data: {\"choices\": [], \"usage\": {\"prompt_tokens\": 100, \"completion_tokens\": 20}}\n\n";
pub const DONE: &str = "data: [DONE]\n\n";

/// A complete reply: the text in deltas of `chars` characters, one event per HTTP chunk, then usage and the end mark.
pub fn sse_reply(text: &str, chars: usize) -> Reply {
    let all: Vec<char> = text.chars().collect();
    let mut pieces: Vec<Vec<u8>> = all.chunks(chars).map(|c| delta(&c.iter().collect::<String>()).into_bytes()).collect();
    pieces.push(USAGE.as_bytes().to_vec());
    pieces.push(DONE.as_bytes().to_vec());
    Reply::Sse { pieces, pause_ms: 0, finish: true }
}

/// An engine that talks to the fake endpoint; nothing is read from the environment.
pub fn engine(endpoint: &Endpoint) -> Engine {
    Engine::connect(&endpoint.url(), "test-model", "", Json::empty()).expect("the fake endpoint is up")
}

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

/// A fresh file for the fake Driver's log of tool calls.
pub fn log_file(test: &str) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!("desksteer-test-{}-{}-{test}.jsonl", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_file(&path);
    path
}

/// The command that starts the fake Driver (never the real one).
pub fn fake_driver_cmd(log: &std::path::Path) -> String {
    format!("python3 '{}' --log '{}'", fixture("fake_driver.py").display(), log.display())
}

/// The fake Driver (with `options`) as a Driver that was found, of the kind given: the session and `Driver::start`
/// start it the way they start that kind, and it never is the real one.
pub fn fake_found(log: &std::path::Path, options: &str, kind: Kind) -> Found {
    Found { kind, args: shell_split(&format!("{} {options}", fake_driver_cmd(log))).expect("a command line"), there: true }
}

/// A stand-in for the keychain: the keys are kept in memory, and every copy of it sees the same ones. While
/// `refuses` is set it does nothing and says that it did not allow it; `read` counts how often a key was read.
#[derive(Clone, Default)]
pub struct Keys {
    kept: Arc<Mutex<BTreeMap<String, String>>>,
    pub refuses: Arc<AtomicBool>,
    pub read: Arc<AtomicUsize>,
}

/// What the stand-in says when it refuses.
pub const REFUSED: &str = "the stand-in did not allow it";

impl Keys {
    /// What is kept: account and key each.
    pub fn kept(&self) -> Vec<(String, String)> {
        self.kept.lock().unwrap().iter().map(|(account, key)| (account.clone(), key.clone())).collect()
    }

    fn allows(&self) -> Result<(), String> {
        if self.refuses.load(Ordering::SeqCst) { Err(REFUSED.to_string()) } else { Ok(()) }
    }
}

impl KeyStore for Keys {
    fn has(&self, account: &str) -> bool {
        self.kept.lock().unwrap().contains_key(account)
    }

    fn get(&self, account: &str) -> Result<Option<String>, String> {
        self.allows()?;
        self.read.fetch_add(1, Ordering::SeqCst);
        Ok(self.kept.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, key: &str) -> Result<(), String> {
        self.allows()?;
        self.kept.lock().unwrap().insert(account.to_string(), key.to_string());
        Ok(())
    }

    fn forget(&self, account: &str) -> Result<(), String> {
        self.allows()?;
        self.kept.lock().unwrap().remove(account);
        Ok(())
    }
}

/// The fake Driver whose sign-up window changes after the first read without a picture (`fake_driver.CHANGES`).
pub fn fake_driver_that_changes(log: &std::path::Path, how: Option<&str>) -> Driver {
    fake_driver_with(log, how, None)
}

/// The same, and with `focus` its sign-up window says which element has the focus when nothing changed.
pub fn fake_driver_with(log: &std::path::Path, how: Option<&str>, focus: Option<i64>) -> Driver {
    let cmd = fake_driver_cmd(log) + &how.map(|how| format!(" --changes {how}")).unwrap_or_default() + &focus.map(|i| format!(" --focus {i}")).unwrap_or_default();
    Driver::with_hidden(Some(&cmd), machine()).expect("the fake Driver starts")
}

/// The tool calls the fake Driver received so far: `{"tool": ..., "args": {...}}` each.
pub fn calls(log: &std::path::Path) -> Vec<Json> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines().map(|l| Json::parse(l).expect("a JSON line in the log")).collect()
}

/// The calls as short texts, for readable assertions: `click {"pid": 4242, ...}`.
pub fn call_lines(log: &std::path::Path) -> Vec<String> {
    calls(log).iter().map(|c| format!("{} {}", c.str_at("tool").unwrap_or("?"), c.get("args").unwrap_or(&Json::Null).dumps(false))).collect()
}

/// The invented serial number and hardware UUID the fake Driver's window shows (`fake_driver.MACHINE`). The tests
/// give them to the client as the machine's; the real ones are never looked up by the library tests.
pub fn machine() -> Vec<String> {
    expected().get("machine").expect("machine").items().iter().map(Json::py_str).collect()
}

/// What no request to the model may contain: the invented identifiers, the start of each, and the value of the row
/// that is hidden by its name.
pub fn secret() -> Vec<String> {
    expected().get("secret").expect("secret").items().iter().map(Json::py_str).collect()
}

/// The fake Driver, started with the invented identifiers as the strings to hide.
pub fn fake_driver(log: &std::path::Path) -> Driver {
    Driver::with_hidden(Some(&fake_driver_cmd(log)), machine()).expect("the fake Driver starts")
}

/// A task or a reply of scenarios.json with the invented identifiers and password in place of `{serial}`, `{uuid}`
/// and `{password}`.
pub fn fill(text: &str) -> String {
    let ids = machine();
    text.replace("{serial}", &ids[0]).replace("{uuid}", &ids[1]).replace("{password}", &password())
}

/// The invented value of the fake window's password field (`fake_driver.PASSWORD`).
pub fn password() -> String {
    expected().str_at("password").expect("password").to_string()
}

/// One of the fake Driver's windows: "PID:WINDOW_ID", or the first one.
pub fn window_of(drv: &mut Driver, want: Option<&str>) -> Win {
    let ws = drv.windows().unwrap();
    let id = |w: &Json| format!("{}:{}", w.get("pid").unwrap().py_str(), w.get("window_id").unwrap().py_str());
    let w = want.map_or(&ws[0], |want| ws.iter().find(|w| id(w) == want).unwrap_or_else(|| panic!("no window {want}")));
    Win::new(w, &drv.hidden).unwrap()
}

/// The policy of an app, with more key combinations allowed and confirmations on or off.
pub fn rules_of(bundle: &str, allow: Option<&Json>, confirm: bool) -> Policy {
    let mut policy = Policy { confirm, ..policy_for(bundle) };
    policy.combos.extend(allow.map(Json::items).unwrap_or_default().iter().filter_map(Json::as_str).map(str::to_string));
    policy
}

/// An answer as scenarios.json writes it.
pub fn answer(name: &str) -> Answer {
    match name {
        "proceed" => Answer::Proceed,
        "decline" => Answer::Decline,
        "stop" => Answer::Stop,
        other => panic!("no such answer: {other}"),
    }
}

/// What `tests/fixtures/expected.py` wrote: the Python prototype's answers.
pub fn expected() -> Json {
    Json::parse(include_str!("../fixtures/expected.json")).expect("expected.json")
}

pub fn scenario(name: &str) -> Json {
    let all = Json::parse(include_str!("../fixtures/scenarios.json")).expect("scenarios.json");
    all.items().iter().find(|s| s.str_at("name") == Some(name)).unwrap_or_else(|| panic!("no scenario {name}")).clone()
}

const CLOCK: [&str; 8] = ["read_ms", "first_token_ms", "end_ms", "wall_ms", "first_action_ms", "waited_ms", "held_ms", "paced_ms"];

/// A record without its clock readings (as expected.py does it): durations become "ms", per-command times go.
pub fn norm(record: &Json) -> Json {
    let Json::Obj(pairs) = record else { return record.clone() };
    Json::Obj(
        pairs
            .iter()
            .filter(|(k, _)| k != "got_ms" && k != "exec_ms")
            .map(|(k, v)| {
                let v = match v {
                    Json::Int(_) | Json::Float(_) if CLOCK.contains(&k.as_str()) => Json::from("ms"),
                    Json::Arr(items) if k == "cmds" => Json::arr(items.iter().map(norm)),
                    other => other.clone(),
                };
                (k.clone(), v)
            })
            .collect(),
    )
}

/// Everything one run of the loop produced, in the shape of expected.json's scenario records.
pub struct Ran {
    pub events: Vec<Json>,
    pub prompts: Vec<String>,
    /// every request body the endpoint received, whole
    pub bodies: Vec<String>,
    /// what the user was asked, and what had happened by then: `{"need", "requests", "calls"}` each; `None` for the
    /// scenarios that name no window (their record has no such part)
    pub asked: Option<Vec<Json>>,
    pub calls: Vec<Json>,
    pub result: TaskResult,
    pub drops: u32,
    /// for the scenarios with a hold: which of "held_ms" and "waited_ms" the result carries
    pub clock: Option<Vec<String>>,
}

impl Ran {
    /// The events as short texts: `command click #af`, `turn 1`, `end done`.
    pub fn outline(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| {
                let kind = e.str_at("event").unwrap_or("?");
                match kind {
                    "turn" | "reply" => format!("{kind} {}", e.get("turn").map(Json::py_str).unwrap_or_default()),
                    "command" => format!("command {} [{}]", e.str_at("line").unwrap_or(""), e.str_at("kind").unwrap_or("")),
                    "need" => format!("need {} {:?}", e.str_at("need").unwrap_or(""), e.str_at("name").unwrap_or("")),
                    "need_end" => format!("need_end {}", e.str_at("answer").unwrap_or("")),
                    "hold" | "hold_end" => kind.to_string(),
                    "said" => format!("said {:?}", e.str_at("text").unwrap_or("")),
                    _ => format!("{kind} {}", e.str_at("stop").unwrap_or("")),
                }
            })
            .collect()
    }

    /// The record in the shape expected.py writes for a scenario.
    pub fn record(&self) -> Json {
        let r = &self.result;
        let mut record = Json::obj([
            ("events", Json::arr(self.events.iter().cloned())),
            ("prompts", Json::arr(self.prompts.iter().map(|p| Json::from(p.as_str())))),
            ("calls", Json::arr(self.calls.iter().cloned())),
            ("turns", Json::arr(r.turns.iter().map(norm))),
            (
                "result",
                Json::obj([
                    ("stop", Json::from(r.stop.as_str())),
                    ("n_turns", Json::from(r.n_turns)),
                    ("actions", Json::Int(r.actions)),
                    ("refused", Json::Int(r.refused)),
                    ("done_said", Json::from(r.done_said.clone())),
                    ("fail_said", Json::from(r.fail_said.clone())),
                ]),
            ),
            ("drops", Json::Int(self.drops as i64)),
        ]);
        if let Some(clock) = &self.clock {
            record.set("clock", Json::arr(clock.iter().map(|k| Json::from(k.as_str()))));
        }
        if let Some(asked) = &self.asked {
            record.set("asked", Json::arr(asked.iter().cloned()));
        }
        record
    }
}

/// Run one scenario of scenarios.json: the loop against the fake Driver and the fake endpoint.
pub fn run_scenario(name: &str) -> Ran {
    let sc = scenario(name);
    let log = log_file(&format!("scenario-{name}"));
    let endpoint = Endpoint::serve(sc.get("replies").unwrap().items().iter().map(|r| sse_reply(&fill(r.as_str().unwrap()), 5)).collect());
    let mut drv = fake_driver_with(&log, sc.str_at("changes"), sc.get("focus").and_then(Json::as_i64));
    let mut win = window_of(&mut drv, sc.str_at("window"));
    let mut eng = engine(&endpoint);
    let policy = rules_of(sc.str_at("bundle").unwrap(), sc.get("allow"), sc.get("confirm").is_some_and(Json::truthy));
    // "hold": what the loop is told each time it asks whether the user is using the computer (then: no);
    // "inbox": what it gets each time it asks for a new instruction (then: nothing)
    let holds: std::cell::RefCell<VecDeque<bool>> = std::cell::RefCell::new(sc.get("hold").map(Json::items).unwrap_or_default().iter().map(Json::truthy).collect());
    let mut said: VecDeque<Option<String>> = sc.get("inbox").map(Json::items).unwrap_or_default().iter().map(|t| t.as_str().map(fill)).collect();
    let hold = || holds.borrow_mut().pop_front().unwrap_or(false);
    let mut inbox = || said.pop_front().flatten();
    let hooks = Hooks {
        hold: if sc.has("hold") { Some(&hold) } else { None },
        inbox: if sc.has("inbox") { Some(&mut inbox) } else { None },
        pace_ms: sc.get("pace_ms").and_then(Json::as_i64).unwrap_or(0) as u64,
        instant: None,
        ahead: None,
        short: false,
    };
    let was_held = std::cell::Cell::new(false);
    let stop_when_held = sc.get("stop_when_held").is_some_and(Json::truthy);
    let stop_after = sc.get("stop_after_commands").and_then(Json::as_i64);
    let commands = std::cell::Cell::new(0i64);
    let mut events = Vec::new();
    // the user's answers, in order; without the key the loop gets no callback and uses its own default
    let mut answers: Option<VecDeque<Answer>> = sc.get("answers").map(|a| a.items().iter().map(|x| answer(x.as_str().unwrap())).collect());
    let has_answers = answers.is_some();
    let mut asked: Vec<Json> = Vec::new();
    let was_asked = std::cell::Cell::new(false);
    let stop_when_asked = sc.get("stop_when_asked").is_some_and(Json::truthy);
    let mut on_need = |need: &Need| {
        was_asked.set(true);
        asked.push(Json::obj([("need", need.to_json()), ("requests", Json::from(endpoint.requests().len())), ("calls", Json::from(calls(&log).len()))]));
        answers.as_mut().and_then(VecDeque::pop_front).unwrap_or_else(|| panic!("{name}: the loop asked for more answers than the scenario gives"))
    };
    let result = run_task_with(
        &mut eng,
        &mut drv,
        &mut win,
        &policy,
        &fill(sc.str_at("task").unwrap()),
        None,
        &mut |kind, data| {
            let mut event = Json::obj([("event", Json::from(kind))]);
            if let Json::Obj(pairs) = norm(data) {
                pairs.into_iter().for_each(|(k, v)| event.set(&k, v));
            }
            events.push(event);
            if kind == "command" {
                commands.set(commands.get() + 1);
            }
            if kind == "hold" {
                was_held.set(true);
            }
        },
        &|| stop_after.is_some_and(|n| commands.get() >= n) || (stop_when_asked && was_asked.get()) || (stop_when_held && was_held.get()),
        if has_answers { Some(&mut on_need) } else { None },
        hooks,
    )
    .expect("the loop runs");
    drv.close();
    assert!(answers.is_none_or(|a| a.is_empty()), "{name}: answers were never asked for");
    assert!(holds.borrow().is_empty() && said.is_empty(), "{name}: hold answers or instructions were never asked for");
    let clock = sc.has("hold").then(|| [("held_ms", result.held_ms), ("waited_ms", result.waited_ms)].iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k.to_string()).collect());
    let prompts = endpoint
        .requests()
        .iter()
        .map(|r| {
            let body = Json::parse_bytes(&r.body).expect("a JSON request body");
            let content = body.get("messages").unwrap().items()[1].get("content").unwrap().items();
            content.last().unwrap().str_at("text").unwrap().to_string()
        })
        .collect();
    let bodies = endpoint.requests().iter().map(|r| String::from_utf8_lossy(&r.body).into_owned()).collect();
    let asked = sc.has("window").then_some(asked);
    let ran = Ran { events, prompts, bodies, asked, calls: calls(&log), result, drops: eng.drops, clock };
    let _ = std::fs::remove_file(&log);
    ran
}
