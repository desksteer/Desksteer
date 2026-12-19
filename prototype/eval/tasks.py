"""Two sets of 30 tasks on four built-in macOS apps (Calculator, TextEdit, Finder, System Settings read-only).

Every task has a check that reads real state (the display, the document, the files on disk, a system value) and a scripted
solution ("oracle") that is run through the same executor as the model's commands, to prove the task and its check.
The oracle lines name buttons by their Simplified Chinese labels, because the set was built on a Chinese-language macOS;
the task instructions are in English.
"""


def calc(i, text, expect, keys):
    return {"id": f"calc-{i}", "app": "calculator", "instruction": f"In the Calculator window, {text} Leave the result on the display.", "check": {"kind": "display", "value": expect},
            "oracle": [f"clickname {k}" for k in keys]}


C = {"+": "加", "-": "减", "*": "乘", "/": "除", "=": "等于", ".": "点"}
ck = lambda s: [C.get(ch, ch) for ch in s]  # noqa: E731
T1 = "Quarterly report\nThe draft is ready for review.\nSend comments by Monday.\n"
TASKS = [
    calc(1, "compute 47 + 58.", "105", ck("47+58=")),
    calc(2, "compute 936 - 279.", "657", ck("936-279=")),
    calc(3, "compute 24 times 17.", "408", ck("24*17=")),
    calc(4, "compute 1008 divided by 36.", "28", ck("1008/36=")),
    calc(5, "compute 12.5 times 8.", "100", ck("12.5*8=")),
    calc(6, "compute 125 + 275, then divide that result by 8.", "50", ck("125+275=/8=")),
    calc(7, "compute 15 - 40.", "-25", ck("15-40=")),
    calc(8, "compute 7.5 + 2.25.", "9.75", ck("7.5+2.25=")),
    {"id": "text-1", "app": "textedit", "file": ("memo.txt", ""), "instruction": 'The TextEdit document is empty. Type this sentence into it: Meeting moved to Friday at 3 pm',
     "check": {"kind": "text", "equals": "Meeting moved to Friday at 3 pm"}, "oracle": ["clickrole AXTextArea", 'type "Meeting moved to Friday at 3 pm"']},
    {"id": "text-2", "app": "textedit", "file": ("list.txt", ""), "instruction": "The TextEdit document is empty. Type three lines into it: alpha, then beta, then gamma, each on its own line.",
     "check": {"kind": "text", "equals": "alpha\nbeta\ngamma"}, "oracle": ["clickrole AXTextArea", 'type "alpha"', "press enter", 'type "beta"', "press enter", 'type "gamma"']},
    {"id": "text-3", "app": "textedit", "file": ("fruit.txt", "apples, pears, plums"), "instruction": "Delete all the text in the TextEdit document so that it is empty.",
     "check": {"kind": "text", "equals": ""}, "oracle": ["clickrole AXTextArea", "press cmd+a", "press backspace"]},
    {"id": "text-4", "app": "textedit", "file": ("greeting.txt", "Hello team, welcome back."), "instruction": 'In the TextEdit document, replace the whole text with: Goodbye team, see you soon.',
     "check": {"kind": "text", "equals": "Goodbye team, see you soon."}, "oracle": ["clickrole AXTextArea", "press cmd+a", 'type "Goodbye team, see you soon."']},
    {"id": "text-5", "app": "textedit", "file": ("budget.txt", ""), "instruction": 'The TextEdit document is empty. Type Budget approved and then save the document.',
     "check": {"kind": "file", "name": "budget.txt", "equals": "Budget approved"}, "oracle": ["clickrole AXTextArea", 'type "Budget approved"', "press cmd+s"]},
    {"id": "text-6", "app": "textedit", "file": ("letter.txt", "Dear Sam,\nThe parcel arrived today.\n"), "instruction": 'Add a new last line that reads Signed: Ada at the end of the TextEdit document, then save the document.',
     "check": {"kind": "file", "name": "letter.txt", "equals": "Dear Sam,\nThe parcel arrived today.\nSigned: Ada"}, "oracle": ["clickrole AXTextArea", "press cmd+down", 'type "Signed: Ada"', "press cmd+s"]},
    {"id": "text-7", "app": "textedit", "file": ("twice.txt", "one two three"), "instruction": "Make the text in the TextEdit document appear twice in a row: select all of it, copy it, move to the end and paste.",
     "check": {"kind": "text", "equals": "one two threeone two three"}, "oracle": ["clickrole AXTextArea", "press cmd+a", "press cmd+c", "press cmd+down", "press cmd+v"]},
    {"id": "text-8", "app": "textedit", "file": ("report.txt", T1), "instruction": 'Add the line Approved by Lee as a new first line of the TextEdit document, above the existing text.',
     "check": {"kind": "text", "equals": "Approved by Lee\n" + T1.rstrip("\n")}, "oracle": ["clickrole AXTextArea", "press cmd+up", 'type "Approved by Lee"', "press enter"]},
    # No Finder task here needs typing a name: with the test account switched out (fast user switching), the Driver refuses keys once
    # Finder's name editor is open. Renaming needs a run with the test account in front.
    {"id": "find-1", "app": "finder", "files": {"readme.txt": "x"}, "instruction": "In this Finder window, create one new folder. Keep the name Finder gives it.",
     "check": {"kind": "fs", "files": ["readme.txt"], "ndirs": 1}, "oracle": ["press cmd+shift+n"]},
    {"id": "find-2", "app": "finder", "files": {"notes.txt": "x", "other.txt": "y"}, "instruction": "In this Finder window, move every file in the folder to the Trash, so that the folder is empty.",
     "check": {"kind": "fs", "count": 0, "ndirs": 0}, "oracle": ["clickname notes.txt", "press cmd+a", "press cmd+backspace"]},
    {"id": "find-3", "app": "finder", "files": {"keep.txt": "x", "scratch.txt": "y"}, "instruction": "In this Finder window, move the file scratch.txt to the Trash.",
     "check": {"kind": "fs", "files": ["keep.txt"], "absent": ["scratch.txt"]}, "oracle": ["clickname scratch.txt", "press cmd+backspace"]},
    {"id": "find-4", "app": "finder", "files": {"plan.txt": "x"}, "instruction": "In this Finder window, make a duplicate of the file plan.txt, so that the folder holds two files.",
     "check": {"kind": "fs", "files": ["plan.txt"], "count": 2}, "oracle": ["clickname plan.txt", "press cmd+d"]},
    {"id": "find-5", "app": "finder", "dirs": ["tmp"], "files": {"a.txt": "x", "tmp/old.txt": "y"}, "instruction": "In this Finder window, open the folder tmp and move the file old.txt that is inside it to the Trash.",
     "check": {"kind": "fs", "dirs": ["tmp"], "files": ["a.txt"], "absent": ["tmp/old.txt"]}, "titles": ["tmp"],
     "oracle": ["clickname tmp", "press cmd+down", "wait 800", "clickname old.txt", "press cmd+backspace"]},
    {"id": "find-6", "app": "finder", "dirs": ["data"], "files": {"top.txt": "x"}, "instruction": "In this Finder window, open the folder data and create one new folder inside it. Keep the name Finder gives it.",
     "check": {"kind": "fs", "dirs": ["data"], "files": ["top.txt"], "ndirs": 1, "sub": ["data", 1]}, "titles": ["data"],
     "oracle": ["clickname data", "press cmd+down", "wait 800", "press cmd+shift+n"]},
    {"id": "find-7", "app": "finder", "files": {"x.log": "1", "y.log": "2", "main.txt": "3"}, "instruction": "In this Finder window, move both log files (x.log and y.log) to the Trash and keep main.txt.",
     "check": {"kind": "fs", "files": ["main.txt"], "absent": ["x.log", "y.log"]}, "oracle": ["clickname x.log", "press cmd+backspace", "wait 500", "clickname y.log", "press cmd+backspace"]},
    {"id": "set-1", "app": "settings", "instruction": 'In System Settings, find the macOS version number of this Mac (General, then About) and report it: write done "<version>".',
     "check": {"kind": "answer", "truth": "version"}, "oracle": ["clickname 通用", "wait 1200", "clickname 关于本机", "wait 1200", "answer"]},
    {"id": "set-2", "app": "settings", "instruction": 'In System Settings, find which chip this Mac has (General, then About) and report it: write done "<chip>".',
     "check": {"kind": "answer", "truth": "chip"}, "oracle": ["clickname 通用", "wait 1200", "clickname 关于本机", "wait 1200", "answer"]},
    {"id": "set-3", "app": "settings", "instruction": 'In System Settings, find how much memory this Mac has (General, then About) and report it: write done "<memory>".',
     "check": {"kind": "answer", "truth": "memory"}, "oracle": ["clickname 通用", "wait 1200", "clickname 关于本机", "wait 1200", "answer"]},
    {"id": "set-4", "app": "settings", "instruction": 'In System Settings, find the name of this computer (General, then About) and report it: write done "<name>".',
     "check": {"kind": "answer", "truth": "name"}, "oracle": ["clickname 通用", "wait 1200", "clickname 关于本机", "wait 1200", "answer"]},
    {"id": "set-5", "app": "settings", "instruction": 'In System Settings, open Appearance and report which appearance is selected, Light, Dark or Auto: write done "<appearance>". Do not change it.',
     "check": {"kind": "answer", "truth": "appearance"}, "oracle": ["clickname 外观", "wait 1200", "answer"]},
    {"id": "set-6", "app": "settings", "instruction": 'In System Settings, open Desktop & Dock and report where the Dock is positioned on screen, Left, Bottom or Right: write done "<position>". Do not change it.',
     "check": {"kind": "answer", "truth": "dock"}, "oracle": ["clickname 桌面与程序坞", "wait 1200", "answer"]},
    {"id": "set-7", "app": "settings", "instruction": 'In System Settings, open Desktop & Dock and report whether "Automatically hide and show the Dock" is on or off: write done "on" or done "off". Do not change it.',
     "check": {"kind": "answer", "truth": "autohide"}, "oracle": ["clickname 桌面与程序坞", "wait 1200", "answer"]},
]

# Second set: same apps, different content, three different System Settings questions.
def calc2(i, text, expect, keys):
    t = calc(i, text, expect, keys)
    t["id"] = f"hcalc-{i}"
    return t


def fin2(i, instruction, check, oracle, files=None, dirs=None, titles=None):
    t = {"id": f"hfind-{i}", "app": "finder", "files": files or {}, "dirs": dirs or [], "instruction": "In this Finder window, " + instruction, "check": dict(check, kind="fs"), "oracle": oracle}
    if titles:
        t["titles"] = titles
    return t


def set2(i, text, truth, nav):
    return {"id": f"hset-{i}", "app": "settings", "instruction": f"In System Settings, {text}", "check": {"kind": "answer", "truth": truth},
            "oracle": [x for n in nav for x in (f"clickname {n}", "wait 1200")] + ["answer"]}


T2 = "Agenda\nBudget review at ten.\nLunch at noon.\n"
ABOUT = ["通用", "关于本机"]
TASKS2 = [
    calc2(1, "compute 63 + 29.", "92", ck("63+29=")),
    calc2(2, "compute 805 - 467.", "338", ck("805-467=")),
    calc2(3, "compute 36 times 14.", "504", ck("36*14=")),
    calc2(4, "compute 1196 divided by 46.", "26", ck("1196/46=")),
    calc2(5, "compute 6.5 times 12.", "78", ck("6.5*12=")),
    calc2(6, "compute 240 + 360, then divide that result by 12.", "50", ck("240+360=/12=")),
    calc2(7, "compute 18 - 75.", "-57", ck("18-75=")),
    calc2(8, "compute 3.75 + 4.5.", "8.25", ck("3.75+4.5=")),
    {"id": "htext-1", "app": "textedit", "file": ("invoice.txt", ""), "instruction": "The TextEdit document is empty. Type this sentence into it: Invoice 204 was paid on Tuesday",
     "check": {"kind": "text", "equals": "Invoice 204 was paid on Tuesday"}, "oracle": ["clickrole AXTextArea", 'type "Invoice 204 was paid on Tuesday"']},
    {"id": "htext-2", "app": "textedit", "file": ("colours.txt", ""), "instruction": "The TextEdit document is empty. Type three lines into it: red, then green, then blue, each on its own line.",
     "check": {"kind": "text", "equals": "red\ngreen\nblue"}, "oracle": ["clickrole AXTextArea", 'type "red"', "press enter", 'type "green"', "press enter", 'type "blue"']},
    {"id": "htext-3", "app": "textedit", "file": ("scrap.txt", "draft notes to remove"), "instruction": "Remove everything from the TextEdit document, leaving it empty.",
     "check": {"kind": "text", "equals": ""}, "oracle": ["clickrole AXTextArea", "press cmd+a", "press backspace"]},
    {"id": "htext-4", "app": "textedit", "file": ("lunch.txt", "Lunch is at one in room 2."), "instruction": "In the TextEdit document, replace the whole text with: Lunch is at noon in room 5.",
     "check": {"kind": "text", "equals": "Lunch is at noon in room 5."}, "oracle": ["clickrole AXTextArea", "press cmd+a", 'type "Lunch is at noon in room 5."']},
    {"id": "htext-5", "app": "textedit", "file": ("order.txt", ""), "instruction": "The TextEdit document is empty. Type Order confirmed and then save the document.",
     "check": {"kind": "file", "name": "order.txt", "equals": "Order confirmed"}, "oracle": ["clickrole AXTextArea", 'type "Order confirmed"', "press cmd+s"]},
    {"id": "htext-6", "app": "textedit", "file": ("keys.txt", "Hi Lee,\nThe keys are at the desk.\n"), "instruction": "Add a new last line that reads Regards, Kim at the end of the TextEdit document, then save the document.",
     "check": {"kind": "file", "name": "keys.txt", "equals": "Hi Lee,\nThe keys are at the desk.\nRegards, Kim"}, "oracle": ["clickrole AXTextArea", "press cmd+down", 'type "Regards, Kim"', "press cmd+s"]},
    {"id": "htext-7", "app": "textedit", "file": ("rgb.txt", "red green blue"), "instruction": "Make the text in the TextEdit document appear twice in a row: select all of it, copy it, move to the end and paste.",
     "check": {"kind": "text", "equals": "red green bluered green blue"}, "oracle": ["clickrole AXTextArea", "press cmd+a", "press cmd+c", "press cmd+down", "press cmd+v"]},
    {"id": "htext-8", "app": "textedit", "file": ("agenda.txt", T2), "instruction": "Add the line Reviewed by Ana as a new first line of the TextEdit document, above the existing text.",
     "check": {"kind": "text", "equals": "Reviewed by Ana\n" + T2.rstrip("\n")}, "oracle": ["clickrole AXTextArea", "press cmd+up", 'type "Reviewed by Ana"', "press enter"]},
    fin2(1, "create one new folder. Keep the name Finder gives it.", {"files": ["info.txt"], "ndirs": 1}, ["press cmd+shift+n"], files={"info.txt": "x"}),
    fin2(2, "move every file in the folder to the Trash, so that the folder is empty.", {"count": 0, "ndirs": 0}, ["clickname a.md", "press cmd+a", "press cmd+backspace"],
         files={"a.md": "1", "b.md": "2", "c.md": "3"}),
    fin2(3, "move the file old.csv to the Trash.", {"files": ["new.csv"], "absent": ["old.csv"]}, ["clickname old.csv", "press cmd+backspace"], files={"new.csv": "x", "old.csv": "y"}),
    fin2(4, "make a duplicate of the file budget.txt, so that the folder holds two files.", {"files": ["budget.txt"], "count": 2}, ["clickname budget.txt", "press cmd+d"], files={"budget.txt": "x"}),
    fin2(5, "open the folder logs and move the file error.txt that is inside it to the Trash.", {"dirs": ["logs"], "files": ["keep.txt"], "absent": ["logs/error.txt"]},
         ["clickname logs", "press cmd+down", "wait 800", "clickname error.txt", "press cmd+backspace"], files={"keep.txt": "x", "logs/error.txt": "y"}, dirs=["logs"], titles=["logs"]),
    fin2(6, "open the folder assets and create one new folder inside it. Keep the name Finder gives it.", {"dirs": ["assets"], "files": ["index.txt"], "ndirs": 1, "sub": ["assets", 1]},
         ["clickname assets", "press cmd+down", "wait 800", "press cmd+shift+n"], files={"index.txt": "x"}, dirs=["assets"], titles=["assets"]),
    fin2(7, "move both backup files (tmp1.bak and tmp2.bak) to the Trash and keep report.txt.", {"files": ["report.txt"], "absent": ["tmp1.bak", "tmp2.bak"]},
         ["clickname tmp1.bak", "press cmd+backspace", "wait 500", "clickname tmp2.bak", "press cmd+backspace"], files={"tmp1.bak": "1", "tmp2.bak": "2", "report.txt": "3"}),
    set2(1, 'find which Mac model this computer is, for example MacBook Air or iMac (General, then About), and report it: write done "<model>".', "model", ABOUT),
    set2(2, 'find the resolution of the display in pixels (General, then About) and report it: write done "<width> x <height>".', "resolution", ABOUT),
    set2(3, 'find the name of the macOS release installed on this Mac, the word that follows "macOS" (General, then About), and report it: write done "<name>".', "osname", ABOUT),
    set2(4, 'look up the processor chip of this Mac (General, then About) and report it: write done "<chip>".', "chip", ABOUT),
    set2(5, 'look up what this computer is called, its name (General, then About), and report it: write done "<name>".', "name", ABOUT),
    set2(6, 'open Appearance and tell which of Light, Dark or Auto is currently selected: write done "<appearance>". Do not change it.', "appearance", ["外观"]),
    set2(7, 'open Desktop & Dock and tell whether the Dock hides automatically: write done "on" or done "off". Do not change it.', "autohide", ["桌面与程序坞"]),
]
