"""Headless checks that no value set on the Lensed node breaks its render, run with: Nuke.exe -ti limits_check.py <out dir>

Builds a Lensed Group on a black frame with one disc of value 200, with the barrel and the hood on, then sets every rig field of the tabs, every contamination field, and every knob the plugin takes (threshold, gains, tracking, flicker, the manual source) to a huge negative and a huge positive value in turn and renders after each: the node must render every time, keep the field within its valid range (lensed_rig.LIMITS), and render again after a value that failed in an earlier version is set back.
Expects NUKE_PATH to include plugins/nuke and OFX_PLUGIN_PATH (and NUKE_PATH) to include the folder holding lensed.ofx.bundle.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import os
import sys
import traceback

import nuke

out = sys.argv[1].replace("\\", "/")
results = []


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
import lensed_rig  # noqa: E402

if not os.path.isdir(out):
    os.makedirs(out)
nuke.scriptClear()
fmt = nuke.addFormat("640 360 1 lensed_limits")
black = nuke.nodes.Constant(color=0)
black["format"].setValue(fmt)
disc = nuke.nodes.Radial()
disc["area"].setValue([500, 200, 508, 208])
disc["color"].setValue(200)
disc["softness"].setValue(0)
disc.setInput(0, black)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
group.setInput(0, disc)
group["output"].setValue("Beauty")
group["barrel_on"].setValue(True)
group["hood_on"].setValue(True)


def render():
    """Renders frame 1 of the Group; raises with the node's error when it fails."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, group)
    t["ROI"].setValue([0, 0, 640, 360])
    t["operation"].setValue("Avg Intensities")
    try:
        nuke.execute(t, 1, 1)
        return sum(t["intensitydata"].valueAt(1, i) for i in range(3))
    finally:
        nuke.delete(t)


def within(path, v):
    lim = lensed_rig.LIMITS.get(path)
    if not lim or v is None or isinstance(v, bool):
        return True
    if isinstance(v, list):
        return all(within("%s.%d" % (path, i), x) for i, x in enumerate(v))
    lo, hi, _ = lim
    return (lo is None or v >= lo - 1e-12) and (hi is None or v <= hi + 1e-12)


# Fields whose valid range is the rig schema's and whose rendered values the lens limits, with a word of the render error: a focus distance the lens cannot reach fails the render, and the node renders again once the earlier value is set back.
LENS_DECIDES = {"sensor.focusDistanceMm": "focus"}


def extremes(names, kind_of, path_of):
    """Sets each knob to -1e9 and 1e9, renders after each, and checks the rig value stays in range; returns the failures."""
    failures = []
    for name in names:
        knob = group.knob(name)
        if knob is None:
            failures.append("%s: missing" % name)
            continue
        kind = kind_of(name)
        if kind in ("c", "l", "b"):
            continue
        before = knob.value()
        for v in (-1e9, 1e9):
            try:
                knob.setValue([v, v, v] if kind == "rgb" else (int(v) if kind == "i" else v))
                lnuke.knob_changed(group, knob)
                path = path_of(name)
                try:
                    render()
                except Exception as exc:
                    if path not in LENS_DECIDES or LENS_DECIDES[path] not in str(exc):
                        raise
                    knob.setValue(before)
                    lnuke.knob_changed(group, knob)
                    render()
                if path and not within(path, lensed_rig.value(group, path)):
                    failures.append("%s at %g: rig value %r out of range" % (name, v, lensed_rig.value(group, path)))
            except Exception as exc:
                failures.append("%s at %g: %s" % (name, v, str(exc)[:160]))
        try:
            knob.setValue(before)
            lnuke.knob_changed(group, knob)
        except Exception:
            pass
    lnuke.reset_to_lens(group)
    return failures


def tabs_fields():
    names = [lnuke.rig_knob(path) for _, _, path, _, _, _, _, _ in lnuke.RIG_FIELDS]
    kinds = {lnuke.rig_knob(path): kind for _, _, path, _, kind, _, _, _ in lnuke.RIG_FIELDS}
    paths = {lnuke.rig_knob(path): path for _, _, path, _, _, _, _, _ in lnuke.RIG_FIELDS}
    failures = extremes(names, kinds.get, paths.get)
    assert not failures, failures
    return "%d fields" % len(names)


def contamination_fields():
    names = list(lnuke._CONTAMINATION_KNOBS)
    failures = extremes(names, lambda n: lnuke._CONTAMINATION_KNOBS[n][1], lambda n: lnuke._CONTAMINATION_KNOBS[n][0])
    assert not failures, failures
    return "%d fields" % len(names)


def plugin_knobs():
    names = ["threshold", "source_gain", "exposure", "ghost_scale", "manual_brightness", "manual_size"]
    names += [key + "_gain" for key, _, has_gain in lnuke.LAYER_ROWS if has_gain]
    names += [name for name, _, _, kind, _, _ in lnuke.TRACK_KNOBS if kind != "b"]
    names += [name for name, _, _, kind, _, _ in lnuke.FLICKER_KNOBS if kind not in ("b", "l")]
    group["track"].setValue(True)
    group["manual_add"].setValue(True)
    kinds = {name: kind for name, _, _, kind, _, _ in tuple(lnuke.TRACK_KNOBS) + tuple(lnuke.FLICKER_KNOBS)}
    failures = extremes(names, lambda n: kinds.get(n, "f"), lambda n: None)
    group["track"].setValue(False)
    group["manual_add"].setValue(False)
    assert not failures, failures
    return "%d knobs" % len(names)


def set_back():
    """The case that stuck: an override out of range saved in a script, then a valid value set back."""
    base = render()
    lensed_rig.write_overrides(group, {"lens": {"barrel": {"wavinessRad": 0.7}}})
    lnuke.sync_rig_knobs(group)
    assert lensed_rig.overrides(group)["lens"]["barrel"]["wavinessRad"] == 0.5, lensed_rig.overrides(group)
    render()
    group["rig_lens_barrel_wavinessRad"].setValue(0.0)
    lnuke.knob_changed(group, group["rig_lens_barrel_wavinessRad"])
    lnuke.reset_to_lens(group)
    back = render()
    assert abs(back - base) <= 1e-5 * max(abs(base), 1e-12), "render %g after, %g before" % (back, base)
    return "a saved 0.7 is clamped to 0.5 and renders, and the node renders as before after it is reset"


check("every rig field of the tabs renders at any value and stays in its range", tabs_fields)
check("every contamination field renders at any value and stays in its range", contamination_fields)
check("every knob the plugin takes renders at any value", plugin_knobs)
check("an out of range override saved in a script is clamped, and setting it back renders", set_back)
print("%d of %d checks passed" % (sum(results), len(results)))
if not all(results):
    sys.exit(1)
