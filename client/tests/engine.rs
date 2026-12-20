//! The streaming client against a fake endpoint: a listener on a local port that answers with canned replies.

mod common;

use common::{delta, engine, expected, sse_reply, Endpoint, Reply, DONE, USAGE};
use desksteer::engine::{ask, Engine, Event, Line};
use desksteer::json::Json;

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
