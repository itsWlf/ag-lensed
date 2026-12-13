"""Headless checks of the Lensed node's lens dropdown, flare tint, contamination section, Plate + 3D sources, scene light rows, plate colorspace tag, and USD camera units: Nuke -ti features_check.py <out dir>.

A 3D scene is handed to the plugin as the JSON of usd.py lights_and_camera on an in memory stage, through a TCL python call as the Group's own Scene lights are.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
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


def channels(node, frame=1):
    """Mean of r, g, and b over the frame, from CurveTool."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue([0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    v = [t["intensitydata"].valueAt(frame, i) for i in range(3)]
    nuke.delete(t)
    return v


def mean(node, frame=1):
    return sum(channels(node, frame))


nuke.scriptClear()
import lensed_link  # noqa: E402
import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402

fmt = nuke.addFormat("1920 1080 1 lensed_features_hd")
base = nuke.nodes.Constant(color=0)
base["format"].setValue(fmt)
# A bright disc at the frame center, the direction (0, 0, -1).
disc = nuke.nodes.Radial()
disc["area"].setValue([952, 532, 968, 548])
disc["color"].setValue(200)
disc["softness"].setValue(0)
disc.setInput(0, base)
for n in nuke.allNodes():
    n.setSelected(False)
disc.setSelected(True)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
group["threshold"].setValue(2.5)
inner = lnuke._inner(group)

# ---- Lens dropdown ----
choice = group["lens_choice"]
labels = list(choice.values())
check("Lens dropdown lists the library and Edited in Lensed", len(labels) > 10 and labels[-1] == lnuke.EDITED_LABEL, "%d entries" % len(labels))
check("Lens dropdown shows the Group's lens", choice.value() == lnuke._entry_for_rel(group["rig"].value())["label"], choice.value())
other = next(e for e in lnuke.library() if e["rel"] != group["rig"].value() and "anamorphic" not in e["label"].lower())
choice.setValue(other["label"])
lnuke.knob_changed(group, choice)
check("choosing a lens sets the rig", group["rig"].value() == other["rel"] and inner["rigFile"].value().endswith(other["rel"]), group["rig"].value())
edited = os.path.join(out, "edited.rig.json").replace("\\", "/")
with open(lnuke.rig_path(group), encoding="utf-8") as fh:
    rig = json.load(fh)
rig["name"] = "Edited lens"
with open(edited, "w", encoding="utf-8") as fh:
    json.dump(rig, fh)
lnuke.set_rig_file(group, edited)
check("a rig file from the app shows as Edited in Lensed", choice.value() == lnuke.EDITED_LABEL, choice.value())
choice.setValue(lnuke._entry_for_rel(lnuke.DEFAULT_RIG)["label"])
lnuke.knob_changed(group, choice)
check("a library lens replaces the rig file", group["rig_file"].value() == "" and group["rig"].value() == lnuke.DEFAULT_RIG, group["rig"].value())

# ---- Flare tint ----
group["output"].setValue("ghosts")
plain = channels(group)
group["flare_tint_on"].setValue(True)
group["flare_tint"].setValue([1.0, 0.0, 0.5])
tinted = channels(group)
check("flare tint multiplies the ghosts per channel", plain[1] > 0 and abs(tinted[0] - plain[0]) < 1e-6 * max(1.0, plain[0]) and tinted[1] < 1e-9 and abs(tinted[2] - 0.5 * plain[2]) < 1e-6 * max(1.0, plain[2]),
      "%s to %s" % (plain, tinted))
group["output"].setValue("plate")
plate_tinted = channels(group)
group["flare_tint_on"].setValue(False)
plate_plain = channels(group)
check("flare tint leaves the plate", plate_plain[1] > 0 and all(abs(a - b) < 1e-9 for a, b in zip(plate_tinted, plate_plain)), "%s %s" % (plate_tinted, plate_plain))
group["output"].setValue("Composite")

# ---- Contamination ----
labels = list(group["contamination_preset"].values())
check("contamination presets on the node", labels[0] == "clean" and labels[-1] == lnuke.CUSTOM_PRESET and len(labels) >= 8, " ".join(labels))
check("a library lens reads as clean", group["contamination_preset"].value() == "clean", group["contamination_preset"].value())
group["output"].setValue("contamination")
clean = mean(group)
group["contamination_preset"].setValue("dusty")
lnuke.knob_changed(group, group["contamination_preset"])
ov = lensed_rig.overrides(group)
check("a preset writes the contamination overrides", ov.get("contamination", {}).get("front", {}).get("dust", {}).get("enabled") is True and group["contamination_on"].value(), json.dumps(ov.get("contamination", {}).get("front", {}).get("dust")))
check("the preset's fields show on the node", group["cont_front_dust_enabled"].value() and abs(group["cont_front_dust_level"].value() - 2000) < 1e-9 and group["cont_rear_dust_enabled"].value())
dusty = mean(group)
check("the preset reaches the render", dusty > clean + 1e-9, "%.6g to %.6g" % (clean, dusty))
group["cont_front_dust_level"].setValue(1500)
lnuke.knob_changed(group, group["cont_front_dust_level"])
check("an edited field is an override and reads as custom", lensed_rig.overrides(group)["contamination"]["front"]["dust"]["level"] == 1500 and group["contamination_preset"].value() == lnuke.CUSTOM_PRESET,
      group["contamination_preset"].value())
group["contamination_preset"].setValue("clean")
lnuke.knob_changed(group, group["contamination_preset"])
check("clean switches every component off", not group["cont_front_dust_enabled"].value() and not group["contamination_on"].value())
group["output"].setValue("ghosts")

# ---- Plate + 3D ----
check("Sources has Plate + 3D last", list(group["sources"].values()) == ["Plate", "3D", "Manual", lnuke.HYBRID], str(group["sources"].values()))
from pxr import Gf, Usd, UsdGeom, UsdLux  # noqa: E402


def scene(lights):
    """lights_and_camera of a centimeter stage with a camera at the origin looking down -z and a sphere light at each position."""
    stage = Usd.Stage.CreateInMemory()
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    UsdGeom.Camera.Define(stage, "/cam").GetFocalLengthAttr().Set(50.0)
    for i, p in enumerate(lights):
        light = UsdLux.SphereLight.Define(stage, "/light%d" % i)
        light.AddTranslateOp().Set(Gf.Vec3d(*p))
        light.GetRadiusAttr().Set(0.3)
        light.GetIntensityAttr().Set(2000.0)
    return lnuke._usd().lights_and_camera(stage, "/cam", None)


import builtins  # noqa: E402

renders = [0]


def render_with(sources, lights):
    """The ghost layer's mean with Sources set and the scene's lights at the given positions handed to the plugin."""
    builtins.LENSED_TEST_SCENE = json.dumps(scene(lights)) if lights is not None else ""
    group["sources"].setValue(sources)
    lnuke._show_sources(group)
    # Trailing spaces, which the JSON reader skips, make each text new, so Nuke renders again.
    renders[0] += 1
    inner["sceneLights"].setValue("[python {__import__('builtins').LENSED_TEST_SCENE}]" + " " * renders[0])
    return mean(group)


center, far = (0.0, 0.0, -100.0), (30.0, 0.0, -100.0)
# The scene camera sizes the sensor, so the plate alone is rendered through the same camera, with no lights.
plate_only = render_with(lnuke.HYBRID, [])
scene_center = render_with("3D", [center])
scene_far = render_with("3D", [far])
both_far = render_with(lnuke.HYBRID, [far])
both_center = render_with(lnuke.HYBRID, [center])
check("3D lights alone draw", scene_center > 0 and scene_far > 0, "center %.6g far %.6g" % (scene_center, scene_far))
check("Plate + 3D adds a scene light away from the plate's sources", abs(both_far - (plate_only + scene_far)) < 0.02 * (plate_only + scene_far), "%.6g vs %.6g + %.6g" % (both_far, plate_only, scene_far))
check("Plate + 3D drops the plate source a scene light stands for", abs(both_center - scene_center) < 0.02 * scene_center, "%.6g vs 3D alone %.6g, plate alone %.6g" % (both_center, scene_center, plate_only))
shown = tuple(name for name in ("threshold", "scene_camera", "manual_pos") if group[name].visible())
check("Plate + 3D shows the knobs of Plate and 3D", shown == ("threshold", "scene_camera"), str(shown))

# ---- Lens fit ----
# A light at (10, 0, -100) cm seen by a 25 mm camera of aperture 20.955 mm, through the 50 mm default lens.
# The starburst layer's peak is the light's image: Fit to camera puts it at the camera's projection, Physical moves it by the ratio of the lens's focal length to the camera's.
fit_scene = scene([(10.0, 0.0, -100.0)])
fit_scene["camera"]["focalLengthMm"] = 25.0
fit_scene["camera"]["horizontalApertureMm"] = 20.955
check("Lens fit lists Fit to camera and Physical, shown with the 3D knobs",
      list(group["lens_fit"].values()) == ["Fit to camera", "Physical"] and "lens_fit" in lnuke.SOURCE_KNOBS["3D"] and "lens_fit" in lnuke.SOURCE_KNOBS[lnuke.HYBRID], str(group["lens_fit"].values()))
check("the plugin's lens fit follows the knob", inner.knob("cameraFit") is not None and inner["cameraFit"].value() == "Fit to camera")
builtins.LENSED_TEST_SCENE = json.dumps(fit_scene)
group["scene_aperture"].setValue(20.955)
group["scene_focal"].setValue(25.0)
group["output"].setValue("starburst")
group["sources"].setValue("3D")
lnuke._show_sources(group)


def light_x():
    """Offset in pixels of the starburst layer's peak from the frame center, the light's image."""
    renders[0] += 1
    inner["sceneLights"].setValue("[python {__import__('builtins').LENSED_TEST_SCENE}]" + " " * renders[0])
    mean(group)
    best = (0.0, None)
    for x in range(group.width()):
        for y in (group.height() // 2 - 1, group.height() // 2):
            v = sum(group.sample(c, x + 0.5, y + 0.5) for c in ("red", "green", "blue"))
            if v > best[0]:
                best = (v, x + 0.5)
    return None if best[1] is None else best[1] - group.width() / 2.0


group["lens_fit"].setValue("Fit to camera")
lnuke.knob_changed(group, group["lens_fit"])
fit_x = light_x()
group["lens_fit"].setValue("Physical")
lnuke.knob_changed(group, group["lens_fit"])
physical_x = light_x()
expected = 25.0 * 0.1 / 20.955 * fmt.width()
check("Fit to camera puts the light at the camera's projection for a lens of another focal length",
      fit_x is not None and abs(abs(fit_x) - expected) < 0.05 * expected, "%s px vs %.1f" % (fit_x, expected))
check("Physical moves the light by the ratio of the focal lengths",
      fit_x is not None and physical_x is not None and abs(abs(physical_x) / abs(fit_x) - 2.0) < 0.1, "%s px vs %s px, ratio %s" % (physical_x, fit_x, (abs(physical_x) / abs(fit_x)) if fit_x else None))
# The camera's focal length changes between two renders with no refresh_scene: the flare follows the scene lights' camera.
group["lens_fit"].setValue("Fit to camera")
lnuke.knob_changed(group, group["lens_fit"])
fit_scene["camera"]["focalLengthMm"] = 50.0
builtins.LENSED_TEST_SCENE = json.dumps(fit_scene)
moved_x = light_x()
expected_50 = 50.0 * 0.1 / 20.955 * fmt.width()
check("the flare follows the scene camera's focal length at render time", moved_x is not None and abs(abs(moved_x) - expected_50) < 0.05 * expected_50, "%s px vs %.1f" % (moved_x, expected_50))
group["lens_fit"].setValue("Physical")
lnuke.knob_changed(group, group["lens_fit"])
physical_rig = lensed_link.build_scene(group, None)["rig"]
check("the link writes camera.fit", physical_rig["camera"]["fit"] == "physical", str(physical_rig["camera"]))
group["lens_fit"].setValue("Fit to camera")
lensed_link.apply_return(group, {"rig": physical_rig, "link": {"lensEdited": False}})
check("camera.fit from the app comes back to the knob", group["lens_fit"].value() == "Physical", group["lens_fit"].value())
group["lens_fit"].setValue("Fit to camera")
group["output"].setValue("ghosts")

# ---- Scene light rows ----
data = scene([center, far])
lnuke._fill_light_rows(group, data["lights"])
check("a row per scene light", group["scene_light1"].visible() and group["scene_light2"].visible() and not group["scene_light3"].visible()
      and "/light0" in group["scene_light1"].label(), group["scene_light1"].label())
group["scene_light1"].setValue(False)
lnuke.knob_changed(group, group["scene_light1"])
group["scene_light2_gain"].setValue(4.0)
lnuke.knob_changed(group, group["scene_light2_gain"])
selection = json.loads(inner["sceneLightSelection"].value())
check("a row's switch and gain reach the plugin", selection.get("/light0", {}).get("enabled") is False and selection.get("/light1", {}).get("gain") == 4.0, inner["sceneLightSelection"].value())
off = render_with("3D", [center])
check("a light switched off on its row draws nothing", off < 1e-6 * max(1.0, scene_center), "%.6g, on %.6g" % (off, scene_center))
link_rig = lensed_link.build_scene(group, None)["rig"]
check("the link carries the rows' choices", link_rig["sources"]["usd"]["lights"]["/light0"]["enabled"] is False)
lnuke.set_light_selection(group, {"/light0": {"enabled": True, "gain": 2.0}})
check("choices from the app come back to the rows", group["scene_light1"].value() and abs(group["scene_light1_gain"].value() - 2.0) < 1e-9)

# ---- USD camera units ----
stage = Usd.Stage.CreateInMemory()
cam = UsdGeom.Camera.Define(stage, "/cam")
cam.GetFocalLengthAttr().Set(0.32)
cam.GetHorizontalApertureAttr().Set(0.20955)
meters = lnuke._usd().lights_and_camera(stage, "/cam", None, scene_unit_mm=1000.0)["camera"]
check("the bundle's USD reader takes the lens values in tenths of a scene unit", abs(meters["focalLengthMm"] - 32.0) < 1e-6 and abs(meters["horizontalApertureMm"] - 20.955) < 1e-6,
      "%s mm, %s mm" % (meters["focalLengthMm"], meters["horizontalApertureMm"]))

# ---- Plate colorspace ----
group["colorspace"].setValue(1)
path = os.path.join(out, "tagged.plate.exr").replace("\\", "/")
if os.path.isfile(path):
    os.remove(path)
lensed_link._render_plate(group, path, 1)
read = nuke.nodes.Read(file=path)
tag = read.metadata().get("exr/lensedColorspace")
check("the link's plate EXR names its colorspace", tag == "acescg", str(tag))
check("ACEScg is the default for an unknown working space", lnuke.COLORSPACES[1] == "ACEScg")

# ---- Panel rebuild ----
# A Group of an earlier version is rebuilt on load; the rebuild must get past the Show tracks link (group.knob gives the plugin's knob it links to) and the closed Contamination group.
group["exposure"].setValue(1.25)
group["scene_light2_gain"].setValue(3.0)
try:
    lnuke._rebuild_panel(group)
    rebuilt = None
except Exception as exc:
    rebuilt = str(exc)
names = [k.name() for k in group.allKnobs()]
twice = sorted(set(n for n in names if n and names.count(n) > 1))
check("a current panel rebuilds in place", rebuilt is None and all(group.knob(k) is not None for k in lnuke.CURRENT_KNOBS) and not twice, rebuilt or ("twice: %s" % twice if twice else ""))
check("the rebuild keeps the values", abs(group["exposure"].value() - 1.25) < 1e-9 and abs(group["scene_light2_gain"].value() - 3.0) < 1e-9)

print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
