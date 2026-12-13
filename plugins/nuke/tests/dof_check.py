"""Headless checks of the Lensed node's DoF tab and sensor presets (lensed_nuke_focus.py, lensed_nuke_tabs.py), run with: Nuke.exe -ti dof_check.py <out dir>

Builds a Lensed Group with a gray Source and a constant Depth input, then: the DoF tab holds the focus, the setup views, the depth unit, and the depth of field fields; Focus point sets Focus (mm) to the depth under it in every depth unit, with inverse depth, and at infinity, and sets a fixed sensor.z to auto; the depth comes from the Source's depth.Z without a Depth input; Separate layers puts numbered layer inputs in place of Depth and back, carrying the connections; a Depth input with its depth in depth.Z and a smaller bounding box renders in focus at the picked depth; the plugin's depth clips take the layers only while depth of field is on; the app's link scene carries the scene unit and the depth layer as an EXR; an earlier version's FG and FG_depth inputs give FG_depth's node to the Depth input; the focal plane setup shows red, green, or blue as the depth lies in front of, at, or behind the focus; the layer setup draws the depth bands; Quality sets the mode and sample knobs to its rung, a sample knob edited by hand makes it custom, a rig file's rung shows its values, and the layer setup follows the band that renders; Focus distance (mm) takes 1 mm below its slider; and the grain and noise presets set their fields, switch their rows on, and read custom after an edit.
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
fmt = nuke.addFormat("640 360 1 lensed_dof_check")
nuke.root()["format"].setValue(fmt)
gray = nuke.nodes.Constant(color=0.18)
gray["format"].setValue(fmt)
depth = nuke.nodes.Constant(color=2.0)
depth["format"].setValue(fmt)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
group.setInput(0, gray)


def input_number(name):
    with group:
        return int(nuke.toNode(name)["number"].value())




class _Knob(object):
    """A stand in for the knob Nuke passes to knobChanged."""

    def __init__(self, name):
        self._name = name

    def name(self):
        return self._name


def connect(name, node):
    """Connects a node to the Group's input of this name and runs what Nuke's inputChange runs."""
    group.setInput(input_number(name), node)
    lnuke.knob_changed(group, _Knob("inputChange"))


connect("Depth", depth)


def means(frame=1):
    """Mean r, g, b of the Group's output over the frame, from CurveTool."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, group)
    t["ROI"].setValue([0, 0, 640, 360])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    v = [t["intensitydata"].valueAt(frame, i) for i in range(3)]
    nuke.delete(t)
    return v


def tab_knobs(tab_name):
    names, inside = [], False
    for knob in group.allKnobs():
        if knob.Class() == "Tab_Knob" and knob.name().startswith("tab_") or knob.name() == "lensed_tab":
            inside = knob.name() == tab_name
        elif inside:
            names.append(knob.name())
    return names


def dof_tab():
    knobs = tab_knobs("tab_dof")
    for name in ("dof_fnumber", "rig_sensor_focusDistanceMm", "focus_point", "focus_view", "focus_tolerance", "depth_unit", "depth_inverse", "rig_depthOfField_enabled", "rig_depthOfField_mode"):
        assert name in knobs, "%s not on the DoF tab" % name
    for name in ("depth_unit", "rig_depthOfField_enabled"):
        assert name not in tab_knobs("tab_sources") + tab_knobs("tab_flare"), "%s still on its old tab" % name
    assert "rig_iris_fNumber" in tab_knobs("lensed_tab")
    assert group.knob("dof_fnumber").value() == group["rig_iris_fNumber"].value()
    return "%d knobs" % len(knobs)


def dof_row():
    assert "dof_on" in tab_knobs("lensed_tab"), "no Depth of field row on the Lensed tab"
    link = [k for k in group.allKnobs() if k.name() == "dof_on"][0]
    assert link.Class() == "Link_Knob" and link.label() == "Depth of field", (link.Class(), link.label())
    link.setTooltip("an earlier tooltip")
    lnuke._apply_switch_labels(group)
    # The row is the depth of field's rig section switch, and its tooltip is that of every row switch (row_tip).
    assert link.tooltip() == lnuke.DOF_ROW_TIP == lnuke.row_tip("depthOfField", "Depth of field"), link.tooltip()
    target = group.knob("dof_on")
    assert target.name() == "rig_depthOfField_enabled", target.name()
    for on in (True, False):
        target.setValue(on)
        lnuke.knob_changed(group, target)
        assert lensed_rig.overrides(group)["depthOfField"]["enabled"] is on, lensed_rig.overrides(group)
        assert bool(group["rig_depthOfField_enabled"].value()) is on
    return "the Lensed tab's row is the DoF tab's Enabled and sets depthOfField.enabled"


def pick(raw, unit, inverse):
    depth["color"].setValue(raw)
    group["depth_unit"].setValue(unit)
    group["depth_inverse"].setValue(inverse)
    group["focus_point"].setValue([320, 180])
    lnuke.knob_changed(group, group["focus_point"])
    return group["rig_sensor_focusDistanceMm"].value()


def focus_at(depth_mm):
    """The Focus (mm) that focuses the Group's rig on a depth from the plate camera center (LensedFocusForDepth of the plugin)."""
    return lnuke.focus_from_depth(depth_mm, group)


def focus_pick():
    assert lnuke._engine() is not None, "the plugin binary with LensedFocusForDepth was not found"
    at2m = focus_at(2000.0)
    assert 1900.0 < at2m < 2000.0, "a depth of 2 m gave the focus %g" % at2m
    cases = [(2.0, "m", False, at2m), (200.0, "cm", False, at2m), (0.5, "m", True, at2m), (2000.0, "mm", False, at2m), (6.5617, "ft", False, focus_at(6.5617 * 304.8)), (0.0, "m", False, 1e9)]
    for raw, unit, inverse, want in cases:
        got = pick(raw, unit, inverse)
        assert abs(got - want) <= 1e-3 * want, "%g %s inverse %s gave %g, want %g" % (raw, unit, inverse, got, want)
        assert abs(lensed_rig.overrides(group)["sensor"]["focusDistanceMm"] - got) < 1e-6
    return "m, cm, inverse, mm, ft, and infinity; a depth of 2 m is a focus of %.2f mm; info: %s" % (at2m, group["focus_info"].value())


def input_names():
    with group:
        return sorted((int(n["number"].value()), n.name()) for n in nuke.allNodes("Input"))


def source_depth_channel():
    group.setInput(input_number("Depth"), None)
    lnuke.knob_changed(group, _Knob("inputChange"))
    assert "No depth" in group["depth_info"].value(), group["depth_info"].value()
    with_z = nuke.nodes.Copy(from0="rgba.red", to0="depth.Z")
    with_z.setInput(0, gray)
    with_z.setInput(1, depth)
    connect("Source", with_z)
    try:
        assert "depth.Z" in group["depth_info"].value(), group["depth_info"].value()
        got = pick(2.0, "m", False)
        assert abs(got - focus_at(2000.0)) < 1e-3, got
        return "%s; picked %g mm" % (group["depth_info"].value(), got)
    finally:
        connect("Source", gray)
        connect("Depth", depth)


def separate_layers():
    before = input_names()
    assert [name for _, name in before] == ["Source", "Scene", "Depth"], before
    group["depth_layers_on"].setValue(True)
    group["depth_layers"].setValue(2)
    lnuke.knob_changed(group, group["depth_layers_on"])
    names = [name for _, name in input_names()]
    assert names == ["Source", "Scene", "Layer1", "Layer1_depth", "Layer2", "Layer2_depth"], names
    assert group.input(input_number("Layer1_depth")).name() == depth.name(), "Layer1_depth did not take the Depth input's node"
    assert group.input(input_number("Layer1")).name() == gray.name(), "Layer1 did not take the Source's node"
    group["depth_layers"].setValue(3)
    lnuke.knob_changed(group, group["depth_layers"])
    assert [name for _, name in input_names()][-2:] == ["Layer3", "Layer3_depth"], input_names()
    near = nuke.nodes.Constant(color=0.5)
    near["format"].setValue(fmt)
    connect("Layer1_depth", near)
    got = pick(0.5, "m", False)
    assert abs(got - focus_at(500.0)) < 1e-3, "picked %g from Layer1_depth, want the focus of 500 mm, %g" % (got, focus_at(500.0))
    info = group["depth_info"].value()
    assert "1 of 3" in info, info
    group["depth_layers_on"].setValue(False)
    lnuke.knob_changed(group, group["depth_layers_on"])
    names = [name for _, name in input_names()]
    assert names == ["Source", "Scene", "Depth"], names
    assert group.input(input_number("Depth")).name() == near.name(), "the Depth input did not take Layer1_depth's node"
    connect("Depth", depth)
    return "%s; Layer1_depth picked; off leaves Source, Scene, Depth" % info


def clips_follow_dof():
    inner = lnuke._inner(group)
    lensed_rig.set_value(group, "depthOfField.enabled", False)
    assert inner.input(1) is None and inner.input(2) is None, (inner.input(1), inner.input(2))
    lensed_rig.set_value(group, "depthOfField.enabled", True)
    assert inner.input(1) is not None and inner.input(2) is not None and inner.input(2).name() == lnuke.DEPTH_FIT % 1, (inner.input(1), inner.input(2))
    lensed_rig.set_value(group, "depthOfField.enabled", False)
    assert inner.input(2) is None
    return "off: no depth clips; on: Source and depth_fit1"


def sharpness(node):
    """Mean absolute difference of a node and its blur over the frame's center."""
    b = nuke.nodes.Blur(size=3)
    b.setInput(0, node)
    d = nuke.nodes.Merge2(operation="difference")
    d.setInput(0, node)
    d.setInput(1, b)
    t = nuke.nodes.CurveTool()
    t.setInput(0, d)
    t["ROI"].setValue([160, 90, 480, 270])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, 1, 1)
    v = t["intensitydata"].valueAt(1, 1)
    for n in (t, d, b):
        nuke.delete(n)
    return v


def depth_render():
    """A Depth input with its depth in depth.Z, an image in rgba, and a smaller bounding box renders the plate in focus at the picked depth."""
    chk = nuke.nodes.CheckerBoard2(boxsize=16)
    chk["format"].setValue(fmt)
    z = nuke.nodes.Copy(from0="rgba.red", to0="depth.Z")
    z.setInput(0, gray)
    z.setInput(1, depth)
    crop = nuke.nodes.Crop()
    crop["box"].setValue([8, 8, 632, 352])
    crop.setInput(0, z)
    connect("Source", chk)
    connect("Depth", crop)
    try:
        assert "depth.Z" in group["depth_info"].value(), group["depth_info"].value()
        got = pick(2.0, "m", False)
        assert abs(got - focus_at(2000.0)) < 1e-3, got
        lensed_rig.set_value(group, "depthOfField.enabled", True)
        sharp = sharpness(group)
        lensed_rig.set_value(group, "sensor.focusDistanceMm", 600.0)
        soft = sharpness(group)
        assert not group.hasError() and not lnuke._inner(group).hasError()
        plate = sharpness(chk)
        assert sharp > 0.5 * plate and soft < 0.5 * sharp, (plate, sharp, soft)
        return "plate %.4f, in focus %.4f, focus 0.6 m %.4f" % (plate, sharp, soft)
    finally:
        lensed_rig.set_value(group, "depthOfField.enabled", False)
        connect("Source", gray)
        connect("Depth", depth)


def link_scene():
    """The app's link scene carries the node's scene unit in every Sources choice and the depth layer as an EXR with its depth in depth.Z."""
    import lensed_link
    group["scene_unit"].setValue("Meters")
    paths = lensed_link._paths(group)
    depth["color"].setValue(2.0)
    scene = lensed_link.build_scene(group, None, lensed_link._render_depth(group, paths, 1))
    assert scene["rig"]["camera"]["sceneUnitToMm"] == 1000.0, scene["rig"]["camera"]
    d = scene["inputs"]["depth"]
    assert d["depthUnit"] == "m" and d["depthInverse"] is False and len(d["layers"]) == 1, d
    path = d["layers"][0]["path"]
    read = nuke.nodes.Read(file=path)
    try:
        assert "depth.Z" in read.channels(), read.channels()
        z = read.sample("depth.Z", 320, 180)
        r = read.sample("rgba.red", 320, 180)
        assert abs(z - 2.0) < 1e-6 and abs(r - 0.18) < 1e-6, (z, r)
    finally:
        nuke.delete(read)
        os.remove(path)
    return "sceneUnitToMm 1000, %s with depth.Z %g" % (os.path.basename(path), z)


def old_inputs():
    """An earlier version's FG and FG_depth inputs, made by hand on a second Group, give their depth to the Depth input; Separate layers stays off."""
    old = lnuke.create()
    with old:
        nuke.delete(nuke.toNode("Depth"))
        for k, name in enumerate(lnuke.OLD_DEPTH_INPUTS):
            inp = nuke.nodes.Input(name=name)
            inp["number"].setValue(2 + k)
    with old:
        fg_number = int(nuke.toNode("FG")["number"].value())
        fgd_number = int(nuke.toNode("FG_depth")["number"].value())
    old.setInput(0, gray)
    old.setInput(fg_number, gray)
    old.setInput(fgd_number, depth)
    lnuke._ensure_depth_inputs(old)
    with old:
        names = [n.name() for n in sorted(nuke.allNodes("Input"), key=lambda n: int(n["number"].value()))]
        d = int(nuke.toNode("Depth")["number"].value())
    assert names == ["Source", "Scene", "Depth"], names
    assert not old["depth_layers_on"].value()
    assert old.input(d) is not None and old.input(d).name() == depth.name(), old.input(d)
    assert old.input(0) is not None and old.input(0).name() == gray.name()
    nuke.delete(old)
    return "inputs %s, FG_depth's node on Depth" % ", ".join(names)


def fixed_sensor_plane():
    """A rig whose sensor.z is a number takes sensor.z "auto" when Focus point sets the focus, so the focus takes effect."""
    lensed_rig.set_value(group, "sensor.z", 51.0)
    assert lensed_rig.value(group, "sensor.z") == 51.0
    got = pick(2.0, "m", False)
    assert lensed_rig.value(group, "sensor.z") == "auto", lensed_rig.value(group, "sensor.z")
    assert abs(got - focus_at(2000.0)) < 1e-3, got
    assert lensed_rig.value(group, "sensor.z") == "auto", lensed_rig.value(group, "sensor.z")
    lensed_rig.clear_value(group, "sensor.z")
    return "sensor.z 51 became auto"


def focal_plane_setup():
    group["focus_view"].setValue("Focal plane setup")
    lnuke.knob_changed(group, group["focus_view"])
    seen = {}
    for name, raw, focus in (("in focus", 2.0, 2000.0), ("in front", 2.0, 1e9), ("behind", 0.0, 2000.0)):
        depth["color"].setValue(raw)
        group["depth_unit"].setValue("m")
        group["depth_inverse"].setValue(False)
        lensed_rig.set_value(group, "sensor.focusDistanceMm", focus)
        seen[name] = means()
    r, g, b = seen["in focus"]
    assert g > 0.2 and r < 1e-6 and b < 1e-6, seen
    r, g, b = seen["in front"]
    assert r > 0.2 and g < 1e-6 and b < 1e-6, seen
    r, g, b = seen["behind"]
    assert b > 0.2 and r < 1e-6 and g < 1e-6, seen
    return ", ".join("%s %s" % (k, ["%.3f" % x for x in v]) for k, v in seen.items())


def layer_setup():
    group["focus_view"].setValue("Layer setup")
    depth["color"].setValue(2.0)
    v = means()
    assert sum(v) > 0.2, v
    group["focus_view"].setValue("Result")
    with group:
        switch = nuke.toNode("focus_switch")
    assert int(switch["which"].value()) == 0
    return "band colors %s; Result passes the render" % ["%.3f" % x for x in v]


def rung_knobs():
    """The values the Depth of field knobs that a rung sets show, {field: value}, in the rig's unit."""
    out = {}
    for field in lensed_rig.DOF_RUNG_FIELDS:
        v = group[lnuke.rig_knob("depthOfField." + field)].value()
        out[field] = v if isinstance(v, str) else float(v)
    return out


def same_values(got, want):
    return all(got[k] == want[k] if isinstance(want[k], str) else abs(got[k] - want[k]) <= 1e-9 * max(1.0, abs(want[k])) for k in want)


def choose(knob, value):
    group[knob].setValue(value)
    lnuke.knob_changed(group, group[knob])


def quality_sets_fields():
    """Each quality sets the mode and sample knobs to its rung, which is what renders, and custom keeps the knobs as they were."""
    lensed_rig.clear_all(group)
    for quality, values in lensed_rig.DOF_RUNGS.items():
        choose("rig_depthOfField_quality", quality)
        assert group["rig_depthOfField_quality"].value() == quality
        assert same_values(rung_knobs(), values), (quality, rung_knobs(), values)
        section = lensed_rig.overrides(group)["depthOfField"]
        assert section["quality"] == quality and not any(f in section for f in lensed_rig.DOF_RUNG_FIELDS), section
        assert same_values(dict((f, lensed_rig.value(group, "depthOfField." + f)) for f in values), values)
    choose("rig_depthOfField_quality", "medium")
    choose("rig_depthOfField_quality", lensed_rig.CUSTOM_QUALITY)
    assert same_values(rung_knobs(), lensed_rig.DOF_RUNGS["medium"]), rung_knobs()
    assert same_values(lensed_rig.overrides(group)["depthOfField"], lensed_rig.DOF_RUNGS["medium"]), lensed_rig.overrides(group)
    lensed_rig.clear_all(group)
    return "%s set their values; custom keeps medium's" % ", ".join(lensed_rig.DOF_RUNGS)


def hand_edit_is_custom():
    """A sample knob edited by hand sets Quality to custom, keeps the other knobs, and its value is the one that renders."""
    lensed_rig.clear_all(group)
    choose("rig_depthOfField_quality", "high")
    before = rung_knobs()
    for knob, value in (("rig_depthOfField_bandPx", 3.0), ("rig_depthOfField_maxConvRadiusPx", 128), ("rig_depthOfField_exactBlurPx", 0.0), ("rig_depthOfField_mode", "full")):
        choose(knob, value)
        assert group["rig_depthOfField_quality"].value() == lensed_rig.CUSTOM_QUALITY, (knob, group["rig_depthOfField_quality"].value())
    want = dict(before, bandPx=3.0, maxConvRadiusPx=128.0, exactBlurPx=0.0, mode="full")
    assert same_values(rung_knobs(), want), (rung_knobs(), want)
    merged = lensed_rig.merged_rig(group)["depthOfField"]
    assert same_values(dict((f, merged[f]) for f in want), want), merged
    lensed_rig.clear_all(group)
    return "band 3, max conv radius 128, exact blur 0, and mode full render under custom with high's other values"


def rig_file_quality():
    """A rig file whose quality names a rung shows the rung's values over the fields it lists, and a script saved with a rung shows its values when it opens."""
    import json
    rig_before = lnuke.rig_path(group)
    rig = json.load(open(rig_before, encoding="utf-8"))
    rig["depthOfField"] = {"enabled": False, "quality": "medium", "bandPx": 9, "nodePx": 32}
    path = out + "/dof_quality.rig.json"
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(rig, fh)
    try:
        lnuke.set_rig_file(group, path)
        assert group["rig_depthOfField_quality"].value() == "medium"
        assert same_values(rung_knobs(), lensed_rig.DOF_RUNGS["medium"]), rung_knobs()
        # A section without a quality is custom, with the values of high for the fields it leaves out.
        rig["depthOfField"] = {"enabled": False, "bandPx": 3}
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(rig, fh)
        lnuke._apply_rig(group)
        assert group["rig_depthOfField_quality"].value() == lensed_rig.CUSTOM_QUALITY
        assert same_values(rung_knobs(), dict(lensed_rig.DOF_LEGACY["fields"], bandPx=3)), rung_knobs()
    finally:
        lnuke.set_rig_file(group, rig_before)
    return "medium over bandPx 9 shows band %g; a section without a quality reads custom" % lensed_rig.DOF_RUNGS["medium"]["bandPx"]


def layer_setup_band():
    """The layer setup draws the bands of the band that renders: preview's, high's, and a band set by hand under custom."""
    group["focus_view"].setValue("Layer setup")
    lnuke.knob_changed(group, group["focus_view"])
    depth["color"].setValue(2.0)
    try:
        seen = {}
        for quality in ("preview", "high"):
            choose("rig_depthOfField_quality", quality)
            assert abs(group["rig_depthOfField_bandPx"].value() - lensed_rig.DOF_RUNGS[quality]["bandPx"]) < 1e-9
            seen[quality] = means()
        choose("rig_depthOfField_bandPx", 7.0)
        seen["custom 7"] = means()
        assert seen["preview"] != seen["high"] and seen["custom 7"] != seen["high"], seen
    finally:
        group["focus_view"].setValue("Result")
        lnuke.knob_changed(group, group["focus_view"])
        lensed_rig.clear_all(group)
    return ", ".join("%s %s" % (k, ["%.3f" % x for x in v]) for k, v in seen.items())


def focus_minimum():
    """Focus distance (mm) takes 1 mm, the smallest the app's field takes, typed or set, below its slider's range."""
    knob = group["rig_sensor_focusDistanceMm"]
    assert knob.label() == "Focus distance (mm)", knob.label()
    choose("rig_sensor_focusDistanceMm", 1.0)
    got = lensed_rig.overrides(group)["sensor"]["focusDistanceMm"]
    assert got == 1.0, got
    lensed_rig.clear_all(group)
    return "1 mm kept as the override below the slider's %g" % knob.min()


def sensor_presets():
    data = lnuke._rig_data()["sensorPresets"]
    lensed_rig.clear_all(group)
    for kind, edit in (("grain", "rig_sensor_grain_gamma"), ("noise", "rig_sensor_noise_readElectrons")):
        entry = data[kind][1]
        group[kind + "_preset"].setValue(entry["label"])
        lnuke.knob_changed(group, group[kind + "_preset"])
        assert group[kind + "_on"].value(), "%s row not on" % kind
        for path, want in entry["fields"].items():
            got = lensed_rig.value(group, path)
            assert got == want or (isinstance(want, list) and [round(x, 9) for x in got] == [round(x, 9) for x in want]), (path, got, want)
        assert group[kind + "_preset"].value() == entry["label"], group[kind + "_preset"].value()
        if kind == "noise":
            group[edit].setValue(group[edit].value() + 1.0)
            lnuke.knob_changed(group, group[edit])
            assert group[kind + "_preset"].value() == lnuke.CUSTOM_PRESET, group[kind + "_preset"].value()
    return "%s and %s set their fields and rows" % (data["grain"][1]["label"], data["noise"][1]["label"])


check("DoF tab", dof_tab)
check("Depth of field row", dof_row)
check("focus pick", focus_pick)
check("focus on a fixed sensor plane", fixed_sensor_plane)
check("depth from the Source's depth.Z", source_depth_channel)
check("Separate layers", separate_layers)
check("depth clips follow depth of field", clips_follow_dof)
check("render in focus at the picked depth", depth_render)
check("link scene", link_scene)
check("inputs of an earlier version", old_inputs)
check("focal plane setup", focal_plane_setup)
check("layer setup", layer_setup)
check("quality sets the mode and sample knobs", quality_sets_fields)
check("a sample knob edited by hand makes the quality custom", hand_edit_is_custom)
check("a rig file's quality shows its rung", rig_file_quality)
check("the layer setup draws the band that renders", layer_setup_band)
check("focus distance takes 1 mm", focus_minimum)
check("sensor presets", sensor_presets)
nuke.scriptSaveAs(os.path.join(out, "dof_check.nk").replace("\\", "/"), 1)
print("%d of %d checks passed" % (sum(results), len(results)))
sys.exit(0 if all(results) else 1)
