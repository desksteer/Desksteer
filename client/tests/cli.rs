//! The `desksteer` command, run as a process against the fake Driver and a fake endpoint.
//!
//! Every invocation here sets `DESKSTEER_DRIVER_CMD` to the fake Driver, so the real one is never started.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Output, Stdio};

use common::{delta, expected, fake_driver_cmd, log_file, norm, scenario, sse_reply, Endpoint, Reply};
use desksteer::agent_loop::{Answer, Need};
use desksteer::cli::{need_line, read_answer};
use desksteer::json::Json;

/// The command with a clean environment: the fake Driver, the given endpoint, no settings from the caller's shell.
fn desksteer(args: &[&str], endpoint: Option<&Endpoint>, log: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_desksteer"));
    cmd.args(args).env("DESKSTEER_DRIVER_CMD", fake_driver_cmd(log)).env("DESKSTEER_MODEL", "test-model");
    cmd.env_remove("DESKSTEER_API_KEY").env_remove("DESKSTEER_EXTRA_BODY").env_remove("DESKSTEER_ENDPOINT");
    if let Some(endpoint) = endpoint {
        cmd.env("DESKSTEER_ENDPOINT", endpoint.url());
    }
    cmd
}

fn run(args: &[&str], endpoint: Option<&Endpoint>, log: &std::path::Path) -> (Output, String, String) {
    let out = desksteer(args, endpoint, log).output().expect("the command runs");
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
    (out, stdout, stderr)
}

fn replies(name: &str) -> Vec<Reply> {
    scenario(name).get("replies").unwrap().items().iter().map(|r| sse_reply(r.as_str().unwrap(), 5)).collect()
}

/// stdout as JSON event lines, without clock readings
fn events(stdout: &str) -> Vec<Json> {
    stdout.lines().map(|l| norm(&Json::parse(l).unwrap_or_else(|e| panic!("not a JSON line: {l:?}: {e}")))).collect()
}

#[test]
fn windows_lists_the_windows() {
    let log = log_file("cli-windows");
    let (out, stdout, _) = run(&["windows"], None, &log);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout, "4242:77\tCalculator\tCalculator\n510:3\tNotes\tShopping list\n620:9\tForms\tSign-up\n");
    let (out, stdout, _) = run(&["windows", "--json"], None, &log);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout,
        "[{\"pid\": 4242, \"window_id\": 77, \"app\": \"Calculator\", \"title\": \"Calculator\", \"width\": 240, \"height\": 400}, \
         {\"pid\": 510, \"window_id\": 3, \"app\": \"Notes\", \"title\": \"Shopping list\", \"width\": 600, \"height\": 500}, \
         {\"pid\": 620, \"window_id\": 9, \"app\": \"Forms\", \"title\": \"Sign-up\", \"width\": 600, \"height\": 500}]\n"
    );
    let _ = std::fs::remove_file(&log);
}

#[test]
fn run_with_events_prints_one_json_object_per_step() {
    let log = log_file("cli-events");
    let endpoint = Endpoint::serve(replies("full"));
    let (out, stdout, stderr) = run(&["run", "--app", "com.apple.calculator", "--events", "add 7 and 8"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let got = events(&stdout);
    assert_eq!(
        got[0].dumps(false),
        format!(r#"{{"event": "start", "app": "Calculator", "bundle": "com.apple.calculator", "pid": 4242, "window_id": 77, "model": "test-model", "endpoint": "127.0.0.1:{}", "read_only": false}}"#, endpoint.port)
    );
    // after the start line: the events of the loop, as the Python prototype's loop emits them for the same replies
    let want = expected();
    let want = want.get("scenarios").and_then(|s| s.get("full")).and_then(|s| s.get("events")).unwrap().items();
    let (got, want): (Vec<String>, Vec<String>) = (got[1..].iter().map(|e| e.dumps(false)).collect(), want.iter().map(|e| e.dumps(false)).collect());
    assert_eq!(got, want);
    // no clock readings of single commands in the event lines
    assert!(!stdout.contains("got_ms") && !stdout.contains("exec_ms"));
    // the app was opened and its window brought to the front before the first read
    let calls = common::call_lines(&log);
    assert_eq!(calls[..4], ["list_windows {}", r#"launch_app {"bundle_id": "com.apple.calculator"}"#, "list_windows {}", r#"bring_to_front {"pid": 4242, "window_id": 77}"#]);
    let _ = std::fs::remove_file(&log);
}

#[test]
fn run_without_events_prints_the_commands_and_a_summary() {
    let log = log_file("cli-plain");
    let endpoint = Endpoint::serve(replies("refused"));
    let (out, stdout, stderr) = run(&["run", "--app=com.apple.calculator", "--open", "notes.txt", "quit the calculator"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines[..7],
        [
            "  press cmd+q   [not sent: cmd+q is not available]",
            "  click #ab   [not sent: the window's close, minimise and full-screen buttons are not available]",
            "  click #al   [not sent: the menu bar is not available]",
            "  click 40 30   [not sent: the window's close, minimise and full-screen buttons are not available]",
            "  click 1200 5   [not sent: click 1200 5: outside the screenshot]",
            "  scroll 500 500 0 300",
            "  click #zz   [not sent: no such element in this turn's list]",
        ]
    );
    let summary = norm(&Json::parse(lines[lines.len() - 1]).unwrap());
    assert_eq!(summary.dumps(false), r#"{"stop": "done", "n_turns": 3, "actions": 3, "refused": 6, "first_action_ms": "ms", "done_said": "", "fail_said": null}"#);
    assert!(common::call_lines(&log).contains(&r#"launch_app {"bundle_id": "com.apple.calculator", "urls": ["notes.txt"]}"#.to_string()));
    let _ = std::fs::remove_file(&log);
}

/// The model gives up: the line it wrote is printed like any command, and the summary says that the task was not
/// completed and why.
#[test]
fn run_prints_a_task_the_model_gave_up_on() {
    let log = log_file("cli-fail");
    let endpoint = Endpoint::serve(replies("fail"));
    let (out, stdout, stderr) = run(&["run", "--app", "com.apple.calculator", "compute 20 percent of 50"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[..2], ["  click #af", "  fail \"the window has no percent key\""]);
    let summary = norm(&Json::parse(lines[lines.len() - 1]).unwrap());
    assert_eq!(
        summary.dumps(false),
        r#"{"stop": "fail", "n_turns": 2, "actions": 1, "refused": 0, "first_action_ms": "ms", "done_said": null, "fail_said": "the window has no percent key"}"#
    );
    assert_eq!(lines.len(), 3);
    let _ = std::fs::remove_file(&log);

    // with --events: the command and the end, as the prototype's loop emits them
    let log = log_file("cli-fail-events");
    let endpoint = Endpoint::serve(replies("fail"));
    let (out, stdout, stderr) = run(&["run", "--app", "com.apple.calculator", "--events", "compute 20 percent of 50"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let got = events(&stdout);
    let want = expected();
    let want = want.get("scenarios").and_then(|s| s.get("fail")).and_then(|s| s.get("events")).unwrap().items();
    let (got, want): (Vec<String>, Vec<String>) = (got[1..].iter().map(|e| e.dumps(false)).collect(), want.iter().map(|e| e.dumps(false)).collect());
    assert_eq!(got, want);
    assert_eq!(got[got.len() - 2], r#"{"event": "reply", "turn": 2, "first_token_ms": "ms", "end_ms": "ms", "commands": 1}"#);
    assert!(got[got.len() - 1].starts_with(r#"{"event": "end", "stop": "fail", "done_said": null, "fail_said": "the window has no percent key", "#));
    let _ = std::fs::remove_file(&log);
}

#[test]
fn run_in_a_window_that_is_already_open() {
    let log = log_file("cli-window");
    let endpoint = Endpoint::serve(vec![sse_reply("click #af\n", 5), sse_reply("done \"7\"\n", 5)]);
    let (out, stdout, stderr) = run(&["run", "--window", "4242:77", "--events", "--model", "other-model", "press 7"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let got = events(&stdout);
    // the bundle is looked up from the process; the fake window belongs to no running app, so the default policy applies
    assert_eq!(
        got[0].dumps(false),
        format!(r#"{{"event": "start", "app": "Calculator", "bundle": "", "pid": 4242, "window_id": 77, "model": "other-model", "endpoint": "127.0.0.1:{}", "read_only": false}}"#, endpoint.port)
    );
    let kinds: Vec<&str> = got.iter().filter_map(|e| e.str_at("event")).collect();
    assert_eq!(kinds, ["start", "turn", "command", "reply", "turn", "command", "reply", "end"]);
    assert_eq!(got[7].str_at("stop"), Some("done"));
    assert_eq!(common::call_lines(&log)[..2], ["list_windows {}", r#"bring_to_front {"pid": 4242, "window_id": 77}"#]);
    let body = Json::parse_bytes(&endpoint.requests()[0].body).unwrap();
    assert_eq!(body.str_at("model"), Some("other-model"));

    // a window that does not exist: one end line, exit code 2, nothing sent to the model
    let (out, stdout, _) = run(&["run", "--window", "4242:1", "--events", "press 7"], Some(&endpoint), &log);
    assert_eq!((out.status.code(), stdout.as_str()), (Some(2), "{\"event\": \"end\", \"stop\": \"no such window\"}\n"));
    assert_eq!(endpoint.requests().len(), 2);
    let _ = std::fs::remove_file(&log);
}

#[test]
fn mistakes_end_with_an_error_code() {
    let log = log_file("cli-errors");
    let endpoint = Endpoint::serve(vec![]);
    // usage errors: exit code 2, the usage text, and the Driver is not started
    for args in [&["run", "press 7"][..], &["run", "--app", "a.b", "--window", "1:2", "x"], &["windows", "now"], &["fly"], &[]] {
        let (out, stdout, stderr) = run(args, Some(&endpoint), &log);
        assert_eq!((out.status.code(), stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(stderr.starts_with("usage: desksteer windows [--json]\n"), "{stderr}");
    }
    assert!(!log.exists(), "the Driver was started for a usage error");
    let (out, stdout, _) = run(&["--help"], None, &log);
    assert!(out.status.code() == Some(0) && stdout.starts_with("usage: desksteer windows [--json]\n"));
    // no model named
    let mut cmd = desksteer(&["run", "--app", "com.apple.calculator", "x"], Some(&endpoint), &log);
    let out = cmd.env_remove("DESKSTEER_MODEL").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "desksteer: set DESKSTEER_MODEL (or pass --model): the model name your endpoint serves\n");
    // a window that is not there, without --events: exit code 2 and nothing printed
    let (out, stdout, _) = run(&["run", "--window", "7:7", "x"], Some(&endpoint), &log);
    assert_eq!((out.status.code(), stdout.as_str()), (Some(2), ""));
    // a Driver command that cannot be started
    let mut cmd = desksteer(&["windows"], None, &log);
    let out = cmd.env("DESKSTEER_DRIVER_CMD", "/nonexistent/desksteer-test-driver").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("desksteer: cannot start the Driver"));
    assert!(endpoint.requests().is_empty());
    let _ = std::fs::remove_file(&log);
}

#[test]
fn a_signal_stops_the_task_before_the_next_command() {
    for signal in ["-TERM", "-INT"] {
        let log = log_file("cli-signal");
        // the reply arrives slowly: one command line every 700 ms
        let slow = Reply::Sse { pieces: ["click #af\n", "click #ag\n", "click #ah\n"].iter().map(|l| delta(l).into_bytes()).collect(), pause_ms: 700, finish: true };
        let endpoint = Endpoint::serve(vec![slow]);
        let mut child = desksteer(&["run", "--app", "com.apple.calculator", "--events", "press 7 8 +"], Some(&endpoint), &log).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map(|l| l.unwrap());
        let mut seen: Vec<String> = Vec::new();
        // wait for the first command, then send the signal
        for line in lines.by_ref() {
            let first_command = line.contains("\"event\": \"command\"");
            seen.push(line);
            if first_command {
                break;
            }
        }
        let killed = Command::new("/bin/kill").args([signal, &child.id().to_string()]).status().unwrap();
        assert!(killed.success());
        seen.extend(lines);
        assert_eq!(child.wait().unwrap().code(), Some(0), "{signal}: the command ends by itself");
        let kinds: Vec<String> = seen.iter().map(|l| Json::parse(l).unwrap().str_at("event").unwrap().to_string()).collect();
        assert_eq!(kinds, ["start", "turn", "command", "reply", "end"], "{signal}");
        assert_eq!(Json::parse(&seen[4]).unwrap().str_at("stop"), Some("stopped"), "{signal}");
        let clicks = common::call_lines(&log).iter().filter(|c| c.starts_with("click ")).count();
        assert_eq!(clicks, 1, "{signal}: nothing reached the desktop after the signal");
        let _ = std::fs::remove_file(&log);
    }
}

/// One line of input -> the user's answer, and a need -> the line the user reads: as the prototype's command does it.
#[test]
fn the_question_and_the_answer() {
    assert_eq!((read_answer("\n"), read_answer("y\n"), read_answer("n\n"), read_answer("q\n")), (Answer::Proceed, Answer::Proceed, Answer::Decline, Answer::Stop));
    // anything else is a no, and so is the end of the input
    assert_eq!((read_answer("yes\n"), read_answer("ok\n"), read_answer("")), (Answer::Decline, Answer::Decline, Answer::Decline));
    let want = expected();
    let cases = want.get("answers").unwrap().items();
    assert_eq!(cases.len(), 14);
    for case in cases {
        let line = case.items()[0].as_str().unwrap();
        assert_eq!(read_answer(line).name(), case.items()[1].as_str().unwrap(), "{line:?}");
    }
    let cases = want.get("need_lines").unwrap().items();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let n = &case.items()[0];
        let window = n.get("window").unwrap();
        let need = Need {
            kind: if n.str_at("need") == Some("password") { "password" } else { "confirm" },
            line: n.str_at("line").map(str::to_string),
            name: n.str_at("name").unwrap().to_string(),
            frame: n.get("frame").unwrap().clone(),
            pid: window.get("pid").unwrap().clone(),
            window_id: window.get("window_id").unwrap().clone(),
            app: window.get("app").unwrap().clone(),
            controls: n.get("controls").map(|c| c.items().iter().map(|x| x.as_str().unwrap().to_string()).collect()),
        };
        assert_eq!(need.to_json().dumps(false), n.dumps(false), "the need as the event carries it");
        assert_eq!(need_line(&need), case.items()[1].as_str().unwrap());
    }
}

/// `run` asks the user on stderr. Here stdin is not a terminal, so nobody can answer: the answer is no, whatever
/// stdin holds. Nothing consequential is clicked and no password is typed.
#[test]
fn without_a_terminal_the_answer_is_no() {
    let replies = || vec![sse_reply("click #ae\nclick #ag\n", 5), sse_reply("type #ac \"guess-123\"\n", 5), sse_reply("click #ag\n", 5), sse_reply("done\n", 5)];
    let args = ["run", "--app", "org.example.notes", "--events", "send the note"];
    for input in [None, Some("y\ny\ny\n")] {
        let log = log_file("cli-need");
        let endpoint = Endpoint::serve(replies());
        let mut cmd = desksteer(&args, Some(&endpoint), &log);
        cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(input) = input {
            let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        }
        let out = child.wait_with_output().unwrap();
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
        assert_eq!(out.status.code(), Some(0), "{stderr}");
        assert_eq!(
            stderr,
            "desksteer: your turn: allow `click #ae` on \"Send\" (Notes)? [Return or y = yes, n = no, q = stop the task] (no terminal: answered no)\n\
             desksteer: your turn: enter the password in \"Password\" (Notes), then press Return here [Return = done, n = not entered, q = stop the task] (no terminal: answered no)\n"
        );
        let got = events(&stdout);
        let kinds: Vec<&str> = got.iter().filter_map(|e| e.str_at("event")).collect();
        assert_eq!(
            kinds,
            ["start", "turn", "need", "need_end", "command", "reply", "turn", "command", "need", "need_end", "reply", "turn", "command", "reply", "turn", "command", "reply", "end"],
            "{stdout}"
        );
        // a window can show and hide its overlay from these two lines alone
        assert_eq!(
            got[2].dumps(false),
            r#"{"event": "need", "need": "confirm", "line": "click #ae", "name": "Send", "frame": {"x": 520, "y": 250, "w": 80, "h": 30}, "window": {"pid": 510, "window_id": 3, "app": "Notes"}}"#
        );
        assert_eq!(got[3].dumps(false), r#"{"event": "need_end", "need": "confirm", "answer": "decline", "waited_ms": "ms"}"#);
        assert_eq!(got[4].dumps(false), r#"{"event": "command", "line": "click #ae", "kind": "reject", "args": [], "why": "the user declined", "need": "confirm", "answer": "decline", "waited_ms": "ms"}"#);
        assert_eq!(got[9].dumps(false), r#"{"event": "need_end", "need": "password", "answer": "decline", "waited_ms": "ms"}"#);
        assert_eq!(got[17].dumps(false), r#"{"event": "end", "stop": "done", "done_said": "", "fail_said": null, "actions": 2, "refused": 2, "first_action_ms": "ms", "wall_ms": "ms", "waited_ms": "ms"}"#);
        // the Driver got the click into the password field and the click on Postpone: no click on Send, no text
        let sent: Vec<String> = common::call_lines(&log).into_iter().filter(|c| !c.starts_with("list_windows") && !c.starts_with("get_window_state") && !c.starts_with("launch_app") && !c.starts_with("bring_to_front")).collect();
        assert_eq!(sent, [r#"click {"element_token": "s2:2", "post_action_wait": "none"}"#, r#"click {"element_token": "s3:6", "post_action_wait": "none"}"#]);
        assert!(!stdout.contains("guess-123"), "what the model wanted to type into the password field is not in the events");
        let _ = std::fs::remove_file(&log);
    }
}

/// A key that may press a control a click would be asked about is asked about too; without a terminal the answer is
/// no. Text without a target in a window with a password field is refused without a question, and not shown.
#[test]
fn keys_and_text_without_a_target_from_the_command_line() {
    let log = log_file("cli-keys");
    let endpoint = Endpoint::serve(vec![sse_reply("type \"guess-123\"\nclick #ab\npress Enter\n", 5), sse_reply("done\n", 5)]);
    let (out, stdout, stderr) = run(&["run", "--app", "org.example.notes", "send the note"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(
        stderr,
        "desksteer: your turn: allow the key return (`press Enter`) in Notes? It may press \"Send\", \"Resend later\", \"\u{53d1}\u{9001}\u{90ae}\u{4ef6}\". \
         [Return or y = yes, n = no, q = stop the task] (no terminal: answered no)\n"
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines[..4],
        [
            "  type \"[hidden]\"   [not sent: this window has a password field and the cursor's place is not known: click the field you mean first]",
            "  click #ab",
            "  press Enter   [not sent: the user declined]",
            "  done",
        ]
    );
    assert!(!stdout.contains("guess-123"));
    let sent: Vec<String> = common::call_lines(&log).into_iter().filter(|c| c.starts_with("click") || c.starts_with("type_text") || c.starts_with("press_key")).collect();
    assert_eq!(sent, [r#"click {"element_token": "s1:1", "post_action_wait": "none"}"#]);
    let _ = std::fs::remove_file(&log);

    // with --no-confirm the key is sent; the text without a target still is not
    let log = log_file("cli-keys-no-confirm");
    let endpoint = Endpoint::serve(vec![sse_reply("type \"guess-123\"\nclick #ab\npress Enter\n", 5), sse_reply("done\n", 5)]);
    let (out, stdout, stderr) = run(&["run", "--no-confirm", "--app", "org.example.notes", "send the note"], Some(&endpoint), &log);
    assert_eq!((out.status.code(), stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout.lines().nth(2), Some("  press Enter"));
    let calls = common::call_lines(&log);
    assert!(calls.iter().any(|c| c.starts_with("press_key")) && !calls.iter().any(|c| c.starts_with("type_text")));
    let _ = std::fs::remove_file(&log);
}

/// With `--no-confirm` a click on Send is sent without a question; a password is still the user's to enter.
#[test]
fn no_confirm_switches_the_confirmations_off() {
    let log = log_file("cli-no-confirm");
    let endpoint = Endpoint::serve(vec![sse_reply("click #ae\ntype #ac \"guess-123\"\n", 5), sse_reply("done\n", 5)]);
    let (out, stdout, stderr) = run(&["run", "--no-confirm", "--app", "org.example.notes", "send the note"], Some(&endpoint), &log);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(stderr, "desksteer: your turn: enter the password in \"Password\" (Notes), then press Return here [Return = done, n = not entered, q = stop the task] (no terminal: answered no)\n");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[..3], ["  click #ae", "  click #ac", "  done"]);
    let calls = common::call_lines(&log);
    assert!(calls.contains(&r#"click {"element_token": "s1:4", "post_action_wait": "none"}"#.to_string()), "the click on Send was sent");
    assert!(!calls.iter().any(|c| c.starts_with("type_text")));
    let _ = std::fs::remove_file(&log);
}

/// Run the command on a terminal of its own (`script`, part of the system, provides one) and type `answers[i]` when
/// the i-th question has appeared; an answer in several pieces is typed with a pause between them.
/// -> (everything the terminal showed, the event lines, the clicks and typed texts the fake Driver got)
fn on_a_terminal(test: &str, replies: Vec<Reply>, answers: &[&[&str]]) -> (String, Vec<Json>, Vec<String>) {
    let log = log_file(test);
    let endpoint = Endpoint::serve(replies);
    let mut cmd = Command::new("/usr/bin/script");
    cmd.args(["-q", "/dev/null", env!("CARGO_BIN_EXE_desksteer"), "run", "--app", "org.example.notes", "--events", "send the note"]);
    cmd.env("DESKSTEER_DRIVER_CMD", fake_driver_cmd(&log)).env("DESKSTEER_MODEL", "test-model").env("DESKSTEER_ENDPOINT", endpoint.url());
    cmd.env_remove("DESKSTEER_API_KEY").env_remove("DESKSTEER_EXTRA_BODY");
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut keys, mut screen) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let (mut shown, mut typed, mut buf) = (Vec::new(), 0, [0u8; 4096]);
    loop {
        let n = screen.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        shown.extend_from_slice(&buf[..n]);
        let questions = String::from_utf8_lossy(&shown).matches("q = stop the task] ").count();
        while typed < questions.min(answers.len()) {
            for (i, piece) in answers[typed].iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                keys.write_all(piece.as_bytes()).and_then(|_| keys.flush()).unwrap();
            }
            typed += 1;
        }
    }
    drop(keys);
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let shown = String::from_utf8_lossy(&shown).to_string();
    let got = shown.lines().filter_map(|l| l.find("{\"event\"").map(|i| l[i..].trim())).map(|l| norm(&Json::parse(l).unwrap_or_else(|e| panic!("not a JSON line: {l:?}: {e}")))).collect();
    let sent = common::call_lines(&log).into_iter().filter(|c| c.starts_with("click") || c.starts_with("type_text")).collect();
    let _ = std::fs::remove_file(&log);
    (shown, got, sent)
}

fn answers_of(events: &[Json]) -> Vec<String> {
    events.iter().filter(|e| e.str_at("event") == Some("need_end")).map(|e| format!("{} {}", e.str_at("need").unwrap(), e.str_at("answer").unwrap())).collect()
}

/// On a terminal the user answers: yes, no, done, stop.
#[test]
fn on_a_terminal_the_user_answers() {
    let replies = vec![sse_reply("click #ae\n", 5), sse_reply("click #af\n", 5), sse_reply("type #ac \"guess-123\"\n", 5), sse_reply("click #ai\n", 5)];
    let (shown, got, sent) = on_a_terminal("cli-terminal", replies, &[&["y\n"], &["n\n"], &["\n"], &["q\n"]]);
    assert_eq!(answers_of(&got), ["confirm proceed", "confirm decline", "password proceed", "confirm stop"], "{shown}");
    assert_eq!(got.last().unwrap().str_at("stop"), Some("stopped"));
    // the questions were put on the terminal, without the note that nobody can answer
    assert!(shown.contains("desksteer: your turn: allow `click #ae` on \"Send\" (Notes)? [Return or y = yes, n = no, q = stop the task] "), "{shown}");
    assert!(shown.contains("desksteer: your turn: enter the password in \"Password\" (Notes), then press Return here"), "{shown}");
    assert!(!shown.contains("no terminal"));
    // sent: the click on Send (yes) and the click into the password field; not the click on Delete (no), no text,
    // and not the last click (stop)
    // (the click on Send goes against the read made after the yes, the second read; later reads count from there)
    assert_eq!(sent, [r#"click {"element_token": "s2:4", "post_action_wait": "none"}"#, r#"click {"element_token": "s4:2", "post_action_wait": "none"}"#]);
}

/// Ctrl-C at the question stops the task: the question still waits for a line, but whatever that line says, the
/// click is not sent.
#[test]
fn ctrl_c_at_the_question_stops_the_task() {
    let (shown, got, sent) = on_a_terminal("cli-terminal-stop", vec![sse_reply("click #ae\n", 5), sse_reply("done\n", 5)], &[&["\u{3}", "y\n"]]);
    assert_eq!(answers_of(&got), ["confirm stop"], "{shown}");
    assert_eq!(got.last().unwrap().str_at("stop"), Some("stopped"));
    assert!(sent.is_empty(), "nothing was sent: {sent:?}");
}

/// The fake Driver with options, and the invented machine identifiers hidden.
fn driver_with(log: &std::path::Path, options: &str) -> desksteer::driver::Driver {
    desksteer::driver::Driver::with_hidden(Some(&format!("{} {options}", fake_driver_cmd(log))), common::machine()).expect("the fake Driver starts")
}

/// `doctor` shows what the Driver answers, in shape, and sends nothing to any window.
#[test]
fn doctor_shows_the_drivers_answers_in_shape() {
    let log = log_file("cli-doctor");
    let mut drv = driver_with(&log, "--desk --front 9 --focus 3");
    let report = desksteer::cli::doctor(&mut drv, 7001).unwrap();
    drv.close();
    let part = |key: &str| report.get(key).unwrap().dumps(false);
    // which Driver this is: here a named command
    assert_eq!(part("driver"), r#"{"kind": "custom"}"#);
    // the permissions as the Driver put them, and what the client makes of them
    assert_eq!(part("permissions"), r#"{"answer": {"permissions": {"accessibility": true, "screen_recording": {"granted": false}}}, "accessibility": true, "screen_recording": false}"#);
    // the stacking of every normal window, and the one in front: not the client's own, not the one off the screen
    let windows = report.get("windows").unwrap();
    assert_eq!(windows.get("listed"), Some(&Json::Int(6)));
    assert_eq!(windows.get("stacking").unwrap().items()[0].dumps(false), r#"{"layer": 0, "z_index": 6, "is_on_screen": true}"#);
    assert_eq!(
        windows.get("front").unwrap().dumps(false),
        r#"{"app": "Forms", "keys": ["pid", "window_id", "app_name", "title", "layer", "z_index", "is_on_screen", "bounds"], "layer": 0, "z_index": 8, "is_on_screen": true}"#
    );
    assert_eq!(
        part("read"),
        r#"{"keys": ["snapshot_id", "elements", "window_bounds", "tree_markdown"], "elements": 7, "element_keys": ["element_index", "role", "title", "frame", "depth", "parent_index", "subrole", "value"]}"#
    );
    // the read that follows at once: nothing changed, and the Driver says where the cursor is
    assert_eq!(
        part("since"),
        r#"{"keys": ["since_status", "tree_diff", "focused_element", "snapshot_id"], "since_status": "no_change", "focused_element": "[3] AXTextField \"Passcode\"", "focused": {"index": 3, "role": "AXTextField", "password": true}, "tree_diff": "no change since s1; focused element is [3] AXTextField \"Passcode\""}"#
    );
    // four calls, none of which acts on a window or brings one to the front; both reads are without a picture
    let sent = common::calls(&log);
    let tools: Vec<&str> = sent.iter().map(|c| c.str_at("tool").unwrap()).collect();
    assert_eq!(tools, ["check_permissions", "list_windows", "get_window_state", "get_window_state"]);
    for read in &sent[2..] {
        let args = read.get("args").unwrap();
        assert_eq!((args.get("window_id"), args.get("include_screenshot")), (Some(&Json::Int(9)), Some(&Json::Bool(false))));
    }
    assert_eq!(sent[3].get("args").unwrap().str_at("since"), Some("s1"));
    let _ = std::fs::remove_file(&log);

    // another window in front: the same report about that one; a Driver that says nothing of the cursor
    let log = log_file("cli-doctor-notes");
    let mut drv = driver_with(&log, "--desk --front 3");
    let report = desksteer::cli::doctor(&mut drv, 7001).unwrap();
    drv.close();
    assert_eq!(report.get("windows").unwrap().get("front").unwrap().str_at("app"), Some("Notes"));
    assert_eq!(report.get("since").unwrap().dumps(false), r#"{"keys": ["since_status", "tree_diff", "snapshot_id"], "since_status": "diff", "focused_element": null, "focused": null, "tree_diff": ""}"#);
    // nothing of what the window's password fields hold, in a report that names the fields' keys
    let all = report.dumps(false);
    assert!(all.contains("\"value\"") && !all.contains(&common::password()) && !common::secret().iter().any(|s| all.contains(s.as_str())));
    let _ = std::fs::remove_file(&log);

    // no telling which window is in front: the stacking is reported as it came, and nothing is read
    let log = log_file("cli-doctor-no-order");
    let mut drv = driver_with(&log, "--desk --no-order");
    let report = desksteer::cli::doctor(&mut drv, 7001).unwrap();
    drv.close();
    let windows = report.get("windows").unwrap();
    assert_eq!((windows.get("front"), windows.get("stacking").unwrap().items()[0].dumps(false).as_str()), (Some(&Json::Null), r#"{"layer": 0, "z_index": null, "is_on_screen": true}"#));
    assert!(!report.has("read") && !report.has("since"));
    assert_eq!(common::calls(&log).len(), 2);
    let _ = std::fs::remove_file(&log);
}

/// What `doctor` prints of an answer: its keys and the kind of each value; no long text, no path, no hidden string.
#[test]
fn the_shape_of_an_answer() {
    let ids = common::machine();
    let answer = Json::parse(&format!(
        r#"{{"granted": true, "status": "granted", "count": 3, "ratio": 0.5, "nothing": null, "serial": "{}", "inside": "id {} here", "path": "/Applications/Some.app",
            "long": "{}", "lines": "a\nb", "list": [1, "two", {{"deep": false}}, 4, 5, 6, 7]}}"#,
        ids[0],
        ids[1],
        "x".repeat(41)
    ))
    .unwrap();
    assert_eq!(
        desksteer::cli::shape(&answer, &ids).dumps(false),
        r#"{"granted": true, "status": "granted", "count": "number", "ratio": "number", "nothing": null, "serial": "[hidden]", "inside": "id [hidden] here", "path": "text(22)", "long": "text(41)", "lines": "text(3)", "list": ["number", "two", {"deep": false}, "number", "number"]}"#
    );
    // a text of the window: what a password field holds and the hidden strings go before it is cut to length
    let log = log_file("cli-masked");
    let mut drv = driver_with(&log, "");
    let mut win = common::window_of(&mut drv, Some("510:3"));
    win.observe(&mut drv, false).unwrap();
    let diff = format!("2 changes\n  ~ [3] AXSecureTextField = \"brand-new-secret\"\n  ~ AXStaticText = \"unit {} of {}\"", ids[0], common::password());
    assert_eq!(win.masked(&diff), "2 changes\n  ~ [3] AXSecureTextField = \"[hidden]\"\n  ~ AXStaticText = \"unit [hidden] of [hidden]\"");
    drv.close();
    let _ = std::fs::remove_file(&log);
}

/// `doctor` says which Driver it spoke to. The one inside the app works for the program that started it: the report
/// has the Driver's own word on whom the system counts the permissions for.
#[test]
fn doctor_says_which_driver_is_used() {
    use desksteer::driver::{Driver, Kind};
    let log = log_file("cli-doctor-kind");
    let mut drv = Driver::start(&common::fake_found(&log, "--desk --front 9", Kind::Embedded), common::machine()).unwrap();
    let report = desksteer::cli::doctor(&mut drv, 7001).unwrap();
    drv.close();
    assert_eq!(
        report.get("driver").unwrap().dumps(false),
        r#"{"kind": "embedded", "attribution": "host", "responsible_executable": "/Applications/Invented Host.app/Contents/MacOS/Invented Host"}"#
    );
    // the answer itself is printed in shape, as ever: a long text only as its length
    assert_eq!(
        report.get("permissions").unwrap().get("answer").unwrap().dumps(false),
        r#"{"permissions": {"accessibility": true, "screen_recording": {"granted": false}}, "source": {"attribution": "host", "embedded": true, "responsible_executable": "text(60)"}}"#
    );
    let mut drv = Driver::start(&common::fake_found(&log, "--desk --front 9", Kind::Standalone), common::machine()).unwrap();
    let report = desksteer::cli::doctor(&mut drv, 7001).unwrap();
    drv.close();
    assert_eq!(report.get("driver").unwrap().dumps(false), r#"{"kind": "standalone"}"#);
    let _ = std::fs::remove_file(&log);
}

/// The command itself: one line of JSON, exit code 0; it takes no arguments.
#[test]
fn the_doctor_command() {
    let log = log_file("cli-doctor-command");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_desksteer"));
    let out = cmd.arg("doctor").env("DESKSTEER_DRIVER_CMD", format!("{} --focus 3 --front 9", fake_driver_cmd(&log))).output().unwrap();
    assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stderr).as_ref()), (Some(0), ""));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 1);
    let report = Json::parse(stdout.trim()).unwrap();
    assert_eq!(report.get("since").unwrap().get("focused").unwrap().dumps(false), r#"{"index": 3, "role": "AXTextField", "password": true}"#);
    assert!(report.has("permissions") && report.has("windows") && report.has("read"));
    assert_eq!(report.get("driver").map(|driver| driver.dumps(false)).as_deref(), Some(r#"{"kind": "custom"}"#));
    assert!(common::calls(&log).iter().all(|c| matches!(c.str_at("tool"), Some("check_permissions" | "list_windows" | "get_window_state"))));
    let _ = std::fs::remove_file(&log);

    let (out, _, stderr) = run(&["doctor", "now"], None, &log);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr.contains("unexpected argument \"now\""), "{stderr}");
    let (out, stdout, _) = run(&["--help"], None, &log);
    assert!(out.status.code() == Some(0) && stdout.contains("desksteer doctor") && stdout.contains("Nothing is sent to any window"));
    // where the Driver comes from inside the app, and whose the permissions are then
    assert!(stdout.contains("Inside Desksteer.app this program uses the Cua Driver that comes with the app, and macOS then counts Accessibility\nand Screen Recording for the terminal it is started from."), "{stdout}");
    let _ = std::fs::remove_file(&log);
}
