"""Cua Driver (https://github.com/trycua/cua, MIT) over MCP on stdio: window reads, element rows for the model, hit testing.

Cua Driver is installed separately and is not bundled. By default the local app is used; DESKSTEER_DRIVER_CMD overrides the
command (for example an ssh prefix to reach a test account). Telemetry and update checks of the Driver are switched off for
the processes started here.

The machine's hardware serial number and hardware UUID are read once when the Driver is started (`ioreg`, read-only) and
replaced by "[hidden]" in every text made here for the model: element rows, names, values, window changes.

The value of a password field (role or subrole AXSecureTextField) is treated the same way: it is never a name, never a
value in a row or in a window change, and every value seen in a read joins the strings that are replaced everywhere.
"""
from __future__ import annotations

import base64
import json
import os
import re
import shlex
import subprocess
import time

DEFAULT_CMD = "/Applications/CuaDriver.app/Contents/MacOS/cua-driver mcp --legacy-mcp"
QUIET = {"CUA_TELEMETRY_ENABLED": "0", "CUA_DRIVER_RS_TELEMETRY_ENABLED": "0", "CUA_DRIVER_RS_UPDATE_CHECK": "0"}
ROW = re.compile(r'^(\s*)- (?:\[(\d+)\] )?(AX\w+)(?: "((?:[^"\\]|\\.)*)")?(?: \(([^)]*)\))?(?: = "((?:[^"\\]|\\.)*)")?(?: \[(.*)\])?')
KIND = {"AXStaticText": "text", "AXTextArea": "textarea", "AXTextField": "field", "AXCheckBox": "checkbox", "AXPopUpButton": "popup", "AXMenuButton": "menubutton",
        "AXRadioButton": "radio", "AXSlider": "slider", "AXImage": "image", "AXRow": "row", "AXCell": "cell", "AXButton": "button", "AXLink": "link"}
MAX_ROWS = 150
WINDOW_BUTTONS = {"AXCloseButton", "AXMinimizeButton", "AXFullScreenButton", "AXZoomButton"}   # title-bar buttons: unnamed in the tree, never offered
HIDDEN = "[hidden]"
SECURE = "AXSecureTextField"         # a password field: on macOS a text field with this subrole
SECRET_MIN = 4                       # a password field's value shorter than this is hidden where it stands, but not searched for in other text
FOCUS_ROWS = ("focused element is", "no change since")  # rows of an answer to `since` that are not changes
MACHINE_IDS = ("IOPlatformSerialNumber", "IOPlatformUUID")   # the hardware serial number and the hardware UUID
code_of = lambda i: chr(97 + i // 26) + chr(97 + i % 26)  # noqa: E731   element ids are two letters: numeric ids collide with digit labels
index_of = lambda c: (ord(c[0]) - 97) * 26 + ord(c[1]) - 97  # noqa: E731


def kind_of(e: dict) -> str:
    r = str(e.get("role") or "")
    return KIND.get(r, r[2:].lower())


def is_secure(e: dict | None) -> bool:
    """a password field"""
    return e is not None and SECURE in (e.get("role"), e.get("subrole"))


def parse_machine_ids(text: str) -> tuple[str, ...]:
    """the identifiers in the output of `ioreg -rd1 -c IOPlatformExpertDevice`; very short values are left out, they would hide ordinary text"""
    found = (re.search(r'"%s" = "([^"]*)"' % k, text) for k in MACHINE_IDS)
    return tuple(m[1] for m in found if m and len(m[1]) >= 6)


def machine_ids(program: str = "/usr/sbin/ioreg") -> tuple[str, ...]:
    """this machine's hardware serial number and hardware UUID, read once at start-up; () when they cannot be read"""
    try:
        out = subprocess.run([program, "-rd1", "-c", "IOPlatformExpertDevice"], stdin=subprocess.DEVNULL, capture_output=True).stdout
        return parse_machine_ids(out.decode(errors="replace"))
    except OSError:
        return ()


def hide(s: str, hidden) -> str:
    """`s` with every exact occurrence of a hidden string replaced: these strings never go to the model"""
    for x in hidden:
        if x:
            s = s.replace(x, HIDDEN)
    return s


class Driver:
    def __init__(self, cmd: str | None = None, hidden=None):
        """`hidden`: strings that never go to the model; by default this machine's hardware serial number and UUID"""
        self.hidden = machine_ids() if hidden is None else tuple(hidden)
        cmd = cmd or os.environ.get("DESKSTEER_DRIVER_CMD", DEFAULT_CMD)
        self.p = subprocess.Popen(shlex.split(cmd), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env={**os.environ, **QUIET})
        self.n = 0
        self._rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "desksteer", "version": "0"}})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})

    def _send(self, m: dict) -> None:
        self.p.stdin.write((json.dumps(m) + "\n").encode())
        self.p.stdin.flush()

    def _rpc(self, method: str, params: dict) -> dict:
        self.n += 1
        self._send({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})
        while True:
            ln = self.p.stdout.readline()
            if not ln:
                raise RuntimeError("the Driver connection closed (is Cua Driver installed, and does DESKSTEER_DRIVER_CMD point at it?)")
            d = json.loads(ln)
            if d.get("id") == self.n:
                return d

    def call(self, tool: str, args: dict) -> tuple[dict, bytes | None, float]:
        """-> (structured result, first image, ms). A refusal or tool error comes back as {"code": ...} or {"error": ...}."""
        t = time.perf_counter()
        d = self._rpc("tools/call", {"name": tool, "arguments": args})
        ms = round((time.perf_counter() - t) * 1000, 1)
        r = d.get("result")
        if r is None:
            return {"error": json.dumps(d.get("error"))[:300]}, None, ms
        img = next((base64.b64decode(c["data"]) for c in r.get("content", []) if c.get("type") == "image"), None)
        sc = r.get("structuredContent")
        if sc is None:
            sc = {"text": " ".join(c.get("text", "") for c in r.get("content", []) if c.get("type") == "text")[:600]}
        if r.get("isError") and "code" not in sc:
            sc["error"] = sc.get("text", "tool error")
        return sc, img, ms

    def windows(self) -> list[dict]:
        sc, _, _ = self.call("list_windows", {})
        return [w for w in sc.get("windows", []) if w.get("layer") == 0]

    def close(self) -> None:
        try:
            self.p.stdin.close()
            self.p.wait(timeout=5)
        except Exception:  # noqa: BLE001
            self.p.kill()


def failed(sc: dict) -> str:
    """"" when the Driver sent the action, else a short reason"""
    if "error" in sc:
        return str(sc["error"])[:160]
    if sc.get("effect") == "refused" or ("code" in sc and "delivery" not in sc):
        why = (sc.get("escalation") or {}).get("reason") or sc.get("reason") or sc.get("summary") or ""
        return f"{sc.get('code', 'refused')}: {str(why)[:160]}".strip(": ")
    return ""


def clean(s: str) -> str:
    s = re.sub(r"\s*\[(?:id=|actions=|help=|custom_actions=)[^\]]*\]", "", s.strip())
    return re.sub(r"\s+", " ", s.replace("‎", ""))[:120]


class Win:
    """One application window: what the model sees of it and how points map to its elements."""

    def __init__(self, drv: Driver, w: dict):
        self.drv, self.pid, self.wid, self.app_name = drv, w["pid"], w["window_id"], w.get("app_name")
        self.P = {"pid": self.pid, "window_id": self.wid}
        self.sid, self.els, self.md, self.bounds, self.size = None, [], "", w["bounds"], (0, 0)
        self.base = None                                     # the read that `since` compares with: the last one with a picture
        self.hidden = tuple(drv.hidden)                      # strings that never go to the model: the Driver's, then what password fields held

    def observe(self, image: bool = True):
        """one Driver read: screenshot (JPEG) + elements + tree. -> (jpeg | None, w, h, ms)"""
        a = dict(self.P, tree_format="both", max_elements=400)
        a.update({"screenshot_format": "jpeg", "screenshot_quality": 70} if image else {"include_screenshot": False})
        sc, img, ms = self.drv.call("get_window_state", a)
        if "snapshot_id" not in sc:
            raise RuntimeError(f"window read failed: {json.dumps(sc, ensure_ascii=False)[:200]}")
        self.sid, self.els, self.md = sc["snapshot_id"], sc.get("elements") or [], sc.get("tree_markdown") or ""
        for e in self.els:                                   # what a password field holds is hidden from now on, wherever it turns up
            v = str(e.get("value") or "") if is_secure(e) else ""
            if len(v) >= SECRET_MIN and v not in self.hidden:
                self.hidden += (v,)
        if sc.get("window_bounds"):
            b = sc["window_bounds"]
            self.bounds = {"x": b.get("x"), "y": b.get("y"), "width": b.get("width", b.get("w")), "height": b.get("height", b.get("h"))}
        if image and img:
            self.size = (sc["screenshot_width"], sc["screenshot_height"])
        if image:
            self.base = self.sid
        return (img if image else None), self.size[0], self.size[1], ms

    def check(self) -> bool:
        """read the window again without a picture, to see whether it is still what the user was shown. The next `since`
        still compares with the read before this one, so that what changed in between is not lost to the model.
        False: the window could not be read."""
        try:
            self.observe(image=False)
        except RuntimeError:
            return False
        return True

    def diff(self) -> str:
        """what changed since the last read, in the Driver's words (tree only)"""
        return self.changes(self.since())

    def since(self) -> dict | None:
        """ask the Driver what changed since the last read (None before the first read); `changes` makes the line of it"""
        if not self.base:
            return None
        sc, _, _ = self.drv.call("get_window_state", dict(self.P, since=self.base, include_screenshot=False, max_elements=400))
        return sc

    def changes(self, sc: dict | None) -> str:
        """the Driver's answer to `since` in one line. The loop makes the line after the next read, so that what a password
        field holds by then (the user may just have entered it) is hidden in it as well."""
        if sc is None:
            return ""
        d = sc.get("tree_diff") or ""
        rows = [clean(hide(self._no_secret(x), self.hidden)) for x in d.split("\n")[1:]
                if x.strip() and "AXMenuBar" not in x and not x.strip().startswith(FOCUS_ROWS)]
        return "; ".join(r for r in rows if r)[:400] if rows else ("no change" if sc.get("since_status") in ("diff", "no_change") else "")

    def focused(self, sc: dict | None) -> dict | None:
        """FOCUS SIGNAL: where the cursor is, in the Driver's own words. An answer to `since` that reports no change names the
        focused element: `focused_element`, a row like `[9] AXTextField "Password"` (the same row follows "focused element
        is" in `tree_diff`). -> that element of the last read, or None: the answer does not say (it never does when
        something changed), or the row does not fit the last read any more."""
        if sc is None:
            return None
        row = sc.get("focused_element")
        if not isinstance(row, str) and sc.get("since_status") == "no_change":
            m = re.search(r"focused element is (\[\d+\][^\n]*)", str(sc.get("tree_diff") or ""))
            row = m[1] if m else None
        m = re.match(r"\s*\[(\d+)\]\s+(\w+)", row) if isinstance(row, str) else None
        e = self.el(int(m[1])) if m else None
        return e if e is not None and e.get("role") == m[2] else None

    def _no_secret(self, row: str) -> str:
        """a row of a window change without its value when the row is a password field: one of the last read, or by its role"""
        m = re.search(r"\[(\d+)\]", row)
        if SECURE in row or (m and is_secure(self.el(int(m[1])))):
            return re.sub(r' = "(?:[^"\\]|\\.)*"', f' = "{HIDDEN}"', row)
        return row

    def el(self, i: int) -> dict | None:
        return next((e for e in self.els if e.get("element_index") == i), None)

    def in_menubar(self, e: dict | None) -> bool:
        while e is not None:
            if str(e.get("role", "")).startswith("AXMenuBar"):
                return True
            p = e.get("parent_index")
            e = self.el(p) if p is not None else None
        return False

    def name_of(self, e: dict) -> str:
        """the element's name as the model may see it (hidden strings are replaced before anything is cut to length)"""
        n = e.get("label") or e.get("title") or e.get("description") or (None if is_secure(e) else e.get("value")) or e.get("placeholder") or ""
        if not n and e.get("role") in ("AXRow", "AXCell"):
            n = hide(" ".join(str(c.get("label") or c.get("value") or "") for c in self.els if c.get("parent_index") == e.get("element_index")), self.hidden)[:60]
        return hide(str(n), self.hidden).replace("‎", "").strip()

    def centre(self, e: dict) -> tuple[float, float] | None:
        """centre of an element in window-screenshot pixels"""
        f = e.get("frame")
        if not f or not self.bounds.get("width"):
            return None
        return f["x"] + f["w"] / 2 - self.bounds["x"], f["y"] + f["h"] / 2 - self.bounds["y"]

    def hit(self, px: float, py: float) -> dict | None:
        """deepest listed element under a window-local point"""
        sx, sy = px + self.bounds["x"], py + self.bounds["y"]
        best = None
        for e in self.els:
            f = e.get("frame")
            if f and f["x"] <= sx <= f["x"] + f["w"] and f["y"] <= sy <= f["y"] + f["h"] and e.get("role") != "AXWindow":
                if best is None or e.get("depth", 0) >= best.get("depth", 0):
                    best = e
        return best

    def has_text_input(self) -> bool:
        return any(e.get("role") in ("AXTextArea", "AXTextField", "AXComboBox", "AXSearchField") for e in self.els)

    def nodes(self) -> tuple[str, list[dict]]:
        """the last read as the comparison with the start of the task takes it (see compare.py): (the window's title, one
        entry per row of the tree). An entry has its kind, name and value, `up` (the place in the list of the entry it
        sits in, -1 at the top) and `anchor` (the name of the nearest named entry above it). The menu bar is left out.
        Hidden strings are replaced before anything is cut to length, a serial number and what a password field holds
        are never a value."""
        out, stack, skip, title = [], [], None, ""
        for ln in self.md.split("\n"):
            m = ROW.match(ln)
            if not m:
                continue                                     # also the further lines of a value with line breaks
            depth, idx, role = len(m[1]), m[2], m[3]
            if skip is not None and depth > skip:
                continue
            skip = None
            if role.startswith("AXMenuBar"):
                skip = depth
                continue
            name, value = (m[4] or m[5] or ""), (m[6] or "")
            e = self.el(int(idx)) if idx is not None else None
            if e is not None:                                # a listed element: its own fields are complete (the tree cuts a value at its first line break)
                name = str(e.get("label") or e.get("title") or e.get("description") or name)
                value = str(e.get("value") if e.get("value") is not None else value)
            name, value = hide(name, self.hidden).replace("\u200e", "").strip()[:60], hide(value, self.hidden).replace("\u200e", "")
            if "序列号" in name or "serial" in name.lower():      # hardware serial numbers never go to the model
                value = HIDDEN
            if value and (role == SECURE or is_secure(e)):   # nor does what a password field holds
                value = HIDDEN
            if role == "AXWindow":
                title = title or name
            while stack and stack[-1][0] >= depth:
                stack.pop()
            up = stack[-1][1] if stack else -1
            out.append({"kind": KIND.get(role, role[2:].lower()), "name": name, "value": "" if value == name else value, "up": up})
            stack.append((depth, len(out) - 1))
        for n in out:                                        # a row or cell without a name of its own is named by the first text in it
            t, u = n["name"] or n["value"], n["up"]
            while t and u >= 0 and out[u]["kind"] in ("row", "cell") and not out[u]["name"]:
                out[u]["name"], u = t[:60], out[u]["up"]
        for n in out:
            u = n["up"]
            while u >= 0 and not out[u]["name"]:
                u = out[u]["up"]
            n["anchor"] = out[u]["name"] if u >= 0 else ""
        return title, out

    def rows(self) -> str:
        """element list for the model: ids for actionable rows, plain text rows for what can only be read; the menu bar and the window's title-bar buttons are left out"""
        w, h = self.size if self.size[0] else (self.bounds["width"], self.bounds["height"])
        out, skip_depth = [], None
        for ln in self.md.split("\n"):
            m = ROW.match(ln)
            if not m:
                continue
            depth, idx, role, title, desc, value, attrs = len(m[1]), m[2], m[3], m[4], m[5], m[6], m[7] or ""
            if skip_depth is not None and depth > skip_depth:
                continue
            skip_depth = None
            if role.startswith("AXMenuBar"):
                skip_depth = depth
                continue
            name = hide(title or desc or "", self.hidden).replace("‎", "")
            ph = re.search(r'placeholder="([^"]*)"', attrs)
            if not name and ph:
                name = hide(ph[1], self.hidden)
            val = hide(value or "", self.hidden).replace("‎", "")
            if idx is None:
                if role == "AXStaticText" and val:
                    out.append(f'text "{val[:80]}"')
                continue
            e = self.el(int(idx))
            if e is not None and e.get("subrole") in WINDOW_BUTTONS:
                continue
            if e is not None and not name:
                name = self.name_of(e)
            if role in ("AXWindow", "AXToolbar", "AXGroup", "AXScrollArea", "AXOutline", "AXSplitGroup") and not val:
                continue
            c = self.centre(e) if e is not None else None
            pos = f" {round(c[0] / w * 1000)} {round(c[1] / h * 1000)}" if c and w and h else ""
            if c and w and h and not (0 <= c[0] <= w and 0 <= c[1] <= h):
                pos = " (not visible, scroll)"
            if "serial" in name.lower() or "序列号" in name:      # hardware serial numbers never go to the model
                val = HIDDEN
            if val and is_secure(e):                         # nor does what a password field holds
                val = HIDDEN
            out.append(f'#{code_of(int(idx))} {KIND.get(role, role[2:].lower())} "{name[:48]}"' + (f' = "{val[:80]}"' if val and val != name else "")
                       + (" (disabled)" if "enabled=false" in attrs else "") + pos)
        return "\n".join(out[:MAX_ROWS])
