"""Headless checks of the Lensed node's tabs (lensed_nuke.py), run with: Nuke.exe -ti tabs_check.py <out dir>

Builds a Lensed Group on a black frame with one disc of value 200, then: the tabs come in order with the main controls on the first; every rig field of RIG_FIELDS has its knob on its tab and shows the rig the Group renders with; a field changed on the node is a rig override that reaches the render; the barrel preset sets the barrel's fields; a field set through lensed_rig shows on the node and Reset to lens clears it; a barrel edit sets the lens's own wall list aside; and a Group whose panel was built before the tabs, or before the Exact blur knob, is rebuilt with them, keeps its values, shows its quality's rung, and has this version's focus slider.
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
fmt = nuke.addFormat("1920 1080 1 lensed_tabs_hd")
black = nuke.nodes.Constant(color=0)
black["format"].setValue(fmt)
disc = nuke.nodes.Radial()
disc["area"].setValue([1500, 600, 1516, 616])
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


def total(frame=1):
    """Mean of r + g + b of the Group's output over the frame, from CurveTool."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, group)
    t["ROI"].setValue([0, 0, 1920, 1080])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    v = sum(t["intensitydata"].valueAt(frame, i) for i in range(3))
    nuke.delete(t)
    return v


def tabs():
    """The Group's tabs in order, and the knobs on each."""
    order = []
    knobs = {}
    current = None
    for knob in group.allKnobs():
        if knob.Class() == "Tab_Knob" and knob.name() in ("lensed_tab",) + tuple("tab_" + t for t in ("sources", "barrel", "flare", "dof", "contamination", "sensor", "flicker")):
            current = knob.label()
            order.append(current)
            knobs[current] = []
        elif current is not None:
            knobs[current].append(knob.name())
    return order, knobs


def tab_order():
    order, knobs = tabs()
    assert order == ["Lensed", "Sources", "Barrel and hood", "Flare", "DoF", "Contamination", "Sensor", "Flicker"], order
    main = knobs["Lensed"]
    for name in ("lens_choice", "rig_iris_fNumber", "exposure", "output", "sources", "threshold", "track", "layers_on", "ghosts_on", "ghosts_gain", "barrel_gain", "hood_on"):
        assert name in main, "%s not on the Lensed tab" % name
    for name in ("plate_squeeze", "colorspace", "scene_camera", "track_carry", "contamination_preset", "flicker_fps", "depth_unit"):
        assert name not in main, "%s still on the Lensed tab" % name
    return ", ".join("%s %d" % (t, len(knobs[t])) for t in order)


def fields_on_tabs():
    _, knobs = tabs()
    missing = []
    for tab, section, path, _, _, _, _, _ in lnuke.RIG_FIELDS:
        tab, _ = lnuke.panel_place(tab, section, path)
        if lnuke.rig_knob(path) not in knobs[tab]:
            missing.append("%s on %s" % (path, tab))
    assert not missing, missing
    # Every knob shows the value the rig renders with, the depth of field's rung fields included.
    doc, ov = lensed_rig.rig_document(group), lensed_rig.overrides(group)
    differ = []
    for name, (path, kind, spec, factor) in lnuke._RIG_KNOBS.items():
        if kind == "a":
            # A number or automatic: the auto knob shows automatic, and the number knob shows the number otherwise.
            v = lnuke.auto_field_value(group, path, doc, ov)
            auto = v is None or v == "auto"
            if bool(group[name + "_auto"].value()) != auto:
                differ.append("%s_auto %s against %r" % (name, group[name + "_auto"].value(), v))
            elif not auto and abs(group[name].value() - float(v)) > 1e-9 * max(1.0, abs(float(v))):
                differ.append("%s %s against %s" % (name, group[name].value(), v))
            continue
        v = lensed_rig.value(group, path, doc, ov)
        if v is None or kind in ("rgb", "c", "b"):
            continue
        if kind == "i2":
            if [int(round(x)) for x in group[name].value()] != [int(x) for x in v]:
                differ.append("%s %s against %s" % (name, group[name].value(), v))
            continue
        if abs(group[name].value() - float(v) * factor) > 1e-9 * max(1.0, abs(float(v) * factor)):
            differ.append("%s %s against %s" % (name, group[name].value(), v))
    assert not differ, differ
    rig = lensed_rig.rig_document(group)
    f = rig.get("iris", {}).get("fNumber")
    assert f is None or abs(group["rig_iris_fNumber"].value() - f) < 1e-9, (group["rig_iris_fNumber"].value(), f)
    return "%d fields; f-number %.3g as the rig file has it" % (len(lnuke.RIG_FIELDS), group["rig_iris_fNumber"].value())


base = total()


def field_override():
    group["rig_starburst_gain"].setValue(1.0)
    lnuke.knob_changed(group, group["rig_starburst_gain"])
    assert lensed_rig.overrides(group).get("starburst", {}).get("gain") == 1.0, lensed_rig.overrides(group)
    raised = total()
    assert raised > base * 1.01, "render %g, base %g" % (raised, base)
    group["rig_iris_rotation"].setValue(30.0)
    lnuke.knob_changed(group, group["rig_iris_rotation"])
    rot = lensed_rig.overrides(group)["iris"]["rotation"]
    assert abs(rot - 30.0 / 57.29577951308232) < 1e-9, rot
    group["rig_sensor_halation_tint"].setValue([0.5, 0.25, 0.125])
    lnuke.knob_changed(group, group["rig_sensor_halation_tint"])
    assert lensed_rig.overrides(group)["sensor"]["halation"]["tint"] == [0.5, 0.25, 0.125]
    group["rig_ghosts_maxReflections"].setValue("4")
    lnuke.knob_changed(group, group["rig_ghosts_maxReflections"])
    assert lensed_rig.overrides(group)["ghosts"]["maxReflections"] == 4
    lensed_rig.clear_all(group)
    assert abs(group["rig_starburst_gain"].value() - lensed_rig.value(group, "starburst.gain")) < 1e-9
    return "starburst strength 1 raises the render %.4g to %.4g; rotation in degrees, tint, and a choice reach the rig" % (base, raised)


def barrel_preset():
    group["rig_barrel_preset"].setValue(lensed_rig.DATA["barrelPresets"]["rough"]["label"])
    lnuke.knob_changed(group, group["rig_barrel_preset"])
    assert lensed_rig.barrel_preset(group) == "rough"
    assert abs(group["rig_lens_barrel_wavinessRad"].value() - lensed_rig.DATA["barrelPresets"]["rough"]["values"]["wavinessRad"]) < 1e-9
    group["rig_lens_barrel_reflectance"].setValue(0.2)
    lnuke.knob_changed(group, group["rig_lens_barrel_reflectance"])
    assert group["rig_barrel_preset"].value() == lnuke.CUSTOM_PRESET, group["rig_barrel_preset"].value()
    lensed_rig.clear_all(group)
    return "rough sets the fields, and an edit makes it custom"


def set_elsewhere():
    lensed_rig.set_value(group, "glare.veil", 0.002)
    assert abs(group["rig_glare_veil"].value() - 0.002) < 1e-12, group["rig_glare_veil"].value()
    lnuke.reset_to_lens(group)
    assert lensed_rig.overrides(group) == {}
    return "glare veil 0.002 set through lensed_rig shows on the Flare tab, and Reset to lens clears it"


def own_walls():
    """A lens with a wall list of its own: a barrel field edited on the node sets the list aside, so the barrel's walls take effect, and Reset to lens brings the list back."""
    import json
    rig = json.load(open(lnuke.rig_path(group), encoding="utf-8"))
    rig["lens"]["barrel"] = {"enabled": True}
    rig["lens"]["walls"] = [{"radiusMm": 30.0, "zStartMm": 60.0, "zEndMm": 80.0}]
    path = out + "/own_walls.rig.json"
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(rig, fh)
    lnuke.set_rig_file(group, path)
    group["barrel_on"].setValue(True)
    assert "1 walls of its own" in group["walls_info"].value(), group["walls_info"].value()
    group["rig_lens_barrel_wavinessRad"].setValue(0.05)
    lnuke.knob_changed(group, group["rig_lens_barrel_wavinessRad"])
    ov = lensed_rig.overrides(group)
    assert "walls" in ov["lens"] and ov["lens"]["walls"] is None, ov
    assert "set aside" in group["walls_info"].value(), group["walls_info"].value()
    assert "walls" not in lensed_rig.merged_rig(group)["lens"]
    lnuke.reset_to_lens(group)
    assert lensed_rig.overrides(group) == {} and "of its own" in group["walls_info"].value()
    return "the list is set aside on a barrel edit and back after Reset to lens"


def throat():
    """The mount throat's own settings: turning them on starts from the barrel's and leaves the render as it was, and the throat's reflectance then changes the barrel layer while the barrel's other walls keep the barrel's."""
    # The Sigma 35 mm F1.4 Art patent example on a 16:9 sensor with the sweet spot barrel, whose throat throws a bright patch into the frame from a source just past its right edge (the throat's radius follows the frame's half diagonal, so on the lens's 3:2 sensor it lands outside the frame).
    import json
    rig_before = lnuke.rig_path(group)
    rig = json.load(open(os.path.join(os.path.dirname(lnuke.__file__), "..", "..", "lenses", "patents", "photo", "JP2014-048488_Example03P.json"), encoding="utf-8"))
    rig["sensor"].update({"height": rig["sensor"]["width"] * 1080 / 1920, "cols": 1920, "rows": 1080})
    rig["iris"]["fNumber"] = 1.981
    path = out + "/throat.rig.json"
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(rig, fh)
    lnuke.set_rig_file(group, path)
    lnuke.reset_to_lens(group)
    group["barrel_on"].setValue(True)
    group["rig_barrel_preset"].setValue(lensed_rig.DATA["barrelPresets"]["sweetSpot"]["label"])
    lnuke.knob_changed(group, group["rig_barrel_preset"])
    group["output"].setValue("barrel")
    # A manual source just past the frame's right edge, where the throat lights the frame.
    group["sources"].setValue("Manual")
    lnuke.knob_changed(group, group["sources"])
    try:
        before = 0.0
        group["manual_pos"].setValue([2215, 750])
        before = total()
        assert before > 0, "no barrel light"
        group["rig_lens_barrel_throat_enabled"].setValue(True)
        lnuke.knob_changed(group, group["rig_lens_barrel_throat_enabled"])
        t = lensed_rig.overrides(group)["lens"]["barrel"]["throat"]
        assert t["enabled"] is True and abs(t["reflectance"] - 0.3) < 1e-12 and abs(t["roughnessNm"] - 40) < 1e-12 and abs(t["clearanceMm"] - 0.1) < 1e-12, t
        assert abs(group["rig_lens_barrel_throat_reflectance"].value() - 0.3) < 1e-9
        same = total()
        assert abs(same - before) <= 1e-6 * before, "render %g after turning the throat on, %g before" % (same, before)
        group["rig_lens_barrel_throat_reflectance"].setValue(0.0)
        lnuke.knob_changed(group, group["rig_lens_barrel_throat_reflectance"])
        dark = total()
        group["rig_lens_barrel_throat_reflectance"].setValue(0.9)
        lnuke.knob_changed(group, group["rig_lens_barrel_throat_reflectance"])
        bright = total()
        assert bright > dark * 1.01, "throat reflectance 0.9 renders %g, 0 renders %g" % (bright, dark)
        walls = lensed_rig.merged_rig(group)["lens"]
        assert walls["barrel"]["reflectance"] == 0.3, walls["barrel"]
    finally:
        group["output"].setValue("Beauty")
        group["sources"].setValue("Plate")
        lnuke.knob_changed(group, group["sources"])
        lnuke.reset_to_lens(group)
        group["barrel_on"].setValue(False)
        lnuke.set_rig_file(group, rig_before)
    return "the barrel layer is %.4g with the throat on the barrel's settings (as before), %.4g at throat reflectance 0, %.4g at 0.9" % (same, dark, bright)


def rebuilt():
    script = out + "/tabs_old.nk"
    group["rig_lens_barrel_seed"].setValue(9)
    lnuke.knob_changed(group, group["rig_lens_barrel_seed"])
    group["exposure"].setValue(1.5)
    group["rig_depthOfField_quality"].setValue("medium")
    lnuke.knob_changed(group, group["rig_depthOfField_quality"])
    group.removeKnob(group["tab_sources"])
    group.removeKnob(group["rig_depthOfField_exactBlurPx"])
    group["rig_sensor_focusDistanceMm"].setRange(100, 1e9)
    nuke.scriptSaveAs(script, overwrite=1)
    nuke.scriptClear()
    nuke.scriptOpen(script)
    g = [n for n in nuke.allNodes("Group") if n.knob("rig") is not None][0]
    assert g.knob("tab_sources") is not None, "not rebuilt"
    assert g["exposure"].value() == 1.5, g["exposure"].value()
    assert g["rig_lens_barrel_seed"].value() == 9, g["rig_lens_barrel_seed"].value()
    assert g.knob("rig_depthOfField_exactBlurPx") is not None and g.knob("rig_depthOfField_maxConvRadiusPx") is not None, "no Exact blur or Max conv radius knob"
    assert g["rig_depthOfField_quality"].value() == "medium", g["rig_depthOfField_quality"].value()
    for field, v in lensed_rig.DOF_RUNGS["medium"].items():
        shown = g[lnuke.rig_knob("depthOfField." + field)].value()
        assert shown == v if isinstance(v, str) else abs(shown - v) < 1e-9, (field, shown, v)
    spec = lnuke._RIG_KNOBS["rig_sensor_focusDistanceMm"][2]
    focus = g["rig_sensor_focusDistanceMm"]
    assert (focus.min(), focus.max()) == tuple(spec), (focus.min(), focus.max(), spec)
    return "tabs back, exposure and an override kept, the quality's rung shown, and the focus slider of this version, %g to %g" % tuple(spec)


check("the tabs come in order with the main controls on the first", tab_order)
check("every rig field has its knob on its tab and shows the rig", fields_on_tabs)
check("a field changed on the node is a rig override that reaches the render", field_override)
check("the barrel preset sets the barrel's fields and an edit makes it custom", barrel_preset)
check("a field set through lensed_rig shows on the node, and Reset to lens clears it", set_elsewhere)
check("a barrel edit sets the lens's own wall list aside", own_walls)
check("the mount throat's own settings start from the barrel's and change only the throat", throat)
check("a Group built before the tabs is rebuilt with them and keeps its values", rebuilt)
print("%d of %d checks passed" % (sum(results), len(results)))
if not all(results):
    sys.exit(1)
