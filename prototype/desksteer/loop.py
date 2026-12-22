"""The loop: read the window, ask the model, send each command line as it arrives, read again.

Four things the loop does that a plain "screenshot in, click out" loop does not:

  * the model gets an element list (ids, labels, positions) next to the screenshot;
  * "done" only counts in a turn of its own, after a fresh read of the window, and so does "fail", the model's way of
    saying that the task is not complete and that it cannot complete it;
  * feedback after every turn: which element each click landed on, what changed in the window, what was refused and why;
  * from the second read of a view on, one line that says what is different from the start of the task (compare.py), so
    that the model can check the whole result before it writes done.

Some steps belong to the user. The loop then raises a need, stops reading the model's reply (no request is open while it
waits), asks the user through on_need and goes on with a fresh read of the window:

  * "password": text was about to go into a password field. It is never sent; the user enters it.
  * "confirm":  with the policy's `confirm` on, a click on a control that sends, deletes, pays or publishes waits for a yes,
    and so does a key that may press such a control (Enter outside a text field of several lines, cmd+return, cmd+delete).

The loop keeps track of where the cursor is from what it sent itself (a click on a text field, Tab, Enter). In a window
that has a password field, text without a target is not sent while that place is not known: the model is told to click
the field it means first.

A yes is bound to what the user was shown: the window is read again before anything is sent, and when the control, its
place, the window's title or the controls a key may press are no longer the same, nothing is sent.

For a window on the desktop run_task takes three more things: `hold` (nothing is sent while the user is using the
computer), `inbox` (instructions given during a task) and `pace_ms` (a pause after every action).
"""
from __future__ import annotations

import re
import time

from . import grammar
from .compare import Views
from .driver import HIDDEN, Driver, Win, failed, hide, index_of, is_secure, kind_of
from .engine import CUT, Engine, ask
from .policy import AREA, MOVES_ON, NOT_KNOWN, ORDINARY, PASSWORD, UNKNOWN, Policy, takes_text, text_fields, text_moves

TURNS, PER_TURN, SECONDS = 10, 6, 90
PROCEED, DECLINE, STOP = "proceed", "decline", "stop"       # the user's answers to a need
STALE = "stale"                      # what need_end says when the user said yes and the window was no longer what they were shown
CHANGED = "the window changed while you were deciding: look again"
FRAME_SLACK = 2                      # points a control's frame may differ between two reads and still be the same place
HOLD_POLL = 0.05                     # s between two looks at whether the user is still using the computer
HELD = "the user was using the computer: look again"
SAID_MAX = 300                       # characters of an instruction given during a task
SAID_KEPT = 5                        # instructions given during a task that stay in the feedback


def target(win: Win, c, w: int, h: int, token: int | None = None) -> dict | None:
    """the listed element a click would land on (None: not a click, a plain area, a point outside the screenshot, an unknown id)"""
    if c[0] not in ("click", "double"):
        return None
    if token is not None:
        return win.el(token)
    a = c[1]
    if not (0 <= a[0] <= 1000 and 0 <= a[1] <= 1000):
        return None
    return win.hit(a[0] / 1000 * w, a[1] / 1000 * h)


def where(win: Win) -> dict:
    """the window a need is about"""
    return {"pid": win.pid, "window_id": win.wid, "app": win.app_name}


def title_of(win: Win) -> str:
    """the window's title in the last read"""
    return next((str(e.get("title") or "") for e in win.els if e.get("role") == "AXWindow"), "")


def same_frame(a, b) -> bool:
    """two frames of one control in two reads: the same but for a point or two of rounding"""
    def sides(f):
        v = [f.get(k, 0) for k in ("x", "y", "w", "h")] if isinstance(f, dict) else None
        return v if v is not None and all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in v) else None

    p, q = sides(a), sides(b)
    if p is None or q is None:                               # not two frames in numbers: the same only when equal
        return a == b
    return all(abs(x - y) <= FRAME_SLACK for x, y in zip(p, q))


def place(win: Win, e: dict) -> dict:
    """what a need says about the element the user is asked about: its name, where it is on the screen, and the window"""
    return {"name": win.name_of(e), "frame": e.get("frame"), "window": where(win)}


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


def run_task(eng: Engine, drv: Driver, win: Win, policy: Policy, instruction: str, titles: list[str] | None = None, on_event=None, should_stop=None,
             on_need=None, hold=None, inbox=None, pace_ms: int = 0) -> dict:
    """Drive one window until the model writes done or fail, the turns or the time run out, the watch stops the task, or the
    user does. The result's "stop" says which: "done", "fail" (the model gave up: "fail_said" has its reason, and the task is
    NOT complete), "turns", "time", "stopped", "error", "window_gone...", or what the watch saw.

    on_event(kind, data) is called with "turn" (a window read is about to be sent to the model), "command" (a command was sent or refused),
    "need" (a step is the user's: the task waits), "need_end" (the user's answer), "reply" (the model's turn is over) and "end".
    should_stop() is asked before every turn and before every command; once it returns True nothing more is sent to the desktop.
    on_need(need) is called between "need" and "need_end" and returns PROCEED, DECLINE or STOP; it may take as long as the user
    takes, and that time counts neither against the time limit nor in the time to the first action. Without on_need every
    need is declined. A yes is bound to what the user was shown: the window is read again before anything is sent, and if
    the control, its place, the window's title or (for a key) the listed controls are no longer the same, nothing is sent
    and "need_end" says "stale". A password is different: there the yes means "I have entered it", and a field that is
    gone by then went with the page when they pressed Return. The answer stays a yes, and the model is told that the
    field is no longer shown.

    hold() is asked before every turn and before every command that would be sent: while it returns True (the user is using
    the computer) nothing is sent. Events "hold" and "hold_end"; the time counts like waiting for the user. A command that
    was about to be sent when the hold began is not sent afterwards: the turn ends and the window is read again. Such a
    turn does not count against the turn limit.
    inbox() is asked before every turn: a text it returns is an instruction given during the task. The model gets it as a
    feedback line that stays at the head of the feedback from then on (the last SAID_KEPT of them); event "said".
    pace_ms is a pause after every action that was sent; like the other two it is off the task's clock ("paced_ms").
    """
    say = on_event or (lambda *_: None)
    halt = should_stop or (lambda: False)
    answer = on_need or (lambda _need: DECLINE)
    holding = hold or (lambda: False)
    base = {(w["app_name"], w.get("title")) for w in drv.windows()}
    system = grammar.system_prompt(PER_TURN)
    hist, fb, turns = [], [], []
    st = {"done": None, "fail": None, "first": None, "actions": 0, "acted": False, "tc": None, "last": None, "stop": "turns", "refused": 0,
          "cursor": (UNKNOWN, None),  # where the cursor is, from what was sent: (UNKNOWN, None), (ORDINARY, the field's role), (PASSWORD, the field)
          "fields": None,            # the text fields of the read before
          "has_secure": False,       # the window has a password field
          "hide_raw": False,         # this turn's reply holds text that may be a password: it is not kept
          "pending": None,           # the command of this turn that waits for the user
          "waited": None,            # ms spent waiting for the user so far (None: never asked)
          "held": None,              # ms spent on hold so far (None: never held)
          "paced": None,             # ms spent in the pauses of pace_ms so far (None: no pause yet)
          "free": 0,                 # turns that were cut by a hold: they do not count against the turn limit
          "quit": False}             # the user answered a need with STOP
    t_ep = time.perf_counter()
    # the task's clock stands still while the user is asked and while the user is using the computer
    # and during the pauses the user's pace asks for
    ep = lambda: round((time.perf_counter() - t_ep) * 1000 - (st["waited"] or 0) - (st["held"] or 0) - (st["paced"] or 0), 1)  # noqa: E731
    said = []                        # what the user said during the task, as feedback lines
    views = Views()                  # what each view of the window showed when the task first saw it

    def wait_out(turn: int) -> float:
        """the user is using the computer: send nothing until they stop (or stop the task). Where the cursor is afterwards is
        not known."""
        say("hold", {"turn": turn})
        t = time.perf_counter()
        while not halt():
            time.sleep(HOLD_POLL)
            if not holding():
                break
        held = round((time.perf_counter() - t) * 1000, 1)
        st["held"] = round((st["held"] or 0) + held, 1)
        st["cursor"] = (UNKNOWN, None)
        say("hold_end", {"turn": turn, "held_ms": held})
        return held

    n = 0
    while n - st["free"] < TURNS:        # a task that is held again and again ends by the stop flag or the time limit only
        n += 1
        if ep() > SECONDS * 1000:
            st["stop"] = "time"
            break
        if halt():
            st["stop"] = "stopped"
            break
        if holding():
            wait_out(n)
            if halt():
                st["stop"] = "stopped"
                break
        t0 = time.perf_counter()
        since = win.since() if n > 1 else None
        try:
            jpeg, w, h, _ = win.observe()
        except RuntimeError as e:
            st["stop"] = f"window_gone: {str(e)[:80]}"
            break
        read_ms = round((time.perf_counter() - t0) * 1000, 1)
        d = win.changes(since)                               # made after the read: what a password field holds by now is hidden in it
        if d:
            fb.append(f"after turn {n - 1}, changes in the window: {d}")
        fields = text_fields(win)
        if st["fields"] is not None and fields != st["fields"]:
            st["cursor"] = (UNKNOWN, None)                   # a new page or sheet: the cursor may be anywhere
        st["fields"], st["has_secure"] = fields, any(is_secure(e) for e in win.els)
        # FOCUS SIGNAL: the Driver's own word on the cursor, when the answer to `since` has one (it has none after a change).
        # A password field or another text field is where the cursor is; anything else says nothing about typed text.
        seen = win.focused(since)
        if seen is not None and (is_secure(seen) or takes_text(seen)):
            st["cursor"] = (PASSWORD, place(win, seen)) if is_secure(seen) else (ORDINARY, seen.get("role"))
        told = inbox() if inbox else None
        told = hide(" ".join(str(told).split()), win.hidden)[:SAID_MAX] if told else ""
        if told:                                             # an instruction given during the task: one feedback line that stays
            said.append(f"the user says: {told}")
            say("said", {"turn": n, "text": told})
        rows = win.rows()
        # the last check on what the model reads: the machine's serial number and UUID are replaced wherever they turn up
        text = grammar.user_text(instruction, w, h, hist, fb, n, TURNS + st["free"], rows, said[-SAID_KEPT:], views.line(*win.nodes(), win.hidden))
        body = eng.body(system, hide(text, win.hidden), jpeg)
        say("turn", {"turn": n, "read_ms": read_ms, "elements": rows.count("\n") + 1 if rows else 0})
        cmds = []
        st["acted"], st["tc"], st["last"], st["sent"], st["pending"], st["hide_raw"] = False, None, None, None, None, False

        def perform(c, ln: str, shown: str, got, token=None, extra=None) -> None:
            """send one command that passed the checks, and write down what came of it"""
            landed, area = target(win, c, w, h, token), st["cursor"] == (ORDINARY, AREA)
            t = time.perf_counter()
            why, hitname = execute(win, policy, c, w, h, token)
            why = hide(why, win.hidden)                      # a Driver's reason is cut to length below: hide first
            row = {"line": ln[:200], "kind": c[0], "args": c[1], "got_ms": got, "exec_ms": round((time.perf_counter() - t) * 1000, 1)}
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
                if c[0] in ("click", "double"):
                    # Typed text goes where the cursor is. A click on a text field puts it there. After a click on anything
                    # else the place is known only if it was a password field (asking again is the safe side); a click on
                    # a label or a button can move the cursor out of an ordinary field.
                    if is_secure(landed):
                        st["cursor"] = (PASSWORD, place(win, landed))
                    elif landed is not None and takes_text(landed):
                        st["cursor"] = (ORDINARY, landed.get("role"))
                    elif st["cursor"][0] == ORDINARY:
                        st["cursor"] = (UNKNOWN, None)
                elif policy.leaves_field(c, area):
                    st["cursor"] = (UNKNOWN, None)           # Tab, Enter: the cursor may be in another field now
                if c[0] in grammar.UI:
                    st["acted"] = True
                    st["actions"] += 1
                    if st["first"] is None:
                        st["first"] = ep()
            row.update(extra or {})
            cmds.append(row)
            say("command", row)
            if pace_ms and not why and c[0] in grammar.UI:   # the user's chosen pace: a pause after every action that was sent
                t = time.perf_counter()
                while (time.perf_counter() - t) * 1000 < pace_ms and not halt():
                    time.sleep(min(HOLD_POLL, pace_ms / 1000))
                # the pause is the user's choice, not the task's time: off the clock like a wait for the user
                st["paced"] = round((st["paced"] or 0) + (time.perf_counter() - t) * 1000, 1)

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
            if c[0] == "fail":                               # like done: only alone in a turn, after a fresh read
                if st["acted"]:
                    cmds.append({"line": ln[:200], "kind": "fail_ignored", "got_ms": got})
                    fb.append("fail ignored: write fail alone in a new turn, after checking the fresh screenshot")
                    return True
                st["fail"] = c[1][0]
                cmds.append({"line": ln[:200], "kind": "fail", "got_ms": got})
                say("command", cmds[-1])
                return True
            kind, at = st["cursor"]
            area = (kind, at) == (ORDINARY, AREA)
            if policy.enters_text(c):
                # What the model wanted to enter may be a password: it is kept out of the records in both cases below.
                unseen = f'type "{HIDDEN}"' if c[0] == "type" else f"press {HIDDEN}"
                if kind == PASSWORD:
                    # the cursor is in a password field: the text is never sent, the user is asked to enter it
                    st["pending"], st["hide_raw"] = {"need": "password", "line": unseen, "got": got, "info": at}, True
                    return True
                why = ""
                if st["has_secure"] and kind == UNKNOWN:
                    why = NOT_KNOWN                          # the text could land in the password field: the model has to say where it goes
                elif st["has_secure"] and c[0] == "type" and text_moves(c[1][0], area)[0]:
                    why = MOVES_ON                           # the text after the tab would land in the next field
                if why:
                    row = {"line": unseen, "kind": "reject", "why": why, "got_ms": got}
                    fb.append(f"not sent: {unseen} ({why})")
                    st["refused"] += 1
                    st["hide_raw"] = True
                    cmds.append(row)
                    say("command", row)
                    return True
            if policy.confirm and c[0] in ("click", "double"):
                e = target(win, c, w, h, token)
                control = policy.consequential(win, e) if e is not None and not policy.click(win, e) else None
                if control is not None:                      # the click would be sent, and it has consequences: the user decides
                    st["pending"] = {"need": "confirm", "line": ln[:200], "got": got, "info": {"line": ln.strip()[:200], **place(win, control)},
                                     "c": c, "shown": shown, "token": token}
                    return True
            elif policy.confirm:
                key = policy.key_need(win, c, area)
                if key is not None:                          # the key may send, submit or delete: the user decides
                    info = {"line": ln.strip()[:200], "name": key[0], "frame": None, "window": where(win), "controls": key[1]}
                    st["pending"] = {"need": "confirm", "line": ln[:200], "got": got, "info": info, "c": c, "shown": shown, "token": None}
                    return True
            if holding():                                    # the user is using the computer: the reply ends here, nothing is sent
                st["pending"] = {"need": "hold", "line": ln[:200], "got": got, "shown": shown}
                return True
            perform(c, ln, shown, got, token)
            return True

        def reviewed(c, token):
            """what a yes is bound to: the control a click would operate (role, name, place) or the controls a key may press,
            and the window's title. None: the command would not ask any more."""
            if c[0] in ("click", "double"):
                e = target(win, c, w, h, token)
                control = policy.consequential(win, e) if e is not None and not policy.click(win, e) else None
                return None if control is None else {"role": control.get("role"), "name": win.name_of(control), "frame": control.get("frame"), "title": title_of(win)}
            key = policy.key_need(win, c, st["cursor"] == (ORDINARY, AREA))
            return None if key is None else {"key": key[0], "controls": sorted(key[1]), "title": title_of(win)}

        def still(p) -> bool:
            """read the window again after a yes: is it still what the user was shown?"""
            if not win.check():
                return False
            if p["need"] == "password":                      # the field the user was sent to
                return any(is_secure(e) and win.name_of(e) == p["info"]["name"] for e in win.els)
            was, now = p["seen"], reviewed(p["c"], p["token"])
            return was is not None and now is not None and same_frame(was.pop("frame", None), now.pop("frame", None)) and was == now

        def settle() -> None:
            """the reply stopped at a command that is the user's to do or to allow: ask, then act on the answer"""
            p, st["pending"] = st["pending"], None
            if p["need"] == "hold":
                held = wait_out(n)
                cmds.append({"line": p["line"], "kind": "not_sent", "why": "held", "got_ms": p["got"], "held_ms": held})
                if p.get("also"):                            # the text that came with the click in one command
                    cmds.append({"line": p["also"], "kind": "not_sent", "why": "held", "got_ms": p["got"]})
                fb.append(f"not sent: {p['shown'][:40]} ({HELD})")
                st["free"] += 1                              # this turn was the user's, not the model's: it is not counted
                return
            if p["need"] == "confirm":
                p["seen"] = reviewed(p["c"], p["token"])
            need = {"need": p["need"], **p["info"]}
            say("need", need)
            t = time.perf_counter()
            ans = answer(need)
            waited = round((time.perf_counter() - t) * 1000, 1)
            st["waited"] = round((st["waited"] or 0) + waited, 1)
            if ans not in (PROCEED, DECLINE, STOP):
                ans = DECLINE
            gone = False
            if ans == PROCEED and not halt():
                if holding():                                # the user is still using the computer: wait until they are done
                    wait_out(n)
                if not halt() and not still(p):
                    if p["need"] == "password":              # they typed it and pressed Return: the field left with the page
                        gone = True
                        st["cursor"] = (UNKNOWN, None)
                    else:                                    # a yes is for what the user was shown, nothing else
                        ans = STALE
            if halt():
                ans = STOP
            extra = {"need": p["need"], "answer": ans, "waited_ms": waited}
            say("need_end", extra)
            if ans == STOP:                                  # like the stop flag: nothing more is sent
                st["quit"] = True
                cmds.append({"line": p["line"], "kind": "not_sent", "why": "stopped", "got_ms": p["got"], **extra})
            elif p["need"] == "password":
                cmds.append({"line": p["line"], "kind": "need", "got_ms": p["got"], **extra})
                entered = "the user entered the password themselves" + ("; the field is no longer shown" if gone else "")
                fb.append(entered if ans == PROCEED else "the user did not enter the password")
                st["refused"] += ans != PROCEED
            elif ans == STALE:
                row = {"line": p["line"], "kind": "reject", "args": p["c"][1], "why": CHANGED, "got_ms": p["got"], **extra}
                fb.append(f"not sent: {p['shown'][:40]} ({CHANGED})")
                st["refused"] += 1
                cmds.append(row)
                say("command", row)
            elif ans == DECLINE:
                row = {"line": p["line"], "kind": "reject", "args": p["c"][1], "why": "the user declined", "got_ms": p["got"], **extra}
                fb.append(f"not sent: {p['shown'][:40]} (the user declined)")
                st["refused"] += 1
                cmds.append(row)
                say("command", row)
            else:
                perform(p["c"], p["line"], p["shown"], p["got"], p["token"], extra)

        def plain(s: str, ms) -> bool:
            m = re.match(r"^(click|double|type)\s+#([a-z]{2})\b\s*(.*)$", s.strip(), re.I)
            if m:
                v = m[1].lower()
                ok = run(("click" if v == "type" else v, []), f"click #{m[2]}" if v == "type" else s, ms, token=index_of(m[2].lower()))
                if v == "type":
                    t = grammar.unquote(m[3])
                    if t and st["pending"] is not None and st["pending"]["need"] == "hold":
                        # the user is using the computer: the click was not sent, and neither is its text. Text meant for a
                        # password field is kept out of the records, as it is when it is asked for.
                        secure = is_secure(target(win, ("click", []), w, h, index_of(m[2].lower())))
                        st["pending"]["also"] = f'type "{HIDDEN}"' if secure else f'type "{t}"'[:200]
                        st["hide_raw"] = st["hide_raw"] or secure
                        return True
                    if t and st["pending"] is not None:      # the click waits for the user's yes, and the reply stops there
                        row = {"line": f'type "{t}"'[:200], "kind": "reject", "args": [t], "why": "not typed: the turn stopped at a click the user has to confirm", "got_ms": ms()}
                        fb.append(f"not sent: {hide(row['line'], win.hidden)[:40]} ({row['why']})")
                        cmds.append(row)
                        say("command", row)
                        return True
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
            if st["done"] is not None or st["fail"] is not None or st["pending"] is not None:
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

        def line(ln: str, ms):
            r = on_line(ln, ms)
            return CUT if st["pending"] is not None else r   # a need ends the reading of this reply

        try:
            rec = ask(eng, body, PER_TURN, line)
            if st["tc"] is not None and st["done"] is None and st["fail"] is None and st["pending"] is None:
                flush_tc(lambda: rec["end_ms"])
            if st["hide_raw"]:
                rec["raw"] = HIDDEN                          # the reply holds what the model wanted to enter: it is not kept
            if st["pending"] is not None:                    # the request is over and dropped: only now is the user asked
                settle()
        except Exception as e:  # noqa: BLE001
            turns.append({"turn": n, "error": f"{type(e).__name__}: {str(e)[:200]}"})
            st["stop"] = "error"
            break
        rec.update(turn=n, read_ms=read_ms, jpeg_bytes=len(jpeg) if jpeg else 0, img=[w, h], rows=rows.count("\n") + 1 if rows else 0, cmds=cmds)
        if told:
            rec["said"] = told
        turns.append(rec)
        say("reply", {"turn": n, "first_token_ms": rec.get("first_token_ms"), "end_ms": rec.get("end_ms"), "commands": len(cmds)})
        if st["done"] is not None or st["fail"] is not None:
            st["stop"] = "done" if st["fail"] is None else "fail"
            break
        if halt() or st["quit"]:
            st["stop"] = "stopped"
            break
        if not any(c["kind"] in grammar.UI | {"wait"} or c.get("need") or c.get("why") == "held" for c in cmds):
            fb.append(f"turn {n}: no command was executed")
        time.sleep(0.25)
        stop = watch(drv, win, base, titles)
        if stop:
            st["stop"] = stop
            break
    waited = {} if st["waited"] is None else {"waited_ms": st["waited"]}    # only when the user was asked: wall_ms does not include it
    if st["held"] is not None:
        waited["held_ms"] = st["held"]                       # only when there was a hold: wall_ms does not include it either
    if st["paced"] is not None:
        waited["paced_ms"] = st["paced"]                     # only when there was a pause: wall_ms does not include it either
    say("end", {"stop": st["stop"], "done_said": st["done"], "fail_said": st["fail"], "actions": st["actions"], "refused": st["refused"], "first_action_ms": st["first"], "wall_ms": ep(), **waited})
    return {"stop": st["stop"], "turns": turns, "n_turns": len(turns), "actions": st["actions"], "refused": st["refused"], "first_action_ms": st["first"],
            "wall_ms": ep(), "done_said": st["done"], "fail_said": st["fail"], **waited}
