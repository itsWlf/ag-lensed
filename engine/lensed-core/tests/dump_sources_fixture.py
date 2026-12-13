"""Dumps the source extraction cases of host/py/tests/test_crosscheck_core.py and the core/sources.js results into tests/fixtures/sources.json.

Run once from host/py: uv run python ../../engine/lensed-core/tests/dump_sources_fixture.py
The images are built by the same functions the cross check test uses, and core/sources.js runs through host/py/tests/crosscheck_sources.mjs.
"""

import copy
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT / "host" / "py" / "tests"))
sys.path.insert(0, str(ROOT / "host" / "py"))

import numpy as np  # noqa: E402
import test_crosscheck_core as cc  # noqa: E402
from conftest import camera_to_world, scene_planes  # noqa: E402

NODE = cc._node()
SCRIPT = ROOT / "host" / "py" / "tests" / "crosscheck_sources.mjs"


def run(job):
    result = subprocess.run([NODE, str(SCRIPT), str(ROOT)], input=json.dumps(job), capture_output=True, text=True, check=True)
    return json.loads(result.stdout)


def main():
    cases = []
    rig = copy.deepcopy(cc.RIG)
    cases.append({"name": "luminance", "job": {"kind": "luminance", "rig": rig, "image": cc._image(cc._plate().astype(np.float32))}})

    rgb, world = scene_planes()
    rig = copy.deepcopy(cc.RIG)
    rig["sources"]["mode"] = "position"
    matrix = camera_to_world().ravel().tolist()
    cases.append({"name": "positions", "job": {"kind": "position", "rig": rig, "positions": cc._image(world.astype(np.float32)), "colors": cc._image(rgb.astype(np.float32)), "cameraToWorld": matrix}})

    rig = copy.deepcopy(cc.RIG)
    rig["sources"]["maxEmitters"] = 10
    cases.append({"name": "edge", "job": {"kind": "luminance", "rig": rig, "image": cc._image(cc._edge_plate())}})

    rgb, world = scene_planes()
    rgb = rgb.astype(np.float32)
    world = world.astype(np.float32)
    rgb[0:3, 50:53] = 5.0
    world[0:3, 50:53] = world[11, 11]
    rig = copy.deepcopy(cc.RIG)
    rig["sources"]["mode"] = "position"
    cases.append({"name": "edge-positions", "job": {"kind": "position", "rig": rig, "positions": cc._image(world), "colors": cc._image(rgb), "cameraToWorld": matrix}})

    for case in cases:
        case["expected"] = run(case["job"])
    (HERE / "fixtures" / "sources.json").write_text(json.dumps(cases))
    print(", ".join(f"{c['name']}: {len(c['expected'])}" for c in cases))


if __name__ == "__main__":
    main()
