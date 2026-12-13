"""Round trips between the Lensed Group and the app window, with every setting changed on both sides: Nuke -ti roundtrip_check.py <out dir>.

Opens the app from the Group as the Open in Lensed button does (the release app, app/src-tauri/target/release/lensed.exe, or LENSED_APP), with LENSED_REMOTE_DEBUG set so app_driver.mjs (beside this file) can read and change the app.
Node to app: every knob the link carries, every rig field of the tabs, and every Contamination field is set to an unusual value, and the app's rig must hold each one as the node sent it.
App to node: every setting of the quick panel and a sample of rig fields and other link settings are changed in the app and Accept is pressed, and the Group must show each one.
Cancel, and closing the window without an answer, must leave the Group as it was.
Also checks, on the node alone: luminance sources from the plate as the threshold passes each one, and several manual sources (the manual source and light rows) adding up.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import math
import os
import subprocess
import sys
import tempfile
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
        sys.stdout.flush()
        return detail
    except Exception as exc:
        results.append(False)
        print("FAIL %s: %s" % (name, exc))
        traceback.print_exc()
        sys.stdout.flush()
        return None


def need(cond, text):
    if not cond:
        raise RuntimeError(text)


def close(a, b, tol):
    return abs(float(a) - float(b)) <= tol


def spin(ms):
    loop = QtCore.QEventLoop()
    QtCore.QTimer.singleShot(int(ms), loop.quit)
    loop.exec()


def mean(node, frame=1):
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue([0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    v = sum(t["intensitydata"].valueAt(frame, i) for i in range(3))
    nuke.delete(t)
    return v


def debug_port(pid, timeout=60):
    """The WebView2 debugging port of the app process pid, from its browser process's command line."""
    deadline = time.time() + timeout
    script = ("Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
              "Where-Object { $_.ParentProcessId -eq %d -and $_.CommandLine -match 'remote-debugging-port=(\\d+)' } | "
              "ForEach-Object { $matches[1] }") % pid
    while time.time() < deadline:
        spin(1000)
        try:
            text = subprocess.check_output(["powershell", "-NoProfile", "-Command", script], text=True, timeout=30).strip()
        except Exception:
            text = ""
        if text:
            return int(text.split()[0])
    raise RuntimeError("no debugging port for app process %d" % pid)


def driver(port, mode):
    """Runs app_driver.mjs while Nuke's event loop keeps turning."""
    # The output goes to files, since a pipe that is read only after the driver exits fills and stops the driver.
    with tempfile.TemporaryFile("w+") as out, tempfile.TemporaryFile("w+") as err:
        proc = subprocess.Popen([NODE_EXE, os.path.join(HERE, "app_driver.mjs"), str(port), mode], stdout=out, stderr=err, text=True)
        while proc.poll() is None:
            spin(200)
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read(), err.read()
    need(proc.returncode == 0, "app_driver %s failed: %s" % (mode, stderr[-600:]))
    last = (stdout.strip().splitlines() or [""])[-1]
    try:
        return json.loads(last)
    except ValueError:
        raise RuntimeError("app_driver %s printed %r; stderr %s" % (mode, stdout[-300:], stderr[-300:]))


def wait_answer(name, timeout=90):
    deadline = time.time() + timeout
    while time.time() < deadline and name in llink._WATCHERS:
        spin(300)
    return name not in llink._WATCHERS


def snapshot(group):
    names = ["exposure", "threshold", "track", "sources", "ghost_scale", "colorspace", "manual_brightness", "manual_size", "rig", "rig_file", "lens_name"]
    names += [k + "_on" for k, _, _ in lnuke.LAYER_ROWS] + [k + "_gain" for k, _, s in lnuke.LAYER_ROWS if s]
    snap = {n: group[n].value() for n in names}
    snap["manual_pos"] = list(group["manual_pos"].value())
    # Every rig field, Contamination field, and other knob of the link too.
    snap.update(knob_values())
    snap.update(("link " + k, v) for k, v in link_paths().items())
    return snap


nuke.scriptClear()
nuke.scriptSaveAs(out + "/roundtrip.nk", overwrite=1)
import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402
import lensed_link as llink  # noqa: E402

fmt = nuke.addFormat("1920 1080 1 lensed_roundtrip_hd")
black = nuke.nodes.Constant(color=0)
black["format"].setValue(fmt)
plate = black
# Three luminance sources of different brightness, and one below every threshold used here.
DISCS = [((1400, 760), 400.0), ((420, 300), 150.0), ((1500, 260), 60.0), ((900, 540), 2.0)]
for (x, y), value in DISCS:
    disc = nuke.nodes.Radial()
    disc["area"].setValue([x - 8, y - 8, x + 8, y + 8])
    disc["color"].setValue(value)
    disc["softness"].setValue(0)
    merge = nuke.nodes.Merge2(operation="plus")
    merge.setInput(0, plate)
    merge.setInput(1, disc)
    disc.setInput(0, black)
    plate = merge
for n in nuke.allNodes():
    n.setSelected(False)
plate.setSelected(True)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
name = group.fullName()

# ---- On the node alone: luminance sources and several manual sources ----


def luminance():
    group["output"].setValue(list(group["output"].values()).index("ghosts"))
    group["sources"].setValue("Plate")
    try:
        levels = []
        for thr in (1000.0, 200.0, 100.0, 3.3):
            group["threshold"].setValue(thr)
            levels.append(mean(group))
    finally:
        group["output"].setValue(0)
    need(levels[0] == 0 and levels[0] < levels[1] < levels[2] < levels[3], "ghosts at thresholds 1000, 200, 100, 3.3: %s" % levels)
    return "ghost layer as the threshold passes each source: " + ", ".join("%.3g" % v for v in levels)


check("luminance: each plate source joins as the threshold passes it", luminance)


def manual_source():
    group["output"].setValue(list(group["output"].values()).index("Beauty"))
    try:
        group["sources"].setValue("Manual")
        group["manual_pos"].setValue([300, 800])
        group["manual_brightness"].setValue(5000.0)
        group["manual_size"].setValue(3.0)
        levels = [mean(group)]
        group["manual_brightness"].setValue(20000.0)
        levels.append(mean(group))
        group["manual_pos"].setValue([1500, 300])
        levels.append(mean(group))
    finally:
        group["output"].setValue(0)
        group["sources"].setValue("Plate")
    need(0 < levels[0] < levels[1], "Beauty at brightness 5000 and 20000: %s" % levels[:2])
    need(abs(levels[2] - levels[1]) > 1e-6 * levels[1], "Beauty did not change when the source moved")
    return "Beauty with the manual source at 5000, 20000, and moved: " + ", ".join("%.3g" % v for v in levels)


check("the manual source alone, ignoring the plate's sources", manual_source)

# ---- Node to app ----
library = [e for e in lnuke.library() if e["rel"] != lnuke.DEFAULT_RIG]
lnuke.set_rig(group, library[5]["rel"])
NODE = {"threshold": 3.3, "exposure": 1.25, "ghost_scale": 0.5, "track": True, "sources": "Plate", "colorspace": 1}
for k, v in NODE.items():
    group[k].setValue(v)
ROWS = {"plate": (True, 0.8), "lensBlur": (False, None), "primary": (True, 1.5), "ghosts": (True, 700.0), "starburst": (True, 6.0), "glare": (True, 2.5),
        "bloom": (True, 3.0), "halation": (True, 4.0), "dust": (False, 1.7)}
for key, (on, gain) in ROWS.items():
    group[key + "_on"].setValue(on)
    if gain is not None:
        group[key + "_gain"].setValue(gain)
group["manual_pos"].setValue([640, 360])
group["manual_brightness"].setValue(7000.0)
group["manual_size"].setValue(5.0)
state = {}


# ---- Every rig field and every other setting the link carries ----

# Rig fields set to a chosen value in place of the generic pick of fields_set (unusual_value), in the knob's unit: values that keep the plate's three sources, a reachable focus, a valid iris geometry, and drop radii in order.
CHOSEN = {
    "iris.fNumber": 5.6, "sources.maxEmitters": 100, "sources.minPixels": 3, "sensor.focusDistanceMm": 3000.0,
    "iris.mechanism.pivotRadius": 2.4, "iris.mechanism.armLength": 1.6, "iris.mechanism.edgeRadius": 2.1,
    "sensor.width": 30.0, "sensor.height": 20.0, "sensor.activeArea.widthMm": 22.0, "lens.hood.openingRadiusMm": 35.0,
    "sensor.highlights.shoulderStart": 3.0, "sensor.highlights.shoulderWhite": 20.0, "ghosts.gridSize": 96, "ghosts.culledGridSize": 16,
    "render.wavelengths": 7, "edgeScatter.maxSamples": 2048, "edgeScatter.pupilSamples": 48, "lensBlur.pupilSamples": 32, "lensBlur.fieldSamples": [5, 4],
    "contamination.inner.surface": 2,
}
for _side in ("front", "rear", "pane"):
    CHOSEN["contamination.%s.drops.radiusMinMm" % _side] = 0.4
    CHOSEN["contamination.%s.drops.radiusMaxMm" % _side] = 1.6
# Fields fields_set leaves as the lens has them: the depth of field switch, since the plate has no depth, and the active area height, so an automatic field makes the trip too.
KEEP = ("depthOfField.enabled", "sensor.activeArea.heightMm")


def _choices(spec):
    return lnuke._rig_data()[spec] if isinstance(spec, str) else spec


def _choice_value(c):
    return c["value"] if isinstance(c, dict) else c


def _choice_label(c):
    return c["label"] if isinstance(c, dict) else str(c)


def unusual_value(i, path, kind, spec, current):
    """A valid value for a field other than `current`, in the knob's unit: the next choice, the other boolean, or a number inside the slider and the field's limits."""
    if path in CHOSEN:
        return CHOSEN[path]
    if kind == "b":
        return not current
    if kind == "c":
        labels = [_choice_label(c) for c in _choices(spec)]
        return labels[(labels.index(current) + 1) % len(labels)] if current in labels else labels[0]
    if kind == "rgb":
        return [0.7, 0.45, 0.3] if path.endswith("tint") else [0.2, 0.15, 0.25]
    lo, hi = float(spec[0]), float(spec[1])
    for step in range(5):
        frac = 0.23 + 0.5 * (((i + step) * 0.618034) % 1.0)
        v = lo * (hi / lo) ** frac if lo > 0 and hi / lo > 1e2 else lo + frac * (hi - lo)
        v = float("%.5g" % v)
        if kind == "i":
            v = int(round(v))
        if abs(float(v) - float(current)) > 1e-9 * max(1.0, abs(float(current))):
            return v
    return v


def rig_knob_value(path, kind, spec, factor, name=None):
    """A field's knob value in the rig's unit and form: a choice's value, a boolean, a number over its factor, a list, or for a field of kind a its number or None and "auto" while automatic."""
    knob = group[name or lnuke.rig_knob(path)]
    if kind == "a":
        if group[lnuke.rig_knob(path) + "_auto"].value():
            return "auto"
        return float(knob.value())
    if kind == "b":
        return bool(knob.value())
    if kind == "c":
        return next(_choice_value(c) for c in _choices(spec) if _choice_label(c) == knob.value())
    if kind in ("rgb",):
        return [float(x) for x in knob.value()]
    if kind == "i2":
        return [int(round(x)) for x in knob.value()]
    if kind == "i":
        return int(knob.value())
    return float(knob.value()) / factor


def rig_at(doc, path):
    """A rig value at a path, or the schema default (lensed_rig_data.json) where the rig leaves it out."""
    v = lnuke._rig_value(doc, path)
    return lensed_rig._default(path) if v is None else v


def same(a, b, auto=False):
    """Two rig values alike: numbers to a millionth, lists element by element, and with auto, None and "auto" alike."""
    if auto and a in (None, "auto") and b in (None, "auto"):
        return True
    if isinstance(a, bool) or isinstance(b, bool):
        return a == b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(float(a) - float(b)) <= 1e-6 * max(1.0, abs(float(a)), abs(float(b)))
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)):
        return len(a) == len(b) and all(same(x, y) for x, y in zip(a, b))
    return a == b


def field_table():
    """Every field of the tabs and of the Contamination section: (rig path, kind, spec, factor, knob name)."""
    out = [(path, kind, spec, factor, lnuke.rig_knob(path)) for _, _, path, _, kind, spec, _, factor in lnuke.RIG_FIELDS]
    out += [(path, {"d": "f"}.get(kind, kind), slider, 1.0, lnuke.contamination_knob(path)) for path, _, kind, slider in lnuke.CONTAMINATION_FIELDS]
    return out


# The knobs the link carries that are not rig fields of the tabs, set to unusual values before the app opens: the source gain, flare tint, scene unit, lens fit, every flicker and tracking knob, and the Hood and Sensor response rows.
LINK_KNOBS = {"source_gain": 2.0, "flare_tint_on": True, "flare_tint": [0.9, 0.7, 0.5], "scene_unit": "Inches", "lens_fit": "Physical", "hood_on": True, "sensorResponse_on": True}


def link_paths():
    """The rig paths the link carries from knobs that are not rig fields of the tabs, with the knob value each should hold: {path: value}."""
    out = {
        "sources.gain": float(group["source_gain"].value()),
        "sources.threshold": float(group["threshold"].value()),
        "render.exposure": float(group["exposure"].value()),
        "render.flareTint.enabled": bool(group["flare_tint_on"].value()),
        "render.flareTint.color": [float(x) for x in group["flare_tint"].value()],
        "camera.sceneUnitToMm": lnuke.SCENE_UNITS[int(group["scene_unit"].getValue())][1],
        "camera.fit": lnuke.LENS_FITS[int(group["lens_fit"].getValue())][1],
        "lens.hood.enabled": bool(group["hood_on"].value()),
        "sources.track.enabled": bool(group["track"].value()),
    }
    for name, _, field, kind, _, _ in lnuke.TRACK_KNOBS:
        v = group[name].value()
        out["sources.track." + field] = bool(v) if kind == "b" else int(v) if kind == "i" else float(v)
    for name, _, field, kind, _, _ in lnuke.FLICKER_KNOBS:
        v = group[name].value()
        out["flicker." + field] = bool(v) if kind == "b" else int(str(v).split()[0]) if kind == "l" else int(v) if kind == "i" else float(v)
    return out


def fields_set():
    """Sets every rig field knob, every Contamination knob, and the other knobs of the link to an unusual valid value."""
    zoomable = group[lnuke.rig_knob(lnuke.ZOOM_PATH)].enabled()
    count = 0
    for i, (path, kind, spec, factor, name) in enumerate(field_table()):
        if path in KEEP or (path == lnuke.ZOOM_PATH and not zoomable):
            continue
        knob = group[name]
        current = knob.value()
        if kind == "a":
            current = float(current)
        v = unusual_value(i, path, kind, spec, current)
        knob.setValue(v)
        lnuke.knob_changed(group, knob)
        count += 1
    for name, v in LINK_KNOBS.items():
        group[name].setValue(v)
        lnuke.knob_changed(group, group[name])
    for i, (name, _, _, kind, _, slider) in enumerate(tuple(lnuke.TRACK_KNOBS) + tuple(lnuke.FLICKER_KNOBS)):
        knob = group[name]
        if kind == "b":
            knob.setValue(not knob.value())
        elif kind == "l":
            knob.setValue("50 Hz" if knob.value() != "50 Hz" else "60 Hz")
        else:
            lo, hi = slider if slider else (0, 1000)
            v = lo + (0.3 + 0.4 * ((i * 0.618034) % 1.0)) * (hi - lo)
            knob.setValue(int(round(v)) if kind == "i" else float("%.5g" % v))
    # The knobs show the rig the node sends.
    sent = llink.build_scene(group, None)["rig"]
    state["sent"] = sent
    problems = []
    for path, kind, spec, factor, name in field_table():
        if path == lnuke.ZOOM_PATH and not zoomable:
            continue
        shown = rig_knob_value(path, kind, spec, factor, name)
        if not same(shown, rig_at(sent, path), auto=(kind == "a")):
            problems.append("%s knob %r, link %r" % (path, shown, rig_at(sent, path)))
    for path, v in link_paths().items():
        if not same(v, rig_at(sent, path)):
            problems.append("%s knob %r, link %r" % (path, v, rig_at(sent, path)))
    need(not problems, "; ".join(problems[:12]))
    return "%d fields and %d other knobs set, each shown in the link's rig" % (count, len(link_paths()))


def fields_node_to_app():
    """Every field and every other setting of the link shows in the app's rig as the node sent it."""
    app_rig = state["read"]["rig"]
    sent = state["sent"]
    problems = []
    checked = 0
    # With the iris mechanism on, the app's document holds the rotation and roundness the blades give (docs/schema/iris.md), which the node's knobs do not edit.
    derived = ("iris.rotation", "iris.roundness") if rig_at(sent, "iris.mechanism.enabled") else ()
    for path, kind, _, _, _ in field_table():
        if (path == lnuke.ZOOM_PATH and not group[lnuke.rig_knob(path)].enabled()) or path in derived:
            continue
        checked += 1
        if not same(rig_at(app_rig, path), rig_at(sent, path), auto=(kind == "a")):
            problems.append("%s app %r, node %r" % (path, rig_at(app_rig, path), rig_at(sent, path)))
    for path in link_paths():
        checked += 1
        if not same(rig_at(app_rig, path), rig_at(sent, path)):
            problems.append("%s app %r, node %r" % (path, rig_at(app_rig, path), rig_at(sent, path)))
    need(not problems, "; ".join(problems[:12]))
    return "%d rig paths alike in the app and on the node" % checked


# The rig fields the app changes before Accept, in the rig's unit (app_driver.mjs edit:<file>), and the other settings of the link among them; None leaves the field out, so it is automatic.
APP_PATCH = {
    "iris.blades": 11, "ghosts.culledGridSize": 24, "edgeScatter.neighbors": 9, "lens.barrel.gain": 0.7, "sensor.irCut.edgeNm": 640.0,
    "sensor.activeArea.heightMm": 18.0, "sensor.activeArea.widthMm": None, "lens.hood.openingRadiusMm": "auto", "sensor.z": "auto",
    "lensBlur.fieldSamples": [7, 6], "render.patternScale": 0.125, "sensor.dust.display": "map", "render.primarySource": "emitters",
    "contamination.front.smudge.index": 1.62, "contamination.minValue": 2.5e-5, "contamination.rear.drops.seed": 77,
    "iris.mechanism.rotation": 0.2, "sensor.width": 28.0, "sources.usd.includeDome": True,
    "sources.gain": 2.5, "render.flareTint.enabled": True, "render.flareTint.color": [1.0, 0.8, 0.6], "camera.sceneUnitToMm": 304.8, "camera.fit": "camera",
    "flicker.organic.amount": 0.35, "flicker.mains.lineHz": 60, "sources.track.damping": 0.45, "sources.track.maxCarryFrames": 33,
}


def patch_on_node():
    """The node shows every field of APP_PATCH as the app set it."""
    kinds = dict((path, (kind, spec, factor, name)) for path, kind, spec, factor, name in field_table())
    others = link_paths()
    problems = []
    for path, want in APP_PATCH.items():
        if path in kinds:
            kind, spec, factor, name = kinds[path]
            got = rig_knob_value(path, kind, spec, factor, name)
            if not same(got, want, auto=(kind == "a")):
                problems.append("%s node %r, app %r" % (path, got, want))
        elif not same(others[path], want):
            problems.append("%s node %r, app %r" % (path, others[path], want))
    need(not problems, "; ".join(problems))
    return "%d settings changed in the app show on the node" % len(APP_PATCH)


def knob_values():
    """Every rig field knob, auto knob, and Contamination knob value, for snapshot."""
    out = {}
    for _, kind, _, _, name in field_table():
        knob = group[name]
        out[name] = list(knob.value()) if kind in ("rgb", "i2") else knob.value()
        if kind == "a":
            out[name + "_auto"] = group[name + "_auto"].value()
    return out


APP_PATCH_FILE = out + "/app_patch.json"
with open(APP_PATCH_FILE, "w") as _fh:
    json.dump(APP_PATCH, _fh)


def open_app():
    # The button on the panel, as an artist presses it.
    group["open_app"].execute()
    w = llink._WATCHERS.get(name)
    need(w is not None and w["proc"] is not None, "the app was not started")
    state["proc"] = w["proc"]
    state["port"] = debug_port(w["proc"].pid)
    return "app process %d, debugging port %d" % (w["proc"].pid, state["port"])


def node_to_app():
    a = driver(state["port"], "read")
    state["read"] = a
    problems = []
    if a["lens"] != group["lens_name"].value():
        problems.append("lens %r, node %r" % (a["lens"], group["lens_name"].value()))
    for key, want in (("exposure", 1.25), ("threshold", 3.3), ("ghostScale", 0.5)):
        if not close(a[key], want, 1e-9):
            problems.append("%s %s" % (key, a[key]))
    if a["track"] is not True or a["plate"] is not True:
        problems.append("track %s plate %s" % (a["track"], a["plate"]))
    # Sources on Plate: the three plate sources above the threshold, not the manual source.
    if a["emitters"] != 3:
        problems.append("emitters %s, want the 3 from the plate" % a["emitters"])
    plate_in = ((a.get("inputs") or {}).get("plate") or {})
    if plate_in.get("colorspace") != "acescg":
        problems.append("plate not read as ACEScg: %s" % plate_in)
    mp = a["manualPx"]
    if not (mp and not mp["on"] and close(mp["x"], 640, 0.75) and close(mp["y"], 360, 0.75) and close(mp["sizePx"], 5, 0.05) and close(mp["brightness"], 7000, 1e-6)):
        problems.append("manual source %s" % mp)
    for key, (on, gain) in ROWS.items():
        row = a["rows"].get(key)
        if row is None or row["visible"] != on:
            problems.append("row %s visible %s" % (key, row and row["visible"]))
        elif gain is not None and not close(row["gain"], math.log(gain, 2), 1e-4):
            problems.append("row %s gain %s stops, want %.4f" % (key, row["gain"], math.log(gain, 2)))
    # The app's section switches follow the node's rows, as the plugin folds them into the rig it renders.
    for key, _, _ in lnuke.LAYER_ROWS + lnuke.SECTION_ROWS:
        if key not in lnuke.ROW_SWITCHES:
            continue
        if lnuke.row_on(a["rig"], key) != bool(group[key + "_on"].value()):
            problems.append("section %s %s in the app, row %s on the node" % (key, lnuke.row_on(a["rig"], key), group[key + "_on"].value()))
    need(not problems, "; ".join(problems))
    return "lens, exposure, threshold, tracking, ghost resolution, plate switch, ACEScg plate, 4 sources, manual source at (%.2f, %.2f), %d rows" % (mp["x"], mp["y"], len(ROWS))


def app_to_node():
    a = driver(state["port"], "edit:" + APP_PATCH_FILE)
    state["edited"] = a
    driver(state["port"], "accept")
    need(wait_answer(name), "the Group did not take the answer")
    spin(500)
    problems = []
    if group["lens_name"].value() != a["lens"]:
        problems.append("lens %r, app %r" % (group["lens_name"].value(), a["lens"]))
    if not group["rig_file"].value() or not os.path.isfile(group["rig_file"].value()):
        problems.append("rig file %r" % group["rig_file"].value())
    for knob, key in (("exposure", "exposure"), ("threshold", "threshold"), ("ghost_scale", "ghostScale")):
        if not close(group[knob].value(), a[key], 1e-9):
            problems.append("%s %s, app %s" % (knob, group[knob].value(), a[key]))
    if bool(group["track"].value()) != a["track"]:
        problems.append("track %s, app %s" % (group["track"].value(), a["track"]))
    if group["sources"].value() != "Plate":
        problems.append("sources %s after the app, sent Plate" % group["sources"].value())
    mp = a["manualPx"]
    pos = group["manual_pos"].value()
    if not (close(pos[0], mp["x"], 1e-3) and close(pos[1], mp["y"], 1e-3)
            and close(group["manual_size"].value(), mp["sizePx"], 1e-6) and close(group["manual_brightness"].value(), mp["brightness"], 1e-6)):
        problems.append("manual source at %s, app %s" % (list(pos), mp))
    for key, _, has_gain in lnuke.LAYER_ROWS:
        row = a["rows"].get(key)
        if row is None:
            continue
        # A row with a rig section takes its switch from the app's rig; the plate row takes the app's row.
        want = lnuke.row_on(a["rig"], key) if key in lnuke.ROW_SWITCHES else row["visible"]
        if bool(group[key + "_on"].value()) != want:
            problems.append("%s_on %s, app %s" % (key, group[key + "_on"].value(), want))
        # Gains from the app are kept to six significant digits.
        if has_gain and not close(group[key + "_gain"].value(), 2.0 ** row["gain"], 1e-5 * max(1.0, 2.0 ** row["gain"])):
            problems.append("%s_gain %s, app %s" % (key, group[key + "_gain"].value(), 2.0 ** row["gain"]))
    try:
        patch_on_node()
    except RuntimeError as exc:
        problems.append(str(exc))
    need(not problems, "; ".join(problems))
    state["after"] = snapshot(group)
    return "lens %s, exposure %g, threshold %g, tracking %s, ghost resolution %g, sources kept, manual source at (%.1f, %.1f), every row, %d rig fields and link settings" % (
        a["lens"], a["exposure"], a["threshold"], a["track"], a["ghostScale"], mp["x"], mp["y"], len(APP_PATCH))


def renders_after():
    m = mean(group)
    need(m > 0, "empty render")
    return "mean %.4g" % m


def cancel_keeps():
    before = snapshot(group)
    llink.open_in_app(group)
    port = debug_port(llink._WATCHERS[name]["proc"].pid)
    driver(port, "edit")
    driver(port, "cancel")
    need(wait_answer(name), "the watch did not end after Cancel")
    after = snapshot(group)
    changed = [k for k in before if before[k] != after[k]]
    need(not changed, "changed after Cancel: %s" % changed)
    return "every knob unchanged"


def closed_keeps():
    before = snapshot(group)
    llink.open_in_app(group)
    proc = llink._WATCHERS[name]["proc"]
    debug_port(proc.pid)
    proc.terminate()
    need(wait_answer(name, 30), "the watch did not end when the window closed")
    after = snapshot(group)
    changed = [k for k in before if before[k] != after[k]]
    need(not changed, "changed after closing: %s" % changed)
    return "watch ended, every knob unchanged"


def second_open_refused():
    llink.open_in_app(group)
    proc = llink._WATCHERS[name]["proc"]
    debug_port(proc.pid)
    messages = []
    real = nuke.message
    nuke.message = messages.append
    try:
        llink.open_in_app(group)
    finally:
        nuke.message = real
    others = [p for p in [llink._WATCHERS.get(name, {}).get("proc")] if p is not None and p is not proc]
    proc.terminate()
    wait_answer(name, 30)
    need(messages and not others, "second open: messages %s" % messages)
    return messages[0]


check("every rig field, Contamination field, and other knob of the link set on the node shows in the link's rig", fields_set)
check("the app opens from the Group", open_app)
if "port" in state:
    check("node to app: every setting the link carries shows in the app", node_to_app)
    check("node to app: every rig field, Contamination field, and other setting of the link shows in the app's rig", fields_node_to_app)
    check("app to node: every setting changed in the app and accepted shows on the Group", app_to_node)
    check("the Group renders with the answer", renders_after)
check("Cancel leaves the Group as it was", cancel_keeps)
check("closing the window without an answer leaves the Group as it was", closed_keeps)
check("a second Open while the window is open is refused", second_open_refused)

nuke.scriptSave()
print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
