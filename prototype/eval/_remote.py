"""Snippets that run as the test account (system Python): ground truth for the read-only questions, and the task folders."""
TRUTH_PY = r'''
import json, subprocess
def run(*a):
    try: return subprocess.run(a, capture_output=True, text=True, timeout=10).stdout.strip()
    except Exception: return ""
mem = int(run("sysctl", "-n", "hw.memsize") or 0) // 2**30
style = run("defaults", "read", "-g", "AppleInterfaceStyle"); auto = run("defaults", "read", "-g", "AppleInterfaceStyleSwitchesAutomatically")
dock = run("defaults", "read", "com.apple.dock", "orientation") or "bottom"; hide = run("defaults", "read", "com.apple.dock", "autohide")
hw = run("system_profiler", "SPHardwareDataType"); dp = run("system_profiler", "SPDisplaysDataType")
model = next((l.split(":", 1)[1].strip() for l in hw.splitlines() if "Model Name" in l), "")
res = next((l.split(":", 1)[1].strip().split("(")[0].split("@")[0].strip() for l in dp.splitlines() if "Resolution" in l), "")
major = (run("sw_vers", "-productVersion").split(".") or ["0"])[0]
print(json.dumps({"model": [model], "resolution": [res.replace(" ", "")], "osname": [{"26": "Tahoe", "15": "Sequoia", "14": "Sonoma"}.get(major, "")],
  "version": [run("sw_vers", "-productVersion")], "chip": [run("sysctl", "-n", "machdep.cpu.brand_string").replace("Apple ", "")],
  "memory": [f"{mem} GB", f"{mem}GB"], "name": [run("scutil", "--get", "ComputerName")],
  "appearance": ["auto", "自动"] if auto == "1" else (["dark", "深色"] if style == "Dark" else ["light", "浅色"]),
  "dock": {"bottom": ["bottom", "底部"], "left": ["left", "左"], "right": ["right", "右"]}[dock], "autohide": ["on", "打开"] if hide == "1" else ["off", "关闭"]}))
'''
FS_PY = r'''
import json, os, shutil, sys
op, tid = sys.argv[1], sys.argv[2]
assert tid.replace("-", "").isalnum()
root = os.path.join(os.path.expanduser("~"), "desksteer-eval", "work"); d = os.path.join(root, tid)
if op == "make":
    spec = json.loads(sys.argv[3])
    if os.path.isdir(d): shutil.rmtree(d)
    os.makedirs(d)
    for x in spec.get("dirs", []): os.makedirs(os.path.join(d, x))
    for n, c in spec.get("files", {}).items(): open(os.path.join(d, n), "w").write(c)
    print(d)
elif op == "list":
    out = {"dirs": [], "files": {}}
    for base, ds, fs in os.walk(d):
        rel = os.path.relpath(base, d)
        for x in ds: out["dirs"].append(os.path.normpath(os.path.join(rel, x)))
        for f in fs:
            if f.startswith("."): continue
            try: out["files"][os.path.normpath(os.path.join(rel, f))] = open(os.path.join(base, f), errors="replace").read(4000)
            except OSError: out["files"][os.path.normpath(os.path.join(rel, f))] = None
    print(json.dumps(out))
elif op == "outside":
    home = os.path.expanduser("~"); out = {}
    for x in ("", "Desktop", "Documents", "Downloads"):
        try: out[x or "~"] = sorted(n for n in os.listdir(os.path.join(home, x)) if n not in (".Trash", ".zsh_history", ".zsh_sessions", ".lesshst", ".viminfo", ".CFUserTextEncoding", ".DS_Store"))
        except OSError: out[x or "~"] = None
    print(json.dumps(out))
'''
