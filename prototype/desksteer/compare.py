"""What is different in the window compared with the start of the task, in one line for the model.

The Driver's own answer to "what changed" covers one turn. A model that is about to write done needs the whole task: what
the window showed at the start and no longer shows, what is new, and which values are different. This module makes that
line from two reads of the element tree (Win.nodes()):

    Since the start of the task: no longer shown: row "a.txt"; newly shown: row "b.txt"; changed: checkbox "Notify me": "0" -> "1"

An element that is gone or new is named alone, without what is inside it. Each list names at most MAX_ITEMS elements and
counts the rest. A long value keeps its start and its end.

A window can show more than one view in a task (a folder, then a folder inside it). Views are told apart by the window's
title, and each is compared with its own first read: entering a folder is not reported as "every file is gone".

The line cannot show everything: whether a file was saved, for example, is not in the element tree.
"""
from __future__ import annotations

from collections import Counter

from .driver import hide

MAX_ITEMS = 8                        # elements named in each of the three lists; the rest is counted
VALUE_MAX, VALUE_HEAD, VALUE_TAIL = 160, 80, 70   # a value longer than the first is shown as its start, " ... " and its end
TITLE_MAX = 40                       # characters of a window title in the line
NO_CHANGE = "no change in the window's elements"
TAKES_VALUE = ("textarea", "field", "checkbox", "radio", "slider", "popup")   # kinds whose value changes while they stay the same element


def _short(v: str) -> str:
    """a name or a value on one line, between double quotes"""
    v = v.replace("\\", "\\\\").replace("\n", "\\n").replace('"', "'")
    return v if len(v) <= VALUE_MAX else v[:VALUE_HEAD] + " ... " + v[-VALUE_TAIL:]


def _say(n: dict) -> str:
    if not n["name"]:
        return f'{n["kind"]} "{_short(n["value"])}"'
    return f'{n["kind"]} "{_short(n["name"])}"' + (f' = "{_short(n["value"])}"' if n["value"] else "")


def cumulative(base: list[dict], now: list[dict]) -> str:
    """what `now` shows differently from `base` (two lists of Win.nodes()), without the "Since ..." head"""
    sig = lambda n: (n["kind"], n["name"], n["value"], n["anchor"])  # noqa: E731

    def only_in(a, b):
        """the entries of `a` that `b` has no equal of, each counted once; not the window itself, not entries without name
        and value, and nothing inside an entry that is already in the answer"""
        left, gone, under, out = Counter(sig(n) for n in b), set(), set(), []
        for i, n in enumerate(a):
            if n["up"] in gone or n["up"] in under:
                under.add(i)
                continue
            if n["kind"] == "window" or not (n["name"] or n["value"]):
                continue
            if left[sig(n)] > 0:
                left[sig(n)] -= 1
                continue
            gone.add(i)
            out.append(n)
        return out

    lost, new, changed = only_in(base, now), only_in(now, base), []
    key = lambda n: (n["kind"], n["name"], n["anchor"])      # noqa: E731
    for g in list(lost):                                     # one gone and one new that are the same element with another value: a change
        a, b = [n for n in lost if key(n) == key(g)], [n for n in new if key(n) == key(g)]
        if len(a) == 1 and len(b) == 1 and (g["name"] or g["kind"] in TAKES_VALUE):
            changed.append(g["kind"] + (f' "{_short(g["name"])}"' if g["name"] else "") + f': "{_short(g["value"])}" -> "{_short(b[0]["value"])}"')
            lost.remove(g)
            new.remove(b[0])
    part = lambda head, xs: f"{head}: " + ", ".join(xs[:MAX_ITEMS]) + (f", and {len(xs) - MAX_ITEMS} more" if len(xs) > MAX_ITEMS else "")  # noqa: E731
    parts = (([part("no longer shown", [_say(n) for n in lost])] if lost else []) + ([part("newly shown", [_say(n) for n in new])] if new else [])
             + ([part("changed", changed)] if changed else []))
    return "; ".join(parts) if parts else NO_CHANGE


class Views:
    """what each view of the window showed when the task first saw it"""

    def __init__(self):
        self.first, self.seen = None, {}                     # the title of the task's first view; title -> the entries of that view's first read

    def line(self, title: str, nodes: list[dict], hidden=()) -> str:
        """"" at the first read of a view (it is kept to compare with); from its second read on, the line for the model.
        `hidden`: the strings that never go to the model, as they are known by now. A first read can be older than one of
        them (what a password field holds joins them when it is first seen), so what was kept is gone through again
        before the comparison: nothing of it can come back in the line, whole or cut."""
        if self.first is None:
            self.first = title
        if title not in self.seen:
            self.seen[title] = nodes
            return ""
        if hidden:
            self.seen[title] = [dict(n, **{k: hide(n[k], hidden) for k in ("name", "value", "anchor")}) for n in self.seen[title]]
        head = "Since the start of the task: " if title == self.first else f'Since "{title[:TITLE_MAX]}" was first shown in this task: '
        return head + cumulative(self.seen[title], nodes)
