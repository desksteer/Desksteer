//! The `desksteer` command, run as a process against the fake Driver and a fake endpoint.
//!
//! Every invocation here sets `DESKSTEER_DRIVER_CMD` to the fake Driver, so the real one is never started.

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};

use common::{delta, expected, fake_driver_cmd, log_file, norm, scenario, sse_reply, Endpoint, Reply};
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
    assert_eq!(stdout, "4242:77\tCalculator\tCalculator\n510:3\tNotes\tShopping list\n");
    let (out, stdout, _) = run(&["windows", "--json"], None, &log);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout,
        "[{\"pid\": 4242, \"window_id\": 77, \"app\": \"Calculator\", \"title\": \"Calculator\", \"width\": 240, \"height\": 400}, \
         {\"pid\": 510, \"window_id\": 3, \"app\": \"Notes\", \"title\": \"Shopping list\", \"width\": 600, \"height\": 500}]\n"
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
    assert_eq!(summary.dumps(false), r#"{"stop": "done", "n_turns": 3, "actions": 3, "refused": 6, "first_action_ms": "ms", "done_said": ""}"#);
    assert!(common::call_lines(&log).contains(&r#"launch_app {"bundle_id": "com.apple.calculator", "urls": ["notes.txt"]}"#.to_string()));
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
