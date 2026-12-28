#!/usr/bin/env python3
"""A stand-in for the Driver in tests (standard library only). It never touches a desktop.

It speaks the same JSON-RPC over stdio and answers from a canned, invented calculator window:

    python3 fake_driver.py [--log FILE] [--changes HOW] [--focus INDEX] [--desk] [--front WINDOW_ID] [--no-order]
                           [--unreadable N]

Every tool call is appended to FILE as one JSON line {"tool": ..., "args": {...}}, so a test can check what was sent.
The window keeps one piece of state, the number of actions it has received; the display shows that number.
A read with `since` reports a change when that number differs from what it was at the read named. Like the real Driver's
it is a read of its own (`snapshot_id`), and references to elements of the reads before are refused from then on.
Some rows show an invented serial number and hardware UUID (MACHINE): the client is told to treat them as its machine's.

A second window (510:3, a note with a sign-in form) has password fields that hold invented values (PASSWORDS) and
buttons whose names say that a click has consequences. It takes typed text. From the second read on its first password
field holds another value, as if the user had entered one; the changes reported before that read already show it.

A third window (620:9, a sign-up form) has a text field, a text field of several lines, a password field, a label and a
Send button. It takes typed text. Once it has been scrolled it lists one more text field. With --changes it is another
window from the first read without a picture on (the read a client makes to check the window before it acts on a yes):
see CHANGES. With --focus its answer to a `since` read that has no change is the one of a Driver that knows where the
cursor is: `since_status` "no_change" and the row of the element with that index as `focused_element`.

With --prefs the list has one more window (730:12, the preferences of an invented app): a checkbox "Night Mode" that
is off and that a click on it turns on, a text field "Font size" that holds what was typed last, and a button "Reset".
With `--prefs stuck` the click and the text are taken and change nothing. With `--prefs files` it also lists three rows,
"a.log", "b.log" and "archive".

The window list says how the windows are stacked (`z_index`, larger = nearer the front; `is_on_screen`): the calculator
is in front. --front names another window that is; with --no-order the stacking is unknown (`z_index` null), as the
Driver reports it when it cannot tell. With --desk the list also has a window of the client itself (DESK[0], in front of
everything) and a large window that is not on the screen.

Started with CUA_DRIVER_EMBEDDED=1 in its environment (as the client starts the Driver that is inside the app), its
answer to `check_permissions` also says whom the permissions are counted for (SOURCE), the way an embedded Driver does.

`Fake` can also be used in-process (see expected.py), which is how the expected records of the loop tests are made.
"""
import base64
import json
import os
import sys

# Invented identifiers. The tests hand them to the client as "this machine's" serial number and hardware UUID; the
# window below shows them, and no text that goes to the model may contain them.
SERIAL, UUID = "ZK7Q2W9XLM4T", "0A1B2C3D-0000-4000-8000-00000000F00D"
MACHINE = (SERIAL, UUID)
# Invented values of the password fields of the second window: no text that goes to the model may contain them. The
# second one is shorter than the client searches for in other text, so it is only hidden where it stands. The third
# is what the first field holds from the second read on.
PASSWORD, SHORT_PASSWORD, NEW_PASSWORD = "Tr0ub4dor-invented-9", "~7~", "c0rrect-invented-42"
PASSWORDS = (PASSWORD, SHORT_PASSWORD, NEW_PASSWORD)
JPEG = b"\xff\xd8 not a real picture \xff\xd9"
WINDOWS = [
    {"pid": 4242, "window_id": 77, "app_name": "Calculator", "title": "Calculator", "layer": 0, "z_index": 6, "is_on_screen": True, "bounds": {"x": 200, "y": 120, "width": 240, "height": 400}},
    {"pid": 4242, "window_id": 78, "app_name": "Calculator", "title": "", "layer": 0, "z_index": 7, "is_on_screen": True, "bounds": {"x": 0, "y": 0, "width": 60, "height": 20}},
    {"pid": 510, "window_id": 3, "app_name": "Notes", "title": "Shopping list", "layer": 0, "z_index": 4, "is_on_screen": True, "bounds": {"x": 500, "y": 80, "width": 600, "height": 500}},
    {"pid": 99, "window_id": 1, "app_name": "Menu Extras", "title": "", "layer": 25, "z_index": 20, "is_on_screen": True, "bounds": {"x": 0, "y": 0, "width": 1440, "height": 24}},
    {"pid": 620, "window_id": 9, "app_name": "Forms", "title": "Sign-up", "layer": 0, "z_index": 3, "is_on_screen": True, "bounds": {"x": 100, "y": 100, "width": 600, "height": 500}},
]
FRONT = 8   # the `z_index` of the window --front names
DESK = [
    {"pid": 7001, "window_id": 500, "app_name": "Desksteer", "title": "", "layer": 0, "z_index": 12, "is_on_screen": True, "bounds": {"x": 500, "y": 30, "width": 420, "height": 120}},
    {"pid": 7002, "window_id": 501, "app_name": "Elsewhere", "title": "On another desktop", "layer": 0, "z_index": 11, "is_on_screen": False, "bounds": {"x": 0, "y": 0, "width": 900, "height": 700}},
]
ELEMENTS = [
    {"element_index": 0, "role": "AXWindow", "title": "Calculator", "frame": {"x": 200, "y": 120, "w": 240, "h": 400}, "depth": 0},
    {"element_index": 1, "role": "AXButton", "subrole": "AXCloseButton", "frame": {"x": 207, "y": 126, "w": 14, "h": 16}, "parent_index": 0, "depth": 1},
    {"element_index": 2, "role": "AXButton", "subrole": "AXMinimizeButton", "frame": {"x": 227, "y": 126, "w": 14, "h": 16}, "parent_index": 0, "depth": 1},
    {"element_index": 4, "role": "AXGroup", "description": "keypad", "frame": {"x": 200, "y": 220, "w": 240, "h": 300}, "parent_index": 0, "depth": 1},
    {"element_index": 5, "role": "AXButton", "title": "7", "frame": {"x": 210, "y": 230, "w": 50, "h": 50}, "parent_index": 4, "depth": 2},
    {"element_index": 6, "role": "AXButton", "title": "8", "frame": {"x": 270, "y": 230, "w": 50, "h": 50}, "parent_index": 4, "depth": 2},
    {"element_index": 7, "role": "AXButton", "description": "Add", "frame": {"x": 330, "y": 230, "w": 50, "h": 50}, "parent_index": 4, "depth": 2},
    {"element_index": 8, "role": "AXButton", "description": "Equals", "frame": {"x": 390, "y": 230, "w": 40, "h": 50}, "parent_index": 4, "depth": 2},
    {"element_index": 9, "role": "AXButton", "title": "Clear", "frame": {"x": 210, "y": 290, "w": 50, "h": 50}, "parent_index": 4, "depth": 2},
    {"element_index": 10, "role": "AXMenuBar", "frame": {"x": 0, "y": 0, "w": 1440, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 11, "role": "AXMenuBarItem", "title": "File", "frame": {"x": 60, "y": 0, "w": 40, "h": 24}, "parent_index": 10, "depth": 2},
    {"element_index": 12, "role": "AXButton", "title": "History", "frame": {"x": 210, "y": 600, "w": 50, "h": 30}, "parent_index": 4, "depth": 2},
    {"element_index": 13, "role": "AXStaticText", "title": "Serial number", "value": "QX-0000-TEST", "frame": {"x": 210, "y": 350, "w": 220, "h": 20}, "parent_index": 4, "depth": 2},
    {"element_index": 14, "role": "AXRow", "frame": {"x": 210, "y": 375, "w": 220, "h": 20}, "parent_index": 4, "depth": 2},
    {"element_index": 15, "role": "AXStaticText", "value": "Memory", "frame": {"x": 210, "y": 375, "w": 110, "h": 20}, "parent_index": 14, "depth": 3},
    {"element_index": 16, "role": "AXStaticText", "value": "MR", "frame": {"x": 320, "y": 375, "w": 110, "h": 20}, "parent_index": 14, "depth": 3},
    {"element_index": 17, "role": "AXRow", "frame": {"x": 210, "y": 400, "w": 220, "h": 20}, "parent_index": 4, "depth": 2},
    {"element_index": 18, "role": "AXStaticText", "value": "About", "frame": {"x": 210, "y": 400, "w": 60, "h": 20}, "parent_index": 17, "depth": 3},
    {"element_index": 19, "role": "AXStaticText", "value": "Unit " + SERIAL, "frame": {"x": 270, "y": 400, "w": 160, "h": 20}, "parent_index": 17, "depth": 3},
    {"element_index": 20, "role": "AXStaticText", "title": "Build", "value": SERIAL + "-b2", "frame": {"x": 210, "y": 425, "w": 220, "h": 20}, "parent_index": 4, "depth": 2},
    {"element_index": 21, "role": "AXRow", "frame": {"x": 210, "y": 450, "w": 220, "h": 20}, "parent_index": 4, "depth": 2},
    {"element_index": 22, "role": "AXStaticText", "value": "About this invented calculator and its maker", "frame": {"x": 210, "y": 450, "w": 150, "h": 20}, "parent_index": 21, "depth": 3},
    {"element_index": 23, "role": "AXStaticText", "value": SERIAL, "frame": {"x": 360, "y": 450, "w": 70, "h": 20}, "parent_index": 21, "depth": 3},
    {"element_index": 24, "role": "AXButton", "title": "Stuck", "parent_index": 4, "depth": 2},
]
TREE = """- [0] AXWindow "Calculator" [id=main]
  - [1] AXButton (close button) [actions=AXPress]
  - [2] AXButton (minimize button) [actions=AXPress]
  - AXStaticText = "{display}"
  - [4] AXGroup (keypad)
    - [5] AXButton "7" [actions=AXPress]
    - [6] AXButton "8" [actions=AXPress]
    - [7] AXButton (Add) [actions=AXPress]
    - [8] AXButton (Equals) [actions=AXPress]
    - [9] AXButton "Clear" [actions=AXPress enabled=false]
    - [12] AXButton "History" [actions=AXPress]
    - [13] AXStaticText "Serial number" = "QX-0000-TEST"
    - [14] AXRow
      - [15] AXStaticText = "Memory"
      - [16] AXStaticText = "MR"
    - [17] AXRow
      - [18] AXStaticText = "About"
      - [19] AXStaticText = "Unit {serial}"
      - AXStaticText = "Hardware UUID {uuid}"
    - [20] AXStaticText "Build" = "{serial}-b2"
    - [21] AXRow
      - [22] AXStaticText = "About this invented calculator and its maker"
      - [23] AXStaticText = "{serial}"
    - [24] AXButton "Stuck" [actions=AXPress]
  - [10] AXMenuBar
    - [11] AXMenuBarItem "File"
"""
NOTE_ELEMENTS = [
    {"element_index": 0, "role": "AXWindow", "title": "Shopping list", "frame": {"x": 500, "y": 80, "w": 600, "h": 500}, "depth": 0},
    {"element_index": 1, "role": "AXTextField", "title": "Account", "value": "sam@example.org", "frame": {"x": 520, "y": 120, "w": 300, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 2, "role": "AXTextField", "subrole": "AXSecureTextField", "title": "Password", "value": PASSWORD, "frame": {"x": 520, "y": 160, "w": 300, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 3, "role": "AXSecureTextField", "value": SHORT_PASSWORD, "frame": {"x": 520, "y": 200, "w": 300, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 4, "role": "AXButton", "title": "Send", "frame": {"x": 520, "y": 250, "w": 80, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 5, "role": "AXButton", "title": "Delete note\u2026", "frame": {"x": 610, "y": 250, "w": 110, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 6, "role": "AXButton", "title": "Postpone", "frame": {"x": 730, "y": 250, "w": 90, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 7, "role": "AXButton", "title": "Resend later", "frame": {"x": 830, "y": 250, "w": 110, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 8, "role": "AXButton", "title": "\u53d1\u9001\u90ae\u4ef6", "frame": {"x": 520, "y": 290, "w": 80, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 9, "role": "AXButton", "title": "Pay now", "frame": {"x": 610, "y": 290, "w": 110, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 10, "role": "AXImage", "frame": {"x": 615, "y": 295, "w": 20, "h": 20}, "parent_index": 9, "depth": 2},
    {"element_index": 11, "role": "AXStaticText", "title": "Design notes", "frame": {"x": 730, "y": 290, "w": 200, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 13, "role": "AXButton", "title": "Border style", "frame": {"x": 520, "y": 330, "w": 110, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 14, "role": "AXTextField", "title": "Order number", "frame": {"x": 640, "y": 330, "w": 200, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 15, "role": "AXStaticText", "title": "Order summary", "frame": {"x": 520, "y": 370, "w": 200, "h": 20}, "parent_index": 0, "depth": 1},
]
NOTE_TREE = """- [0] AXWindow "Shopping list" [id=main]
  - AXStaticText = "{display} steps"
  - [1] AXTextField "Account" = "sam@example.org"
  - [2] AXTextField "Password" = "{password}"
  - [3] AXSecureTextField = "{short}"
  - [4] AXButton "Send" [actions=AXPress]
  - [5] AXButton "Delete note\u2026" [actions=AXPress]
  - [6] AXButton "Postpone" [actions=AXPress]
  - [7] AXButton "Resend later" [actions=AXPress]
  - [8] AXButton "\u53d1\u9001\u90ae\u4ef6" [actions=AXPress]
  - [9] AXButton "Pay now" [actions=AXPress]
    - [10] AXImage
  - [11] AXStaticText "Design notes"
  - [13] AXButton "Border style" [actions=AXPress]
  - [14] AXTextField "Order number"
  - [15] AXStaticText "Order summary"
"""
# what the second window reports as changed: the password fields with their values (the first one with the value the
# next read will show), and a row without an id that repeats that value
NOTE_DIFF = "4 changes\n  ~ AXStaticText = \"%d steps\"\n  ~ [2] AXTextField \"Password\" = \"%s\"\n  ~ [3] AXSecureTextField = \"%s\"\n  + AXStaticText = \"last entry %s\"\n"
FORM_ELEMENTS = [
    {"element_index": 0, "role": "AXWindow", "title": "Sign-up", "frame": {"x": 100, "y": 100, "w": 600, "h": 500}, "depth": 0},
    {"element_index": 1, "role": "AXTextField", "title": "Name", "frame": {"x": 120, "y": 140, "w": 300, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 2, "role": "AXTextArea", "title": "Message", "frame": {"x": 120, "y": 180, "w": 300, "h": 80}, "parent_index": 0, "depth": 1},
    {"element_index": 3, "role": "AXTextField", "subrole": "AXSecureTextField", "title": "Passcode", "value": PASSWORD, "frame": {"x": 120, "y": 280, "w": 300, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 4, "role": "AXButton", "title": "Send", "frame": {"x": 120, "y": 330, "w": 80, "h": 30}, "parent_index": 0, "depth": 1},
    {"element_index": 5, "role": "AXStaticText", "title": "Your passcode", "frame": {"x": 440, "y": 280, "w": 120, "h": 24}, "parent_index": 0, "depth": 1},
    {"element_index": 6, "role": "AXButton", "title": "Help", "frame": {"x": 220, "y": 330, "w": 80, "h": 30}, "parent_index": 0, "depth": 1},
]
# listed once the window has been scrolled
FORM_MORE = {"element_index": 7, "role": "AXTextField", "title": "Coupon code", "frame": {"x": 120, "y": 380, "w": 300, "h": 24}, "parent_index": 0, "depth": 1}
FORM_TREE = """- [0] AXWindow "Sign-up" [id=main]
  - AXStaticText = "{display} steps"
  - [1] AXTextField "Name"
  - [2] AXTextArea "Message"
  - [3] AXTextField "Passcode" = "{password}"
  - [4] AXButton "Send" [actions=AXPress]
  - [5] AXStaticText "Your passcode"
  - [6] AXButton "Help" [actions=AXPress]
"""
SENT = {"effect": "sent", "delivery": "event"}
# how the third window differs once it has been read without a picture: the Send button somewhere else, a point or two
# off, under another name; another title; no password field; one more button that sends; no window at all
CHANGES = ("moved", "nudged", "renamed", "retitled", "gone", "more", "closed")
# With --unreadable N the first N reads of the first window are answered the way the Driver answers for a window
# that is there and whose controls it cannot get at: a picture's size, no snapshot, and its reason in a sentence.
UNREADABLE = {"app_name": "Calculator", "window_id": 77, "window_title": "Calculator", "degraded": True, "elements": [], "element_count": 0,
              "screenshot_width": 400, "screenshot_height": 300,
              "degraded_reason": "ax_window_unresolved: window_id 77 exists and is owned by pid 4242, but none of the 0 AXWindow element(s) under that pid "
                                 "reports this CGWindowID. The tree is returned EMPTY on purpose: presenting other surfaces would misground the next action."}
PREFS = {"pid": 730, "window_id": 12, "app_name": "Lamp", "title": "Preferences", "layer": 0, "z_index": 2, "is_on_screen": True, "bounds": {"x": 300, "y": 200, "width": 400, "height": 300}}
PREFS_TREE = """- [0] AXWindow "Preferences" [id=main]
  - AXStaticText = "Appearance"
  - [1] AXCheckBox "Night Mode" = "{night}" [actions=AXPress]
  - [2] AXTextField "Font size"{size}
  - [3] AXButton "Reset" [actions=AXPress]
"""


ROWS = ("a.log", "b.log", "archive")


def prefs_elements(night, size, rows=()):
    return [{"element_index": 4 + i, "role": "AXRow", "title": name, "frame": {"x": 500, "y": 260 + 30 * i, "w": 180, "h": 24}, "parent_index": 0, "depth": 1} for i, name in enumerate(rows)] + [
        {"element_index": 0, "role": "AXWindow", "title": "Preferences", "frame": {"x": 300, "y": 200, "w": 400, "h": 300}, "depth": 0},
        {"element_index": 1, "role": "AXCheckBox", "title": "Night Mode", "value": str(night), "frame": {"x": 320, "y": 260, "w": 120, "h": 20}, "parent_index": 0, "depth": 1},
        dict({"element_index": 2, "role": "AXTextField", "title": "Font size", "frame": {"x": 320, "y": 300, "w": 120, "h": 24}, "parent_index": 0, "depth": 1}, **({"value": size} if size else {})),
        {"element_index": 3, "role": "AXButton", "title": "Reset", "frame": {"x": 320, "y": 350, "w": 80, "h": 30}, "parent_index": 0, "depth": 1},
    ]


FORM_PAY = {"element_index": 8, "role": "AXButton", "title": "Pay", "frame": {"x": 320, "y": 330, "w": 80, "h": 30}, "parent_index": 0, "depth": 1}


def altered(how, elements, tree):
    """the third window's elements and tree after the change `how`"""
    def each(index, **new):
        return [dict(e, **new) if e["element_index"] == index else e for e in elements]

    if how == "moved":
        return each(4, frame={"x": 160, "y": 330, "w": 80, "h": 30}), tree
    if how == "nudged":
        return each(4, frame={"x": 121, "y": 328, "w": 80, "h": 30.5}), tree
    if how == "renamed":
        return each(4, title="Send to everyone"), tree.replace('AXButton "Send"', 'AXButton "Send to everyone"')
    if how == "retitled":
        return each(0, title="Sign-up (2 of 2)"), tree.replace('AXWindow "Sign-up"', 'AXWindow "Sign-up (2 of 2)"')
    if how == "gone":
        return [e for e in elements if e["element_index"] != 3], "".join(ln for ln in tree.splitlines(True) if "[3]" not in ln)
    if how == "more":
        return elements + [FORM_PAY], tree + '  - [8] AXButton "Pay" [actions=AXPress]\n'
    return elements, tree


class RpcError(Exception):
    pass


# What an embedded Driver adds to its answer about permissions: they are counted for the program that started it.
# An invented host.
SOURCE = {"attribution": "host", "embedded": True, "responsible_executable": "/Applications/Invented Host.app/Contents/MacOS/Invented Host"}


class Fake:
    def __init__(self, log_path=None, changes=None, focus=None, front=None, order=True, desk=False, unreadable=0, prefs=None):
        self.prefs, self.night, self.size, self.last = prefs, 0, "", None   # the preferences window (see the module's text), and the window read last
        self.unreadable = unreadable                         # how many reads of the first window get no read: see UNREADABLE
        self.focus = focus                                   # the index of the element the third window reports as focused
        self.front, self.order, self.desk = front, order, desk   # the window list: see the module's text
        self.log_path, self.log, self.actions, self.reads, self.seen, self.scrolled = log_path, [], 0, 0, 0, False
        self.changes, self.checked = changes, False          # how the third window changes, and whether it has by now
        self.newer, self.current = 0, None                   # answers to `since` so far, and the read whose element references count
        self.at = {}                                         # the number of actions at each read: `since` names the read to compare with

    def tool(self, name, a):
        sc, error = self.answer(name, a)
        if name == "get_window_state" and sc and "since" in a and "since_status" in sc:
            self.newer += 1
            sc["snapshot_id"] = "n%d" % self.newer
        if name == "get_window_state" and sc and "snapshot_id" in sc:
            self.current = sc["snapshot_id"]
        return sc, error

    def answer(self, name, a):
        self.log.append({"tool": name, "args": a})
        if self.log_path:
            with open(self.log_path, "a") as fh:
                fh.write(json.dumps(self.log[-1]) + "\n")
        if name == "list_windows":
            stack = lambda w: None if not self.order else FRONT if w["window_id"] == self.front else w["z_index"]   # noqa: E731
            return {"windows": [dict(w, z_index=stack(w)) for w in WINDOWS + (DESK if self.desk else []) + ([PREFS] if self.prefs else [])]}, None
        if name == "check_permissions":
            # an invented shape: what a running Driver answers has not been seen
            answer = {"permissions": {"accessibility": True, "screen_recording": {"granted": False}}}
            if os.environ.get("CUA_DRIVER_EMBEDDED") == "1":
                answer["source"] = dict(SOURCE)
            return answer, None
        if name == "launch_app":
            if a.get("bundle_id") == "org.example.notes":
                return {"name": "Notes", "launch_state": {"pid": 510}}, None
            if a.get("bundle_id") != "com.apple.calculator":
                return None, "no app with the bundle id " + str(a.get("bundle_id"))
            return {"name": "Calculator", "launch_state": {"pid": 4242}}, None
        if name == "bring_to_front":
            return dict(SENT), None
        if name == "get_window_state":
            self.last = a.get("window_id")
        if name == "get_window_state" and a.get("window_id") == 12 and self.prefs:
            if "since" in a:
                diff = "1 change\n  ~ [1] AXCheckBox \"Night Mode\" = \"%d\"\n" % self.night if self.prefs != "stuck" and self.actions != self.at.get(a["since"], self.seen) else ""
                return {"since_status": "diff", "tree_diff": diff}, None
            self.reads, self.seen = self.reads + 1, self.actions
            self.at["s%d" % self.reads] = self.actions
            rows = ROWS if self.prefs == "files" else ()
            sc = {"snapshot_id": "s%d" % self.reads, "elements": prefs_elements(self.night, self.size, rows), "window_bounds": {"x": 300, "y": 200, "w": 400, "h": 300},
                  "tree_markdown": PREFS_TREE.format(night=self.night, size=' = "%s"' % self.size if self.size else "") + "".join('  - [%d] AXRow "%s"\n' % (4 + i, name) for i, name in enumerate(rows))}
            if a.get("include_screenshot") is not False:
                sc.update(screenshot_width=400, screenshot_height=300)
            return sc, None
        if name == "get_window_state" and a.get("window_id") == 3:
            if "since" in a:
                diff = NOTE_DIFF % (self.actions, NEW_PASSWORD, SHORT_PASSWORD, NEW_PASSWORD) if self.actions != self.at.get(a["since"], self.seen) else ""
                return {"since_status": "diff", "tree_diff": diff}, None
            self.reads, self.seen = self.reads + 1, self.actions
            self.at["s%d" % self.reads] = self.actions
            password = PASSWORD if self.reads == 1 else NEW_PASSWORD
            elements = [dict(e, value=password) if e["element_index"] == 2 else e for e in NOTE_ELEMENTS]
            sc = {"snapshot_id": "s%d" % self.reads, "elements": elements, "window_bounds": {"x": 500, "y": 80, "w": 600, "h": 500},
                  "tree_markdown": NOTE_TREE.format(display=self.actions, password=password, short=SHORT_PASSWORD)}
            if a.get("include_screenshot") is not False:
                sc.update(screenshot_width=600, screenshot_height=500)
            return sc, None
        if name == "get_window_state" and a.get("window_id") == 9:
            if "since" in a:
                diff = "1 change\n  ~ AXStaticText = \"%d steps\"\n" % self.actions if self.actions != self.at.get(a["since"], self.seen) else ""
                e = next((e for e in FORM_ELEMENTS if e["element_index"] == self.focus), None)
                if e is not None and not diff:
                    row = "[%d] %s \"%s\"" % (e["element_index"], e["role"], e.get("title", ""))
                    return {"since_status": "no_change", "tree_diff": "no change since %s; focused element is %s" % (a["since"], row), "focused_element": row}, None
                return {"since_status": "diff", "tree_diff": diff}, None
            self.checked = self.checked or (self.changes is not None and a.get("include_screenshot") is False)
            if self.checked and self.changes == "closed":
                return {"code": "window_not_found", "reason": "no window with this id"}, None
            self.reads, self.seen = self.reads + 1, self.actions
            self.at["s%d" % self.reads] = self.actions
            elements = FORM_ELEMENTS + [FORM_MORE] * self.scrolled
            tree = FORM_TREE.format(display=self.actions, password=PASSWORD) + "  - [7] AXTextField \"Coupon code\"\n" * self.scrolled
            if self.checked:
                elements, tree = altered(self.changes, elements, tree)
            sc = {"snapshot_id": "s%d" % self.reads, "elements": elements, "window_bounds": {"x": 100, "y": 100, "w": 600, "h": 500}, "tree_markdown": tree}
            if a.get("include_screenshot") is not False:
                sc.update(screenshot_width=600, screenshot_height=500)
            return sc, None
        if name == "get_window_state":
            if a.get("window_id") != 77:
                return {"code": "window_not_found", "reason": "no window with this id"}, None
            if self.unreadable > 0 and "since" not in a:
                self.unreadable -= 1
                return dict(UNREADABLE), None
            if "since" in a:
                changed = self.actions != self.at.get(a["since"], self.seen)
                diff = ("2 changes\n  ~ AXStaticText = \"%d\"   [id=display] [actions=AXShowMenu]\n  ~ [10] AXMenuBar\n  ~ [19] AXStaticText = \"Unit %s\"\n"
                        % (self.actions, SERIAL) if changed else "")
                return {"since_status": "diff", "tree_diff": diff}, None
            self.reads, self.seen = self.reads + 1, self.actions
            self.at["s%d" % self.reads] = self.actions
            sc = {"snapshot_id": "s%d" % self.reads, "elements": ELEMENTS, "tree_markdown": TREE.format(display=self.actions, serial=SERIAL, uuid=UUID),
                  "window_bounds": {"x": 200, "y": 120, "w": 240, "h": 400}}
            if a.get("include_screenshot") is not False:
                sc.update(screenshot_width=240, screenshot_height=400)
            return sc, None
        if name in ("click", "double_click"):
            if "element_token" in a and str(a["element_token"]).split(":")[0] != self.current:
                return None, "unknown element_token: read the window again"
            if str(a.get("element_token", "")).endswith((":12", ":24")):   # 24 has no frame: the client cannot fall back to a point
                return {"code": "no_action", "effect": "refused", "reason": "the element takes no press action"}, None
        if self.prefs and self.prefs != "stuck" and self.last == 12:
            if name == "click" and str(a.get("element_token", "")).endswith(":1"):
                self.night = 1 - self.night
            if name == "type_text":
                self.size = a.get("text", "")
        if name == "type_text" and a.get("window_id") not in (3, 9, 12):
            return {"code": "no_focused_text_input", "reason": "no text field has the focus"}, None
        if name in ("click", "double_click", "press_key", "hotkey", "scroll", "type_text"):
            self.actions += 1
            self.scrolled = self.scrolled or name == "scroll"
            return dict(SENT), None
        raise RpcError("unknown tool: " + name)

    def handle(self, msg):
        """one JSON-RPC message -> the answer, or None for a notification"""
        if "id" not in msg:
            return None
        out = {"jsonrpc": "2.0", "id": msg["id"]}
        if msg["method"] == "initialize":
            out["result"] = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake-driver", "version": "0"}}
        elif msg["method"] == "tools/call":
            p = msg.get("params") or {}
            try:
                sc, error = self.tool(p.get("name"), p.get("arguments") or {})
            except RpcError as e:
                out["error"] = {"message": str(e), "code": -32602, "data": {"tool": p.get("name")}}
                return out
            if error:
                out["result"] = {"isError": True, "content": [{"type": "text", "text": error}]}
            else:
                content = [{"type": "text", "text": "ok"}]
                if "screenshot_width" in sc:
                    content.append({"type": "image", "mimeType": "image/jpeg", "data": base64.b64encode(JPEG).decode()})
                out["result"] = {"content": content, "structuredContent": sc}
        else:
            out["error"] = {"code": -32601, "message": "unknown method"}
        return out


def main():
    arg = lambda flag: sys.argv[sys.argv.index(flag) + 1] if flag in sys.argv else None   # noqa: E731
    if arg("--changes") not in (None,) + CHANGES:
        sys.exit("fake_driver: --changes takes one of " + ", ".join(CHANGES))
    fake = Fake(arg("--log"), arg("--changes"), int(arg("--focus")) if arg("--focus") else None, int(arg("--front")) if arg("--front") else None, "--no-order" not in sys.argv, "--desk" in sys.argv, int(arg("--unreadable") or 0),
                None if "--prefs" not in sys.argv else next((how for how in ("stuck", "files") if sys.argv[sys.argv.index("--prefs") + 1:][:1] == [how]), "on"))
    for line in sys.stdin:
        if not line.strip():
            continue
        out = fake.handle(json.loads(line))
        if out is not None:
            # a notification first: the client has to skip lines that do not answer its request
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info"}}) + "\n")
            sys.stdout.write(json.dumps(out) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
