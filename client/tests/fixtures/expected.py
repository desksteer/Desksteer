#!/usr/bin/env python3
"""Make the expected values of the Rust tests by running the Python prototype (standard library only).

    python3 expected.py [PROTOTYPE_DIR]      default: ../../../prototype (the directory that holds the desksteer package)

Writes, next to this file and one level up:

    ../grammar.rs        the table of lines and what the prototype's parser makes of them
    expected.json        prompts, a request body, element rows, policy answers, the comparisons with the start of a
                         task (COMPARE), and the records of the scenarios in scenarios.json as the prototype's loop
                         produces them

In scenarios.json, {serial} and {uuid} in a task or a reply stand for the invented identifiers of fake_driver.MACHINE,
and {password} for the invented value of the fake window's password field. The script stops when a request to the model
contains one of them.

A scenario may name the window it runs in ("window": "PID:WINDOW_ID", default the first one), switch the policy's
confirmations on ("confirm": true) and give the user's answers to the needs the loop raises ("answers", in order;
without the key the loop gets no callback and uses its own default). "allow" lists key combinations the scenario's policy
allows on top of its app's. With "stop_when_asked": true the stop flag is
raised from the moment the user is asked.

The scenario records need the prototype's loop with events and a stop flag: run_task(..., on_event, should_stop).

Nothing here starts a Driver or opens a connection: the prototype's Driver class talks to fake_driver.Fake in-process,
and the engine is a stub that hands out the scenario's replies.
"""
import dataclasses
import json
import os
import sys
import time
import types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "..", "..", "..", "prototype")))
sys.path.insert(0, HERE)

from desksteer import compare, driver, engine, grammar, loop, policy  # noqa: E402
from desksteer import __main__ as cli  # noqa: E402
from fake_driver import MACHINE, NEW_PASSWORD, PASSWORD, PASSWORDS, Fake  # noqa: E402

LINES = [
    # click and double
    "click 10 20", "click 10,20", "click 10.5 20.25", "click(10, 20)", "click(10, 20);", "click(10, 20) ;", "click (10, 20)", "click(10, 20) now",
    "Click 10 20", "CLICK 10 20", "cLICK 10 20", "click", "click 10", "click ten twenty", "click 10 20 30", "click -5 20", "click x=10 y=20",
    "click 1e3 5", "click #ab", "click 10-20", "click 1,000 2", "click 10 20.", "click 1.5.2 3", "click .5 .25", "click --3 4", "click 0 1000",
    "left_click 5 6", "LEFT_CLICK 5 6", "Left_Click(5, 6)", "click\t10 20", "  click 10 20  ", "`click 10 20`", "```click 10 20```", "click  10   20",
    "click [10, 20]", "click at (10, 20)", "click 10px 20px", "click １０ ２０", "click ٣ ٤.٥",
    "double 1 2", "doubleclick 1 2", "double_click 1 2", "dblclick 1 2", "DoubleClick 1 2", "DBLCLICK 1 2", "double 1", "double", "double_click(3,4)",
    "double click 3 4", "double-click 3 4",
    # type
    'type "hello"', "type 'hello'", "type hello world", 'type "a\\nb"', 'type "say \\"hi\\""', "type “smart”", "type ‘smart’",
    'type "unclosed', 'type ""', "type", "type ", 'type   "  spaced  "  ', 'write "x"', 'WRITE "x"', 'type("x")', 'type("a) b");', 'type "a" + "b"',
    'type "tab\\there"', 'type "back\\\\slash"', 'type "\\q"', "type '", 'type "', 'type "a"b"', "type 12", 'type "×÷ 日本"',
    "type 'it\\'s'", "type \"mixed'", "type “mixed\"", 'type "trailing\\"', "type \\n", 'type "24*17="', "Type \"x\"", "type\t\"x\"",
    # press
    "press enter", "press Enter", "press RETURN", "press cmd+a", "press Cmd + A", "press ctrl+shift+z", "press a", "press A", "press f5", "press F5",
    'press "cmd+c"', "press 'tab'", "press", "press ", "press +", "press ++", "press a+b+c+d+e", "press a+b+c+d", "press space", "press cmd+", "press +a",
    "key enter", "hotkey cmd+s", "keypress esc", "KeyPress Esc", "press cmd+backspace", "press pageup", "press Left", "press option+left",
    'press " cmd+a "', "press cmd + shift + 4", "press ß", "press ünï", "press(enter)", "press cmd-a", "press del", "press delete",
    "press command+control+alt+shift", "press cmd +  + a", "press ''", "press \"", "press escape now", "press cmd+shift+N", "press home", "press end",
    "press up", "press down", "press right", "press pagedown", "press meta+z", "press ctrl+c", "press alt+tab", "press 1", "press =", "press cmd+=",
    # scroll
    "scroll 500 500 0 300", "scroll 500 500 0 -300", "scroll 1 2 3", "scroll", "scroll(1,2,3,4)", "scroll 1 2 3 4 5", "scroll 500 500 dx=0 dy=120",
    "scroll 500, 500, -40.5, 0", "Scroll 1 2 3 4", "scroll down",
    # wait
    "wait 500", "wait 5000", "wait -5", "wait -0", "wait 0", "wait", "sleep 100", "SLEEP 100", "wait 1.5", "wait(250)", "wait 250ms", "wait abc",
    "wait 2000", "wait 2000.5", "wait 1 2",
    # done
    "done", 'done "all set"', "done all set", "finish", 'finish "ok"', "FINISH", "done()", 'done("ok")', "DONE", "Done.", "done.", 'done "unclosed',
    "done ''", "done “ok”", 'done "a\\nb"', "done 15", "done:", "done ",
    # fail
    "fail", 'fail "the file is gone"', "fail the file is gone", 'fail("no such button")', "fail()", "FAIL", "Fail.", "fail.", 'fail "unclosed', "fail ''",
    "fail “no”", 'fail "a\\nb"', "fail:", "fail ", "failed to click", "failing", '`fail "x"`', '- fail "x"', 'fail "' + "é" * 230 + '"', "fail " + "long " * 60,
    'fail "say \\"no\\""', "fail \"mixed'", 'fail ""x""', "<function=fail>", "<function=FAIL>x", "<function=failure>", "thought</think> fail",
    # list markers, thinking, tool-call openers
    "1. click 10 20", '2) type "x"', "- press enter", "* wait 10", "• done", "12.click 1 2", "-click 1 2", "1.  click 1 2", "1.\tclick 1 2",
    "- - click 1 2", "١. click 1 2", "10) done", "<think>hmm</think>click 1 2", "thought</think> done", "a</think>b</think>wait 5",
    "</think>", "<think>click 1 2", "<function=done>", "<function=finish>", "<function=FINISH>", "<function=click>", "<function=Done>x", "<function=>",
    "<function=done", "`<function=done>`", "1. <function=done>",
    # prose
    "I will click the button", "The task is complete.", "", "   ", "clicking 10 20", "okay", "Type the text", "press: enter", 'type: "x"', "click: 1 2",
    "click, 1 2", "Wait 5", "wait, what?", "typewriter", "pressing enter", "scrolling 1 2 3 4", "écrire \"x\"", "click\u00a010\u00a020",
]

TOOLCALLS = [
    ["click", "", "<parameter=x>146</parameter>", "<parameter=y>338</parameter>", ""],
    ["click", "<parameter=coordinate>[10, 20]</parameter>"],
    ["click", "<parameter=x>10</parameter>"],
    ["left_click", "<parameter=120>", "<parameter=340>"],
    ["LEFT_CLICK", "<parameter= 120 >x</parameter><parameter=-3.5>"],
    ["double_click", "<parameter=x> 1 </parameter> <parameter=y> 2 </parameter>"],
    ["doubleclick", "<parameter=point>3,4"],
    ["double", "<parameter=point>3"],
    ["scroll", "<parameter=coordinate>[500, 500]</parameter><parameter=delta>[0, 300]</parameter>"],
    ["scroll", "<parameter=x>1</parameter><parameter=y>2</parameter><parameter=dy>3</parameter>"],
    ["wait", "<parameter=ms>5000</parameter>"],
    ["sleep", "<parameter=ms>-5</parameter>"],
    ["wait", "<parameter=ms>soon</parameter>"],
    ["type", "<parameter=text>", "hello world", "</parameter>"],
    ["write", "<parameter=text>  a\nb  </parameter>"],
    ["type", "<parameter=text></parameter>"],
    ["type", "<parameter=a>  </parameter><parameter=b>second</parameter>"],
    ["type", "<parameter=text>never closed"],
    ["type", "<parameter=text"],
    ["press", "<parameter=key>cmd+a</parameter>"],
    ["key", "<parameter=key>Enter</parameter>"],
    ["hotkey", "<parameter=keys>cmd + shift + z</parameter>"],
    ["press", "<parameter=key>", "+", "</parameter>"],
    ["press", "<parameter=key>a+b+c+d+e</parameter>"],
    ["press", "<parameter=key></parameter>"],
    ["press", "<parameter=key>x</think>done</parameter>"],
    ["key", "<parameter=a></parameter><parameter=key> + </parameter>"],
    ["press", "<parameter=key>", "a+b+c+d+e", "  f", "</parameter>"],
    ["Hotkey", "<parameter=keys>", "+", "", "\t+", "</parameter>"],
    ["press", "<parameter=key>a  +\x1f b\u00a0+c+d+e</parameter>"],
    ["done", ""],
    ["finish", "<parameter=summary>all good</parameter>"],
    ["Done", "<parameter=summary>", "two", "lines", "</parameter>"],
    ["fail", ""],
    ["fail", "<parameter=reason>", "not possible", "</parameter>"],
    ["FAIL", "<parameter=reason>the list has no such file</parameter><parameter=other>x</parameter>"],
    ["fail", "<parameter=reason>" + "ü" * 230 + "</parameter>"],
    ["open", "<parameter=app>Notes</parameter>"],
    ["", ""],
]

UNQUOTE = ['"a b"', "  'x'  ", "“hi”", "plain text", '"a\\nb\\t\\"c\\\\ \\x"', '""', "", '"open', '"', "''", "a\\", '"a\\\nb"', "'mixed\"", " ‘a’ "]

KEYS = ["Meta+a", "Meta+c", "Meta+q", "Meta+Shift+z", "Shift+Meta+z", "Shift+a", "Shift+ArrowUp", "Alt+ArrowLeft", "Meta+Backspace", "Meta+Delete", "Control+c",
        "Enter", "Escape", "Tab", " ", "a", "A", "F5", "ArrowDown", "PageUp", "Home", "Backspace", "Delete", "+", "Meta++", "Cmd+a", "Meta+Meta+a", "Meta",
        "Meta+Shift+n", "Meta+ArrowDown", "Meta+o", "Meta+s", "Meta+b", "Alt+Shift+ArrowRight", "Shift+Tab", "Meta+", "a+b", "Meta+Alt+Escape", "Shift+Delete"]
BUNDLES = ["com.apple.calculator", "com.apple.TextEdit", "com.apple.finder", "com.apple.systempreferences", "org.example.other"]


def rust(s):
    """a Rust string literal"""
    out = []
    for ch in s:
        if ch in '"\\':
            out.append("\\" + ch)
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\r":
            out.append("\\r")
        elif ord(ch) < 0x20 or ord(ch) > 0x7e:
            out.append("\\u{%x}" % ord(ch))
        else:
            out.append(ch)
    return '"' + "".join(out) + '"'


def dump(v):
    return json.dumps(v, ensure_ascii=False)


def grammar_rs():
    rows = ["// Generated by tests/fixtures/expected.py from the Python prototype's parser. Do not edit by hand: change the",
            "// lists in that script and run it again.", "",
            "use desksteer::grammar::{from_toolcall, parse, toolcall_line, unquote};", "use desksteer::json::Json;", "",
            "/// (line, what `grammar.parse(line)` returns in Python, written as JSON; `null` is prose)",
            "const LINES: &[(&str, &str)] = &["]
    rows += ["    (%s, %s)," % (rust(ln), rust(dump(grammar.parse(ln)))) for ln in LINES]
    rows += ["];", "", "/// (the lines of a tool call, what `grammar.from_toolcall` returns, the line the loop records for it)",
             "const TOOLCALLS: &[(&[&str], &str, &str)] = &["]
    for buf in TOOLCALLS:
        c = grammar.from_toolcall(buf)
        rows.append("    (&[%s], %s, %s)," % (", ".join(rust(b) for b in buf), rust(dump(c)), rust(grammar.toolcall_line(buf, c) if c else "")))
    rows += ["];", "", "/// (text, what `grammar.unquote(text)` returns, as JSON)", "const UNQUOTE: &[(&str, &str)] = &["]
    rows += ["    (%s, %s)," % (rust(s), rust(dump(grammar.unquote(s)))) for s in UNQUOTE]
    rows += ["];", "", '''fn json(v: Option<Json>) -> String {
    v.unwrap_or(Json::Null).dumps(false)
}

#[test]
fn lines_parse_as_in_the_prototype() {
    assert_eq!(LINES.len(), %d);
    for (line, expected) in LINES {
        assert_eq!(json(parse(line).map(|p| p.to_json())), *expected, "line: {line:?}");
    }
}

#[test]
fn tool_calls_parse_as_in_the_prototype() {
    assert_eq!(TOOLCALLS.len(), %d);
    for (buf, expected, line) in TOOLCALLS {
        let buf: Vec<String> = buf.iter().map(|s| s.to_string()).collect();
        let parsed = from_toolcall(&buf);
        assert_eq!(json(parsed.as_ref().map(|p| p.to_json())), *expected, "tool call: {buf:?}");
        assert_eq!(parsed.as_ref().map(|p| toolcall_line(&buf, p)).unwrap_or_default(), *line, "tool call: {buf:?}");
    }
}

#[test]
fn unquote_as_in_the_prototype() {
    for (text, expected) in UNQUOTE {
        assert_eq!(json(unquote(text).map(Json::from)), *expected, "text: {text:?}");
    }
}''' % (len(LINES), len(TOOLCALLS))]
    return "\n".join(rows) + "\n"


class StubDriver(driver.Driver):
    """the prototype's Driver with the process replaced by fake_driver.Fake"""

    def __init__(self, fake, hidden=MACHINE):
        self.fake, self.n, self.hidden = fake, 0, tuple(hidden)     # the invented identifiers stand for the machine's: nothing is looked up

    def _rpc(self, method, params):
        self.n += 1
        return self.fake.handle({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})


class StubEngine:
    """the prototype's request body, and replies from a list instead of an endpoint"""
    model, extra = "test-model", {}
    body = engine.Engine.body

    def __init__(self, replies, delta_chars):
        self.replies, self.delta_chars, self.bodies, self.drops = list(replies), delta_chars, [], 0

    def stream(self, body):
        self.bodies.append(body)
        text = self.replies.pop(0)
        for i in range(0, len(text), self.delta_chars):
            yield "delta", text[i:i + self.delta_chars]
        yield "usage", {"prompt_tokens": 100, "completion_tokens": 20}
        yield "end", None

    def drop(self):
        self.drops += 1


# what no request to the model may contain: the invented identifiers, the start of each (a text cut to length must not keep
# a piece of one), and the value of the row that is hidden by its name
SECRET = MACHINE + (MACHINE[0][:4], MACHINE[1][:8], "QX-0000-TEST") + PASSWORDS + (PASSWORD[:6], NEW_PASSWORD[:6])
MS = ("read_ms", "first_token_ms", "end_ms", "wall_ms", "first_action_ms", "waited_ms", "held_ms", "paced_ms")


def norm(d):
    """a record without its clock readings: durations become "ms", per-command times are dropped"""
    return {k: (("ms" if isinstance(v, (int, float)) else v) if k in MS else v) for k, v in d.items() if k not in ("got_ms", "exec_ms")}


def fill(text):
    """a task or a reply of scenarios.json with the invented identifiers and password in place of {serial}, {uuid}, {password}"""
    return text.replace("{serial}", MACHINE[0]).replace("{uuid}", MACHINE[1]).replace("{password}", PASSWORD)


def window_of(drv, sc=None):
    """the window a scenario runs in: "PID:WINDOW_ID", or the first one"""
    ws = drv.windows()
    want = (sc or {}).get("window")
    return driver.Win(drv, next(w for w in ws if "%d:%d" % (w["pid"], w["window_id"]) == want) if want else ws[0])


def rules_of(bundle, allow=None, confirm=False):
    """the policy of an app, with more key combinations allowed and confirmations on or off"""
    rules = policy.policy_for(bundle)
    return dataclasses.replace(rules, confirm=confirm, combos=set(rules.combos) | set(allow or []))


def run_scenario(sc):
    fake = Fake(changes=sc.get("changes"), focus=sc.get("focus"))
    drv = StubDriver(fake)
    win = window_of(drv, sc)
    eng = StubEngine([fill(r) for r in sc["replies"]], 5)
    events, seen, asked, answers = [], {"commands": 0, "asked": False, "held": False}, [], list(sc.get("answers") or [])
    # "hold": what the loop is told each time it asks whether the user is using the computer (then: no);
    # "inbox": what it gets each time it asks for a new instruction (then: nothing)
    holds, said = list(sc.get("hold") or []), list(sc.get("inbox") or [])

    def on_need(need):
        # what the user is asked, and what had happened by then: the requests sent to the model and the calls made to the Driver
        asked.append({"need": need, "requests": len(eng.bodies), "calls": len(fake.log)})
        seen["asked"] = True
        return answers.pop(0)

    def on_event(kind, data):
        events.append({"event": kind, **norm(data)})
        seen["commands"] += kind == "command"
        seen["held"] = seen["held"] or kind == "hold"

    def inbox():
        text = said.pop(0) if said else None
        return fill(text) if text else None

    stop_after = sc.get("stop_after_commands")
    rules = rules_of(sc["bundle"], sc.get("allow"), bool(sc.get("confirm")))
    out = loop.run_task(eng, drv, win, rules, fill(sc["task"]), on_event=on_event,
                        should_stop=(lambda: seen["commands"] >= stop_after) if stop_after is not None
                        else (lambda: seen["asked"]) if sc.get("stop_when_asked")
                        else (lambda: seen["held"]) if sc.get("stop_when_held") else None,
                        on_need=on_need if "answers" in sc else None,
                        **({"hold": lambda: bool(holds and holds.pop(0))} if "hold" in sc else {}),
                        **({"inbox": inbox} if "inbox" in sc else {}),
                        **({"pace_ms": sc["pace_ms"]} if "pace_ms" in sc else {}))
    if answers:
        raise SystemExit("scenario %s: %d answers were never asked for" % (sc["name"], len(answers)))
    if holds or said:
        raise SystemExit("scenario %s: %d hold answers and %d instructions were never asked for" % (sc["name"], len(holds), len(said)))
    for body in eng.bodies:                                  # whatever the scenario, the identifiers never reach the model
        text = json.dumps(json.loads(body), ensure_ascii=False)
        leaked = [x for x in SECRET if x in text]
        if leaked:
            raise SystemExit("scenario %s: a request to the model contains %r" % (sc["name"], leaked))
    kept = json.dumps([events, out["turns"]], ensure_ascii=False)   # what a window shows and what is kept on disk
    leaked = [x for x in PASSWORDS if len(x) >= driver.SECRET_MIN and x in kept]
    if leaked:
        raise SystemExit("scenario %s: an event or a record contains %r" % (sc["name"], leaked))
    return {
        "events": events,
        "prompts": [json.loads(b)["messages"][1]["content"][-1]["text"] for b in eng.bodies],
        "calls": fake.log,
        "turns": [{**norm(t), "cmds": [norm(c) for c in t.get("cmds", [])]} for t in out["turns"]],
        "result": {k: out[k] for k in ("stop", "n_turns", "actions", "refused", "done_said", "fail_said")},
        **({"clock": sorted(k for k in ("waited_ms", "held_ms") if k in out)} if "hold" in sc else {}),
        "drops": eng.drops,
        **({"asked": asked} if "window" in sc else {}),      # the older scenarios keep their record as it was
    }


NAMES = ["Send", "send\u2026", "SEND", "Re-send", "Resend later", "Postpone", "Border style", "Sign in", "Design notes", "\u53d1\u9001\u90ae\u4ef6", "SEND_NOW",
         "Send\u00e9", "resends", "Pay now", "Repay", "order2", "Order #2", "\u017fend", "Buy", "", "Delete note\u2026", "Deleted items", "\u5220\u9664",
         "\u53d6\u6d88", "Submit order", "Compose", "Transfer\u00a0funds", "\u212aonfirm", "confirm3", "3confirm", "x.post(y)",
         "Sign", "Sign document", "Sign and send", "sign-in", "SIGN  UP", "Sign on", "Sign out", "Signed in", "Sign in to send", "Sign into", "Sign off",
         "sign -- out", "Sign-out now", "Sign in2", "Sign in / Sign", "design in", "Sign\u00a0in", "Sign\tin", "Sign in\u2026", "sign_in", "Sign-", "Sign in-app",
         "Move to Trash", "Empty trash", "Trashcan", "Discard changes", "Discarded", "Share", "Shared", "Share\u2026",
         "\u79fb\u5230\u5e9f\u7eb8\u7bd3", "\u4e22\u5f03\u66f4\u6539", "\u5206\u4eab\u94fe\u63a5", "\u5171\u4eab", "\u5206\u949f"]
# keys and texts that may submit, move the cursor or neither
SUBMIT_KEYS = ["Enter", "Shift+Enter", "Meta+Enter", "Meta+Backspace", "Meta+Delete", "Control+Enter", "Meta+Shift+Enter", "Tab", "Shift+Tab", "Meta+Tab", "a",
               "Escape", "Backspace", "ArrowDown", "Meta+v"]
TEXTS = ["", "a", "a\tb", "a\t", "\t", "a\nb", "a\n", "a\r\n", "\n\n", "a\n\tb\n", "\ta", "a b"]
# (the app's rules, the window, key combinations allowed on top)
PLACES = [("org.example.notes", "510:3", []), ("org.example.notes", "510:3", ["cmd+return", "cmd+delete"]), ("org.example.forms", "620:9", ["cmd+return"]),
          ("com.apple.calculator", None, ["cmd+return", "cmd+delete"]), ("com.apple.finder", "620:9", []), ("com.apple.systempreferences", "510:3", ["cmd+return"])]


def key_facts():
    """the questions of the cursor and key rules, put to the policy: what moves the cursor, and which keys wait for a yes where"""
    commands = [("press", [k]) for k in SUBMIT_KEYS] + [("type", [t]) for t in TEXTS]
    places = []
    for bundle, window, allow in PLACES:
        drv = StubDriver(Fake())
        win = window_of(drv, {"window": window})
        win.observe()
        rules = rules_of(bundle, allow, True)
        places.append({"bundle": bundle, "window": window, "allow": allow, "fields": policy.text_fields(win), "asking": rules.asking(win),
                       "needs": [[c[0], c[1][0], [(lambda need: None if need is None else [need[0], need[1]])(rules.key_need(win, c, area)) for area in (False, True)]]
                                 for c in commands],
                       "leaves": [[c[0], c[1][0], [rules.leaves_field(c, area) for area in (False, True)]] for c in commands]})
    return {"text_moves": [[t, [list(policy.text_moves(t, area)) for area in (False, True)]] for t in TEXTS], "places": places}


def note_facts():
    """the window with the password fields and the consequential buttons: what the model may read of it, and what the policy says"""
    fake = Fake()
    drv = StubDriver(fake)
    win = window_of(drv, {"window": "510:3"})
    win.observe()
    rules = policy.policy_for("")
    facts = {
        "rows": win.rows(),
        "hidden": list(win.hidden),
        "names": [[e["element_index"], win.name_of(e), driver.is_secure(e)] for e in win.els],
        "consequential": [[e["element_index"], (rules.consequential(win, e) or {}).get("element_index")] for e in win.els],
        "targets": [[line, (loop.target(win, grammar.parse(line), 600, 500) or {}).get("element_index")]
                    for line in ("click 283 184", "click 208 450", "double 100 370", "click 990 990", "click 1001 5", "press a", "type \"x\"")],
    }
    drv.call("click", dict(win.P, x=1, y=1))
    # as the loop does it: ask for the changes, read the window, then make the line. The changes show a value that only the
    # second read reveals as a password field's; a line made before that read keeps it where no password field stands.
    since = win.since()
    facts["diff_before_the_read"] = win.changes(since)
    win.observe()
    facts["diff"] = win.changes(since)
    facts["hidden_after"] = list(win.hidden)
    return facts


def window_facts(hidden=MACHINE):
    fake = Fake()
    drv = StubDriver(fake, hidden)
    win = driver.Win(drv, drv.windows()[0])
    win.observe()
    hits = []
    for gx in range(0, 1001, 50):
        for gy in range(0, 1001, 50):
            e = win.hit(gx / 1000 * 240, gy / 1000 * 400)
            hits.append([gx, gy, None if e is None else e["element_index"]])
    clicks = {b: [[e["element_index"], policy.policy_for(b).click(win, e)] for e in win.els] + [[None, policy.policy_for(b).click(win, None)]] for b in BUNDLES}
    drv.call("click", dict(win.P, x=1, y=1))
    return {
        "rows": win.rows(),
        "names": [[e["element_index"], win.name_of(e), driver.kind_of(e), win.in_menubar(e)] for e in win.els],
        "centres": [[e["element_index"], win.centre(e)] for e in win.els],
        "hits": hits,
        "clicks": clicks,
        "diff": win.diff(),
    }


# answers to a `since` read of the sign-up window: which element they say has the focus, and the line of changes
SINCE = [
    {"since_status": "no_change", "focused_element": '[3] AXTextField "Passcode"', "tree_diff": 'no change since s1; focused element is [3] AXTextField "Passcode"'},
    {"since_status": "no_change", "focused_element": '[1] AXTextField "Name"'},
    {"focused_element": '[2] AXTextArea "Message"'},
    {"focused_element": '  [4] AXButton "Send"'},
    {"focused_element": '[4] AXTextField "Send"'},
    {"focused_element": '[99] AXTextField "x"'},
    {"focused_element": "[3]AXTextField"},
    {"focused_element": "AXTextField [3]"},
    {"focused_element": "[] AXTextField"},
    {"focused_element": "[3] "},
    {"since_status": "diff", "focused_element": 3},
    {"since_status": "no_change", "tree_diff": 'no change since s1; focused element is [3] AXTextField "Passcode"'},
    {"since_status": "no_change", "tree_diff": 'nothing\nfocused element is [1] AXTextField "Name"\n'},
    {"since_status": "no_change", "tree_diff": 'header\n  no change since s1\n  focused element is [1] AXTextField "Name"\n  ~ [1] AXTextField "Name" = "x"'},
    {"since_status": "diff", "tree_diff": '1 change\n  ~ [1] AXTextField "Name" = "x"\nfocused element is [3] AXTextField "Passcode"'},
    {"since_status": "no_change", "tree_diff": 'focused element is [x] no; focused element is [2] AXTextArea "Message"'},
    {"since_status": "no_change", "focused_element": None, "tree_diff": None},
    {"since_status": "no_change"},
    {"since_status": "full"},
    {},
    None,
]


def focus_facts():
    drv = StubDriver(Fake())
    win = driver.Win(drv, next(w for w in drv.windows() if w["window_id"] == 9))
    win.observe()
    return [[sc, (win.focused(sc) or {}).get("element_index"), win.changes(sc)] for sc in SINCE]


def watch_facts():
    """what the watch after a turn says about the fake Driver's windows"""
    fake = Fake()
    drv = StubDriver(fake)
    ws = drv.windows()
    win, moved = driver.Win(drv, ws[0]), driver.Win(drv, dict(ws[0], window_id=5))
    base = {(w["app_name"], w.get("title")) for w in ws}
    return {
        "nothing new": loop.watch(drv, win, base),
        "a window of another app": loop.watch(drv, win, {("Calculator", "Calculator"), ("Calculator", "")}),
        "the task window is gone": loop.watch(drv, moved, base),
        "an allowed title": loop.watch(drv, win, base, ["Calculator", "Untitled"]),
        "another title": loop.watch(drv, win, base, ["Untitled"]),
    }


IOREG = """+-o Root  <class IOPlatformExpertDevice, id 0x100000110, registered, matched, active, busy 0 (0 ms), retain 40>
    {
      "IOPolledInterface" = "SMCPolledInterface is not serializable"
      "IOPlatformUUID" = "%s"
      "serial-number" = <00000000>
      "IOBusyInterest" = "IOCommand is not serializable"
      "IOPlatformSerialNumber" = "%s"
      "model" = <"Invented1,1">
    }
"""


def machine_facts():
    """outputs of the identifier lookup (invented) and what the prototype reads from them"""
    texts = [IOREG % (MACHINE[1], MACHINE[0]), IOREG % ("", "0"), IOREG % (MACHINE[1], "12345"), IOREG % ("abcdef", "é" * 6), "", "no such class\n",
             '"IOPlatformSerialNumber" = "%s' % MACHINE[0], '"IOPlatformSerialNumber"="%s"' % MACHINE[0],
             '  "IOPlatformSerialNumber" = "%s"\n  "IOPlatformSerialNumber" = "SECOND-ONE"\n' % MACHINE[0]]
    return [[t, list(driver.parse_machine_ids(t))] for t in texts]


def shown(tree, elements=()):
    """one read of a window: its tree and its listed elements, written by hand (no Driver, nothing is read)"""
    return [tree, list(elements)]


def file_list(names, title="Reports"):
    """a file list as a tree: a side bar, one row per file (a cell with the name in a text field, a cell with the kind), the menu bar"""
    rows, els, i = [], [], 6
    for n in names:
        rows += ["      - [%d] AXRow" % i, "        - [%d] AXCell" % (i + 1), '          - [%d] AXTextField = "%s"' % (i + 2, n), "        - [%d] AXCell" % (i + 3),
                 '          - AXStaticText = "Plain Text Document"']
        els.append({"element_index": i + 2, "role": "AXTextField", "value": n})
        i += 4
    head = ('- [0] AXWindow "%s"\n  - [1] AXSplitGroup\n    - [2] AXOutline "sidebar"\n      - [3] AXRow\n        - [4] AXCell\n          - AXStaticText = "Desktop"\n'
            '    - [5] AXOutline "list view"\n' % title)
    return shown(head + "".join(r + "\n" for r in rows) + '  - [90] AXMenuBar\n    - [91] AXMenuBarItem "File"\n', els)


def document(value, title="note.txt"):
    """a document window: one text area. The tree breaks a value at its line breaks; the listed element has all of it"""
    return shown('- [0] AXWindow "%s"\n  - [1] AXScrollArea\n    - [2] AXTextArea = "%s"\n' % (title, value), [{"element_index": 2, "role": "AXTextArea", "value": value}])


def form(password, pin):
    return shown('- [0] AXWindow "Sign in"\n  - [1] AXTextField "Password" = "%s"\n  - AXSecureTextField "PIN" = "%s"\n' % (password, pin),
                 [{"element_index": 1, "role": "AXTextField", "subrole": "AXSecureTextField", "title": "Password", "value": password}])


THREE = ["part1.tmp", "part2.tmp", "whole.txt"]
CALC = [{"element_index": 1, "role": "AXButton", "label": "7"}]
# Reads of one window in one task, in order, and the line the model gets with each ("" at the first read of a view).
# (name, strings that are hidden everywhere, [(read, line) or (read, line, the hidden strings from this read on)]).
# Every value here is invented.
COMPARE = [
    ("files", (), [
        (file_list(THREE), ""),
        (file_list(THREE), "Since the start of the task: no change in the window's elements"),
        (file_list(["whole.txt"]), 'Since the start of the task: no longer shown: row "part1.tmp", row "part2.tmp"'),
        (file_list([]), 'Since the start of the task: no longer shown: row "part1.tmp", row "part2.tmp", row "whole.txt"'),
        (file_list(THREE + ["\u672a\u547d\u540d\u6587\u4ef6\u5939"]), 'Since the start of the task: newly shown: row "\u672a\u547d\u540d\u6587\u4ef6\u5939"'),
        (file_list(THREE + ["whole.txt"]), 'Since the start of the task: newly shown: row "whole.txt"'),
        (file_list(["part1.tmp", "whole.txt", "copy.txt"]), 'Since the start of the task: no longer shown: row "part2.tmp"; newly shown: row "copy.txt"'),
    ]),
    ("more than eight", (), [
        (file_list(["f%d.txt" % i for i in range(12)]), ""),
        (file_list([]), "Since the start of the task: no longer shown: " + ", ".join('row "f%d.txt"' % i for i in range(8)) + ", and 4 more"),
        (file_list(["f%d.txt" % i for i in range(3, 12)]), 'Since the start of the task: no longer shown: row "f0.txt", row "f1.txt", row "f2.txt"'),
    ]),
    ("a folder inside the folder", (), [
        (file_list(["rules.txt"]), ""),
        (file_list(["spam.txt"], "inbox"), ""),
        (file_list(["spam.txt"], "inbox"), 'Since "inbox" was first shown in this task: no change in the window\'s elements'),
        (file_list([], "inbox"), 'Since "inbox" was first shown in this task: no longer shown: row "spam.txt"'),
        (file_list(["rules.txt", "new.txt"]), 'Since the start of the task: newly shown: row "new.txt"'),
        (file_list([], "a very long window title that goes on and on and on"), ""),
        (file_list(["x"], "a very long window title that goes on and on and on"),
         'Since "a very long window title that goes on an" was first shown in this task: newly shown: row "x"'),
    ]),
    ("a text area", (), [
        (document("Hello Mia,\nThe printer is fixed.\n"), ""),
        (document("Hello Mia,\nThe printer is fixed.\n\nThanks, Omar"),
         'Since the start of the task: changed: textarea: "Hello Mia,\\nThe printer is fixed.\\n" -> "Hello Mia,\\nThe printer is fixed.\\n\\nThanks, Omar"'),
        (document('say "hi" in C:\\tmp'), 'Since the start of the task: changed: textarea: "Hello Mia,\\nThe printer is fixed.\\n" -> "say \'hi\' in C:\\\\tmp"'),
        (document(""), 'Since the start of the task: no longer shown: textarea "Hello Mia,\\nThe printer is fixed.\\n"'),
    ]),
    ("a long value", (), [
        (document("x" * 300), ""),
        (document("x" * 300 + "\nlast line"), 'Since the start of the task: changed: textarea: "%s ... %s" -> "%s ... %s\\nlast line"' % ("x" * 80, "x" * 70, "x" * 80, "x" * 59)),
        (document("\u00e9" * 160), 'Since the start of the task: changed: textarea: "%s ... %s" -> "%s"' % ("x" * 80, "x" * 70, "\u00e9" * 160)),
        (document("\u00e9" * 161), 'Since the start of the task: changed: textarea: "%s ... %s" -> "%s ... %s"' % ("x" * 80, "x" * 70, "\u00e9" * 80, "\u00e9" * 70)),
    ]),
    ("a calculator", (), [
        (shown('- [0] AXWindow "Calculator"\n  - AXStaticText = "0"\n  - [1] AXButton "7"\n', CALC), ""),
        (shown('- [0] AXWindow "Calculator"\n  - AXStaticText = "84+3"\n  - AXStaticText = "87"\n  - [1] AXButton "7"\n', CALC),
         'Since the start of the task: no longer shown: text "0"; newly shown: text "84+3", text "87"'),
    ]),
    ("controls", (), [
        (shown('- [0] AXWindow "w"\n  - [1] AXCheckBox "Notify me" = "0"\n  - AXCheckBox "On" = "0"\n  - AXCheckBox "On" = "0"\n  - [2] AXSlider (Volume) = "3"\n  - [3] AXPopUpButton = "Small"\n',
               [{"element_index": 1, "role": "AXCheckBox", "label": "Notify me", "value": "0"}, {"element_index": 2, "role": "AXSlider", "description": "Volume", "value": 3},
                {"element_index": 3, "role": "AXPopUpButton", "value": "Small"}]), ""),
        # a named control with another value is a change; a value that is a number reads the same; two controls of one name are not paired
        (shown('- [0] AXWindow "w"\n  - [1] AXCheckBox "Notify me" = "1"\n  - AXCheckBox "On" = "1"\n  - AXCheckBox "On" = "1"\n  - [2] AXSlider (Volume) = "7"\n  - [3] AXPopUpButton = "Large"\n',
               [{"element_index": 1, "role": "AXCheckBox", "label": "Notify me", "value": 1}, {"element_index": 2, "role": "AXSlider", "description": "Volume", "value": 7.5},
                {"element_index": 3, "role": "AXPopUpButton", "value": "Large"}]),
         'Since the start of the task: no longer shown: checkbox "On" = "0", checkbox "On" = "0"; newly shown: checkbox "On" = "1", checkbox "On" = "1"; '
         'changed: checkbox "Notify me": "0" -> "1", slider "Volume": "3" -> "7.5", popup: "Small" -> "Large"'),
    ]),
    ("names", (), [
        # a name with a left-to-right mark and spaces around it, a name that is its value, a quote in a name, a group with a description, a row named by a cell's text
        (shown('- [0] AXWindow "Mail \\"draft\\""\n  - [1] AXButton "Send"\n  - [2] AXStaticText "Total" = "Total"\n  - [3] AXGroup (toolbar)\n    - [4] AXButton "Bold"\n'
               '  - [5] AXRow\n    - [6] AXCell\n      - AXImage\n      - AXStaticText = "Inbox"\n    - AXStaticText = "12"\n',
               [{"element_index": 1, "role": "AXButton", "title": " \u200eSend\u200e ", "value": None}, {"element_index": 2, "role": "AXStaticText", "title": "Total", "value": "Total"},
                {"element_index": 4, "role": "AXButton", "title": "Bold"}]), ""),
        (shown('- [0] AXWindow "Mail \\"draft\\""\n  - [1] AXButton "Send"\n  - [3] AXGroup (toolbar)\n  - [5] AXRow\n    - [6] AXCell\n      - AXImage\n      - AXStaticText = "Inbox"\n    - AXStaticText = "13"\n'
               '  - [7] AXButton "Say \\"hi\\""\n',
               [{"element_index": 1, "role": "AXButton", "title": "Send"}, {"element_index": 7, "role": "AXButton", "title": 'Say "hi"'}]),
         'Since the start of the task: no longer shown: text "Total", button "Bold", text "12"; newly shown: text "13", button "Say \'hi\'"'),
    ]),
    ("serial numbers and passwords", ("INVENTED0003",), [
        (shown('- [0] AXWindow "About"\n  - [1] AXStaticText "Serial number" = "INVENTED0001"\n  - [2] AXStaticText "\u5e8f\u5217\u53f7" = "INVENTED0002"\n  - AXStaticText "SERIAL" = "INVENTED0004"\n',
               [{"element_index": 1, "role": "AXStaticText", "label": "Serial number", "value": "INVENTED0001"},
                {"element_index": 2, "role": "AXStaticText", "label": "\u5e8f\u5217\u53f7", "value": "INVENTED0002"}]), ""),
        (shown('- [0] AXWindow "About"\n  - [1] AXStaticText "Serial number" = "INVENTED0009"\n  - AXStaticText "Unit" = "INVENTED0003"\n',
               [{"element_index": 1, "role": "AXStaticText", "label": "Serial number", "value": "INVENTED0009"}]),
         'Since the start of the task: no longer shown: text "\u5e8f\u5217\u53f7" = "[hidden]", text "SERIAL" = "[hidden]"; newly shown: text "Unit" = "[hidden]"'),
        (form("", ""), ""),
        (form("invented-one", "4321"), 'Since "Sign in" was first shown in this task: changed: field "Password": "" -> "[hidden]", securetextfield "PIN": "" -> "[hidden]"'),
        (form("invented-two", "8765"), 'Since "Sign in" was first shown in this task: changed: field "Password": "" -> "[hidden]", securetextfield "PIN": "" -> "[hidden]"'),
        # a hidden string is replaced before the value is cut to length: a cut through it would leave a piece of it
        (document("", "cut"), ""),
        (document("y" * 75 + "INVENTED0003" + "z" * 100, "cut"), 'Since "cut" was first shown in this task: newly shown: textarea "%s[hidd ... %s"' % ("y" * 75, "z" * 70)),
    ]),
    # a text the window showed before the client knew it was to be hidden (a password field held it later): the first read
    # still has it, and the line brings nothing of it back, whole or cut
    ("hidden after the first read", (), [
        (document("w" * 75 + "INVENTED0005" + "v" * 100), ""),
        (document("w" * 75 + "INVENTED0005" + "v" * 100 + "!"),
         'Since the start of the task: changed: textarea: "%s[hidd ... %s" -> "%s[hidd ... %s!"' % ("w" * 75, "v" * 70, "w" * 75, "v" * 69), ("INVENTED0005",)),
        (document("INVENTED0005"), 'Since the start of the task: changed: textarea: "%s[hidd ... %s" -> "[hidden]"' % ("w" * 75, "v" * 70)),
    ]),
]
# what no line and no entry of COMPARE may contain, whatever is hidden: the values of the rows named as serial numbers and
# of the password fields
COMPARE_SECRET = ("INVENTED0001", "INVENTED0002", "INVENTED0004", "INVENTED0009", "invented-", "4321", "8765")


def compare_facts():
    """COMPARE as the prototype answers it: for each read the window's title, its entries, and the line. The script stops
    when a line is not the one written above, or when something hidden shows."""
    out = []
    for name, hidden, reads in COMPARE:
        views, rows = compare.Views(), []
        for (tree, elements), want, *more in reads:
            hidden = tuple(more[0]) if more else tuple(hidden)
            win = driver.Win(types.SimpleNamespace(hidden=hidden), {"pid": 1, "window_id": 2, "bounds": {"x": 0, "y": 0, "width": 800, "height": 600}})
            win.md, win.els = tree, elements
            title, nodes = win.nodes()
            line = views.line(title, nodes, win.hidden)
            if line != want:
                raise SystemExit("compare %s: the line is\n  %s\nnot\n  %s" % (name, line, want))
            # a hidden string, or the start of one (a text cut to length must not keep a piece of it)
            if any(x in json.dumps([title, nodes, line], ensure_ascii=False) for x in COMPARE_SECRET + tuple(h[:5] for h in hidden)):
                raise SystemExit("compare %s: something hidden shows" % name)
            rows.append({"tree": tree, "elements": elements, "hidden": list(hidden), "title": title, "nodes": nodes, "line": line})
        out.append({"name": name, "reads": rows})
    return out


def node_facts():
    """the fake Driver's three windows as the comparison takes them: [the window's title, its entries]"""
    out = {}
    for want in ("4242:77", "510:3", "620:9"):
        win = window_of(StubDriver(Fake()), {"window": want})
        win.observe()
        out[want] = list(win.nodes())
    return out


# two frames of one control in two reads: the same place or not
FRAMES = [({"x": 120, "y": 330, "w": 80, "h": 30}, {"x": 120, "y": 330, "w": 80, "h": 30}), ({"x": 120, "y": 330, "w": 80, "h": 30}, {"x": 122, "y": 328, "w": 80.5, "h": 30}),
          ({"x": 120, "y": 330, "w": 80, "h": 30}, {"x": 122.5, "y": 330, "w": 80, "h": 30}), ({"x": 120, "y": 330, "w": 80, "h": 30}, {"x": 120, "y": 330, "w": 83, "h": 30}),
          ({"x": 120, "y": 330, "w": 80, "h": 30}, {"x": 120, "y": 327, "w": 80, "h": 30}), (None, None), (None, {"x": 1, "y": 2, "w": 3, "h": 4}),
          ({"x": 1, "y": 2, "w": 3, "h": 4}, None), ({"x": 1, "y": 2}, {"x": 1, "y": 2, "w": 2, "h": 0}), ({"x": 1, "y": 2}, {"x": 1, "y": 2, "w": 3}),
          ({"x": "1", "y": 2, "w": 3, "h": 4}, {"x": 1, "y": 2, "w": 3, "h": 4}), ({"x": "a", "y": 2, "w": 3, "h": 4}, {"x": "a", "y": 2, "w": 3, "h": 4}),
          ({"x": "a", "y": 2, "w": 3, "h": 4}, {"x": "b", "y": 2, "w": 3, "h": 4}), ({}, {}), ([1, 2], [1, 2]), ([1, 2], [1, 3])]


def clock_checks(scenarios):
    """what the normalised records cannot show: a hold and a pause are where they belong on the task's clock"""
    by_name = {sc["name"]: sc for sc in scenarios}

    def timed(name):
        sc, holds = by_name[name], list(by_name[name].get("hold") or [])
        win = window_of(StubDriver(Fake()), sc)
        eng = StubEngine([fill(r) for r in sc["replies"]], 5)
        return loop.run_task(eng, win.drv, win, rules_of(sc["bundle"], sc.get("allow"), bool(sc.get("confirm"))), fill(sc["task"]),
                             hold=lambda: bool(holds and holds.pop(0)), pace_ms=sc.get("pace_ms", 0))

    out = timed("hold_before_turn")                          # two looks, 50 ms apart, before the first read
    if not (out["held_ms"] >= 2 * loop.HOLD_POLL * 1000 - 5 and out["first_action_ms"] < out["held_ms"] / 2):
        raise SystemExit("a hold is on the task's clock: %r" % {k: out[k] for k in ("held_ms", "first_action_ms", "wall_ms")})
    t = time.perf_counter()
    out, pace = timed("paced"), by_name["paced"]["pace_ms"]  # two actions, a pause after each: off the clock like a hold
    total = (time.perf_counter() - t) * 1000
    if not (out["first_action_ms"] < pace and out["paced_ms"] >= 2 * pace - 1 and out["wall_ms"] + out["paced_ms"] <= total + 1 and "held_ms" not in out):
        raise SystemExit("the pause is not where it belongs: %r of %r" % ({k: out[k] for k in ("first_action_ms", "wall_ms", "paced_ms")}, total))


def main():
    import inspect
    if "should_stop" not in inspect.signature(loop.run_task).parameters:
        raise SystemExit("this prototype's loop.run_task has no should_stop: point PROTOTYPE_DIR at the version with events and a stop flag")
    with open(os.path.join(HERE, "scenarios.json")) as fh:
        scenarios = json.load(fh)
    system, text = grammar.system_prompt(6), grammar.user_text("add 7 and 8", 240, 400, ["click #af"] * 14, ["fb %d" % i for i in range(10)], 3, 10, '#af button "7" 146 338')
    stub = types.SimpleNamespace(model="test-model", extra={"temperature": 0.2, "reasoning_effort": "none", "note": "é"})
    expected = {
        "system_prompt_6": system,
        "user_text": text,
        "user_text_first_turn": grammar.user_text("t", 1, 2, [], [], 1, 10, ""),
        "user_text_since": grammar.user_text("t", 1, 2, [], ["fb"], 2, 10, "", ["the user says: x"], 'Since the start of the task: newly shown: row "a.txt"'),
        "body_with_image": engine.Engine.body(stub, system, text + " 日本", b"\xff\xd8 not a real picture \xff\xd9").decode(),
        "body_without_image": engine.Engine.body(types.SimpleNamespace(model="m", extra={}), "s", "t", None).decode(),
        "machine": list(MACHINE),
        "password": PASSWORD,
        "new_password": NEW_PASSWORD,
        "secret": list(SECRET),
        "machine_ids": machine_facts(),
        "hide": [[t, driver.hide(t, MACHINE)] for t in ("", "nothing here", MACHINE[0], "a %s b %s c %s" % (MACHINE[0], MACHINE[1], MACHINE[0]), MACHINE[0][:-1],
                                                         MACHINE[0].lower(), MACHINE[0] * 2 + MACHINE[1][1:])],
        "window": window_facts(),
        "window_nothing_hidden": {k: v for k, v in window_facts(()).items() if k in ("rows", "names", "diff")},
        "keys": {b: [[k, list(policy.policy_for(b).key(k))] for k in KEYS] for b in BUNDLES},
        "watch": watch_facts(),
        "typing": {b: policy.policy_for(b).typing() for b in BUNDLES},
        "note": note_facts(),
        "keys_and_cursor": key_facts(),
        "confirm_names": [[n, policy.says_consequences(n)] for n in NAMES],
        "enters_text": {b: [[k, policy.policy_for(b).enters_text(("press", [k]))] for k in KEYS] + [["type", policy.policy_for(b).enters_text(("type", ["x"]))]]
                        for b in BUNDLES},
        "answers": [[line, cli.read_answer(line)] for line in ("\n", "y\n", " Y \n", "n\n", "q\n", "Q", "yes\n", "quit\n", "x\n", "", "\r\n", "y y\n", " \n", "N\n")],
        "need_lines": [[n, cli.need_line(n)] for n in (
            {"need": "password", "name": "Password", "frame": None, "window": {"pid": 1, "window_id": 2, "app": "Notes"}},
            {"need": "password", "name": "", "frame": None, "window": {"pid": 1, "window_id": 2, "app": None}},
            {"need": "confirm", "line": "click #ae", "name": "Send", "frame": {"x": 1, "y": 2, "w": 3, "h": 4}, "window": {"pid": 1, "window_id": 2, "app": "Notes"}},
            {"need": "confirm", "line": "press Enter", "name": "return", "frame": None, "window": {"pid": 1, "window_id": 2, "app": "Notes"}, "controls": ["Send", "Delete note\u2026", "Pay now"]},
            {"need": "confirm", "line": "press cmd+Backspace", "name": "cmd+delete", "frame": None, "window": {"pid": 1, "window_id": 2, "app": None}, "controls": []},
            {"need": "confirm", "line": "type \"hi\\n\"", "name": "return", "frame": None, "window": {"pid": 1, "window_id": 2, "app": "Forms"}, "controls": ["Send"]})],
        "same_frame": [[a, b, loop.same_frame(a, b)] for a, b in FRAMES],
        "focus": focus_facts(),
        "compare": compare_facts(),
        "nodes": node_facts(),
        "scenarios": {sc["name"]: run_scenario(sc) for sc in scenarios},
    }
    clock_checks(scenarios)
    with open(os.path.join(HERE, "expected.json"), "w") as fh:
        json.dump(expected, fh, ensure_ascii=False, indent=1)
        fh.write("\n")
    with open(os.path.join(HERE, "..", "grammar.rs"), "w") as fh:
        fh.write(grammar_rs())
    print("lines: %d, tool calls: %d, unquote: %d, keys: %d x %d, comparisons: %d, scenarios: %d"
          % (len(LINES), len(TOOLCALLS), len(UNQUOTE), len(KEYS), len(BUNDLES), len(COMPARE), len(scenarios)))


if __name__ == "__main__":
    main()
