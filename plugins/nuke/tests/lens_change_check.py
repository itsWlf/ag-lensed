"""Headless check that lenses accepted from the app one after another each reach the render: Nuke -ti lens_change_check.py <out dir>.

Sends the Group three answers that change the lens, as the app's Accept writes them, and checks that the node shows each lens's name and that each render differs from the one before.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import json
import os
import sys

import nuke

out = sys.argv[1].replace("\\", "/")
if not os.path.isdir(out):
    os.makedirs(out)
nuke.scriptClear()
nuke.scriptSaveAs(out + "/lens_change.nk", overwrite=1)
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%s %s%s" % ("PASS" if ok else "FAIL", name, (": %s" % detail) if detail else ""))


def mean(node):
    t = nuke.nodes.CurveTool()
    t.setInput(0, node)
    t["ROI"].setValue([0, 0, node.width(), node.height()])
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, 1, 1)
    v = sum(t["intensitydata"].valueAt(1, i) for i in range(3))
    nuke.delete(t)
    return v


import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402
import lensed_link as llink  # noqa: E402

fmt = nuke.addFormat("1920 1080 1 lensed_lens_hd")
base = nuke.nodes.Constant(color=0)
base["format"].setValue(fmt)
disc = nuke.nodes.Radial()
disc["area"].setValue([1300, 700, 1316, 716])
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
group["ghosts_gain"].setValue(300.0)

# Three library lenses with different optics, and different from the lens the node starts on, the first look's (some library entries share one prescription under two names).
lenses, seen = [], []
with open(lnuke.rig_path(group), encoding="utf-8") as fh:
    seen.append(json.load(fh)["lens"])
for e in lnuke.library():
    with open(lnuke.lenses_dir() + "/" + e["rel"], encoding="utf-8") as fh:
        optics = json.load(fh)["lens"]
    if optics not in seen:
        seen.append(optics)
        lenses.append(e)
    if len(lenses) == 3:
        break
last = mean(group)
check("starts on the first look's lens", group["lens_name"].value() != "", group["lens_name"].value())
for entry in lenses:
    with open(lnuke.lenses_dir() + "/" + entry["rel"], encoding="utf-8") as fh:
        rig = json.load(fh)
    llink.apply_return(group, {"kind": "scene", "rig": rig, "view": {"exposure": 0}, "link": {"action": "accept", "lensEdited": True}})
    now = mean(group)
    check("lens %s reaches the node" % entry["name"], group["lens_name"].value() == lnuke.re.sub(r"[\[\]{}\\$<>]", "", entry["name"]), group["lens_name"].value())
    check("render changed for %s" % entry["name"], abs(now - last) > 1e-7, "%.6g to %.6g" % (last, now))
    last = now

print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
