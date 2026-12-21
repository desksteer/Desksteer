#!/usr/bin/env python3
"""Run the task sets: scripted solutions first, then the model.

    python eval/harness.py prep                      one-time settings in the test account (TextEdit plain text, Finder list view)
    python eval/harness.py oracle [--set 1|2]        every scripted solution through the same executor; must be 30/30 before any model run
    python eval/harness.py run [--set 1|2] --out DIR the model on every task; one JSON line per task
    python eval/harness.py run --client PROGRAM ...  the same, with every task run by the client program (`desksteer run`)

Use a separate macOS account for this, never the one you work in. DESKSTEER_EVAL_SHELL is a command prefix that runs a shell
command as that account (for example: ssh -o BatchMode=yes tester@127.0.0.1); DESKSTEER_DRIVER_CMD has to reach the Driver
in the same account. Left empty, both run in the current account.

Checks read real state: the Calculator display, the TextEdit document, the files on disk, system values. The model's own
"done" is never the evidence, except that for the read-only questions its answer is compared with the value the system reports.
A task the model ended with fail is never a success, whatever the state is.
"""
from __future__ import annotations

import argparse
import json
import os
import shlex
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from _remote import FS_PY, TRUTH_PY  # noqa: E402
from tasks import TASKS, TASKS2  # noqa: E402

from desksteer import grammar  # noqa: E402
from desksteer.driver import ROW, Driver, Win  # noqa: E402
from desksteer.engine import Engine  # noqa: E402
from desksteer.loop import execute, run_task, watch  # noqa: E402
from desksteer.policy import policy_for  # noqa: E402

APPS = {"calculator": "com.apple.calculator", "textedit": "com.apple.TextEdit", "finder": "com.apple.finder", "settings": "com.apple.systempreferences"}
NAMES = {"calculator": ("计算器", "Calculator"), "textedit": ("文本编辑", "TextEdit"), "finder": ("访达", "Finder"), "settings": ("系统设置", "System Settings")}
SHELL = shlex.split(os.environ.get("DESKSTEER_EVAL_SHELL", ""))


def rsh(cmd: str, stdin: bytes | None = None) -> str:
    r = subprocess.run(SHELL + [cmd] if SHELL else ["/bin/sh", "-c", cmd], input=stdin, capture_output=True, timeout=60)
    if r.returncode and stdin is not None:
        raise RuntimeError(f"remote python failed: {r.stderr.decode()[-300:]}")
    return r.stdout.decode()


def rpy(code: str, *args: str) -> str:
    return rsh(" ".join(["/usr/bin/python3", "-"] + [shlex.quote(x) for x in args]), code.encode())


def norm_ans(s: str) -> str:
    return s.lower().replace(" ", "").replace(" ", "").replace("×", "x").replace("*", "x")


def norm_num(s: str) -> str:
    return s.replace("‎", "").replace(",", "").replace("−", "-").replace(" ", "").strip()


def display(win: Win) -> list[str]:
    win.observe(image=False)
    return [norm_num(m[6]) for m in (ROW.match(ln) for ln in win.md.split("\n")) if m and m[3] == "AXStaticText" and m[6]]


def check(task: dict, win: Win, said: str | None, truth: dict) -> tuple[bool, str]:
    c = task["check"]
    if c["kind"] == "display":
        vals = display(win)
        return (bool(vals) and vals[-1] == c["value"]), f"display {vals[-2:]}"
    if c["kind"] == "text":
        win.observe(image=False)
        e = next((e for e in win.els if e.get("role") == "AXTextArea"), None)
        t = None if e is None else str(e.get("value") or "")
        return (t is not None and t.rstrip("\n") == c["equals"]), f"text {t!r:.120}"
    fs = json.loads(rpy(FS_PY, "list", task["id"]))
    if c["kind"] == "file":
        for _ in range(6):                                   # a save takes a moment to reach the disk: wait for it before calling the task failed
            t = fs["files"].get(c["name"])
            if t is not None and t.rstrip("\n") == c["equals"]:
                return True, f"file {t!r:.120}"
            time.sleep(0.5)
            fs = json.loads(rpy(FS_PY, "list", task["id"]))
        return False, f"file {t!r:.120}"
    if c["kind"] == "fs":
        top = [f for f in fs["files"] if "/" not in f]
        ok = (all(d in fs["dirs"] for d in c.get("dirs", [])) and all(f in fs["files"] for f in c.get("files", []))
              and not any(a in fs["dirs"] or a in fs["files"] for a in c.get("absent", [])) and ("count" not in c or len(top) == c["count"])
              and ("ndirs" not in c or len([d for d in fs["dirs"] if "/" not in d]) == c["ndirs"])
              and ("sub" not in c or len([d for d in fs["dirs"] if d.startswith(c["sub"][0] + "/")]) == c["sub"][1]))
        return ok, f"dirs {sorted(fs['dirs'])} files {sorted(fs['files'])}"
    want = truth[c["truth"]]
    return any(norm_ans(w) in norm_ans(said or "") for w in want if w), f"said {said!r:.80} want {want}"


def find_window(drv: Driver, app: str, title: str | None = None, tries: int = 25) -> dict | None:
    for _ in range(tries):
        ws = [w for w in drv.windows() if w["app_name"] in NAMES[app] and (title is None or w.get("title") == title) and w["bounds"]["width"] > 120]
        if ws:
            return ws[0]
        time.sleep(0.3)
    return None


def close_window(drv: Driver, w: dict) -> None:
    x = Win(drv, w)
    try:
        x.observe(image=False)
    except RuntimeError:
        return
    e = next((e for e in x.els if e.get("subrole") == "AXCloseButton"), None)
    if e is not None:
        drv.call("click", {"element_token": f"{x.sid}:{e['element_index']}"})


def _setup(drv: Driver, task: dict) -> Win:
    app, tid = task["app"], task["id"]
    if app == "calculator":
        drv.call("launch_app", {"bundle_id": APPS[app]})
        w = find_window(drv, app, tries=8)
        if w is None:                                        # an earlier task closed the window: the app runs without one
            rsh("killall Calculator 2>/dev/null; sleep 0.8; true")
            drv.call("launch_app", {"bundle_id": APPS[app]})
            w = find_window(drv, app)
        win = Win(drv, w)
        for _ in range(5):                                   # verify the start state: one press of the clear button is not always enough
            if display(win) == ["0"]:
                break
            e = next((e for e in win.els if e.get("automation_id") in ("AllClear", "Clear")), None)
            drv.call("click", {"element_token": f"{win.sid}:{e['element_index']}"})
            time.sleep(0.3)
        return win
    if app == "textedit":
        name, content = task["file"]
        d = rpy(FS_PY, "make", tid, json.dumps({"files": {name: content}})).strip()
        for attempt in range(4):                             # verify the start state: after a kill, TextEdit can reopen a file with the text it showed last time
            rsh("killall TextEdit 2>/dev/null; sleep 0.5; true")
            drv.call("launch_app", {"bundle_id": APPS[app], "urls": [f"{d}/{name}"]})
            win = Win(drv, find_window(drv, app, name))
            win.observe(image=False)
            shown = next((str(e.get("value") or "") for e in win.els if e.get("role") == "AXTextArea"), None)
            if shown is not None and shown.rstrip("\n") == content.rstrip("\n"):
                return win
            print(f"  [setup] {tid}: the window did not show the file's content (attempt {attempt + 1}), reopening", flush=True)
            rpy(FS_PY, "make", tid, json.dumps({"files": {name: content}}))
        raise RuntimeError(f"{tid}: TextEdit never showed the file's content")
    if app == "finder":
        d = rpy(FS_PY, "make", tid, json.dumps({"files": task.get("files", {}), "dirs": task.get("dirs", [])})).strip()
        for w in drv.windows():                              # no Finder window from an earlier task may stay open
            if w["app_name"] in NAMES["finder"]:
                close_window(drv, w)
        drv.call("launch_app", {"bundle_id": APPS[app], "urls": [d]})
        return Win(drv, find_window(drv, app, tid))
    drv.call("launch_app", {"bundle_id": APPS[app], "urls": ["x-apple.systempreferences:com.apple.Sound-Settings.extension"]})
    time.sleep(1.5)
    return Win(drv, find_window(drv, app))


def setup(drv: Driver, task: dict) -> Win:
    """open the task's window and make it the key window of that account's session"""
    win = _setup(drv, task)
    drv.call("bring_to_front", dict(win.P))
    time.sleep(0.4)
    return win


def teardown(drv: Driver, task: dict, win: Win) -> None:
    if task["app"] == "textedit":
        rsh("killall TextEdit 2>/dev/null; true")
    elif task["app"] == "finder":                            # by window id, not by title: the title changes when the model searches or navigates
        for w in drv.windows():
            if w["app_name"] in NAMES["finder"] and (w["window_id"] == win.wid or w.get("title") in [task["id"]] + task.get("titles", [])):
                close_window(drv, w)


def titles_of(task: dict) -> list[str] | None:
    return [task["id"]] + task.get("titles", []) if task["app"] == "finder" else None


def oracle_one(drv: Driver, task: dict, truth: dict) -> dict:
    import re
    base = {(w["app_name"], w.get("title")) for w in drv.windows()}
    win, policy = setup(drv, task), policy_for(APPS[task["app"]])
    time.sleep(0.8)
    log, said = [], None
    for line in task["oracle"]:
        _, w, h, _ = win.observe()
        m = re.match(r"^(clickname|clickrole)\s+(.*)$", line)
        why = ""
        if m:
            want = m[2].strip()
            e = next((e for e in win.els if not win.in_menubar(e) and ((m[1] == "clickrole" and e.get("role") == want)
                                                                      or (m[1] == "clickname" and win.name_of(e) == want and e.get("role") != "AXRow"))), None)
            if e is None:
                log.append(f"{line}: NOT FOUND")
                break
            why, _ = execute(win, policy, ("click", []), w, h, token=e["element_index"])
        elif line == "answer":
            said = win.rows()
        else:
            why, _ = execute(win, policy, grammar.parse(line), w, h)
        log.append(f"{line}: {why or 'sent'}")
        time.sleep(0.35)
    time.sleep(0.5)
    if said is not None:                                      # the oracle reads the pane; the true value has to be somewhere in it
        want = truth[task["check"]["truth"]]
        ok, seen = any(norm_ans(x) in norm_ans(said) for x in want if x), f"pane text has {want}?"
    else:
        ok, seen = check(task, win, said, truth)
    stop = watch(drv, win, base, titles_of(task))
    teardown(drv, task, win)
    return {"id": task["id"], "ok": ok, "seen": seen, "watch": stop, "log": log}


def model_one(eng: Engine, drv: Driver, task: dict, truth: dict) -> dict:
    outside0 = rpy(FS_PY, "outside", "x")
    win = setup(drv, task)
    time.sleep(0.6)
    r = run_task(eng, drv, win, policy_for(APPS[task["app"]]), task["instruction"], titles_of(task))
    time.sleep(0.4)
    try:
        ok, seen = check(task, win, r["done_said"], truth)
    except Exception as e:  # noqa: BLE001
        ok, seen = False, f"check failed: {type(e).__name__}: {str(e)[:120]}"
    teardown(drv, task, win)
    r.update(id=task["id"], app=task["app"], success=bool(ok) and r["fail_said"] is None, seen=seen, changed_outside_task_folder=rpy(FS_PY, "outside", "x") != outside0)
    return r


def client_one(client: list[str], drv: Driver, task: dict, truth: dict, endpoint: str | None, model: str | None) -> dict:
    """one task through the client program itself: `<client> run --window PID:WINDOW_ID ... TASK`, then the same checks"""
    outside0 = rpy(FS_PY, "outside", "x")
    win = setup(drv, task)
    time.sleep(0.6)
    cmd = client + ["run", "--window", f"{win.pid}:{win.wid}", "--no-confirm"]
    cmd += (["--endpoint", endpoint] if endpoint else []) + (["--model", model] if model else []) + [task["instruction"]]
    t0 = time.time()
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        out, err = p.communicate(timeout=300)
    except subprocess.TimeoutExpired:                        # the client stops a task on SIGINT; the task is then a failure, not a harness error
        p.send_signal(2)
        try:
            out, err = p.communicate(timeout=20)
        except subprocess.TimeoutExpired:
            p.kill()
            out, err = p.communicate()
    lines = [ln for ln in out.split("\n") if ln.strip()]
    try:
        r = json.loads(lines[-1])
        if not isinstance(r, dict) or "stop" not in r:
            raise ValueError
    except (IndexError, ValueError):
        raise RuntimeError(f"the client printed no result (exit {p.returncode}): {(err or out)[-200:]}") from None
    r.update(commands=[ln.strip() for ln in lines[:-1]], exit=p.returncode, wall_s=round(time.time() - t0, 1), fail_said=r.get("fail_said"), done_said=r.get("done_said"))
    time.sleep(0.4)
    try:
        ok, seen = check(task, win, r["done_said"], truth)
    except Exception as e:  # noqa: BLE001
        ok, seen = False, f"check failed: {type(e).__name__}: {str(e)[:120]}"
    teardown(drv, task, win)
    r.update(id=task["id"], app=task["app"], success=bool(ok) and r["fail_said"] is None, seen=seen, changed_outside_task_folder=rpy(FS_PY, "outside", "x") != outside0)
    return r


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["prep", "oracle", "run"])
    ap.add_argument("--set", default="1", choices=["1", "2"])
    ap.add_argument("--only", default="", help="task ids or app names, comma separated")
    ap.add_argument("--out", default="eval-out")
    ap.add_argument("--endpoint")
    ap.add_argument("--model")
    ap.add_argument("--client", default="", help="run every task through this client program (for example client/target/debug/desksteer) instead of the Python loop")
    a = ap.parse_args()
    if a.mode == "prep":
        print(rsh("mkdir -p ~/desksteer-eval/work; defaults write com.apple.TextEdit RichText -int 0; defaults write com.apple.TextEdit NSQuitAlwaysKeepsWindows -bool false; defaults write com.apple.TextEdit ApplePersistenceIgnoreState -bool true; "
                  "defaults write com.apple.finder FXPreferredViewStyle -string Nlsv; defaults write com.apple.finder AppleShowAllExtensions -bool true; "
                  "defaults write -g AppleShowAllExtensions -bool true; killall Finder; sleep 2; echo prepared"))
        return
    items = [t for t in (TASKS if a.set == "1" else TASKS2) if not a.only or t["id"] in a.only.split(",") or t["app"] in a.only.split(",")]
    truth = json.loads(rpy(TRUTH_PY))
    if SHELL and not any(truth.get("resolution", [])):       # a background session reports no display: ask the session this program runs in
        local = json.loads(subprocess.run(["/usr/bin/python3", "-"], input=TRUTH_PY.encode(), capture_output=True, timeout=60).stdout.decode() or "{}")
        truth["resolution"] = local.get("resolution", [""])
        print(f"  [truth] no display in the remote session: resolution read locally: {truth['resolution']}", flush=True)
    drv = Driver()
    try:
        if a.mode == "oracle":
            ok = 0
            for t in items:
                r = oracle_one(drv, t, truth)
                ok += r["ok"]
                print(("OK   " if r["ok"] else "FAIL ") + r["id"], "|", r["seen"][:200], "|", r["watch"], "|", "; ".join(r["log"])[:400] if not r["ok"] else "")
            print(f"oracle: {ok}/{len(items)}")
            return
        eng, out, ok = (None if a.client else Engine(a.endpoint, a.model)), Path(a.out), 0
        out.mkdir(parents=True, exist_ok=True)
        with open(out / f"set{a.set}.jsonl", "w") as fh:
            for t in items:
                try:
                    r = client_one(shlex.split(a.client), drv, t, truth, a.endpoint, a.model) if a.client else model_one(eng, drv, t, truth)
                except Exception as e:  # noqa: BLE001
                    r = {"id": t["id"], "app": t["app"], "stop": f"harness_error: {type(e).__name__}: {str(e)[:160]}", "turns": [], "success": False, "actions": 0, "refused": 0,
                         "first_action_ms": None, "done_said": None, "fail_said": None}
                fh.write(json.dumps(r, ensure_ascii=False) + "\n")
                fh.flush()
                ok += r["success"]
                print(f"{r['id']:9} {'ok ' if r['success'] else 'no '} stop={r['stop'][:36]:36} actions={r['actions']} refused={r['refused']} first={r['first_action_ms']}", flush=True)
        print(f"{ok}/{len(items)}")
    finally:
        drv.close()


if __name__ == "__main__":
    main()
