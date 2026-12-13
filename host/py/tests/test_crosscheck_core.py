"""Cross check of sources.py against core/sources.js on the same synthetic images.

Skipped when Node or core/sources.js is not available.
"""

import json
import os
import shutil
import subprocess
from pathlib import Path

import numpy as np
import pytest
from conftest import HEIGHT, WIDTH, camera_to_world, scene_planes

from lensed_host import sources

REPO_ROOT = Path(__file__).resolve().parents[3]
SCRIPT = Path(__file__).with_name("crosscheck_sources.mjs")


def _node():
    """The Node executable: LENSED_NODE, else the path in a .lensed-node file at the repository root, else node on PATH."""
    local = REPO_ROOT / ".lensed-node"
    stored = local.read_text(encoding="utf-8").strip() if local.is_file() else None
    for candidate in (os.environ.get("LENSED_NODE"), stored, shutil.which("node")):
        if candidate and Path(candidate).is_file():
            return candidate
    return None


NODE = _node()
pytestmark = pytest.mark.skipif(
    NODE is None or not (REPO_ROOT / "core" / "sources.js").is_file(),
    reason="Node or core/sources.js not available",
)

RIG = {
    "lensed": 0,
    "name": "crosscheck",
    "lens": {
        "surfaces": [
            {"type": "sphere", "radius": 40.0, "thickness": 4.0, "glass": {"n": 1.6, "v": 50.0}, "semiDiameter": 12.0},
            {"type": "sphere", "radius": -120.0, "thickness": 3.0, "glass": "air", "semiDiameter": 12.0},
            {"type": "stop", "radius": 0.0, "thickness": 40.0, "glass": "air", "semiDiameter": 8.0},
        ]
    },
    # The sensor sits on the paraxial image, where the image scale at infinity focus is the efl of the sidecar's pinhole.
    "sensor": {"width": 36.0, "height": 24.0, "cols": WIDTH, "rows": HEIGHT, "z": "auto", "focusDistanceMm": 1e9, "focusPlane": "paraxial"},
    "camera": {"sceneUnitToMm": 10.0},
    "sources": {"mode": "luminance", "threshold": 1.0, "minPixels": 2, "maxEmitters": 5, "assumedDistanceMm": 1e9, "overscan": 0.5},
}


def _plate():
    """A plate with eight components of varied size and brightness, one single pixel, and two diagonal neighbors."""
    rng = np.random.default_rng(7)
    rgb = rng.random((HEIGHT, WIDTH, 3), dtype=np.float32) * 0.5
    for k, (row, col, h, w) in enumerate([(2, 3, 3, 4), (10, 50, 2, 2), (20, 20, 5, 3), (40, 5, 2, 6), (30, 30, 1, 1), (44, 60, 3, 3), (12, 30, 4, 1), (25, 55, 2, 3)]):
        rgb[row:row + h, col:col + w] = rng.random(3, dtype=np.float32) * 6.0 + 1.5 + k
    rgb[5, 40] = rgb[6, 41] = 9.0
    return rgb


def _run_core(job):
    result = subprocess.run(
        [NODE, str(SCRIPT), str(REPO_ROOT)], input=json.dumps(job), capture_output=True, text=True, timeout=60, check=False,
    )
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def _image(array):
    array = np.asarray(array, dtype=np.float32)
    return {"width": array.shape[1], "height": array.shape[0], "data": array.ravel().tolist()}


def _compare(ours, theirs):
    assert len(ours) == len(theirs)
    for a, b in zip(ours, theirs):
        assert a["pixelCount"] == b["pixelCount"]
        assert a["edge"] == b["edge"]
        assert a["inFrame"] == b["inFrame"]
        np.testing.assert_allclose(a["hiddenFraction"], b["hiddenFraction"], rtol=1e-9, atol=1e-12)
        np.testing.assert_allclose(a["pixel"], b["pixel"], rtol=1e-12)
        np.testing.assert_allclose(a["dir"], b["dir"], rtol=1e-9, atol=1e-12)
        np.testing.assert_allclose(a["distanceMm"], b["distanceMm"], rtol=1e-9)
        np.testing.assert_allclose(a["radiance"], b["radiance"], rtol=1e-6)
        np.testing.assert_allclose(a["angularRadius"], b["angularRadius"], rtol=1e-9)


def test_luminance_matches_core():
    rgb = _plate().astype(np.float32)
    theirs = _run_core({"kind": "luminance", "rig": RIG, "image": _image(rgb)})
    ours = sources.emitters_from_luminance(rgb, RIG)
    assert len(ours) == RIG["sources"]["maxEmitters"]
    _compare(ours, theirs)


def test_positions_match_core():
    rgb, world = scene_planes()
    rgb = rgb.astype(np.float32)
    world = world.astype(np.float32)
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["mode"] = "position"
    matrix = camera_to_world().ravel().tolist()
    theirs = _run_core({"kind": "position", "rig": rig, "positions": _image(world), "colors": _image(rgb), "cameraToWorld": matrix})
    ours = sources.emitters_from_positions(world, rgb, matrix, rig)
    assert len(ours) == 2
    _compare(ours, theirs)


def _disk(rgb, cx, cy, radius, value, core=0.0):
    """Paint a disk of the given radius in pixels, optionally with a Gaussian core of sigma radius / 3 and peak `core` times `value`."""
    rows, cols = np.indices(rgb.shape[:2], dtype=np.float64)
    d2 = (cols + 0.5 - cx) ** 2 + (rows + 0.5 - cy) ** 2
    inside = d2 <= radius * radius
    gain = 1.0 + core * np.exp(-d2 / (2.0 * (radius / 3.0) ** 2))
    rgb[inside] = (np.asarray(value)[None, :] * gain[inside][:, None]).astype(rgb.dtype)


def _edge_plate():
    """A plate with disks leaving through the right edge, the top left corner, and the bottom edge, plus one inside."""
    rgb = np.full((HEIGHT, WIDTH, 3), 0.05, dtype=np.float32)
    _disk(rgb, WIDTH + 2.3, 20.4, 8.0, [4.0, 3.0, 2.0])
    _disk(rgb, 1.7, 2.2, 6.0, [2.0, 2.5, 3.0], core=5.0)
    _disk(rgb, 30.2, HEIGHT - 1.0, 5.0, [6.0, 1.0, 1.0])
    _disk(rgb, 40.0, 25.0, 3.0, [1.5, 1.5, 1.5])
    return rgb


def test_edge_rule_matches_core():
    rgb = _edge_plate()
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["maxEmitters"] = 10
    theirs = _run_core({"kind": "luminance", "rig": rig, "image": _image(rgb)})
    ours = sources.emitters_from_luminance(rgb, rig)
    assert sum(e["edge"] for e in ours) == 3
    assert any(not e["inFrame"] for e in ours)
    _compare(ours, theirs)


def test_edge_flag_in_position_mode_matches_core():
    rgb, world = scene_planes()
    rgb = rgb.astype(np.float32)
    world = world.astype(np.float32)
    rgb[0:3, 50:53] = 5.0
    world[0:3, 50:53] = world[11, 11]
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["mode"] = "position"
    matrix = camera_to_world().ravel().tolist()
    theirs = _run_core({"kind": "position", "rig": rig, "positions": _image(world), "colors": _image(rgb), "cameraToWorld": matrix})
    ours = sources.emitters_from_positions(world, rgb, matrix, rig)
    assert [e["edge"] for e in ours].count(True) == 1
    _compare(ours, theirs)
