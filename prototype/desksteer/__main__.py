"""python -m desksteer run --app com.apple.calculator "compute 47 + 58"

Opens (or reuses) one window of the app, makes it the key window, and runs the loop on it. Environment: see engine.py and driver.py.
"""
from __future__ import annotations

import argparse
import json
import time

from .driver import Driver, Win
from .engine import Engine
from .loop import run_task
from .policy import policy_for


def open_window(drv: Driver, bundle_id: str, urls: list[str] | None = None, title: str | None = None, tries: int = 25) -> Win | None:
    before = {w["window_id"] for w in drv.windows()}
    sc, _, _ = drv.call("launch_app", {"bundle_id": bundle_id, **({"urls": urls} if urls else {})})
    name = sc.get("name")
    pid = (sc.get("launch_state") or {}).get("pid") or sc.get("pid")
    for _ in range(tries):
        ws = [w for w in drv.windows() if w["bounds"]["width"] > 120 and (title is None or w.get("title") == title)
              and ((pid and w["pid"] == pid) or (name and w.get("app_name") == name) or w["window_id"] not in before)]
        if ws:
            win = Win(drv, ws[0])
            drv.call("bring_to_front", dict(win.P))          # keys reach the app only when its window is the key window
            time.sleep(0.4)
            return win
        time.sleep(0.3)
    return None


def main() -> None:
    ap = argparse.ArgumentParser(prog="desksteer")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run", help="run one task on one app window")
    r.add_argument("--app", required=True, help="bundle id, for example com.apple.calculator")
    r.add_argument("--open", action="append", default=[], help="a file or folder to open with the app")
    r.add_argument("--endpoint")
    r.add_argument("--model")
    r.add_argument("task")
    a = ap.parse_args()
    eng, drv = Engine(a.endpoint, a.model), Driver()
    try:
        win = open_window(drv, a.app, a.open or None)
        if win is None:
            raise SystemExit(f"no window of {a.app} appeared")
        out = run_task(eng, drv, win, policy_for(a.app), a.task,
                       on_event=lambda kind, row: print(f"  {row['line']}" + (f"   [not sent: {row['why']}]" if row.get("why") else "")) if kind == "command" else None)
        print(json.dumps({k: out[k] for k in ("stop", "n_turns", "actions", "refused", "first_action_ms", "done_said")}, ensure_ascii=False))
    finally:
        drv.close()


if __name__ == "__main__":
    main()
