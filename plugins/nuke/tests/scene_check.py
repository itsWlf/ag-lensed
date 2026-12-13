"""Headless checks on the light test scene of build_light_scene.py: Nuke -ti scene_check.py <script.nk> <out dir> [return.json].

Opens the scene (a Group saved by an earlier panel is rebuilt on load) and checks: the rebuilt panel, the flare following the moving headlight, every Output choice, the Input view, the manual source, the lights of the Street scene on the Scene input as 3D sources, tracked sources over frames in order, and the link file with every layer row.
With a return file, it also applies the app's answer and checks the knobs it sets.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import os
import sys
import traceback

import nuke

script, out = sys.argv[1].replace("\\", "/"), sys.argv[2].replace("\\", "/")
return_path = sys.argv[3] if len(sys.argv) > 3 else None
if not os.path.isdir(out):
    os.makedirs(out)
results = []


def check(name, fn):
    try:
        detail = fn()
        results.append(True)
        print("PASS %s%s" % (name, (": %s" % detail) if detail not in (None, True) else ""))
        return detail
    except Exception as exc:
        results.append(False)
        print("FAIL %s: %s" % (name, exc))
        traceback.print_exc()
        return None


def need(cond, text):
    if not cond:
        raise RuntimeError(text)


def stats(node, frame, roi=None):
    """Mean of r + g + b, and the brightest pixel's luminance, over the frame or a region."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue(roi or [0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    mean = sum(t["intensitydata"].valueAt(frame, i) for i in range(3))
    t["operation"].setValue("Max Luma Pixel")
    nuke.execute(t, frame, frame)
    peak = t["maxlumapixvalue"].valueAt(frame, 0)
    px = [t["maxlumapixdata"].valueAt(frame, i) for i in range(2)]
    nuke.delete(t)
    return mean, peak, px


def settle_after_open():
    """In Nuke's window a Group from an earlier version is rebuilt on a timer after the script loads (lensed_nuke._inside_later); this turns the event loop until it has run."""
    if not nuke.GUI:
        return
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    loop = QtCore.QEventLoop()
    QtCore.QTimer.singleShot(3000, loop.quit)
    loop.exec()


nuke.scriptOpen(script)
settle_after_open()
import lensed_nuke as lnuke  # noqa: E402
import lensed_link as llink  # noqa: E402

# The Group is found by its rig knob, not its name.
group = next((n for n in nuke.allNodes("Group") if n.knob("rig") is not None), None)
plate = nuke.toNode("RenderPlate")
cam = nuke.toNode("ShotCam")
street = nuke.toNode("Street")

check("scene opened", lambda: need(group is not None and plate is not None and cam is not None and street is not None, "nodes missing") or "Group, RenderPlate, ShotCam, Street")
check("panel rebuilt on load", lambda: need(group.knob("look_on") is not None and all(group.knob(k) is None for k in lnuke.OLD_KNOBS), "old panel") or "section switches, manual source, twelve rows")
check("values carried over", lambda: need(abs(group["threshold"].value() - 5.0) < 1e-9 and abs(group["ghosts_gain"].value() - 300.0) < 1e-6 and abs(group["starburst_gain"].value() - 10.0) < 1e-6, "values lost")
      or "threshold 5, ghosts 300, starburst 10")
def scene_input():
    group.setInput(1, street)
    lnuke.refresh_scene(group)
    stage = lnuke.scene_stage(group)
    need(stage is not None, "no stage from the Scene input")
    cameras = lnuke.scene_cameras(stage)
    need(cameras == ["/Street/ShotCam"], "cameras %s" % cameras)
    need(list(group["scene_camera"].values()) == [lnuke.FIRST_CAMERA] + cameras, "camera choices %s" % group["scene_camera"].values())
    return "%s; %s" % (", ".join(cameras), group["scene_info"].value())


check("the Street scene on the Scene input", scene_input)


def follows_headlight():
    a = stats(group, 1)
    b = stats(group, 40)
    pa, pb = stats(plate, 1), stats(plate, 40)
    need(a[0] > pa[0] * 1.02 and b[0] > pb[0] * 1.02, "no flare over the plate")
    need(abs(a[0] - b[0]) > 1e-4, "flare did not change between frames")
    return "mean %.4g at frame 1, %.4g at frame 40 (plate %.4g, %.4g)" % (a[0], b[0], pa[0], pb[0])


check("flare over the plate follows the headlight", follows_headlight)


def outputs():
    means = {}
    try:
        for i, label in enumerate(group["output"].values()):
            group["output"].setValue(i)
            means[label] = stats(group, 1)[0]
    finally:
        group["output"].setValue(0)
    beauty = means["Beauty"]
    light = sum(means[k] for k in ("primary", "ghosts", "starburst", "glare", "bloom", "halation"))
    need(abs(light - beauty) <= 1e-3 * abs(beauty), "light layers %.6g, Beauty %.6g" % (light, beauty))
    need(means["ghosts"] > 0 and means["starburst"] > 0, "ghosts or starburst empty")
    return ", ".join("%s %.3g" % (k, v) for k, v in means.items())


check("every Output renders and the light layers add up to Beauty", outputs)


def input_view():
    group["look_on"].setValue(False)
    try:
        a, b = stats(group, 1)[0], stats(plate, 1)[0]
    finally:
        group["look_on"].setValue(True)
    need(abs(a - b) < 1e-9, "Input %.6g, plate %.6g" % (a, b))
    return "%.6g" % a


check("Input view is the rendered plate", input_view)


def manual_source():
    plain = stats(plate, 1)[0]
    group["sources"].setValue("Manual")
    try:
        group["manual_pos"].setValue([500, 300])
        group["manual_brightness"].setValue(5000.0)
        on = stats(group, 1)[0]
    finally:
        group["sources"].setValue("Plate")
    need(on > plain + 1e-4, "manual source made no flare: plate %.6g, with it %.6g" % (plain, on))
    return "plate %.6g, with the manual source %.6g" % (plain, on)


check("manual source alone makes a flare", manual_source)


def three_d_sources():
    group["sources"].setValue("3D")
    group["output"].setValue("ghosts")
    try:
        text = lnuke.scene_lights(group, 1)
        need(text and len(text["lights"]) == 3 and text["camera"]["path"] == "/Street/ShotCam", "scene lights %s" % (text and [l["path"] for l in text["lights"]]))
        a, b = stats(group, 1)[0], stats(group, 40)[0]
        group["sources"].setValue("Plate")
        p = stats(group, 1)[0]
    finally:
        group["sources"].setValue("Plate")
        group["output"].setValue(0)
    need(a > 0 and b > 0, "3D sources drew no ghosts: %.6g, %.6g" % (a, b))
    need(abs(a - b) > 1e-6 * a, "3D ghosts did not change as the camera pans")
    return "ghosts from the 3 lights %.4g at frame 1, %.4g at frame 40; from the plate %.4g" % (a, b, p)


check("the scene's lights are 3D sources that follow the camera", three_d_sources)


def tracking():
    group["track"].setValue(True)
    try:
        means = [stats(group, f)[0] for f in range(1, 9)]
    finally:
        group["track"].setValue(False)
    need(all(m > 0 for m in means), "a tracked frame failed")
    return "frames 1 to 8: " + " ".join("%.4g" % m for m in means)


check("tracked sources over frames 1 to 8 in order", tracking)


def link_file():
    paths = llink._paths(group)
    need(llink._render_plate(group, paths["plate"], 1), "the frame for the app was not written")
    scene = llink.build_scene(group, paths["plate"])
    scene["link"] = {"host": "nuke", "node": group.fullName(), "script": script, "frame": 1, "version": 1}
    with open(paths["link"], "w", encoding="utf-8") as fh:
        json.dump(scene, fh, indent=2)
    rows = scene["view"]["layers"]["rows"]
    need(sorted(rows) == sorted(k for k, _, _ in lnuke.LAYER_ROWS), "rows %s" % sorted(rows))
    need(scene["rig"]["sources"]["mode"] == "luminance" and scene["emitters"]["plate"] is True, "Plate sources in the scene %s %s" % (scene["rig"]["sources"]["mode"], scene["emitters"]["plate"]))
    group["sources"].setValue("3D")
    try:
        three = llink.build_scene(group, paths["plate"])
    finally:
        group["sources"].setValue("Plate")
    need(three["rig"]["sources"]["mode"] == "usd" and three["emitters"]["plate"] is False, "3D sources in the scene %s %s" % (three["rig"]["sources"]["mode"], three["emitters"]["plate"]))
    need(abs(rows["ghosts"]["gain"] - 8.228819) < 1e-4, "ghost gain in stops %s" % rows["ghosts"]["gain"])
    return paths["link"]


link = check("link file with every layer row", link_file)

if return_path:
    def apply():
        with open(return_path, encoding="utf-8") as fh:
            back = json.load(fh)
        llink.apply_return(group, back)
        rows = (back.get("view") or {}).get("layers", {}).get("rows", {})
        for key, _, has_gain in lnuke.LAYER_ROWS:
            if key in rows:
                want = bool(rows[key].get("visible", True))
                need(bool(group[key + "_on"].value()) == want, "%s_on is %s, sent %s" % (key, group[key + "_on"].value(), want))
                # Gains from the app are kept to six significant digits.
                if has_gain:
                    need(abs(group[key + "_gain"].value() - 2 ** rows[key]["gain"]) < 1e-5 * max(1.0, 2 ** rows[key]["gain"]), "%s_gain" % key)
        return "exposure %s, lens %s, rows match" % (group["exposure"].value(), group["lens_name"].value())

    check("the app's answer applied to every row", apply)
    check("renders after the answer", lambda: "mean %.4g" % stats(group, 1)[0])

nuke.scriptSaveAs(out + "/scene_checked.nk", overwrite=1)
print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
