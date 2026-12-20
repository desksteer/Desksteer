"""What the client refuses to send, whatever the model writes.

The limits live here, in code, and are checked before a command reaches the desktop:

  * every action carries the task window's process id and window id, so it cannot land in another app;
  * menu bar items and the window's close, minimise and full-screen buttons are never clickable;
  * key combinations come from a short list per app; anything else is refused;
  * a read-only policy (System Settings) allows navigation rows and a few named buttons only, and no typing;
  * text is never sent into a password field: the user is asked to enter it (see loop.py);
  * in a window that has a password field, text is not sent while the client does not know where the cursor is;
  * with `confirm` on, a click on a control whose name says it sends, deletes, pays or publishes waits for the user's yes,
    and so does a key that may press such a control.

A refused command is logged and reported back to the model as feedback; it is never sent.
"""
from __future__ import annotations

import re
from dataclasses import dataclass, field

from .driver import WINDOW_BUTTONS, Win, is_secure, kind_of

MODS = {"Meta": "cmd", "Control": "ctrl", "Alt": "option", "Shift": "shift"}
KEYNAMES = {"Enter": "return", "Escape": "escape", "Backspace": "delete", "Delete": "forwarddelete", "Tab": "tab", " ": "space", "ArrowUp": "up", "ArrowDown": "down",
            "ArrowLeft": "left", "ArrowRight": "right", "PageUp": "pageup", "PageDown": "pagedown", "Home": "home", "End": "end"}
NAV = {"up", "down", "left", "right", "pageup", "pagedown", "home", "end"}
EDIT = {"cmd+a", "cmd+c", "cmd+v", "cmd+x", "cmd+z", "cmd+s", "cmd+shift+z"} | {f"{m}+{k}" for m in ("shift", "cmd", "option", "cmd+shift", "option+shift") for k in NAV}
# A click on a control with one of these words in its name is consequential. A Latin word counts where no ASCII letter or digit
# stands directly before or after it ("Send…" and "Re-send" count, "Postpone" and "Border" do not); upper and lower case are the
# same. The other words count wherever they stand in the name: their script writes no spaces between words.
CONFIRM_WORDS = ("send", "resend", "submit", "delete", "remove", "erase", "pay", "buy", "purchase", "order", "publish", "post", "confirm", "sign", "transfer",
                 "trash", "discard", "share")
CONFIRM_PARTS = ("发送", "提交", "删除", "移除", "支付", "购买", "下单", "发布", "确认", "转账", "废纸篓", "丢弃", "分享", "共享")
# "sign" is a signature, not an account: "Sign in", "sign-up", "Sign on", "Sign out" do not count ("Sign", "Sign document" do).
# Between the two words: spaces (the no-break space too) or hyphens.
SIGN_ACCOUNT = r"(?![ \u00a0-]+(?:in|up|on|out)(?![A-Za-z0-9]))"
CONFIRM = re.compile(r"(?<![A-Za-z0-9])(?:%s)(?![A-Za-z0-9])" % "|".join(w + SIGN_ACCOUNT if w == "sign" else w for w in CONFIRM_WORDS), re.I | re.A)
TEXT_ROLES = {"AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXSecureTextField"}     # a click there only places the cursor
CONTROL_ROLES = {"AXButton", "AXLink", "AXMenuItem", "AXMenuButton", "AXPopUpButton", "AXCheckBox", "AXRadioButton"}


def says_consequences(name: str) -> bool:
    """a control's name has one of the words above"""
    return bool(CONFIRM.search(name)) or any(k in name for k in CONFIRM_PARTS)


# What a plain Enter may press is a form's main button, so for Enter only the words for sending and paying count. A toolbar's
# Share or Delete button is not what Enter presses, and counting it would ask at every Enter in almost every window.
SUBMIT_WORDS = ("send", "resend", "submit", "pay", "buy", "purchase", "order", "publish", "post", "confirm", "transfer")
SUBMIT_PARTS = ("发送", "提交", "支付", "购买", "下单", "发布", "确认", "转账")
SUBMIT = re.compile(r"(?<![A-Za-z0-9])(?:%s)(?![A-Za-z0-9])" % "|".join(SUBMIT_WORDS), re.I | re.A)


def says_submits(name: str) -> bool:
    """a control's name has one of the words for sending or paying"""
    return bool(SUBMIT.search(name)) or any(k in name for k in SUBMIT_PARTS)


def takes_text(e: dict) -> bool:
    """an element a click puts the cursor in"""
    return e.get("role") in TEXT_ROLES


# Where the cursor is, as far as the client knows from what it sent itself (see loop.py): in a password field or in another
# text field after a click that landed on one; not known at the start, after Tab or Enter, and when the window's text fields
# are not the ones of the read before.
UNKNOWN, ORDINARY, PASSWORD = "unknown", "ordinary", "password"
AREA = "AXTextArea"                  # a text field of several lines: Enter is a new line there
ENTER = ("return", "enter")
# why text without a target is not sent in a window that has a password field
NOT_KNOWN = "this window has a password field and the cursor's place is not known: click the field you mean first"
MOVES_ON = "this window has a password field and the text has a tab or a line break, which moves the cursor: type one field at a time"


def text_fields(win: Win) -> list:
    """the text fields of the last read, without what they hold: when the list differs between two reads, a new page or sheet is
    showing"""
    return sorted([str(e.get(k) or "") for k in ("role", "subrole", "label", "title", "description", "placeholder")]
                  for e in win.els if takes_text(e) or is_secure(e))


def text_moves(text: str, area: bool) -> tuple[bool, bool]:
    """typed text that moves the cursor itself: a tab, or a line break outside a text field of several lines
    -> (text follows such a character, the text has such a character)"""
    marks = "\t" if area else "\t\n\r"
    return any(ch in marks for ch in text.rstrip(marks)), any(ch in marks for ch in text)

READ_ROLES = {"AXRow", "AXStaticText", "AXOutline", "AXCell", "AXGroup", "AXScrollArea", "AXWindow", "AXImage", "AXSplitGroup", "AXList", "AXTable", "AXHeading"}


@dataclass
class Policy:
    combos: set = field(default_factory=lambda: set(EDIT))
    read_only: bool = False
    nav_buttons: tuple = ()           # in a read-only policy: buttons that only navigate (matched as lower-case substrings)
    blocked: tuple = ()               # element names that are never clickable (lower-case substrings)
    keys_as_text: bool = False        # the window takes keyboard input without a text field: send typed text as key presses
    confirm: bool = False             # ask the user before a click on a control whose name is in the list above, and before a key that may press one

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

    def consequential(self, win: Win, e: dict | None) -> dict | None:
        """the control a click on `e` would operate, when its name says the click has consequences: `e` itself (text fields and
        the window excepted), or a button, link or menu item `e` sits in (a click on a button's picture or label)"""
        x, first = e, True
        while x is not None:
            role = x.get("role", "")
            if (role not in TEXT_ROLES | {"AXWindow"} and not is_secure(x)) if first else role in CONTROL_ROLES:
                if says_consequences(win.name_of(x)):
                    return x
            p = x.get("parent_index")
            x, first = (win.el(p) if p is not None else None), False
        return None

    def enters_text(self, c) -> bool:
        """a command that puts characters into the field that has the cursor: typed text, a printable key, a paste"""
        if c[0] == "type":
            return not self.typing()
        if c[0] != "press":
            return False
        k = self.key(c[1][0])
        if k[0] != "key":
            return False
        return (all(m == "shift" for m in k[2]) and (len(k[1]) == 1 or k[1] == "space")) or (k[1] == "v" and k[2] == ["cmd"])

    def leaves_field(self, c, area: bool) -> bool:
        """a sent command after which the cursor may be in another field: Tab, Enter (a plain Enter in a text field of several
        lines is a new line), typed text with a tab or such a line break"""
        if c[0] == "type":
            return text_moves(c[1][0], area)[1]
        if c[0] != "press":
            return False
        k = self.key(c[1][0])
        if k[0] != "key":
            return False
        return k[1] == "tab" or (k[1] in ENTER and not (area and not k[2]))

    def asking(self, win: Win) -> list[str]:
        """the names of the controls in the window that send or pay: what a plain Enter may press"""
        return [win.name_of(e) for e in win.els if e.get("role") in CONTROL_ROLES and not self.click(win, e) and says_submits(win.name_of(e))]

    def key_need(self, win: Win, c, area: bool):
        """a key that may send, submit or delete -> (the key's name, the names of up to three controls it may press) | None.
        cmd+return and cmd+delete always ask, when the app's key list allows them at all. A plain Enter, pressed or typed as
        a line break, asks outside a text field of several lines when the window shows a control that sends or pays."""
        if c[0] == "type":
            if self.typing() or area or not any(ch in "\n\r" for ch in c[1][0]):
                return None
            key, mods = "return", []
        elif c[0] == "press":
            k = self.key(c[1][0])
            if k[0] != "key":
                return None
            key, mods = k[1], k[2]
        else:
            return None
        if mods == ["cmd"] and key in ENTER + ("delete",):
            return (f"cmd+{key}", [])
        if not mods and key in ENTER and not area:
            names = self.asking(win)
            return (key, names[:3]) if names else None
        return None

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
