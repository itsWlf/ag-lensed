"""Headless checks of the Lensed panel against the app's quick panel: Nuke -ti panel_check.py <out dir>.

Checks a new node's first look, the knobs and the fourteen layer rows, that a new node takes its rows from the lens's sections, that a row's switch switches a section the rig has off, the Input view, and the manual source.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import os
import sys

import nuke

out = sys.argv[1].replace("\\", "/")
if not os.path.isdir(out):
    os.makedirs(out)
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%s %s%s" % ("PASS" if ok else "FAIL", name, (": %s" % detail) if detail else ""))


def mean(node, frame=1):
    """Mean of r + g + b over the frame, from CurveTool."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue([0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    v = sum(t["intensitydata"].valueAt(frame, i) for i in range(3))
    nuke.delete(t)
    return v


def plate(black=False):
    fmt = nuke.addFormat("1920 1080 1 lensed_panel_hd")
    base = nuke.nodes.Constant(color=0)
    base["format"].setValue(fmt)
    if black:
        return base
    disc = nuke.nodes.Radial()
    disc["area"].setValue([1300, 700, 1316, 716])
    disc["color"].setValue(200)
    disc["softness"].setValue(0)
    disc.setInput(0, base)
    return disc


nuke.scriptClear()
import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402

src = plate()
for n in nuke.allNodes():
    n.setSelected(False)
src.setSelected(True)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK of core/switches.js).
look = lnuke.FIRST_LOOK
fmt = src.format()
pos = group["manual_pos"].value()
check("a new node has Sources on with the manual source", group["sources_on"].value() and group["sources"].value() == "Manual", "%s, %s" % (group["sources_on"].value(), group["sources"].value()))
check("a new node's manual source sits at the first look's place, brightness, and size",
      abs(pos[0] - look["manualFrame"][0] * fmt.width()) < 1e-6 and abs(pos[1] - look["manualFrame"][1] * fmt.height()) < 1e-6
      and group["manual_brightness"].value() == lnuke.MANUAL_SOURCE["intensity"] and group["manual_size"].value() == look["manualSizePx"],
      "%s, %s, %s" % (list(pos), group["manual_brightness"].value(), group["manual_size"].value()))
check("a new node has Sensor response on with OLPF, mosaic, and highlights", group["sensorResponse_on"].value() and all(lensed_rig.value(group, p) is True for p in lnuke.ROW_SWITCHES["sensorResponse"]))
check("a new node has Fit to plate on, disabled without camera metadata", group["plate_fit"].value() and not group["plate_fit"].enabled())
check("a new node has depth of field off at medium quality", not lensed_rig.value(group, "depthOfField.enabled") and lensed_rig.value(group, "depthOfField.quality") == "medium")
check("a new node draws a flare with no clicks", mean(group) > mean(src) * 1.0001, "%.6g, plate %.6g" % (mean(group), mean(src)))
# The checks below render flare from the plate's sources with Sensor response off, as their expectations were made.
group["sources"].setValue("Plate")
lnuke.knob_changed(group, group["sources"])
group["sensorResponse_on"].setValue(False)
lnuke.knob_changed(group, group["sensorResponse_on"])
group["threshold"].setValue(2.5)

# The knobs of the quick panel.
check("the Lens dropdown and no earlier lens knobs", all(group.knob(k) is None for k in ("lens", "lens_prev", "lens_next")) and group.knob("lens_choice") is not None and group.knob("lens_info") is not None)
for knob in ("lens_info", "open_app", "look_on", "sources_on", "layers_on", "flicker_on", "exposure", "sources", "plate_squeeze", "threshold", "scene_camera", "manual_pos", "manual_brightness"):
    check("knob %s" % knob, group.knob(knob) is not None)
check("Sources is Plate, 3D, Manual, or Plate + 3D", list(group["sources"].values()) == ["Plate", "3D", "Manual", "Plate + 3D"], str(group["sources"].values()))
check("no Lights tab", all(group.knob(k) is None for k in ("lights_tab", "add_light", "light1_on")))
check("a Scene input, no Camera input", group.node("Scene") is not None and group.node("Camera") is None)
# Each Sources choice shows its own knobs.
shown = {}
for choice in ("Plate", "3D", "Manual"):
    group["sources"].setValue(choice)
    lnuke.knob_changed(group, group["sources"])
    shown[choice] = tuple(name for name in ("threshold", "scene_camera", "manual_pos") if group[name].visible())
check("each Sources choice shows its knobs", shown == {"Plate": ("threshold",), "3D": ("scene_camera",), "Manual": ("manual_pos",)}, str(shown))
group["sources"].setValue("Plate")
rows = [key for key, _, _ in lnuke.LAYER_ROWS]
check("fourteen layer rows in the quick panel's order", rows == ["plate", "lensBlur", "primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "dust", "noise", "grain"], " ".join(rows))
check("every row has its switch", all(group.knob(k + "_on") is not None for k in rows))
check("no presets or Designer", all(group.knob(k) is None for k in lnuke.OLD_KNOBS))
inner = lnuke._inner(group)
check("Switch sections on in the plugin", inner.knob("viewRows") is not None and bool(inner["viewRows"].value()))

# A new node takes its rows from the lens: the first look's lens, as the Double Gauss rig, has halation, lens blur, noise, grain, and edge scatter off and starburst, glare, and bloom on.
state = {k: bool(group[k + "_on"].value()) for k in rows}
check("a new node's rows are the lens's sections", not state["halation"] and not state["lensBlur"] and not state["noise"] and not state["edgeScatter"] and state["starburst"] and state["glare"] and state["bloom"], str(state))
# The Sensor tab's switches are disabled while the Sensor response row is off.
check("the Sensor tab's switches follow the Sensor response row", not any(group[n].enabled() for n in lnuke.ROW_MASTERED_KNOBS["sensorResponse"]))

base = mean(group)
group["halation_on"].setValue(True)
group["halation_gain"].setValue(50.0)
with_halation = mean(group)
check("a row's switch switches on a section the rig has off", with_halation > base * 1.0001, "%.6g to %.6g" % (base, with_halation))
group["halation_on"].setValue(False)
group["halation_gain"].setValue(1.0)

group["look_on"].setValue(False)
check("Look off is the plate", abs(mean(group) - mean(src)) < 1e-9, "%.6g, plate %.6g" % (mean(group), mean(src)))
group["look_on"].setValue(True)

# The Sources switch off draws no source: the ghosts layer is black.
group["output"].setValue("ghosts")
lit = mean(group)
group["sources_on"].setValue(False)
dark = mean(group)
group["sources_on"].setValue(True)
group["output"].setValue("Composite")
check("Sources off draws no ghosts", lit > 0 and dark == 0, "ghosts %.6g on, %.6g off" % (lit, dark))

# The Layers switch sets every row, and a row sets it to whether any row is on; on again restores the rows that were on.
before = {k for k in lnuke.LAYER_KEYS if group[k + "_on"].value()}
group["layers_on"].setValue(False)
lnuke.knob_changed(group, group["layers_on"])
group["layers_on"].setValue(True)
lnuke.knob_changed(group, group["layers_on"])
after = {k for k in lnuke.LAYER_KEYS if group[k + "_on"].value()}
check("Layers off then on restores the rows", before == after, "before %s after %s" % (sorted(before), sorted(after)))
group["layers_on"].setValue(False)
lnuke.knob_changed(group, group["layers_on"])
off = [k for k in lnuke.LAYER_KEYS if group[k + "_on"].value()]
group["ghosts_on"].setValue(True)
lnuke.knob_changed(group, group["ghosts_on"])
one = bool(group["layers_on"].value())
check("Layers off hides every row, and a row switched on sets it on", not off and one, "rows left on %s, switch after one row %s" % (off, one))
for key in lnuke.LAYER_KEYS:
    group[key + "_on"].setValue(key in before)

# The manual source on a black frame, where the plate gives no sources.
black = plate(black=True)
group.setInput(0, black)
dark = mean(group)
group["sources"].setValue("Manual")
group["manual_pos"].setValue([700, 400])
lit = mean(group)
check("the manual source makes a flare", lit > dark + 1e-4, "%.6g to %.6g" % (dark, lit))
# Flicker: with Organic on, the manual source's flare changes between frames; off, it holds still.
check("flicker knobs", all(group.knob(name) is not None for name, *_ in lnuke.FLICKER_KNOBS))
steady = (mean(group, 1), mean(group, 2))
group["flicker_on"].setValue(True)
group["flicker_organic"].setValue(0.8)
flickered = (mean(group, 1), mean(group, 2))
group["flicker_on"].setValue(False)
group["flicker_organic"].setValue(0.0)
check("flicker changes the flare between frames", abs(steady[0] - steady[1]) <= 1e-9 * steady[0] and abs(flickered[0] - flickered[1]) > 1e-4 * flickered[0], "steady %s, flickered %s" % (steady, flickered))
group["sources"].setValue("Plate")
check("back on Plate the black frame has no flare", abs(mean(group) - dark) < 1e-9, "%.6g, dark %.6g" % (mean(group), dark))
group.setInput(0, src)
# 3D with nothing on the Scene input has no sources, so no ghosts (bloom still comes from the plate's own bright pixels).
group["output"].setValue("ghosts")
plate_ghosts = mean(group)
group["sources"].setValue("3D")
check("3D with no scene draws no ghosts", mean(group) == 0.0 and plate_ghosts > 0.0, "%.6g, from the plate %.6g" % (mean(group), plate_ghosts))
group["sources"].setValue("Plate")
group["output"].setValue(0)

print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
