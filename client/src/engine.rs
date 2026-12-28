//! Streaming client for an OpenAI-compatible chat endpoint.
//!
//! ```text
//! DESKSTEER_ENDPOINT   base URL, default http://127.0.0.1:8000/v1
//! DESKSTEER_MODEL      model name sent in the request (required)
//! DESKSTEER_API_KEY    optional bearer token
//! DESKSTEER_EXTRA_BODY optional JSON object merged into every request, for example {"reasoning_effort": "none"} to turn thinking off
//! ```
//!
//! Port of `prototype/desksteer/engine.py`. The request body is byte for byte what the prototype sends. The connection
//! handling differs: the prototype keeps one connection plus a warm spare; here the HTTP library keeps the connection
//! of a reply that was read to its end, and a reply that is dropped early costs a new connection on the next turn.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::driver::hide;
use crate::json::Json;
use crate::panel::words;
use crate::text::{b64_encode, head, is_space, round1, strip};

pub const MAX_TOKENS: i64 = 300;
pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:8000/v1";
/// the prototype's socket timeout: for connecting and for every single read or write
const TIMEOUT: Duration = Duration::from_secs(120);
/// How long the test request of the set-up page may take, from the first byte sent to the answer's status.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// Characters of the server's own error message that a sentence about the test request carries.
pub const EXCERPT_MAX: usize = 120;
/// The picture the test request carries: 64 by 64 points, a dark square on a light ground. A task sends a picture of
/// the window with every request, so the test has to find out whether the model takes one.
pub const PROBE_JPEG: &[u8] = include_bytes!("probe.jpg");

/// What a reply stream yields.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// a piece of the reply text
    Delta(String),
    /// the token counts the endpoint reports
    Usage(Json),
    /// the reply is complete; always the last event
    End,
}

/// scheme, host, port and path of an endpoint URL, read the way the prototype reads them
fn split_endpoint(endpoint: &str) -> Result<(bool, String, u16, String), String> {
    let bad = || format!("the endpoint must be a URL like {DEFAULT_ENDPOINT}, got {endpoint:?}");
    let (scheme, rest) = endpoint.split_once("://").ok_or_else(bad)?;
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, tail) = rest.split_at(cut);
    let path = &tail[..tail.find(['?', '#']).unwrap_or(tail.len())];
    let hostport = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let (host, port) = match hostport.strip_prefix('[').and_then(|h| h.split_once(']')) {
        Some((h, after)) => (h, after.strip_prefix(':')),
        None => hostport.split_once(':').map_or((hostport, None), |(h, p)| (h, Some(p))),
    };
    // as in the prototype, anything that is not https is spoken to as plain http
    let tls = scheme.eq_ignore_ascii_case("https");
    let port = match port {
        Some(p) if !p.is_empty() => p.parse::<u16>().map_err(|_| bad())?,
        _ if tls => 443,
        _ => 80,
    };
    if host.is_empty() {
        return Err(bad());
    }
    Ok((tls, host.to_lowercase(), port, format!("{}/chat/completions", path.trim_end_matches('/'))))
}

/// The address a request goes to, from the parts of an endpoint URL.
fn url_of(tls: bool, host: &str, port: u16, path: &str) -> String {
    let bracketed = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    format!("{}://{}:{}{}", if tls { "https" } else { "http" }, bracketed, port, path)
}

/// `address` can be an endpoint as a person enters it: an http or https URL with a host.
pub fn is_endpoint(address: &str) -> bool {
    let address = address.trim();
    let web = address.split_once("://").is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"));
    web && split_endpoint(address).is_ok()
}

/// `DESKSTEER_EXTRA_BODY`: the JSON object that is merged into every request (left out: an empty one).
pub fn extra_body() -> Result<Json, String> {
    match Json::parse(&std::env::var("DESKSTEER_EXTRA_BODY").unwrap_or_else(|_| "{}".to_string())) {
        Ok(extra @ Json::Obj(_)) => Ok(extra),
        Ok(_) => Err("DESKSTEER_EXTRA_BODY must be a JSON object".into()),
        Err(e) => Err(format!("DESKSTEER_EXTRA_BODY is not valid JSON: {e}")),
    }
}

pub struct Engine {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub model: String,
    /// the model the short questions go to ([`crate::short`]), when it is not `model`
    pub short_model: Option<String>,
    url: String,
    auth: Option<String>,
    extra: Vec<(String, Json)>,
    agent: ureq::Agent,
    /// requests that had to be sent a second time
    pub reconnects: u32,
    /// replies that were dropped before their end
    pub drops: u32,
}

impl Engine {
    /// Arguments override the environment. Fails when no model is named or the endpoint cannot be reached.
    pub fn new(endpoint: Option<&str>, model: Option<&str>, api_key: Option<&str>) -> Result<Engine, String> {
        let pick = |arg: Option<&str>, var: &str, default: &str| match arg {
            Some(v) if !v.is_empty() => v.to_string(),
            _ => std::env::var(var).unwrap_or_else(|_| default.to_string()),
        };
        Engine::connect(&pick(endpoint, "DESKSTEER_ENDPOINT", DEFAULT_ENDPOINT), &pick(model, "DESKSTEER_MODEL", ""), &pick(api_key, "DESKSTEER_API_KEY", ""), extra_body()?)
    }

    /// The same without the environment: every setting is given. `extra` is a JSON object merged into each request.
    pub fn connect(endpoint: &str, model: &str, api_key: &str, extra: Json) -> Result<Engine, String> {
        let (tls, host, port, path) = split_endpoint(endpoint)?;
        if model.is_empty() {
            return Err("set DESKSTEER_MODEL (or pass --model): the model name your endpoint serves".into());
        }
        let Json::Obj(extra) = extra else { return Err("the extra request body must be a JSON object".into()) };
        // The prototype opens its connection here, so an endpoint that is down is reported before anything touches
        // the desktop. The HTTP library connects on the first request; this plain connection keeps the early failure.
        let reachable = (host.as_str(), port).to_socket_addrs().map_err(|e| e.to_string()).and_then(|addrs| {
            let mut last = "no address".to_string();
            for addr in addrs {
                match TcpStream::connect_timeout(&addr, TIMEOUT) {
                    Ok(_) => return Ok(()),
                    Err(e) => last = e.to_string(),
                }
            }
            Err(last)
        });
        if let Err(e) = reachable {
            return Err(format!("cannot connect to the endpoint {host}:{port}: {e}"));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false) // the status is checked here, with the start of the body in the message
            .max_redirects(0) // the prototype does not follow redirects
            .proxy(None) // nor does it read proxy settings from the environment
            .timeout_connect(Some(TIMEOUT))
            .timeout_per_read(Some(TIMEOUT))
            .timeout_per_write(Some(TIMEOUT))
            .build();
        Ok(Engine {
            url: url_of(tls, &host, port, &path),
            auth: if api_key.is_empty() { None } else { Some(format!("Bearer {api_key}")) },
            agent: ureq::Agent::new_with_config(config),
            tls,
            host,
            port,
            path,
            model: model.to_string(),
            short_model: None,
            extra,
            reconnects: 0,
            drops: 0,
        })
    }

    /// Whether this is the engine that [`Engine::connect`] would make from these.
    pub fn is_for(&self, endpoint: &str, model: &str, api_key: &str) -> bool {
        let auth = (!api_key.is_empty()).then(|| format!("Bearer {api_key}"));
        split_endpoint(endpoint).is_ok_and(|(tls, host, port, path)| url_of(tls, &host, port, &path) == self.url) && self.model == model && self.auth == auth
    }

    /// The request body of one turn: the system prompt, then the screenshot (when there is one) and the text.
    pub fn body(&self, system: &str, text: &str, jpeg: Option<&[u8]>) -> Vec<u8> {
        let s = Json::from;
        let mut content = Vec::new();
        if let Some(jpeg) = jpeg.filter(|j| !j.is_empty()) {
            let url = format!("data:image/jpeg;base64,{}", b64_encode(jpeg));
            content.push(Json::obj([("type", s("image_url")), ("image_url", Json::obj([("url", Json::from(url))]))]));
        }
        content.push(Json::obj([("type", s("text")), ("text", s(text))]));
        let messages = [Json::obj([("role", s("system")), ("content", s(system))]), Json::obj([("role", s("user")), ("content", Json::Arr(content))])];
        let mut body = Json::obj([
            ("model", s(&self.model)),
            ("messages", Json::arr(messages)),
            ("stream", Json::Bool(true)),
            ("stream_options", Json::obj([("include_usage", Json::Bool(true))])),
            ("temperature", Json::Int(0)),
            ("max_tokens", Json::Int(MAX_TOKENS)),
        ]);
        for (k, v) in &self.extra {
            body.set(k, v.clone());
        }
        body.dumps(true).into_bytes()
    }

    /// The request body of one short question ([`crate::short`]): text only, a reply of one line and of at most
    /// `max_tokens` tokens, without thinking (a reply that begins with thoughts would end at their first line break).
    /// It goes to `short_model` when one is set. The members of `DESKSTEER_EXTRA_BODY` are merged in as in
    /// [`Engine::body`].
    pub fn body_short(&self, system: &str, text: &str, max_tokens: i64) -> Vec<u8> {
        let s = Json::from;
        let content = vec![Json::obj([("type", s("text")), ("text", s(text))])];
        let messages = [Json::obj([("role", s("system")), ("content", s(system))]), Json::obj([("role", s("user")), ("content", Json::Arr(content))])];
        let mut body = Json::obj([
            ("model", s(self.short_model.as_deref().unwrap_or(&self.model))),
            ("messages", Json::arr(messages)),
            ("stream", Json::Bool(true)),
            ("stream_options", Json::obj([("include_usage", Json::Bool(true))])),
            ("temperature", Json::Int(0)),
            ("max_tokens", Json::Int(max_tokens)),
            ("stop", Json::arr([s("\n")])),
            ("reasoning_effort", s("none")),
            ("seed", Json::Int(0)),
        ]);
        for (k, v) in &self.extra {
            body.set(k, v.clone());
        }
        body.dumps(true).into_bytes()
    }

    /// Send one request. The stream yields deltas and usage and ends with [`Event::End`]; the caller may stop early
    /// and hand the stream to [`Engine::drop_stream`].
    pub fn stream(&mut self, body: &[u8]) -> Result<Stream, String> {
        let mut attempt = 0;
        let response = loop {
            let mut request = self.agent.post(&self.url).header("Content-Type", "application/json");
            if let Some(auth) = &self.auth {
                request = request.header("Authorization", auth);
            }
            match request.send(body) {
                Ok(r) => break r,
                Err(e) if attempt > 0 => return Err(format!("endpoint request failed: {e}")),
                Err(_) => {
                    // a kept connection may have gone stale: once more
                    attempt += 1;
                    self.reconnects += 1;
                }
            }
        };
        let status = response.status().as_u16();
        let mut reader = response.into_body().into_reader();
        if status != 200 {
            let mut start = Vec::new();
            let _ = reader.by_ref().take(300).read_to_end(&mut start);
            // a server may repeat the key it was sent: it is in no message made here
            let key = self.auth.as_deref().and_then(|auth| auth.strip_prefix("Bearer ")).unwrap_or("").to_string();
            return Err(format!("endpoint HTTP {status}: {}", hide(&String::from_utf8_lossy(&start), &[key])));
        }
        Ok(Stream { reader: BufReader::new(Box::new(reader)), pending: VecDeque::new(), finished: false })
    }

    /// Give up a reply before its end. The connection is closed, so the endpoint stops generating.
    pub fn drop_stream(&mut self, stream: Stream) {
        self.drops += 1;
        drop(stream);
    }
}

/// The server's own error message in the body of an answer: `error.message`, `error`, `message` or `detail` of a
/// JSON body when one of them is a text, else the body as it came. One line, without the key, cut to
/// [`EXCERPT_MAX`] characters (the key goes before the cut: a cut may not leave half of it standing).
fn excerpt(body: &str, key: &str) -> String {
    let json = Json::parse(body).unwrap_or(Json::Null);
    let said = [json.get("error").and_then(|e| e.get("message")), json.get("error"), json.get("message"), json.get("detail")];
    let text = said.into_iter().flatten().find_map(Json::as_str).map(str::to_string).or_else(|| cut_message(body)).unwrap_or_else(|| body.to_string());
    let line = text.split(is_space).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    head(&hide(&line, &[key.to_string()]), EXCERPT_MAX).to_string()
}

/// The message of a JSON body that was cut before its end (a task keeps only the start of an error body): what
/// follows `"message":` up to the closing quote or the cut. `None`: the body has no such member.
fn cut_message(body: &str) -> Option<String> {
    let rest = &body[body.find("\"message\"")? + 9..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let (mut out, mut chars) = (String::new(), rest.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 't' | 'r') => out.push(' '),
                Some('u') => {
                    let code: String = chars.by_ref().take(4).collect();
                    out.push(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32).unwrap_or(' '));
                }
                Some(other) => out.push(other),
                None => break,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

/// The server's own words in the start of an error body, as [`Engine::stream`] puts it into its error: one line,
/// cut to [`EXCERPT_MAX`] characters. The key was taken out where the error was made.
pub fn server_words(body_start: &str) -> String {
    excerpt(body_start, "")
}

/// The body of an answer says that the trouble is the picture: the model takes none.
pub fn about_pictures(body: &str) -> bool {
    let body = body.to_lowercase();
    ["image", "picture", "multimodal", "multi-modal", "multi modal", "vision", "modalit"].iter().any(|said| body.contains(said))
}

/// The body of an answer says that the server does not know the model.
fn model_unknown(body: &str) -> bool {
    let body = body.to_lowercase();
    body.contains("model_not_found") || (body.contains("model") && ["not found", "does not exist", "unknown", "no such", "not a valid", "invalid model"].iter().any(|said| body.contains(said)))
}

/// The test request of the set-up page: one small request that is not streamed, with the values as given and
/// nothing from the environment. It carries a small picture ([`PROBE_JPEG`]), as every request of a task carries
/// one of the window. `Ok`: the server answered 200. `Err`: a sentence for the person that says what is in the way.
/// When the server refuses the request, the same request without the picture tells whether the picture was the
/// reason. The key is in no sentence.
pub fn probe(endpoint: &str, model: &str, key: Option<&str>) -> Result<(), String> {
    probe_within(endpoint, model, key, PROBE_TIMEOUT)
}

/// [`probe`] with the time the request may take.
pub fn probe_within(endpoint: &str, model: &str, key: Option<&str>, timeout: Duration) -> Result<(), String> {
    let (address, model, key) = (endpoint.trim(), model.trim(), key.map_or("", str::trim));
    let (tls, host, port, path) = split_endpoint(address).ok().filter(|_| is_endpoint(address)).ok_or(words::BAD_ADDRESS)?;
    if model.is_empty() {
        return Err(words::NO_MODEL_NAME.to_string());
    }
    let shown = hide(address, &[key.to_string()]);
    let started = Instant::now();
    let url = url_of(tls, &host, port, &path);
    // one request, with or without the picture, within the time that is left; the status and the start of the body
    let send = |picture: bool, within: Duration| -> Result<(u16, String), String> {
        let config = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).proxy(None).timeout_global(Some(within)).build();
        let text = Json::obj([("type", Json::from("text")), ("text", Json::from("Hi"))]);
        let content = if picture {
            let url = format!("data:image/jpeg;base64,{}", b64_encode(PROBE_JPEG));
            Json::arr([Json::obj([("type", Json::from("image_url")), ("image_url", Json::obj([("url", Json::from(url))]))]), text])
        } else {
            Json::from("Hi")
        };
        let message = Json::obj([("role", Json::from("user")), ("content", content)]);
        let body = Json::obj([("model", Json::from(model)), ("messages", Json::arr([message])), ("max_tokens", Json::Int(1)), ("stream", Json::Bool(false))]);
        let mut request = ureq::Agent::new_with_config(config).post(&url).header("Content-Type", "application/json");
        if !key.is_empty() {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }
        let response = match request.send(body.dumps(true).as_bytes()) {
            Ok(response) => response,
            Err(ureq::Error::Timeout(_)) => return Err(words::no_answer_in_time(&shown, timeout.as_secs())),
            Err(_) => return Err(words::cannot_reach(&shown)),
        };
        let status = response.status().as_u16();
        let mut start = Vec::new();
        if status != 200 {
            let _ = response.into_body().into_reader().take(4000).read_to_end(&mut start);
        }
        Ok((status, String::from_utf8_lossy(&start).into_owned()))
    };
    let (status, body) = send(true, timeout)?;
    if status == 200 {
        return Ok(());
    }
    if status == 401 || status == 403 {
        return Err(if key.is_empty() { words::KEY_NEEDED } else { words::KEY_NOT_ACCEPTED }.to_string());
    }
    let said = excerpt(&body, key);
    if status == 404 || model_unknown(&body) {
        return Err(words::not_known_to_server(&said));
    }
    // refused: was it the picture? The same request without one says so, when there is time left for it
    let left = timeout.saturating_sub(started.elapsed());
    if matches!(status, 400 | 413 | 415 | 422 | 500 | 501) && left >= Duration::from_secs(1) && matches!(send(false, left), Ok((200, _))) {
        return Err(words::no_pictures(&said));
    }
    Err(words::server_answered(status, &said))
}

/// One reply as it arrives. Dropping the stream before [`Event::End`] closes the connection.
pub struct Stream {
    reader: BufReader<Box<dyn Read>>,
    pending: VecDeque<Event>,
    finished: bool,
}

impl Stream {
    /// Read lines until one carries events or the reply ends.
    fn fill(&mut self) -> Result<(), String> {
        while self.pending.is_empty() {
            let mut line = Vec::new();
            if self.reader.read_until(b'\n', &mut line).map_err(|e| format!("endpoint stream broke: {e}"))? == 0 {
                break;
            }
            let Some(data) = line.strip_prefix(b"data:") else { continue };
            let data = data.trim_ascii();
            if data == b"[DONE]" {
                // read the rest, so that the connection can be used for the next turn
                let _ = std::io::copy(&mut self.reader, &mut std::io::sink());
                break;
            }
            let j = Json::parse_bytes(data).map_err(|e| format!("endpoint sent a line that is not JSON: {e}"))?;
            if !matches!(j, Json::Obj(_)) {
                return Err("endpoint sent a line that is not a JSON object".into());
            }
            if let Some(usage) = j.get("usage").filter(|u| u.truthy()) {
                self.pending.push_back(Event::Usage(usage.clone()));
            }
            for choice in j.get("choices").map(Json::items).unwrap_or_default() {
                match choice.get("delta").and_then(|d| d.get("content")) {
                    Some(Json::Str(t)) if !t.is_empty() => self.pending.push_back(Event::Delta(t.clone())),
                    Some(other) if other.truthy() => return Err("endpoint sent content that is not text".into()),
                    _ => {}
                }
            }
        }
        if self.pending.is_empty() {
            self.pending.push_back(Event::End);
        }
        Ok(())
    }
}

impl Iterator for Stream {
    type Item = Result<Event, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        if self.pending.is_empty() {
            if let Err(e) = self.fill() {
                self.finished = true;
                return Some(Err(e));
            }
        }
        let event = self.pending.pop_front()?;
        self.finished = event == Event::End;
        Some(Ok(event))
    }
}

/// What a line handler made of one line of the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// not a command
    Other,
    /// counted as a command
    Command,
    /// counted as a command, and the reply must not be read any further: the connection is dropped, as at the limit
    Cut,
}

impl From<bool> for Line {
    fn from(counted: bool) -> Line {
        if counted {
            Line::Command
        } else {
            Line::Other
        }
    }
}

/// Send one request and call `on_line(line, ms)` for every complete line as it arrives; stop after `limit` commands.
///
/// `on_line` says what the line was: a [`Line`], or simply true when it counted as a command; an error from it ends
/// the request. `ms` is a function giving milliseconds since the request started. The returned record holds what the
/// prototype records per request.
pub fn ask<L: Into<Line>>(eng: &mut Engine, body: &[u8], limit: usize, on_line: &mut dyn FnMut(&str, &dyn Fn() -> f64) -> Result<L, String>) -> Result<Json, String> {
    let t0 = Instant::now();
    let ms = move || round1(t0.elapsed().as_secs_f64() * 1000.0);
    let mut rec = Json::obj([("body_bytes", Json::from(body.len())), ("raw", Json::from("")), ("lines", Json::Int(0))]);
    let (mut raw, mut buf, mut n, mut cut) = (String::new(), String::new(), 0usize, false);
    let mut stream = eng.stream(body)?;
    for event in stream.by_ref() {
        match event? {
            Event::Usage(v) => rec.set("usage", v),
            Event::Delta(v) => {
                if !rec.has("first_token_ms") {
                    rec.set("first_token_ms", Json::from(ms()));
                }
                raw.push_str(&v);
                buf.push_str(&v);
                while !cut {
                    let Some(i) = buf.find('\n') else { break };
                    let line: String = buf.drain(..=i).collect();
                    let line = &line[..line.len() - 1];
                    if !strip(line).is_empty() {
                        let took: Line = on_line(line, &ms)?.into();
                        n += (took != Line::Other) as usize;
                        cut = n >= limit || took == Line::Cut;
                    }
                }
                if cut {
                    break;
                }
            }
            Event::End => {
                if !strip(&buf).is_empty() && !cut {
                    n += (on_line(&buf, &ms)?.into() != Line::Other) as usize;
                }
            }
        }
    }
    rec.set("raw", Json::from(raw));
    rec.set("end_ms", Json::from(ms()));
    rec.set("cut", Json::Bool(cut));
    rec.set("lines", Json::from(n));
    if cut {
        eng.drop_stream(stream);
    }
    Ok(rec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_urls() {
        let ok = |s: &str| split_endpoint(s).unwrap();
        assert_eq!(ok("http://127.0.0.1:8000/v1"), (false, "127.0.0.1".into(), 8000, "/v1/chat/completions".into()));
        assert_eq!(ok("https://API.example.com/v1/"), (true, "api.example.com".into(), 443, "/v1/chat/completions".into()));
        assert_eq!(ok("http://example.com"), (false, "example.com".into(), 80, "/chat/completions".into()));
        assert_eq!(ok("http://user:pw@example.com:81/a/b?x=1#f"), (false, "example.com".into(), 81, "/a/b/chat/completions".into()));
        assert_eq!(ok("http://[::1]:8000/v1"), (false, "::1".into(), 8000, "/v1/chat/completions".into()));
        assert!(split_endpoint("127.0.0.1:8000/v1").is_err());
        assert!(split_endpoint("http://:8000/v1").is_err());
        assert!(split_endpoint("http://host:port/v1").is_err());
    }
}
