//! The streaming client against a fake endpoint: a listener on a local port that answers with canned replies.

mod common;

use std::time::{Duration, Instant};

use common::{delta, engine, expected, sse_reply, Endpoint, Reply, DONE, USAGE};
use desksteer::engine::{about_pictures, ask, is_endpoint, probe, probe_within, server_words, Engine, Event, Line, EXCERPT_MAX, PROBE_JPEG, PROBE_TIMEOUT};
use desksteer::json::Json;
use desksteer::panel::words;

fn deltas(events: &[Event]) -> String {
    events.iter().filter_map(|e| if let Event::Delta(t) = e { Some(t.as_str()) } else { None }).collect()
}

#[test]
fn deltas_arrive_whole_when_the_reply_is_cut_at_any_byte() {
    // a reply as servers write it: a comment line, an event without content, a data line without the space, usage, the
    // end mark, and something after the end mark that must be ignored
    let text = [
        ": keep-alive\n\n",
        "data: {\"choices\": [{\"delta\": {\"role\": \"assistant\"}}]}\n\n",
        &delta("cli"),
        &delta("ck 10 20\ncl"),
        "event: note\n",
        &delta("ick #ab\nty"),
        &delta("pe \"日本 é 😀\"\n"),
        "data:{\"choices\":[{\"delta\":{\"content\":\"do\"}},{\"delta\":{\"content\":\"ne\"}}]}\n\n",
        "data: {\"choices\": [{\"delta\": {\"content\": \"\"}}, {\"delta\": {}}, {\"delta\": null}]}\n\n",
        USAGE,
        DONE,
        "data: {\"choices\": [{\"delta\": {\"content\": \"after the end\"}}]}\n\n",
    ]
    .concat();
    for size in [1, 2, 3, 7, 64, text.len()] {
        let pieces = text.as_bytes().chunks(size).map(<[u8]>::to_vec).collect();
        let endpoint = Endpoint::serve(vec![Reply::Sse { pieces, pause_ms: 0, finish: true }]);
        let mut eng = engine(&endpoint);
        let events: Vec<Event> = eng.stream(b"{}").unwrap().map(|e| e.unwrap()).collect();
        assert_eq!(deltas(&events), "click 10 20\nclick #ab\ntype \"日本 é 😀\"\ndone", "pieces of {size} bytes");
        assert_eq!(events.iter().filter(|e| matches!(e, Event::Delta(_))).count(), 6);
        let usage = Json::parse(r#"{"prompt_tokens": 100, "completion_tokens": 20}"#).unwrap();
        assert_eq!(events[events.len() - 2..], [Event::Usage(usage), Event::End], "usage, then the end, and nothing after it");
    }
}

#[test]
fn the_request_is_what_the_prototype_sends() {
    let endpoint = Endpoint::serve(vec![sse_reply("done\n", 5)]);
    let mut eng = Engine::connect(&endpoint.url(), "test-model", "secret-token", Json::empty()).unwrap();
    let body = eng.body("system text", "user text", Some(b"\xff\xd8\xff"));
    assert_eq!(eng.stream(&body).unwrap().last(), Some(Ok(Event::End)));
    let request = &endpoint.requests()[0];
    let head = request.head.to_ascii_lowercase();
    assert!(request.head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"), "{}", request.head);
    assert!(head.contains("\r\ncontent-type: application/json\r\n"));
    assert!(head.contains("\r\nauthorization: bearer secret-token\r\n"));
    assert_eq!(request.body, body);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        r#"{"model": "test-model", "messages": [{"role": "system", "content": "system text"}, {"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,/9j/"}}, {"type": "text", "text": "user text"}]}], "stream": true, "stream_options": {"include_usage": true}, "temperature": 0, "max_tokens": 300}"#
    );

    // byte for byte the body the Python prototype builds, with and without an image, with extra settings merged in
    let want = expected();
    let extra = Json::parse(r#"{"temperature": 0.2, "reasoning_effort": "none", "note": "é"}"#).unwrap();
    let with_extra = Engine::connect(&endpoint.url(), "test-model", "", extra).unwrap();
    let (system, text) = (want.str_at("system_prompt_6").unwrap(), format!("{} 日本", want.str_at("user_text").unwrap()));
    let body = with_extra.body(system, &text, Some(b"\xff\xd8 not a real picture \xff\xd9"));
    assert_eq!(String::from_utf8(body).unwrap(), want.str_at("body_with_image").unwrap());
    let plain = Engine::connect(&endpoint.url(), "m", "", Json::empty()).unwrap();
    assert_eq!(String::from_utf8(plain.body("s", "t", None)).unwrap(), want.str_at("body_without_image").unwrap());
    assert_eq!(plain.body("s", "t", Some(b"")), plain.body("s", "t", None), "an empty picture is no picture");
}

#[test]
fn ask_hands_over_lines_as_they_complete() {
    let endpoint = Endpoint::serve(vec![sse_reply("click 10 20\n\n  \nclick #ab\r\ntype \"a b\"\ndone", 4)]);
    let mut eng = engine(&endpoint);
    let mut lines = Vec::new();
    let rec = ask(&mut eng, b"{\"x\": 1}", 6, &mut |line, ms| {
        assert!(ms() >= 0.0);
        lines.push(line.to_string());
        Ok(line != "done")
    })
    .unwrap();
    // blank lines are skipped; the last line has no line end and arrives when the reply ends
    assert_eq!(lines, ["click 10 20", "click #ab\r", "type \"a b\"", "done"]);
    assert_eq!(rec.get("lines"), Some(&Json::Int(3)), "lines that counted as commands");
    assert_eq!(rec.get("cut"), Some(&Json::Bool(false)));
    assert_eq!(rec.str_at("raw"), Some("click 10 20\n\n  \nclick #ab\r\ntype \"a b\"\ndone"));
    assert_eq!(rec.get("body_bytes"), Some(&Json::Int(8)));
    assert_eq!(rec.get("usage").map(|u| u.dumps(false)).as_deref(), Some(r#"{"prompt_tokens": 100, "completion_tokens": 20}"#));
    assert!(rec.num_at("first_token_ms").unwrap() <= rec.num_at("end_ms").unwrap());
    let keys: Vec<&str> = if let Json::Obj(pairs) = &rec { pairs.iter().map(|(k, _)| k.as_str()).collect() } else { vec![] };
    assert_eq!(keys, ["body_bytes", "raw", "lines", "first_token_ms", "usage", "end_ms", "cut"]);
    assert_eq!(eng.drops, 0);
}

#[test]
fn an_error_status_is_an_error_with_the_start_of_the_body() {
    let endpoint = Endpoint::serve(vec![Reply::Status(503, "the model is still loading"), Reply::Status(404, ""), Reply::Status(201, "created")]);
    let mut eng = engine(&endpoint);
    assert_eq!(eng.stream(b"{}").err().as_deref(), Some("endpoint HTTP 503: the model is still loading"));
    assert_eq!(eng.stream(b"{}").err().as_deref(), Some("endpoint HTTP 404: "));
    assert_eq!(eng.stream(b"{}").err().as_deref(), Some("endpoint HTTP 201: created"), "anything but 200 is an error, as in the prototype");
    assert_eq!(endpoint.requests().len(), 3, "an error status is not retried");
    let failed = ask(&mut eng, b"{}", 6, &mut |_, _| Ok(true));
    assert!(failed.is_err(), "no reply left: {failed:?}");
}

#[test]
fn a_reply_can_be_dropped_mid_stream() {
    let open = Reply::Sse { pieces: vec![delta("click 1 2\n").into_bytes(), delta("click 3 4\n").into_bytes()], pause_ms: 0, finish: false };
    let endpoint = Endpoint::serve(vec![open, sse_reply("done\n", 5)]);
    let mut eng = engine(&endpoint);
    let mut stream = eng.stream(b"{}").unwrap();
    assert_eq!(stream.next(), Some(Ok(Event::Delta("click 1 2\n".into()))));
    assert_eq!(stream.next(), Some(Ok(Event::Delta("click 3 4\n".into()))));
    // the server keeps this reply open; dropping the stream closes the connection, which the server sees
    eng.drop_stream(stream);
    assert!(endpoint.wait_hung_up(1), "the endpoint saw the client close the connection");
    assert_eq!(eng.drops, 1);
    // the next request goes out on a new connection
    let events: Vec<Event> = eng.stream(b"{}").unwrap().map(|e| e.unwrap()).collect();
    assert_eq!(deltas(&events), "done\n");
    let requests = endpoint.requests();
    assert_ne!(requests[0].connection, requests[1].connection);
}

#[test]
fn ask_drops_the_reply_at_the_command_limit() {
    let lines = ["click 1 2\n", "this is prose\n", "click 3 4\n", "click 5 6\n", "click 7 8\n"];
    let open = Reply::Sse { pieces: lines.iter().map(|l| delta(l).into_bytes()).collect(), pause_ms: 0, finish: false };
    let endpoint = Endpoint::serve(vec![open]);
    let mut eng = engine(&endpoint);
    let mut seen = Vec::new();
    let rec = ask(&mut eng, b"{}", 2, &mut |line, _| {
        seen.push(line.to_string());
        Ok(line.starts_with("click"))
    })
    .unwrap();
    assert_eq!(seen, ["click 1 2", "this is prose", "click 3 4"], "nothing after the second command is handed over");
    assert_eq!((rec.get("cut"), rec.get("lines")), (Some(&Json::Bool(true)), Some(&Json::Int(2))));
    assert_eq!(rec.str_at("raw"), Some("click 1 2\nthis is prose\nclick 3 4\n"));
    assert!(!rec.has("usage"));
    assert_eq!(eng.drops, 1);
    assert!(endpoint.wait_hung_up(1), "the endpoint saw the client close the connection");
}

/// The line handler can end the reading itself: the reply is dropped after that line, as at the limit.
#[test]
fn ask_drops_the_reply_when_the_line_handler_says_so() {
    let lines = ["this is prose\n", "click 1 2\n", "click 3 4\n", "click 5 6\n"];
    let open = Reply::Sse { pieces: lines.iter().map(|l| delta(l).into_bytes()).collect(), pause_ms: 0, finish: false };
    let endpoint = Endpoint::serve(vec![open]);
    let mut eng = engine(&endpoint);
    let mut seen = Vec::new();
    let rec = ask(&mut eng, b"{}", 6, &mut |line, _| {
        seen.push(line.to_string());
        Ok(match line {
            "click 3 4" => Line::Cut,
            l if l.starts_with("click") => Line::Command,
            _ => Line::Other,
        })
    })
    .unwrap();
    assert_eq!(seen, ["this is prose", "click 1 2", "click 3 4"], "nothing after that line is handed over");
    assert_eq!((rec.get("cut"), rec.get("lines")), (Some(&Json::Bool(true)), Some(&Json::Int(2))));
    assert_eq!(eng.drops, 1);
    assert!(endpoint.wait_hung_up(1), "the endpoint saw the client close the connection");
    assert_eq!((Line::from(true), Line::from(false)), (Line::Command, Line::Other));
}

#[test]
fn an_error_from_the_line_handler_ends_the_request() {
    let endpoint = Endpoint::serve(vec![sse_reply("click 1 2\nclick 3 4\n", 5)]);
    let mut eng = engine(&endpoint);
    let mut seen = 0;
    let out = ask(&mut eng, b"{}", 6, &mut |_, _| {
        seen += 1;
        Err::<bool, String>("the Driver went away".to_string())
    });
    assert_eq!((out.err().as_deref(), seen), (Some("the Driver went away"), 1));
}

#[test]
fn a_connection_is_kept_when_the_reply_was_read_to_its_end() {
    let endpoint = Endpoint::serve(vec![sse_reply("click 1 2\n", 5), sse_reply("done\n", 5)]);
    let mut eng = engine(&endpoint);
    for _ in 0..2 {
        assert_eq!(eng.stream(b"{}").unwrap().last(), Some(Ok(Event::End)));
    }
    let requests = endpoint.requests();
    assert_eq!(requests[0].connection, requests[1].connection);
    assert_eq!((eng.reconnects, eng.drops), (0, 0));
}

#[test]
fn a_broken_stream_is_an_error() {
    let not_json = Reply::Sse { pieces: vec![delta("click 1 2\n").into_bytes(), b"data: {not json}\n\n".to_vec()], pause_ms: 0, finish: true };
    let endpoint = Endpoint::serve(vec![not_json]);
    let mut eng = engine(&endpoint);
    let mut stream = eng.stream(b"{}").unwrap();
    assert_eq!(stream.next(), Some(Ok(Event::Delta("click 1 2\n".into()))));
    assert!(matches!(stream.next(), Some(Err(_))));
    assert_eq!(stream.next(), None);
}

#[test]
fn settings_are_checked_before_anything_is_sent() {
    let endpoint = Endpoint::serve(vec![]);
    let no_model = Engine::connect(&endpoint.url(), "", "", Json::empty());
    assert_eq!(no_model.err().as_deref(), Some("set DESKSTEER_MODEL (or pass --model): the model name your endpoint serves"));
    assert!(Engine::connect(&endpoint.url(), "m", "", Json::arr([])).is_err(), "extra settings must be an object");
    assert!(Engine::connect("127.0.0.1:8000/v1", "m", "", Json::empty()).is_err(), "not a URL");
    // a port nobody listens on: the engine reports it when it is made, not in the first turn
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let down = Engine::connect(&format!("http://127.0.0.1:{free}/v1"), "m", "", Json::empty());
    assert!(down.err().unwrap().starts_with(&format!("cannot connect to the endpoint 127.0.0.1:{free}: ")));
    let eng = Engine::connect(&endpoint.url(), "m", "", Json::empty()).unwrap();
    assert_eq!((eng.host.as_str(), eng.port, eng.path.as_str(), eng.tls), ("127.0.0.1", endpoint.port, "/v1/chat/completions", false));
    assert!(endpoint.requests().is_empty());
}

/// The test request of the set-up page: one small request that is not streamed, with the key that was given and
/// with a small picture, as every request of a task carries a picture of the window.
#[test]
fn the_test_request_is_one_small_request() {
    let endpoint = Endpoint::serve(vec![Reply::Status(200, r#"{"choices": [{"message": {"role": "assistant", "content": "H"}}]}"#), Reply::Status(200, "{}")]);
    assert_eq!(probe(&format!(" {}/ ", endpoint.url()), " test-model ", Some(" invented-key ")), Ok(()));
    assert_eq!(probe(&endpoint.url(), "test-model", None), Ok(()));
    let asked = endpoint.requests();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"), "{}", asked[0].head);
    assert!(asked[0].head.to_lowercase().contains("authorization: bearer invented-key\r\n"));
    let body = Json::parse_bytes(&asked[0].body).unwrap();
    let picture = format!("data:image/jpeg;base64,{}", desksteer::text::b64_encode(PROBE_JPEG));
    assert_eq!(
        body.dumps(false),
        format!(r#"{{"model": "test-model", "messages": [{{"role": "user", "content": [{{"type": "image_url", "image_url": {{"url": "{picture}"}}}}, {{"type": "text", "text": "Hi"}}]}}], "max_tokens": 1, "stream": false}}"#)
    );
    // the picture is a small JPEG file, and the whole request stays small
    assert!(PROBE_JPEG.starts_with(&[0xff, 0xd8, 0xff]) && PROBE_JPEG.ends_with(&[0xff, 0xd9]) && PROBE_JPEG.len() < 2000);
    assert!(asked[0].body.len() < 3000, "{}", asked[0].body.len());
    // without a key no key is sent
    assert!(!asked[1].head.to_lowercase().contains("authorization"));
    assert_eq!(PROBE_TIMEOUT, Duration::from_secs(15));
}

/// What the test says when it does not connect: one sentence for each thing that can be in the way.
#[test]
fn the_test_request_says_what_is_in_the_way() {
    let long = "x".repeat(300);
    let long_body: &'static str = Box::leak(format!(r#"{{"message": "{long}"}}"#).into_boxed_str());
    let endpoint = Endpoint::serve(vec![
        Reply::Status(401, r#"{"error": {"message": "Incorrect API key provided: invented-key."}}"#),
        Reply::Status(403, "Forbidden"),
        Reply::Status(401, ""),
        Reply::Status(404, r#"{"detail": "Not Found"}"#),
        Reply::Status(404, ""),
        Reply::Status(400, r#"{"error": {"message": "The model `test-model` does not exist.", "type": "invalid_request_error", "code": "model_not_found"}}"#),
        Reply::Status(400, "{\"error\": \"the request named the key invented-key\\nand\\tfailed\"}"),
        Reply::Status(400, "refused without the picture as well"),
        Reply::Status(503, "The engine is  loading.\n"),
        Reply::Status(500, long_body),
        Reply::Status(500, long_body),
        Reply::Status(429, ""),
    ]);
    let url = endpoint.url();
    let said = |key: Option<&str>| probe(&url, "test-model", key).unwrap_err();
    assert_eq!(said(Some("invented-key")), "The key was not accepted.");
    assert_eq!(said(Some("invented-key")), words::KEY_NOT_ACCEPTED);
    assert_eq!(said(None), "The server asks for a key, and none was given.");
    // the address or the model name: with what the server itself says, as far as it says anything
    assert_eq!(said(None), "The address or the model name is not known to the server. It says: Not Found");
    assert_eq!(said(None), "The address or the model name is not known to the server.");
    assert_eq!(said(None), "The address or the model name is not known to the server. It says: The model `test-model` does not exist.");
    // any other status, with the server's words on one line; a key that the server repeats is not shown
    assert_eq!(said(Some("invented-key")), "The server answered 400. It says: the request named the key [hidden] and failed");
    assert_eq!(said(None), "The server answered 503. It says: The engine is loading.");
    let cut = said(None);
    assert_eq!(cut, format!("The server answered 500. It says: {}", "x".repeat(EXCERPT_MAX)));
    assert_eq!((EXCERPT_MAX, said(None).as_str()), (120, "The server answered 429."));
    // a refusal that may be about the picture (400, 500) was asked once more without it; nothing else was
    let asked = endpoint.requests();
    let with_picture: Vec<bool> = asked.iter().map(|r| String::from_utf8_lossy(&r.body).contains("image_url")).collect();
    assert_eq!(with_picture, [true, true, true, true, true, true, true, false, true, true, false, true]);

    // nobody listens at the address
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let down = format!("http://127.0.0.1:{free}/v1");
    assert_eq!(probe(&format!("  {down} "), "m", Some("invented-key")), Err(format!("Cannot reach {down}.")));
    // somebody listens and never answers: the test ends by itself
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let quiet = format!("http://127.0.0.1:{}/v1", silent.local_addr().unwrap().port());
    let begun = Instant::now();
    assert_eq!(probe_within(&quiet, "m", None, Duration::from_millis(1200)), Err(format!("No answer from {quiet} within 1 seconds.")));
    assert!(begun.elapsed() < Duration::from_secs(10));
    drop(silent);

    // what cannot be an address or a model name is said before anything is sent
    let untouched = Endpoint::serve(vec![]);
    for bad in ["", "127.0.0.1:8000/v1", "ftp://127.0.0.1/v1", "http://", "http://127.0.0.1:port/v1"] {
        assert_eq!(probe(bad, "m", None), Err(words::BAD_ADDRESS.to_string()), "{bad:?}");
        assert!(!is_endpoint(bad), "{bad:?}");
    }
    assert_eq!(probe(&untouched.url(), "  ", None), Err(words::NO_MODEL_NAME.to_string()));
    assert!(is_endpoint(&untouched.url()) && is_endpoint(" HTTPS://models.example.test/v1 ") && untouched.requests().is_empty());
}

/// A model that takes no pictures answers the plain test and refuses every request of a task. The test finds that
/// out: refused with the picture, answered without it.
#[test]
fn the_test_request_says_when_the_model_takes_no_pictures() {
    let refusal = r#"{"error": {"message": "At most 0 image(s) may be provided in one prompt.", "type": "BadRequestError", "code": 400}}"#;
    let endpoint = Endpoint::serve(vec![
        Reply::Status(400, refusal),
        Reply::Status(200, r#"{"choices": [{"message": {"role": "assistant", "content": "H"}}]}"#),
        Reply::Status(422, "unsupported content part"),
        Reply::Status(200, "{}"),
        // refused without the picture too: it was not the picture
        Reply::Status(400, refusal),
        Reply::Status(400, "max_tokens must be at least 16"),
        // a key that is not accepted and a model that is not known are said as before, and asked once
        Reply::Status(401, ""),
        Reply::Status(404, ""),
    ]);
    let url = endpoint.url();
    let said = || probe(&url, "text-only-model", Some("invented-key")).unwrap_err();
    assert_eq!(said(), format!("{} It says: At most 0 image(s) may be provided in one prompt.", words::NO_PICTURES));
    assert_eq!(said(), format!("{} It says: unsupported content part", words::NO_PICTURES));
    assert_eq!(said(), "The server answered 400. It says: At most 0 image(s) may be provided in one prompt.");
    assert_eq!(said(), words::KEY_NOT_ACCEPTED);
    assert_eq!(said(), "The address or the model name is not known to the server.");
    let asked = endpoint.requests();
    assert_eq!(asked.len(), 8);
    // the second request is the first without the picture: same model, same key, same size limit
    let second = Json::parse_bytes(&asked[1].body).unwrap();
    assert_eq!(second.dumps(false), r#"{"model": "text-only-model", "messages": [{"role": "user", "content": "Hi"}], "max_tokens": 1, "stream": false}"#);
    assert!(asked[1].head.to_lowercase().contains("authorization: bearer invented-key\r\n"));
    assert!(words::NO_PICTURES.starts_with("This model does not take pictures"));
}

/// An error status during a task: the key is in no message, and the server's words can be read out of a body that
/// was cut before its end.
#[test]
fn an_error_status_hides_the_key_and_its_words_can_be_read() {
    let endpoint = Endpoint::serve(vec![Reply::Status(400, r#"{"error": {"message": "the key invented-key may not send images"}}"#)]);
    let mut eng = Engine::connect(&endpoint.url(), "test-model", "invented-key", Json::empty()).unwrap();
    let error = eng.stream(b"{}").err().unwrap();
    assert_eq!(error, r#"endpoint HTTP 400: {"error": {"message": "the key [hidden] may not send images"}}"#);
    assert_eq!(server_words(r#"{"error": {"message": "At most 0 image(s)\nmay be provided", "type": "BadRequestError"}}"#), "At most 0 image(s) may be provided");
    // cut in the middle of the message, in the middle of an escape, or before it: what is there is read
    assert_eq!(server_words(r#"{"object": "error", "message": "The model does not support \"image\" inp"#), "The model does not support \"image\" inp");
    assert_eq!(server_words(r#"{"error": {"message": "caf\u00e9 is closed\"#), "caf\u{e9} is closed");
    assert_eq!(server_words(r#"{"error": {"code": 400, "mess"#), r#"{"error": {"code": 400, "mess"#);
    assert_eq!(server_words("  plain\ttext \n"), "plain text");
    assert_eq!(server_words(""), "");
    assert_eq!(server_words(&"y".repeat(400)).len(), EXCERPT_MAX);
    for body in ["At most 0 image(s) may be provided", "this model is text-only: no multimodal input", "Unsupported modality", "no vision tower loaded"] {
        assert!(about_pictures(body), "{body}");
    }
    for body in ["out of memory", "context length exceeded: 300000 tokens", ""] {
        assert!(!about_pictures(body), "{body}");
    }
}
