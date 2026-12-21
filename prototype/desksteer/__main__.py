"""Command line of the prototype.

    python3 -m desksteer windows [--json]                               the windows a task can be given
    python3 -m desksteer run --app com.apple.calculator "compute 47 + 58"   open (or reuse) a window of the app and work in it
    python3 -m desksteer run --window PID:WINDOW_ID "..."               work in a window that is already open

With --events every step is printed as one JSON object per line (this is what the menu-bar app reads). SIGINT or SIGTERM
stops the task: nothing more is sent to the desktop after the signal. Environment: see engine.py and driver.py.

Some steps are the user's: entering a password, and (unless --no-confirm is given) allowing a click that sends, deletes,
pays or publishes, or a key that may press such a control. `run` then prints one line on stderr and reads one line from stdin: empty or y = go on, n = no,
q = stop the task. When stdin is not a terminal nobody can answer, and the answer is no.
"""
from __future__ import annotations

import argparse
import dataclasses
import json
import plistlib
import signal
import subprocess
import sys
import time

from .driver import Driver, Win
from .engine import Engine
from .loop import DECLINE, PROCEED, STOP, run_task
from .policy import policy_for


def bundle_of(pid: int) -> str:
    """bundle id of a running app, read from the Info.plist of the app its executable sits in ("" when there is none)"""
    try:
        exe = subprocess.run(["/bin/ps", "-o", "comm=", "-p", str(pid)], capture_output=True, timeout=5).stdout.decode().strip()
        k = exe.rfind(".app/")
        if k < 0:
            return ""
        with open(exe[: k + 4] + "/Contents/Info.plist", "rb") as fh:
            return str(plistlib.load(fh).get("CFBundleIdentifier") or "")
    except Exception:  # noqa: BLE001
        return ""


def list_windows(drv: Driver) -> list[dict]:
    return [{"pid": w["pid"], "window_id": w["window_id"], "app": w.get("app_name") or "", "title": w.get("title") or "", "width": w["bounds"]["width"], "height": w["bounds"]["height"]}
            for w in drv.windows() if w["bounds"]["width"] > 120 and w["bounds"]["height"] > 80]


def open_window(drv: Driver, bundle_id: str, urls: list[str] | None = None, title: str | None = None, tries: int = 25) -> Win | None:
    before = {w["window_id"] for w in drv.windows()}
    sc, _, _ = drv.call("launch_app", {"bundle_id": bundle_id, **({"urls": urls} if urls else {})})
    name = sc.get("name")
    pid = (sc.get("launch_state") or {}).get("pid") or sc.get("pid")
    for _ in range(tries):
        ws = [w for w in drv.windows() if w["bounds"]["width"] > 120 and (title is None or w.get("title") == title)
              and ((pid and w["pid"] == pid) or (name and w.get("app_name") == name) or w["window_id"] not in before)]
        if ws:
            return front(drv, Win(drv, ws[0]))
        time.sleep(0.3)
    return None


def front(drv: Driver, win: Win) -> Win:
    drv.call("bring_to_front", dict(win.P))                  # keys reach the app only when its window is the key window
    time.sleep(0.4)
    return win


def need_line(need: dict) -> str:
    """a need in one plain line for the terminal"""
    name, app = need["name"] or "(no name)", need["window"]["app"] or "the app"
    if need["need"] == "password":
        return f'your turn: enter the password in "{name}" ({app}), then press Return here [Return = done, n = not entered, q = stop the task]'
    if "controls" in need:                                   # a key: what it may press, as far as the window shows
        may = " It may press " + ", ".join(f'"{n}"' for n in need["controls"]) + "." if need["controls"] else ""
        return f'your turn: allow the key {name} (`{need["line"]}`) in {app}?{may} [Return or y = yes, n = no, q = stop the task]'
    return f'your turn: allow `{need["line"]}` on "{name}" ({app})? [Return or y = yes, n = no, q = stop the task]'


def read_answer(line: str) -> str:
    """the user's answer from one line of input ("" without a line end: the input ended, which is a no)"""
    if not line:
        return DECLINE
    s = line.strip().lower()
    return PROCEED if s in ("", "y") else STOP if s == "q" else DECLINE


def ask_user(need: dict) -> str:
    """print the need on stderr and read the answer from stdin; without a terminal nobody can answer: no"""
    if not sys.stdin.isatty():
        print(f"desksteer: {need_line(need)} (no terminal: answered no)", file=sys.stderr, flush=True)
        return DECLINE
    print(f"desksteer: {need_line(need)} ", end="", file=sys.stderr, flush=True)
    return read_answer(sys.stdin.readline())


def main() -> None:
    ap = argparse.ArgumentParser(prog="desksteer")
    sub = ap.add_subparsers(dest="cmd", required=True)
    w = sub.add_parser("windows", help="list the windows a task can be given")
    w.add_argument("--json", action="store_true")
    r = sub.add_parser("run", help="run one task on one app window")
    g = r.add_mutually_exclusive_group(required=True)
    g.add_argument("--app", help="bundle id, for example com.apple.calculator")
    g.add_argument("--window", help="PID:WINDOW_ID of an open window, as printed by `windows`")
    r.add_argument("--open", action="append", default=[], help="with --app: a file or folder to open")
    r.add_argument("--endpoint")
    r.add_argument("--model")
    r.add_argument("--events", action="store_true", help="print one JSON object per step")
    r.add_argument("--no-confirm", action="store_true", help="do not ask before a click or a key that sends, deletes, pays or publishes")
    r.add_argument("task")
    a = ap.parse_args()
    drv = Driver()
    try:
        if a.cmd == "windows":
            ws = list_windows(drv)
            if a.json:
                print(json.dumps(ws, ensure_ascii=False))
            else:
                for x in ws:
                    print(f'{x["pid"]}:{x["window_id"]}\t{x["app"]}\t{x["title"]}')
            return
        stop = {"now": False}
        for sig in (signal.SIGINT, signal.SIGTERM):
            signal.signal(sig, lambda *_: stop.update(now=True))

        def emit(kind: str, data: dict) -> None:
            if a.events:
                print(json.dumps({"event": kind, **{k: v for k, v in data.items() if k not in ("got_ms", "exec_ms")}}, ensure_ascii=False), flush=True)
            elif kind == "command":
                print(f"  {data['line']}" + (f"   [not sent: {data['why']}]" if data.get("why") else ""), flush=True)

        eng = Engine(a.endpoint, a.model)
        if a.window:
            pid, wid = (int(x) for x in a.window.split(":"))
            mine = next((x for x in drv.windows() if x["pid"] == pid and x["window_id"] == wid), None)
            if mine is None:
                emit("end", {"stop": "no such window"})
                raise SystemExit(2)
            win, bundle = front(drv, Win(drv, mine)), bundle_of(pid)
        else:
            win, bundle = open_window(drv, a.app, a.open or None), a.app
            if win is None:
                emit("end", {"stop": f"no window of {a.app} appeared"})
                raise SystemExit(2)
        policy = dataclasses.replace(policy_for(bundle), confirm=not a.no_confirm)
        emit("start", {"app": win.app_name, "bundle": bundle, "pid": win.pid, "window_id": win.wid, "model": eng.model, "endpoint": f"{eng.host}:{eng.port}", "read_only": policy.read_only})
        out = run_task(eng, drv, win, policy, a.task, on_event=emit, should_stop=lambda: stop["now"], on_need=ask_user)
        if not a.events:
            print(json.dumps({k: out[k] for k in ("stop", "n_turns", "actions", "refused", "first_action_ms", "done_said", "fail_said")}, ensure_ascii=False))
    finally:
        drv.close()


if __name__ == "__main__":
    main()
