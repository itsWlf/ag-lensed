"""More Lensed checks an artist would run into: Nuke -ti extras_check.py <out dir>, or inside Nuke's window (plugins/nuke/tests/gui).

Two Groups in one script, each opened in its own app window, each take their own answer.
In Nuke's window, an accepted answer is one undo step: Undo puts every knob back, and Redo applies it again.
A copied and pasted Group renders, keeps the values of the copy, and its own Open in Lensed works.
Uses the release app with LENSED_REMOTE_DEBUG, driven by app_driver.mjs as in roundtrip_check.py.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import os
import subprocess
import tempfile
import sys
import time
import traceback

import nuke

try:
    from PySide6 import QtCore
except ImportError:
    from PySide2 import QtCore

out = sys.argv[1].replace("\\", "/")
if not os.path.isdir(out):
    os.makedirs(out)
HERE = os.path.dirname(os.path.abspath(__file__))
def _node_exe():
    """The Node executable: LENSED_NODE, else the path in a .lensed-node file at the repository root, else node on PATH."""
    stored = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", ".lensed-node")
    if os.environ.get("LENSED_NODE"):
        return os.environ["LENSED_NODE"]
    if os.path.isfile(stored):
        return open(stored).read().strip()
    return "node"


NODE_EXE = _node_exe()
# One debugging port for every app window this test opens, so the windows share a WebView2 browser process (app/src-tauri/src/lib.rs).
os.environ["LENSED_REMOTE_DEBUG"] = "9341"
qapp = QtCore.QCoreApplication.instance() or QtCore.QCoreApplication([])
results = []


def check(name, fn):
    try:
        detail = fn()
        results.append(True)
        print("PASS %s%s" % (name, (": %s" % detail) if detail not in (None, True) else ""))
    except Exception as exc:
        results.append(False)
        print("FAIL %s: %s" % (name, exc))
        traceback.print_exc()
    sys.stdout.flush()


def need(cond, text):
    if not cond:
        raise RuntimeError(text)


def spin(ms):
    loop = QtCore.QEventLoop()
    QtCore.QTimer.singleShot(int(ms), loop.quit)
    loop.exec()


def mean(node):
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue([0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, 1, 1)
    v = sum(t["intensitydata"].valueAt(1, i) for i in range(3))
    nuke.delete(t)
    return v


def debug_port(pid, timeout=60):
    """The WebView2 debugging port serving the app process pid: its own browser process's, or, when app windows share one browser process, the port of any app's."""
    deadline = time.time() + timeout
    script = (
        "$apps = @(Get-CimInstance Win32_Process -Filter \"Name='lensed.exe'\" | ForEach-Object { $_.ProcessId }); "
        "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
        "Where-Object { $apps -contains $_.ParentProcessId -and $_.CommandLine -like '*remote-debugging-port=*' } | "
        "Sort-Object { if ($_.ParentProcessId -eq %d) { 0 } else { 1 } } | "
        "ForEach-Object { if ($_.CommandLine -match 'remote-debugging-port=(\\d+)') { $matches[1] } }"
    ) % pid
    while time.time() < deadline:
        spin(1000)
        try:
            text = subprocess.check_output(["powershell", "-NoProfile", "-Command", script], text=True, timeout=30).strip()
        except Exception:
            text = ""
        if text:
            return int(text.split()[0])
    raise RuntimeError("no debugging port for app process %d" % pid)


def driver(port, mode, match=None):
    args = [NODE_EXE, os.path.join(HERE, "app_driver.mjs"), str(port), mode] + ([match] if match else [])
    # The output goes to files, since a pipe that fills while Nuke waits stops the driver.
    with tempfile.TemporaryFile("w+") as out_file, tempfile.TemporaryFile("w+") as err_file:
        proc = subprocess.Popen(args, stdout=out_file, stderr=err_file, text=True)
        while proc.poll() is None:
            spin(200)
        out_file.seek(0)
        err_file.seek(0)
        stdout, stderr = out_file.read(), err_file.read()
    need(proc.returncode == 0, "app_driver %s failed: %s" % (mode, stderr[-600:]))
    return json.loads(stdout.strip().splitlines()[-1])


def wait_answer(name, timeout=90):
    deadline = time.time() + timeout
    while time.time() < deadline and name in llink._WATCHERS:
        spin(300)
    return name not in llink._WATCHERS


def same(a, b):
    """Equal, with float values compared to single precision, which Nuke's undo stores some knobs in."""
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)):
        return len(a) == len(b) and all(same(x, y) for x, y in zip(a, b))
    if isinstance(a, float) or isinstance(b, float):
        try:
            return abs(float(a) - float(b)) <= 1e-6 * max(1.0, abs(float(a)), abs(float(b)))
        except (TypeError, ValueError):
            return False
    return a == b


def knobs(group):
    names = ["exposure", "threshold", "track", "sources", "ghost_scale", "manual_brightness", "manual_size", "rig", "rig_file", "lens_name"]
    names += [k + "_on" for k, _, _ in lnuke.LAYER_ROWS] + [k + "_gain" for k, _, s in lnuke.LAYER_ROWS if s]
    snap = {n: group[n].value() for n in names}
    snap["manual_pos"] = list(group["manual_pos"].value())
    return snap


nuke.scriptClear()
nuke.scriptSaveAs(out + "/extras.nk", overwrite=1)
import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402
import lensed_link as llink  # noqa: E402

# A message from the panel is logged, not shown, so a modal dialog never stops the run in Nuke's window.
MESSAGES = []
nuke.message = lambda text: MESSAGES.append(text) or print("MESSAGE " + text)

fmt = nuke.addFormat("1920 1080 1 lensed_extras_hd")
base = nuke.nodes.Constant(color=0)
base["format"].setValue(fmt)
disc = nuke.nodes.Radial()
disc["area"].setValue([1300, 700, 1316, 716])
disc["color"].setValue(200)
disc["softness"].setValue(0)
disc.setInput(0, base)
groups = []
for i in range(2):
    for n in nuke.allNodes():
        n.setSelected(False)
    disc.setSelected(True)
    g = lnuke.create()
    # A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
    # This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
    g["sources"].setValue("Plate")
    g["sensorResponse_on"].setValue(False)
    g["threshold"].setValue(2.5)
    g["exposure"].setValue(0.5 * i)
    groups.append(g)
a, b = groups


def two_nodes():
    """Opens both Groups at once; the app of A gets Accept after an edit, the app of B gets Cancel."""
    need(a.fullName() != b.fullName(), "both Groups are named %s" % a.fullName())
    a["open_app"].execute()
    b["open_app"].execute()
    need(not MESSAGES, "messages: %s" % MESSAGES)
    pa = debug_port(llink._WATCHERS[a.fullName()]["proc"].pid)
    pb = debug_port(llink._WATCHERS[b.fullName()]["proc"].pid)
    la, lb = a.name() + ".lensedlink.json", b.name() + ".lensedlink.json"
    read_a, read_b = driver(pa, "read", la), driver(pb, "read", lb)
    need(abs(read_a["exposure"] - 0.0) < 1e-9 and abs(read_b["exposure"] - 0.5) < 1e-9, "app exposures %s and %s" % (read_a["exposure"], read_b["exposure"]))
    before_b = knobs(b)
    edited = driver(pa, "edit", la)
    driver(pa, "accept", la)
    driver(pb, "edit", lb)
    driver(pb, "cancel", lb)
    need(wait_answer(a.fullName()) and wait_answer(b.fullName()), "an answer did not arrive")
    spin(500)
    need(abs(a["exposure"].value() - edited["exposure"]) < 1e-9 and a["lens_name"].value() == edited["lens"], "A: exposure %s lens %s" % (a["exposure"].value(), a["lens_name"].value()))
    changed = [k for k, v in knobs(b).items() if v != before_b[k]]
    need(not changed, "B changed after its Cancel: %s" % changed)
    state["accepted"] = knobs(a)
    return "A took its Accept (lens %s, exposure %g); B kept everything after its Cancel" % (edited["lens"], edited["exposure"])


def undo_redo():
    need(nuke.GUI, "needs Nuke's window")
    accepted = state["accepted"]
    nuke.undo()
    after_undo = knobs(a)
    nuke.redo()
    after_redo = knobs(a)
    undone = [k for k in accepted if not same(after_undo[k], accepted[k])]
    need(undone, "Undo changed nothing")
    missed = [k for k in accepted if not same(after_redo[k], accepted[k])]
    need(not missed, "Redo did not bring the answer back: %s" % ["%s %r, want %r" % (k, after_redo[k], accepted[k]) for k in missed])
    need(abs(after_undo["exposure"] - 0.0) < 1e-9, "Undo left exposure at %s" % after_undo["exposure"])
    return "Undo put back %d knobs, Redo applied them again" % len(undone)


def copy_paste():
    for n in nuke.allNodes():
        n.setSelected(False)
    a.setSelected(True)
    nuke.nodeCopy("%clipboard%")
    for n in nuke.allNodes():
        n.setSelected(False)
    nuke.nodePaste("%clipboard%")
    spin(2000)
    pasted = [n for n in nuke.selectedNodes() if n.Class() == "Group"]
    need(len(pasted) == 1, "pasted %s" % [n.name() for n in nuke.selectedNodes()])
    c = pasted[0]
    c.setInput(0, disc)
    spin(2000)
    need(c.node("view_switch") is not None and c.node("Scene") is not None, "pasted Group lacks its View switch or Scene input")
    want, got = knobs(a), knobs(c)
    differs = [k for k in want if want[k] != got[k]]
    need(not differs, "pasted values differ: %s" % differs)
    m = mean(c)
    need(m > 0, "pasted Group renders nothing")
    c["open_app"].execute()
    w = llink._WATCHERS.get(c.fullName())
    need(w is not None and w["proc"] is not None, "the pasted Group's button opened nothing")
    port = debug_port(w["proc"].pid)
    read = driver(port, "read", c.name() + ".lensedlink.json")
    driver(port, "cancel", c.name() + ".lensedlink.json")
    need(wait_answer(c.fullName()), "no answer from the pasted Group's window")
    need(read["lens"] == c["lens_name"].value(), "app lens %s, node %s" % (read["lens"], c["lens_name"].value()))
    return "%s renders (mean %.4g), keeps the copy's values, and opens its own window" % (c.name(), m)


state = {}
check("two Groups, two windows: each takes its own answer", two_nodes)
if nuke.GUI:
    check("an accepted answer is one undo step", undo_redo)
if nuke.GUI:
    check("a copied and pasted Group works on its own (the clipboard needs Nuke's window)", copy_paste)

nuke.scriptSave()
print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
