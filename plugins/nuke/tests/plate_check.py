"""Headless checks of the Lensed tab's plate camera, its shortcut knobs, a new node's defaults, and the sections the link file carries, run with: Nuke.exe -ti plate_check.py <out dir>

Builds a Lensed Group on a gray 2000 by 2000 plate whose metadata holds the worldToCamera and worldToNDC matrices of a Karma render of a 70 mm camera on a 20.955 mm gate, then: a new node starts with the first look (Sources on with the manual source, the lens's rows, Sensor response and Fit to plate on); the Lensed tab shows Quality, Focus distance, Flare output, Plate effects output, and Max sources linked to their own knobs; the plate camera's field of view is read from the metadata; Fit to plate sets the sensor width so the lens sees that field of view; the link file's rig has each layer row's sections switched as the row; and a Source whose depth is in depth_extra.z gives the depth.
Expects NUKE_PATH to include plugins/nuke and OFX_PLUGIN_PATH (and NUKE_PATH) to include the folder holding lensed.ofx.bundle.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import math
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


def need(cond, text):
    if not cond:
        raise RuntimeError(text)


import lensed_nuke as lnuke  # noqa: E402
import lensed_link as llink  # noqa: E402
import lensed_rig  # noqa: E402

# The matrices of a Karma XPU render through a 70 mm camera with a 20.955 mm square aperture (horizontal field of view 17.03 degrees), rows first.
WORLD_TO_CAMERA = [0.5647883415222168, 0.4225561022758484, 0.7088444232940674, 0.0, 1.4901161193847656e-08, 0.8589599132537842, -0.5120428800582886, 0.0,
                   0.8252357244491577, -0.28919583559036255, -0.48513054847717285, 0.0, 0.5832566618919373, -0.3174046576023102, 0.10151307284832001, 1.0]
WORLD_TO_NDC = [3.773341655731201, 2.8230903148651123, 0.7088444232940674, 0.7088444232940674, 9.955440560815987e-08, 5.738696575164795, -0.5120428800582886, -0.5120428800582886,
                5.513386249542236, -1.9321125745773315, -0.48513054847717285, -0.48513054847717285, 3.896728038787842, -2.120575189590454, 0.09151307493448257, 0.10151307284832001]
PLATE_FOV = math.degrees(2.0 * math.atan(20.955 / (2.0 * 70.0)))

if not os.path.isdir(out):
    os.makedirs(out)
nuke.scriptClear()
fmt = nuke.addFormat("2000 2000 1 lensed_plate_square")
gray = nuke.nodes.Constant(color=0.18)
gray["format"].setValue(fmt)
meta = nuke.nodes.ModifyMetaData()
meta.setInput(0, gray)
meta["metadata"].fromScript("{set exr/worldToCamera \"%s\"}\n{set exr/worldToNDC \"%s\"}" % (" ".join(repr(v) for v in WORLD_TO_CAMERA), " ".join(repr(v) for v in WORLD_TO_NDC)))
group = lnuke.create()


def _rows_on():
    on = [key for key, _, _ in lnuke.LAYER_ROWS if key != "plate" and group[key + "_on"].value()]
    return on + [key for key, _, _ in lnuke.SECTION_ROWS if group[key + "_on"].value()]


def new_node_defaults():
    look = lnuke.FIRST_LOOK
    need(group["sources_on"].value() and group["sources"].value() == "Manual", "Sources %s, %s in a new node" % (group["sources_on"].value(), group["sources"].value()))
    need(group["look_on"].value() and group["layers_on"].value(), "Look %s, Layers %s" % (group["look_on"].value(), group["layers_on"].value()))
    rig = lensed_rig.rig_document(group)
    want = [key for key, _, _ in lnuke.LAYER_ROWS if key != "plate" and lnuke.row_on(rig, key)] + [key for key, _, _ in lnuke.SECTION_ROWS if lnuke.row_on(rig, key) or key in look["rowsOn"]]
    need(_rows_on() == want, "rows on in a new node: %s, want %s" % (_rows_on(), want))
    need(all(lensed_rig.value(group, path) is True for path in lnuke.ROW_SWITCHES["sensorResponse"]), "Sensor response is on without its three switches")
    need(group["plate_on"].value(), "the Plate row is off in a new node")
    need(group["plate_fit"].value() is bool(look["fitToPlate"]), "Fit to plate %s in a new node" % group["plate_fit"].value())
    need(group["manual_brightness"].value() == lnuke.MANUAL_SOURCE["intensity"] and group["manual_size"].value() == look["manualSizePx"], "manual source %s, %s" % (group["manual_brightness"].value(), group["manual_size"].value()))
    need(not lensed_rig.value(group, "depthOfField.enabled") and lensed_rig.value(group, "depthOfField.quality") == "medium", "depth of field %s at %s" % (lensed_rig.value(group, "depthOfField.enabled"), lensed_rig.value(group, "depthOfField.quality")))
    return "Sources on with the manual source, rows %s, Look and Layers on, Fit to plate on, depth of field off at medium" % ", ".join(want)


def lens_keeps_rows():
    before = _rows_on()
    group["halation_on"].setValue(True)
    lnuke.set_rig(group, "lookalike/leitz-thalia/leitz-thalia.70mm.json")
    on = _rows_on()
    need(set(on) == set(before) | {"halation"}, "rows on after a lens change: %s, before %s plus halation" % (on, before))
    group["halation_on"].setValue(False)
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    return "a lens change keeps the rows"


def shortcut_knobs():
    problems = []
    for name, path in (("dof_quality", "depthOfField.quality"), ("dof_vignetting", "depthOfField.compensateVignetting"), ("dof_distortion", "depthOfField.compensateDistortion"), ("dof_focus", "sensor.focusDistanceMm"), ("flare_output", "render.flareOutput"), ("plate_effects_output", "render.plateEffectsOutput"), ("max_sources", "sources.maxEmitters")):
        links = [k for k in group.allKnobs() if k.name() == name]
        if not links or links[0].Class() != "Link_Knob":
            problems.append("%s is not a link" % name)
            continue
        # A link's name reaches the knob it links to.
        target = group.knob(name)
        if target is None or target.name() != lnuke.rig_knob(path):
            problems.append("%s links to %s, want %s" % (name, target and target.name(), lnuke.rig_knob(path)))
        elif links[0].label() != lnuke.field_label(path):
            problems.append("%s label %r, want %r" % (name, links[0].label(), lnuke.field_label(path)))
    tabs, tab = {}, None
    for knob in group.allKnobs():
        if isinstance(knob, nuke.Tab_Knob):
            tab = knob.label()
        tabs[knob.name()] = tab
    for name in ("dof_quality", "dof_vignetting", "dof_distortion", "dof_focus", "flare_output", "plate_effects_output", "max_sources", "plate_info", "plate_fit", "condition_build", "condition_wear", "condition_seed"):
        if tabs.get(name) != "Lensed":
            problems.append("%s on the %s tab" % (name, tabs.get(name)))
    for name in ("flare_tint_on", "flare_tint", "rig_iris_blades"):
        if tabs.get(name) != "Flare":
            problems.append("%s on the %s tab" % (name, tabs.get(name)))
    if tabs.get("rig_lens_barrel_clearanceMm") != "Barrel and hood":
        problems.append("the barrel on the %s tab" % tabs.get("rig_lens_barrel_clearanceMm"))
    need(not problems, "; ".join(problems))
    return "Quality, Compensate vignetting, Compensate distortion, Focus distance, Flare output, Plate effects output, Max sources, the plate camera, and Build, Wear, and Seed on the Lensed tab; Flare tint and Iris on Flare; the barrel on Barrel and hood"


def no_metadata():
    group.setInput(0, gray)
    need(lnuke.plate_camera(group) is None, "a plate without metadata gave a camera")
    lnuke.update_plate_info(group)
    need("no camera metadata" in group["plate_info"].value(), "info %r" % group["plate_info"].value())
    need(not group["plate_fit"].enabled(), "Fit to plate is enabled without metadata")
    return group["plate_info"].value()


def reads_camera():
    group.setInput(0, meta)
    cam = lnuke.plate_camera(group)
    need(cam is not None, "no camera from the metadata")
    need(abs(cam["fovX"] - PLATE_FOV) < 0.01 and abs(cam["fovY"] - PLATE_FOV) < 0.01, "field of view %.4f by %.4f, want %.4f" % (cam["fovX"], cam["fovY"], PLATE_FOV))
    lnuke.update_plate_info(group)
    need(group["plate_fit"].enabled(), "Fit to plate is disabled with metadata")
    rec = lnuke.recommended_focal(group, cam)
    own = lensed_rig.rig_document(group)["sensor"]["width"]
    want = own / (2.0 * math.tan(math.radians(PLATE_FOV) / 2.0))
    need(rec is not None and abs(rec["infinity"] - want) < 0.01, "recommended %s, want %.3f mm" % (rec, want))
    need("Recommended focal length" in group["plate_info"].value(), "no recommendation in %r" % group["plate_info"].value())
    return "%.3f by %.3f deg; %s" % (cam["fovX"], cam["fovY"], group["plate_info"].value())


def _fit(on):
    group["plate_fit"].setValue(on)
    lnuke.knob_changed(group, group["plate_fit"])


def fits_plate():
    f = lnuke.frame_focal(group)
    need(f is not None, "the plugin has no LensedFrameFocal")
    lensed_rig.set_value(group, "sensor.focusDistanceMm", 400.0)
    before = lnuke.lens_fov(group)
    _fit(True)
    f = lnuke.frame_focal(group)
    width = lensed_rig.value(group, "sensor.width")
    plate = lensed_rig.value(group, "depthOfField.plateFocalMm")
    tan_x = math.tan(math.radians(PLATE_FOV) / 2.0)
    need(abs(lnuke.lens_fov(group) - PLATE_FOV) < 0.01, "frame %.4f deg at focus after the fit, plate %.4f" % (lnuke.lens_fov(group), PLATE_FOV))
    need(abs(width - 2.0 * f["focus"] * tan_x) < 1e-3, "sensor width %.4f, want %.4f" % (width, 2.0 * f["focus"] * tan_x))
    need(abs(plate - width / (2.0 * tan_x)) < 1e-3, "plate focal %.4f, want %.4f" % (plate, width / (2.0 * tan_x)))
    need(f["focus"] > f["efl"], "the focus focal length %.3f is not longer than the efl %.3f at 400 mm" % (f["focus"], f["efl"]))
    need("<font" not in group["plate_info"].value(), "info still flags a mismatch: %r" % group["plate_info"].value())
    return "frame %.2f deg before, %.3f after; sensor width %.3f mm, plate focal %.3f mm, focus focal %.3f against efl %.3f" % (before, lnuke.lens_fov(group), width, plate, f["focus"], f["efl"])


def fit_follows_focus():
    width = lensed_rig.value(group, "sensor.width")
    group[lnuke.rig_knob("sensor.focusDistanceMm")].setValue(5000.0)
    lnuke.knob_changed(group, group[lnuke.rig_knob("sensor.focusDistanceMm")])
    after = lensed_rig.value(group, "sensor.width")
    need(after < width, "sensor width %.4f at 5 m, %.4f at 400 mm" % (after, width))
    need(abs(lnuke.lens_fov(group) - PLATE_FOV) < 0.01, "frame %.4f deg at 5 m" % lnuke.lens_fov(group))
    return "sensor width %.3f mm at 400 mm, %.3f mm at 5 m" % (width, after)


def fit_hand_edit_and_off():
    knob = group[lnuke.rig_knob("depthOfField.plateFocalMm")]
    knob.setValue(80.0)
    lnuke.knob_changed(group, knob)
    need(not group["plate_fit"].value(), "Fit to plate stayed on after a hand edit")
    need(lensed_rig.value(group, "depthOfField.plateFocalMm") == 80.0, "plate focal %s after the hand edit" % lensed_rig.value(group, "depthOfField.plateFocalMm"))
    _fit(True)
    _fit(False)
    left = [p for p in lnuke.FIT_PATHS if lensed_rig.is_overridden(group, p)]
    need(not left, "overrides left after Fit to plate off: %s" % left)
    return "a hand edit of Plate focal switches the fit off; off removes the sensor width and plate focal overrides"


def fit_survives_app_return():
    import copy
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    own = lensed_rig.value(group, "sensor.width")
    _fit(True)
    fitted = lensed_rig.value(group, "sensor.width")
    rig = copy.deepcopy(lensed_rig.merged_rig(group))
    llink.apply_return(group, {"rig": rig, "link": {"lensEdited": True}})
    need(group["plate_fit"].value(), "Fit to plate went off after an answer that kept the fit")
    need(abs(lensed_rig.rig_document(group)["sensor"]["width"] - own) < 1e-9, "the returned rig file holds width %s, the lens %s" % (lensed_rig.rig_document(group)["sensor"]["width"], own))
    need(abs(lensed_rig.value(group, "sensor.width") - fitted) < 1e-3, "the fit width %s after the answer, %s before" % (lensed_rig.value(group, "sensor.width"), fitted))
    _fit(False)
    need(abs(lensed_rig.value(group, "sensor.width") - own) < 1e-9, "width %s after Fit to plate off, the lens %s" % (lensed_rig.value(group, "sensor.width"), own))
    _fit(True)
    rig = copy.deepcopy(lensed_rig.merged_rig(group))
    rig["sensor"]["width"] = 30.0
    llink.apply_return(group, {"rig": rig, "link": {"lensEdited": True}})
    need(not group["plate_fit"].value(), "Fit to plate stayed on after the app changed the width")
    need(abs(lensed_rig.value(group, "sensor.width") - 30.0) < 1e-9, "width %s after the app set 30" % lensed_rig.value(group, "sensor.width"))
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    # A lens chosen in the app keeps Fit to plate on and is fitted again.
    _fit(True)
    other_name = "summicron-1976.50mm.json"
    with open(os.path.join(lnuke.lenses_dir(), other_name), encoding="utf-8") as fh:
        other = json.load(fh)
    rig = copy.deepcopy(lensed_rig.merged_rig(group))
    rig.update(name=other["name"], lens=other["lens"], meta=dict(other.get("meta") or {}, file=other_name))
    rig["sensor"]["width"] = other["sensor"]["width"]
    llink.apply_return(group, {"rig": rig, "link": {"lensEdited": True}})
    need(group["plate_fit"].value(), "Fit to plate went off after a lens chosen in the app")
    need(abs(lnuke.lens_fov(group) - PLATE_FOV) < 0.01, "frame %.4f deg after a lens chosen in the app, plate %.4f" % (lnuke.lens_fov(group), PLATE_FOV))
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    return "an answer that kept the fit keeps the lens's %.4g mm in the rig file and the fit's %.4g mm as the override; one that set 30 mm switches the fit off and keeps 30; a lens chosen in the app is fitted again" % (own, fitted)


def rows_switch_sections_on():
    lnuke.set_rig(group, "lookalike/leitz-thalia/leitz-thalia.70mm.json")
    lensed_rig.clear_all(group)
    problems = []
    for key in ("noise", "grain", "edgeScatter", "sensorResponse"):
        knob = group[key + "_on"]
        knob.setValue(False)
        knob.setValue(True)
        lnuke.knob_changed(group, knob)
        merged = lensed_rig.merged_rig(group)
        problems += ["%s off after its row" % path for path in lnuke.ROW_SWITCHES[key] if lnuke._rig_value(merged, path) is not True]
    knob = group["contamination_on"]
    knob.setValue(True)
    lnuke.knob_changed(group, knob)
    if not lnuke.row_on(lensed_rig.merged_rig(group), "contamination") or group["condition_wear"].value() != lnuke.CONTAMINATION_WEAR:
        problems.append("contamination off or not at the wear %s after its row" % lnuke.CONTAMINATION_WEAR)
    rig = llink.build_scene(group, None)["rig"]
    for key in ("noise", "grain", "edgeScatter", "contamination", "sensorResponse"):
        if not lnuke.row_on(rig, key):
            problems.append("the link file has %s off" % key)
    for key in ("noise", "grain", "edgeScatter", "contamination", "sensorResponse"):
        group[key + "_on"].setValue(False)
    lensed_rig.clear_all(group)
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    need(not problems, "; ".join(problems))
    return "Noise, Grain, Edge scatter, Sensor response (all three switches), and Contamination switch their sections on in the rig and the link file"


def condition_presets():
    import lensed_condition as lcond
    lnuke.set_rig(group, "lookalike/leitz-thalia/leitz-thalia.70mm.json")
    group["condition_seed"].setValue(7)
    lnuke.knob_changed(group, group["condition_seed"])
    group["condition_build"].setValue("standard")
    lnuke.knob_changed(group, group["condition_build"])
    doc = lensed_rig.merged_rig(group)
    need(lcond.build_of(doc, 7) == "standard", "the rig reads %s after Build standard" % lcond.build_of(doc, 7))
    need(group["edgeScatter_on"].value(), "the Edge scatter row is off after a build with a rim finish")
    group["condition_wear"].setValue("worn")
    lnuke.knob_changed(group, group["condition_wear"])
    doc = lensed_rig.merged_rig(group)
    need(lcond.wear_of(doc, 7) == "worn", "the rig reads %s after Wear worn" % lcond.wear_of(doc, 7))
    need(group["contamination_on"].value(), "the Contamination row is off after Wear worn")
    group["condition_seed"].setValue(8)
    lnuke.knob_changed(group, group["condition_seed"])
    doc = lensed_rig.merged_rig(group)
    need(lcond.build_of(doc, 8) == "standard" and lcond.wear_of(doc, 8) == "worn", "seed 8 reads %s and %s" % (lcond.build_of(doc, 8), lcond.wear_of(doc, 8)))
    count = len(doc["lens"]["surfaces"])
    lnuke.set_rig(group, lnuke.DEFAULT_RIG)
    doc = lensed_rig.merged_rig(group)
    own = len(lensed_rig.rig_document(group)["lens"]["surfaces"])
    need(len(doc["lens"]["surfaces"]) == own, "the surface list has %d surfaces after a lens change, the lens %d" % (len(doc["lens"]["surfaces"]), own))
    need(lcond.build_of(doc, 8) == "standard", "the new lens reads %s" % lcond.build_of(doc, 8))
    need(group["condition_build"].value() == "standard" and group["condition_wear"].value() == "worn", "menus %s and %s" % (group["condition_build"].value(), group["condition_wear"].value()))
    lnuke.reset_to_lens(group)
    need(group["condition_build"].value() == lcond.build_of(lensed_rig.rig_document(group), int(group["condition_seed"].value())), "Build %s after Reset to lens" % group["condition_build"].value())
    for key in ("edgeScatter", "contamination"):
        group[key + "_on"].setValue(False)
    return "Build standard and Wear worn at seed 7, reseeded to 8, carried to a lens of %d surfaces from one of %d, cleared by Reset to lens" % (own, count)


def link_sections():
    group["sources_on"].setValue(True)
    for key in ("ghosts", "starburst", "glare", "bloom"):
        group[key + "_on"].setValue(key == "bloom")
    scene = llink.build_scene(group, None)
    rig = scene["rig"]
    problems = []
    for key, path in (("ghosts", "render.ghosts"), ("starburst", "starburst.enabled"), ("glare", "glare.enabled"), ("bloom", "sensor.bloom.enabled")):
        value = lnuke._rig_value(rig, path)
        if value is not bool(group[key + "_on"].value()):
            problems.append("%s %s with the row %s" % (path, value, group[key + "_on"].value()))
    need(scene["emitters"]["enabled"] is True, "emitters.enabled %s with Sources on" % scene["emitters"]["enabled"])
    need(not problems, "; ".join(problems))
    return "ghosts, starburst, and glare off and bloom on, as the rows"


def karma_depth():
    import lensed_nuke_focus as focus
    if "depth_extra" not in nuke.layers():
        nuke.Layer("depth_extra", ["depth_extra.z"])
    add = nuke.nodes.AddChannels(channels="depth_extra")
    add.setInput(0, meta)
    group.setInput(0, add)
    try:
        slot = focus._slots(group)[0]
        need(slot["channel"] == "depth_extra.z" and slot["source"] == "the Source", "slot %s from %s" % (slot["channel"], slot["source"]))
    finally:
        group.setInput(0, meta)
        nuke.delete(add)
    return "the Source's depth_extra.z is its depth"


check("a new node starts with the first look", new_node_defaults)
check("a lens change keeps the rows", lens_keeps_rows)
check("the Lensed tab holds the quality, focus, and output knobs", shortcut_knobs)
check("a plate without camera metadata says so", no_metadata)
check("the plate camera's field of view comes from the metadata", reads_camera)
check("Fit to plate gives the frame at focus the plate's field of view", fits_plate)
check("Fit to plate follows the focus", fit_follows_focus)
check("a hand edit switches Fit to plate off, and off removes its overrides", fit_hand_edit_and_off)
check("an answer from the app keeps the lens's own values under Fit to plate", fit_survives_app_return)
check("a row the plugin only switches off switches its section on", rows_switch_sections_on)
check("Build, Wear, and Seed write the condition and follow the lens", condition_presets)
check("the link file's sections follow the layer rows", link_sections)
check("a Source with Karma's depth, read by Nuke as depth_extra.z, gives its depth", karma_depth)

failed = results.count(False)
print("SUMMARY %d passed, %d failed" % (results.count(True), failed))
sys.exit(1 if failed else 0)
