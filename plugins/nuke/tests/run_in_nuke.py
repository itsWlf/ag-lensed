"""Headless checks of the Lensed Nuke panel and the app link, run with: Nuke.exe -ti run_in_nuke.py <plate.exr | synthetic> <out dir> [return.json]

Expects NUKE_PATH to include plugins/nuke and OFX_PLUGIN_PATH (and NUKE_PATH) to include the folder holding lensed.ofx.bundle.
Without a return file it builds the Group, renders, and writes a link file; with one it also applies the return and renders again.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import os
import sys
import traceback

import nuke

plate, out = sys.argv[1].replace("\\", "/"), sys.argv[2].replace("\\", "/")
return_path = sys.argv[3] if len(sys.argv) > 3 else None
results = []


def check(name, fn):
    try:
        detail = fn()
        results.append(True)
        print("PASS %s%s" % (name, (": %s" % detail) if detail else ""))
        return detail
    except Exception as exc:
        results.append(False)
        print("FAIL %s: %s" % (name, exc))
        traceback.print_exc()
        return None


def pixel_sum(path):
    """Mean of r + g + b over the frame, from CurveTool's Avg Intensities."""
    r = nuke.nodes.Read(file=path)
    r["raw"].setValue(True)
    stats = nuke.nodes.CurveTool()
    stats["operation"].setValue("Avg Intensities")
    stats["ROI"].setValue([0, 0, r.width(), r.height()])
    stats.setInput(0, r)
    nuke.execute(stats, 1, 1)
    value = [stats["intensitydata"].valueAt(1, i) for i in range(3)]
    nuke.delete(stats)
    nuke.delete(r)
    return sum(value)


def synthetic_plate(path):
    """A black 1920 x 1080 frame with one small disc of value 200 off center, written as a float EXR."""
    fmt = nuke.addFormat("1920 1080 1 lensed_test_hd")
    black = nuke.nodes.Constant(color=0)
    black["format"].setValue(fmt)
    disc = nuke.nodes.Radial()
    disc["area"].setValue([1300, 700, 1316, 716])
    disc["color"].setValue(200)
    disc["softness"].setValue(0)
    disc.setInput(0, black)
    render(disc, path)
    nuke.delete(disc)
    nuke.delete(black)
    return path


def render(node, path):
    w = nuke.nodes.Write(file=path, file_type="exr")
    w.setInput(0, node)
    w["channels"].setValue("rgb")
    w["datatype"].setValue("32 bit float")
    if "raw" in w.knobs():
        w["raw"].setValue(True)
    nuke.execute(w, 1, 1)
    nuke.delete(w)
    return path


if not os.path.isdir(out):
    os.makedirs(out)
nuke.scriptClear()
nuke.root()["first_frame"].setValue(1)
nuke.root()["last_frame"].setValue(1)
script = out + "/shot.nk"
nuke.scriptSaveAs(script, overwrite=1)

if plate == "synthetic":
    plate = synthetic_plate(out + "/plate.exr")

import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402
import lensed_link as llink  # noqa: E402

check("Nuke version", lambda: nuke.NUKE_VERSION_STRING)
check("plugin bundle on the plugin path", lambda: lnuke.bundle_dir() or (_ for _ in ()).throw(RuntimeError("bundle not found on nuke.pluginPath()")))
check("lens library", lambda: "%d rigs" % len(lnuke.library()) if lnuke.library() else (_ for _ in ()).throw(RuntimeError("empty")))

read = nuke.nodes.Read(file=plate)
read["first"].setValue(1)
read["last"].setValue(1)
read["raw"].setValue(True)
for n in nuke.allNodes():
    n.setSelected(False)
read.setSelected(True)
group = check("create the Group", lambda: lnuke.create())

if group is not None:
    # A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
    # This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
    group["sources"].setValue("Plate")
    group["sensorResponse_on"].setValue(False)
    check("panel has Open in Lensed and no Designer", lambda: "ok" if group.knob("open_app") is not None and group.knob("designer") is None else (_ for _ in ()).throw(RuntimeError("knobs wrong")))
    check("inner plugin node", lambda: lnuke._inner(group).Class())
    group["threshold"].setValue(2.5)
    group["ghosts_gain"].setValue(300.0)
    before = check("render with the default look", lambda: pixel_sum(render(group, out + "/render_before.exr")))
    plate_mean = check("plate sum", lambda: pixel_sum(plate))

    def outputs():
        """Each Output choice; the five layers add up to Beauty, and Beauty is the composite less the plate."""
        means = {}
        try:
            for i, label in enumerate(group["output"].values()):
                group["output"].setValue(i)
                means[label] = pixel_sum(render(group, "%s/output_%d.exr" % (out, i)))
        finally:
            group["output"].setValue(0)
        beauty = means["Beauty"]
        layers = sum(means[k] for k in ("primary", "ghosts", "starburst", "glare", "bloom", "halation"))
        if abs(layers - beauty) > 1e-3 * abs(beauty):
            raise RuntimeError("layers sum to %.6g, Beauty is %.6g" % (layers, beauty))
        if abs(means["Composite"] - plate_mean - beauty) > 1e-3 * abs(beauty):
            raise RuntimeError("composite less plate is %.6g, Beauty is %.6g" % (means["Composite"] - plate_mean, beauty))
        return ", ".join("%s %.3g" % (k, v) for k, v in means.items())

    check("outputs add up", outputs)

    paths = llink._paths(group)
    check("frame written for the app", lambda: llink._render_plate(group, paths["plate"], 1) and paths["plate"])

    def write_link():
        scene = llink.build_scene(group, paths["plate"])
        scene["link"] = {"host": "nuke", "node": group.fullName(), "script": script, "frame": 1, "version": 1}
        with open(paths["link"], "w", encoding="utf-8") as fh:
            json.dump(scene, fh, indent=2)
        return paths["link"]

    check("link file", write_link)

    if return_path:
        def apply():
            with open(return_path, encoding="utf-8") as fh:
                llink.apply_return(group, json.load(fh))
            return "exposure %s, threshold %s, lens %s, glare_on %s" % (group["exposure"].value(), group["threshold"].value(), group["lens_name"].value(), group["glare_on"].value())

        check("apply the return", apply)
        after = check("render after the return", lambda: pixel_sum(render(group, out + "/render_after.exr")))
        if before is not None and after is not None:
            check("the return changed the render", lambda: "%.6g to %.6g" % (before, after) if abs(after - before) > 1e-9 * max(1.0, abs(before)) else (_ for _ in ()).throw(RuntimeError("render unchanged: %.6g" % after)))

    nuke.scriptSave(script)

print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
