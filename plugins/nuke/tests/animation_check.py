"""Headless checks of the Lensed node's animation (lensed_nuke_build.link_frame_fields), run with: Nuke.exe -ti animation_check.py <out dir>

Builds a Lensed Group over a black frame with one bright disc as its plate source, then: keys Focus distance (mm) at frames 1 and 2, renders both frames, and checks that the pictures differ and that the plugin's log shows each frame's focus; keys the f-number at frames 3 and 4 and checks the same; and checks that a static rig field takes no keys.
Expects NUKE_PATH to include plugins/nuke, OFX_PLUGIN_PATH (and NUKE_PATH) to include the folder holding lensed.ofx.bundle, and LENSED_OFX_LOG to name a log file the plugin appends to.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import os
import re
import sys
import traceback

import nuke

out = sys.argv[1].replace("\\", "/")
results = []

# The focus distances and f-numbers keyed, by frame.
FOCUS_KEYS = {1: 600.0, 2: 20000.0}
FNUMBER_KEYS = {3: 1.4, 4: 16.0}


def check(name, fn):
    try:
        detail = fn()
        results.append(True)
        print("PASS %s%s" % (name, (": %s" % detail) if detail else ""))
    except Exception as exc:
        results.append(False)
        print("FAIL %s: %s" % (name, exc))
        traceback.print_exc()


import lensed_nuke as lnuke  # noqa: E402

if not os.path.isdir(out):
    os.makedirs(out)
log_path = os.environ.get("LENSED_OFX_LOG", "")
nuke.scriptClear()
fmt = nuke.addFormat("640 360 1 lensed_animation_check")
nuke.root()["format"].setValue(fmt)
nuke.root()["first_frame"].setValue(1)
nuke.root()["last_frame"].setValue(4)
black = nuke.nodes.Constant(color=0)
black["format"].setValue(fmt)
disc = nuke.nodes.Radial()
disc["area"].setValue([420, 220, 432, 232])
disc["color"].setValue(200)
disc["softness"].setValue(0)
disc.setInput(0, black)
group = lnuke.create()
group.setInput(0, disc)
group["sources"].setValue("Plate")
lnuke.knob_changed(group, group["sources"])
group["sources_on"].setValue(True)
group["output"].setValue("Beauty")


def key(name, frames):
    """Keys a knob of the Group at each frame of {frame: value}, as the panel does, with the Group's knobChanged after each key."""
    knob = group[name]
    # setValueAt makes no key on a knob that is not animated, so the knob is animated first, as the panel's Set key does.
    knob.setAnimated()
    for frame, value in sorted(frames.items()):
        nuke.frame(frame)
        knob.setValueAt(value, frame)
        lnuke.knob_changed(group, knob)


def render(frame):
    """Renders the Group's output at a frame to an EXR in the out dir and returns its path."""
    path = "%s/animation.%04d.exr" % (out, frame)
    w = nuke.nodes.Write(file=path, file_type="exr")
    w.setInput(0, group)
    w["channels"].setValue("rgb")
    w["datatype"].setValue("32 bit float")
    if "raw" in w.knobs():
        w["raw"].setValue(True)
    nuke.execute(w, frame, frame)
    nuke.delete(w)
    return path


def difference(a, b):
    """Mean of r + g + b of the absolute difference of two EXR files, from CurveTool's Avg Intensities."""
    ra, rb = nuke.nodes.Read(file=a), nuke.nodes.Read(file=b)
    for r in (ra, rb):
        r["raw"].setValue(True)
    merge = nuke.nodes.Merge2(operation="difference")
    merge.setInput(0, ra)
    merge.setInput(1, rb)
    stats = nuke.nodes.CurveTool()
    stats["operation"].setValue("Avg Intensities")
    stats["ROI"].setValue([0, 0, 640, 360])
    stats.setInput(0, merge)
    nuke.execute(stats, 1, 1)
    value = sum(stats["intensitydata"].valueAt(1, i) for i in range(3))
    for node in (stats, merge, ra, rb):
        nuke.delete(node)
    return value


def log_lines():
    with open(log_path, encoding="utf-8", errors="replace") as fh:
        return fh.read().splitlines()


def log_has(pattern):
    return [line for line in log_lines() if re.search(pattern, line)]


def setup():
    assert log_path, "LENSED_OFX_LOG is not set"
    with open(log_path, "w"):
        pass
    inner = lnuke._inner(group)
    assert inner["focusDistance"].hasExpression(), "the plugin's Focus (mm) has no expression"
    assert int(inner["focusFrom"].getValue()) == lnuke.FOCUS_FROM_RIG, "Focus from is not Rig on a new node"
    return "log %s" % log_path


def focus_keys():
    key(lnuke.FOCUS_KNOB, FOCUS_KEYS)
    inner = lnuke._inner(group)
    assert int(inner["focusFrom"].getValue()) == lnuke.FOCUS_FROM_DISTANCE, "Focus from is not Distance with the focus keyed"
    a, b = render(1), render(2)
    diff = difference(a, b)
    assert diff > 1e-6, "frames 1 and 2 render the same picture (difference %g)" % diff
    found = []
    for frame, focus in sorted(FOCUS_KEYS.items()):
        lines = log_has(r"^focus frame %d: from Distance, .* focus %g mm$" % (frame, focus))
        assert lines, "the log shows no focus of %g mm at frame %d" % (focus, frame)
        found.append(lines[-1])
    return "difference %g; %s" % (diff, " | ".join(found))


def fnumber_keys():
    key("rig_iris_fNumber", FNUMBER_KEYS)
    inner = lnuke._inner(group)
    assert inner["frameFNumber"].hasExpression(), "the plugin's frameFNumber has no expression"
    a, b = render(3), render(4)
    diff = difference(a, b)
    assert diff > 1e-6, "frames 3 and 4 render the same picture (difference %g)" % diff
    found = []
    for frame, n in sorted(FNUMBER_KEYS.items()):
        lines = log_has(r"^animated frame %d: f-number %g," % (frame, n))
        assert lines, "the log shows no f-number of %g at frame %d" % (n, frame)
        found.append(lines[-1])
    return "difference %g; %s" % (diff, " | ".join(found))


def static_knob():
    knob = group["rig_sensor_width"]
    assert knob.getFlag(nuke.NO_ANIMATION), "Sensor width (mm) takes keys"
    assert not group[lnuke.FOCUS_KNOB].getFlag(nuke.NO_ANIMATION), "Focus distance (mm) takes no keys"
    return "Sensor width (mm) takes no keys; Focus distance (mm) does"


check("setup", setup)
check("keyed focus distance renders at each frame", focus_keys)
check("keyed f-number renders at each frame", fnumber_keys)
check("a static rig field takes no keys", static_knob)
nuke.scriptSaveAs(os.path.join(out, "animation_check.nk").replace("\\", "/"), 1)
print("%d of %d checks passed" % (sum(results), len(results)))
sys.exit(0 if all(results) else 1)
