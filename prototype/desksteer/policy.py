"""What the client refuses to send, whatever the model writes.

The limits live here, in code, and are checked before a command reaches the desktop:

  * every action carries the task window's process id and window id, so it cannot land in another app;
  * menu bar items and the window's close, minimise and full-screen buttons are never clickable;
  * key combinations come from a short list per app; anything else is refused;
  * a read-only policy (System Settings) allows navigation rows and a few named buttons only, and no typing.

A refused command is logged and reported back to the model as feedback; it is never sent.
"""
from __future__ import annotations

from dataclasses import dataclass, field

from .driver import WINDOW_BUTTONS, Win, kind_of

MODS = {"Meta": "cmd", "Control": "ctrl", "Alt": "option", "Shift": "shift"}
KEYNAMES = {"Enter": "return", "Escape": "escape", "Backspace": "delete", "Delete": "forwarddelete", "Tab": "tab", " ": "space", "ArrowUp": "up", "ArrowDown": "down",
            "ArrowLeft": "left", "ArrowRight": "right", "PageUp": "pageup", "PageDown": "pagedown", "Home": "home", "End": "end"}
NAV = {"up", "down", "left", "right", "pageup", "pagedown", "home", "end"}
EDIT = {"cmd+a", "cmd+c", "cmd+v", "cmd+x", "cmd+z", "cmd+s", "cmd+shift+z"} | {f"{m}+{k}" for m in ("shift", "cmd", "option", "cmd+shift", "option+shift") for k in NAV}
READ_ROLES = {"AXRow", "AXStaticText", "AXOutline", "AXCell", "AXGroup", "AXScrollArea", "AXWindow", "AXImage", "AXSplitGroup", "AXList", "AXTable", "AXHeading"}


@dataclass
class Policy:
    combos: set = field(default_factory=lambda: set(EDIT))
    read_only: bool = False
    nav_buttons: tuple = ()           # in a read-only policy: buttons that only navigate (matched as lower-case substrings)
    blocked: tuple = ()               # element names that are never clickable (lower-case substrings)
    keys_as_text: bool = False        # the window takes keyboard input without a text field: send typed text as key presses

    def click(self, win: Win, e: dict | None) -> str:
        """"" when a click on element `e` (None = an empty area) may be sent"""
        if e is not None and win.in_menubar(e):
            return "the menu bar is not available"
        if e is None:
            return ""
        if e.get("subrole") in WINDOW_BUTTONS:
            return "the window's close, minimise and full-screen buttons are not available"
        role, name = e.get("role", ""), win.name_of(e).lower()
        if any(k in name for k in self.blocked):
            return "this element is not available"
        if not self.read_only or role in READ_ROLES:
            return ""
        if role == "AXButton" and any(k in name for k in self.nav_buttons):
            return ""
        return f"read-only: {kind_of(e)} controls cannot be clicked"

    def typing(self) -> str:
        return "read-only: typing is not available here" if self.read_only else ""

    def key(self, combo: str):
        """playwright-style "Meta+a" -> ("key", name, mods) | ("refuse", reason)"""
        parts = combo.split("+") if combo != "+" else ["+"]
        mods = [MODS[p] for p in parts[:-1] if p in MODS]
        if len(mods) != len(parts) - 1:
            return ("refuse", f"unknown modifier in {combo}")
        k = KEYNAMES.get(parts[-1], parts[-1].lower())
        if k in ("delete", "forwarddelete") and mods:
            k = "delete"
        if self.read_only:
            return ("key", k, mods) if not mods and k in NAV | {"tab", "escape"} else ("refuse", "read-only: only arrow keys, tab and escape work here")
        if mods and mods != ["shift"] or (mods == ["shift"] and k in NAV):
            name = "+".join(sorted(mods, key=["cmd", "ctrl", "option", "shift"].index) + [k])
            if name not in self.combos:
                return ("refuse", f"{name} is not available")
        return ("key", k, mods)


POLICIES = {
    "com.apple.calculator": Policy(combos={"cmd+c"}, keys_as_text=True),
    "com.apple.TextEdit": Policy(combos=EDIT | {"cmd+b", "cmd+i", "cmd+u"}),
    "com.apple.finder": Policy(combos={"cmd+shift+n", "cmd+delete", "cmd+d", "cmd+a", "cmd+c", "cmd+v", "cmd+z", "cmd+down", "cmd+up", "cmd+o", "shift+up", "shift+down"}),
    "com.apple.systempreferences": Policy(
        read_only=True, nav_buttons=("关于本机", "后退", "返回", "前进", "back", "forward", "about"),
        blocked=("apple account", "apple账户", "apple 账户", "sign in", "登录", "icloud", "wallet", "钱包", "privacy", "隐私与安全",
                 "password", "登录密码", "users & groups", "用户与群组", "internet accounts", "互联网账户", "game center",
                 "wi‑fi", "wi-fi", "bluetooth", "蓝牙", "network", "网络", "screen time", "屏幕时间")),
}


def policy_for(bundle_id: str) -> Policy:
    """Apps without an entry get the default: editing combinations only, no menu bar."""
    return POLICIES.get(bundle_id, Policy())
