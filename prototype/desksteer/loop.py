"""The loop: read the window, ask the model, send each command line as it arrives, read again.

Three things the loop does that a plain "screenshot in, click out" loop does not:

  * the model gets an element list (ids, labels, positions) next to the screenshot;
  * "done" only counts in a turn of its own, after a fresh read of the window;
  * feedback after every turn: which element each click landed on, what changed in the window, what was refused and why.
"""
from __future__ import annotations

import re
import time

from . import grammar
from .driver import Driver, Win, failed, hide, index_of, kind_of
from .engine import Engine, ask
from .policy import Policy

TURNS, PER_TURN, SECONDS = 10, 6, 90


def execute(win: Win, policy: Policy, c, w: int, h: int, token: int | None = None) -> tuple[str, str]:
    """send one parsed command. -> (reason it was not sent or "", name of the element a click landed on)"""
    kind, a = c
    P, drv = win.P, win.drv
    if kind in ("click", "double"):
        tool = "click" if kind == "click" else "double_click"
        if token is not None:
            e = win.el(token)
            if e is None:
                return "no such element in this turn's list", ""
            why = policy.click(win, e)
            if why:
                return why, ""
            hitname = f'{kind_of(e)} "{win.name_of(e)[:32]}"'
            sc, _, _ = drv.call(tool, {"element_token": f"{win.sid}:{token}", "post_action_wait": "none"})
            if failed(sc) and win.centre(e):                 # some rows take no accessibility action: click their centre instead
                px, py = win.centre(e)
                sc, _, _ = drv.call(tool, dict(P, x=round(px), y=round(py), post_action_wait="none"))
            return failed(sc), hitname
        if not (0 <= a[0] <= 1000 and 0 <= a[1] <= 1000):
            return f"{kind} {a[0]:g} {a[1]:g}: outside the screenshot", ""
        px, py = a[0] / 1000 * w, a[1] / 1000 * h
        e = win.hit(px, py)
        why = policy.click(win, e)
        if why:
            return why, ""
        hitname = "no listed element (plain area)" if e is None else f'{kind_of(e)} "{win.name_of(e)[:32]}"'
        sc, _, _ = drv.call(tool, dict(P, x=round(px), y=round(py), post_action_wait="none"))
        return failed(sc), hitname
    if kind == "type":
        why = policy.typing()
        if why:
            return why, ""
        sc, _, _ = drv.call("type_text", dict(P, text=a[0], post_action_wait="none"))
        if policy.keys_as_text and sc.get("code") == "no_focused_text_input" and len(a[0]) <= 40:
            for ch in a[0]:                                  # no text field in this window: send the text as key presses
                ch = {"×": "*", "÷": "/", "−": "-", "\n": "return", " ": ""}.get(ch, ch)
                if not ch:
                    continue
                k = {"*": ("8", ["shift"]), "+": ("=", ["shift"])}.get(ch, (ch, []))
                sc, _, _ = drv.call("press_key", dict(P, key=k[0], modifiers=k[1], post_action_wait="none"))
                if failed(sc):
                    return f"key {ch}: {failed(sc)}", ""
                time.sleep(0.04)
        return failed(sc), ""
    if kind == "press":
        k = policy.key(a[0])
        if k[0] == "refuse":
            return k[1], ""
        sc, _, _ = (drv.call("hotkey", dict(P, keys=k[2] + [k[1]], post_action_wait="none")) if k[2]
                    else drv.call("press_key", dict(P, key=k[1], post_action_wait="none")))
        return failed(sc), ""
    if kind == "scroll":
        if not (0 <= a[0] <= 1000 and 0 <= a[1] <= 1000):
            return "scroll: outside the screenshot", ""
        dx, dy = a[2], a[3]
        d = ("down" if dy > 0 else "up") if abs(dy) >= abs(dx) else ("right" if dx > 0 else "left")
        sc, _, _ = drv.call("scroll", dict(P, x=round(a[0] / 1000 * w), y=round(a[1] / 1000 * h), direction=d, amount=max(1, min(10, round(max(abs(dx), abs(dy)) / 100)))))
        return failed(sc), ""
    if kind == "wait":
        time.sleep(a[0] / 1000)
    return "", ""


def watch(drv: Driver, win: Win, base: set, titles: list[str] | None = None) -> str:
    """after a turn: "" or the reason the task has to stop (a window of another app appeared, the task window left its allowed titles)"""
    ws = drv.windows()
    foreign = [w["app_name"] for w in ws if w["app_name"] != win.app_name and (w["app_name"], w.get("title")) not in base]
    if foreign:
        return f"outside: a window of {foreign[0]} appeared"
    mine = next((w for w in ws if w["window_id"] == win.wid), None)
    if mine is None:
        return "window_gone"
    if titles and mine.get("title") not in titles:
        time.sleep(1.0)                                      # a title can show a progress text for a moment
        mine = next((w for w in drv.windows() if w["window_id"] == win.wid), None) or mine
        if mine.get("title") not in titles:
            return f"left: the window shows {mine.get('title')!r}"
    return ""


def run_task(eng: Engine, drv: Driver, win: Win, policy: Policy, instruction: str, titles: list[str] | None = None, on_event=None, should_stop=None) -> dict:
    """Drive one window until the model writes done, the turns or the time run out, the watch stops the task, or the user does.

    on_event(kind, data) is called with "turn" (a window read is about to be sent to the model), "command" (a command was sent or refused),
    "reply" (the model's turn is over) and "end". should_stop() is asked before every turn and before every command; once it returns
    True nothing more is sent to the desktop.
    """
    say = on_event or (lambda *_: None)
    halt = should_stop or (lambda: False)
    base = {(w["app_name"], w.get("title")) for w in drv.windows()}
    system = grammar.system_prompt(PER_TURN)
    hist, fb, turns = [], [], []
    st = {"done": None, "first": None, "actions": 0, "acted": False, "tc": None, "last": None, "stop": "turns", "refused": 0}
    t_ep = time.perf_counter()
    ep = lambda: round((time.perf_counter() - t_ep) * 1000, 1)  # noqa: E731
    for n in range(1, TURNS + 1):
        if ep() > SECONDS * 1000:
            st["stop"] = "time"
            break
        if halt():
            st["stop"] = "stopped"
            break
        t0 = time.perf_counter()
        if n > 1:
            d = win.diff()
            if d:
                fb.append(f"after turn {n - 1}, changes in the window: {d}")
        try:
            jpeg, w, h, _ = win.observe()
        except RuntimeError as e:
            st["stop"] = f"window_gone: {str(e)[:80]}"
            break
        read_ms = round((time.perf_counter() - t0) * 1000, 1)
        rows = win.rows()
        # the last check on what the model reads: the machine's serial number and UUID are replaced wherever they turn up
        body = eng.body(system, hide(grammar.user_text(instruction, w, h, hist, fb, n, TURNS, rows), win.hidden), jpeg)
        say("turn", {"turn": n, "read_ms": read_ms, "elements": rows.count("\n") + 1 if rows else 0})
        cmds = []
        st["acted"], st["tc"], st["last"], st["sent"] = False, None, None, None

        def run(c, ln: str, ms, token=None) -> bool:
            """send one command; st["sent"] says afterwards whether it reached the desktop (None: the user stopped the task)"""
            got = ms()
            shown = hide(ln.strip(), win.hidden)             # the line as it is fed back to the model: hidden before it is cut to length
            st["sent"] = None if halt() else False
            if st["sent"] is None:                                       # the user pressed stop: read the rest of the reply, send nothing
                cmds.append({"line": ln[:200], "kind": "not_sent", "why": "stopped", "got_ms": got})
                return True
            if c[0] == "reject":
                cmds.append({"line": ln[:200], "kind": "reject", "why": c[1], "got_ms": got})
                fb.append(f"rejected: {shown[:80]} ({c[1]})")
                return True
            if c[0] == "done":
                if st["acted"]:
                    cmds.append({"line": ln[:200], "kind": "done_ignored", "got_ms": got})
                    fb.append("done ignored: write done alone in a new turn, after checking the fresh screenshot")
                    return True
                st["done"] = c[1][0]
                cmds.append({"line": ln[:200], "kind": "done", "got_ms": got})
                say("command", cmds[-1])
                return True
            why, hitname = execute(win, policy, c, w, h, token)
            why = hide(why, win.hidden)                      # a Driver's reason is cut to length below: hide first
            row = {"line": ln[:200], "kind": c[0], "args": c[1], "got_ms": got, "exec_ms": round(ms() - got, 1)}
            if hitname:
                row["hit"] = hitname
                fb.append(f"{shown[:40]} -> {hitname}")
            if why:
                row["kind"], row["why"] = "reject", why
                fb.append(f"not sent: {shown[:40]} ({why[:140]})")
                st["refused"] += 1
            else:
                hist.append(shown[:120] + (f" ({hitname})" if hitname else ""))
                st["last"], st["sent"] = c, True
                if c[0] in grammar.UI:
                    st["acted"] = True
                    st["actions"] += 1
                    if st["first"] is None:
                        st["first"] = ep()
            cmds.append(row)
            say("command", row)
            return True

        def plain(s: str, ms) -> bool:
            m = re.match(r"^(click|double|type)\s+#([a-z]{2})\b\s*(.*)$", s.strip(), re.I)
            if m:
                v = m[1].lower()
                ok = run(("click" if v == "type" else v, []), f"click #{m[2]}" if v == "type" else s, ms, token=index_of(m[2].lower()))
                if v == "type":
                    t = grammar.unquote(m[3])
                    if t and st["sent"] is None:             # the user pressed stop before the click
                        cmds.append({"line": f'type "{t}"'[:200], "kind": "not_sent", "why": "stopped", "got_ms": ms()})
                        return True
                    if t and not st["sent"]:                 # the click was refused or failed: the text is NOT typed
                        row = {"line": f'type "{t}"'[:200], "kind": "reject", "args": [t], "why": f"not typed: the click on #{m[2].lower()} was not sent", "got_ms": ms()}
                        fb.append(f"not sent: {hide(row['line'], win.hidden)[:40]} ({row['why']})")
                        cmds.append(row)
                        say("command", row)
                        return True                          # with its click the pair counts as one command
                    return run(("type", [t]) if t else ("reject", "type: needs quoted text"), f'type "{t}"' if t else s, ms)
                return ok
            c = grammar.parse(s)
            if c is None:
                cmds.append({"line": s[:200], "kind": "prose", "got_ms": ms()})
                return False
            return run(c, s, ms)

        def flush_tc(ms) -> bool:
            buf, st["tc"] = st["tc"], None
            c = grammar.from_toolcall(buf)
            if c is None:
                cmds.append({"line": ("<function=" + " ".join(buf))[:200], "kind": "prose", "got_ms": ms()})
                return False
            if st["last"] is not None and c[0] == st["last"][0] and c[1] == st["last"][1]:
                cmds.append({"line": ("<function=" + " ".join(buf))[:200], "kind": "repeat", "got_ms": ms()})
                return False
            return run(c, grammar.toolcall_line(buf, c), ms)

        def on_line(ln: str, ms) -> bool:
            if st["done"] is not None:
                return False
            s = ln.split("</think>")[-1].strip()
            if st["tc"] is not None:
                if "</function>" in s or "</tool_call>" in s:
                    st["tc"].append(s.split("</function>")[0].split("</tool_call>")[0])
                    return flush_tc(ms)
                st["tc"].append(s)
                return False
            m = re.search(r"<function=(\w+)>", s)
            if m:
                head = s[: m.start()].replace("<tool_call>", "").strip()
                r = plain(head, ms) if head else False
                st["tc"] = [m[1], s[m.end():]]
                return r
            s = s.replace("<tool_call>", "").strip()
            return plain(s, ms) if s else False

        try:
            rec = ask(eng, body, PER_TURN, on_line)
            if st["tc"] is not None and st["done"] is None:
                flush_tc(lambda: rec["end_ms"])
        except Exception as e:  # noqa: BLE001
            turns.append({"turn": n, "error": f"{type(e).__name__}: {str(e)[:200]}"})
            st["stop"] = "error"
            break
        rec.update(turn=n, read_ms=read_ms, jpeg_bytes=len(jpeg) if jpeg else 0, img=[w, h], rows=rows.count("\n") + 1 if rows else 0, cmds=cmds)
        turns.append(rec)
        say("reply", {"turn": n, "first_token_ms": rec.get("first_token_ms"), "end_ms": rec.get("end_ms"), "commands": len(cmds)})
        if st["done"] is not None:
            st["stop"] = "done"
            break
        if halt():
            st["stop"] = "stopped"
            break
        if not any(c["kind"] in grammar.UI | {"wait"} for c in cmds):
            fb.append(f"turn {n}: no command was executed")
        time.sleep(0.25)
        stop = watch(drv, win, base, titles)
        if stop:
            st["stop"] = stop
            break
    say("end", {"stop": st["stop"], "done_said": st["done"], "actions": st["actions"], "refused": st["refused"], "first_action_ms": st["first"], "wall_ms": ep()})
    return {"stop": st["stop"], "turns": turns, "n_turns": len(turns), "actions": st["actions"], "refused": st["refused"], "first_action_ms": st["first"],
            "wall_ms": ep(), "done_said": st["done"]}
