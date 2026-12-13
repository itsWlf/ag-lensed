"""The focus picker's depth sample (lensed_host.depth, POST /api/depth/sample) on small EXR files written here.

The same cases run in Rust in engine/lensed-pack/tests/depth_sample.rs; test_native_routes.py compares the two routes.
"""

import json

import numpy as np
import pytest
from conftest import BLOB_A, EMITTER_A, SCENE_UNIT_TO_MM, camera_to_world, write_scene_exr
from test_server import request, server  # noqa: F401

from lensed_host import depth, exr

W, H = 10, 8


def _write(path, depth_plane, alpha=None, depth_name="Z", prefix="", extra=None):
    """An EXR of W by H gray pixels with a depth channel, an optional alpha, and optional extra channels, all in one part."""
    q = (lambda c: f"{prefix}.{c}" if prefix else c)
    channels = {q("R"): np.full((H, W), 0.25, np.float32), q("G"): np.full((H, W), 0.25, np.float32), q("B"): np.full((H, W), 0.25, np.float32)}
    if alpha is not None:
        channels[q("A")] = np.asarray(alpha, np.float32)
    channels[depth_name] = np.asarray(depth_plane, np.float32)
    channels.update(extra or {})
    return exr.write(path, channels)


def _grid(f):
    ys, xs = np.mgrid[0:H, 0:W]
    return np.vectorize(f, otypes=[np.float32])(xs, ys)


def _at(x, y):
    return (x + 0.5) / W, (y + 0.5) / H


def _layers(paths, unit="m", inverse=False, **extra):
    return {"layers": [{"path": str(p), **extra} for p in paths], "depthUnit": unit, "depthInverse": inverse}


def _sample(spec, x, y, frame=None):
    u, v = _at(x, y)
    return depth.sample({"kind": "layers", "depth": spec, "u": u, "v": v, "frame": frame}, None, lambda text, f: text)


def test_a_pixel_reads_the_depth_of_its_layer_in_mm(tmp_path):
    ramp = _write(tmp_path / "ramp.exr", _grid(lambda x, y: 1.0 + 0.1 * x))
    s = _sample(_layers([ramp]), 4, 3)
    assert (s["x"], s["y"], s["layer"], s["samples"], s["covered"]) == (4, 3, 0, 9, True)
    assert s["depthMm"] == float(np.float32(np.float32(1.4) * 1000.0))
    assert (s["width"], s["height"]) == (W, H)
    corner = depth.sample({"kind": "layers", "depth": _layers([ramp]), "u": 0.0, "v": 0.0}, None, lambda text, f: text)
    assert (corner["x"], corner["y"], corner["samples"]) == (0, 0, 4)
    assert corner["depthMm"] == 1000.0
    edge = depth.sample({"kind": "layers", "depth": _layers([ramp]), "u": 1.0, "v": 1.0}, None, lambda text, f: text)
    assert (edge["x"], edge["y"]) == (W - 1, H - 1)
    with pytest.raises(ValueError):
        depth.sample({"kind": "layers", "depth": _layers([ramp]), "u": 1.01, "v": 0.5}, None, lambda text, f: text)


@pytest.mark.parametrize("unit, unit_mm", list(depth.DEPTH_UNITS.items()))
def test_units_convert_to_mm(tmp_path, unit, unit_mm):
    flat = _write(tmp_path / "flat.exr", np.full((H, W), 4.0), depth_name="depth.Z")
    assert _sample(_layers([flat], unit), 5, 4)["depthMm"] == float(np.float32(4.0 * unit_mm))


def test_inverse_depth_and_a_layer_depth(tmp_path):
    flat = _write(tmp_path / "flat.exr", np.full((H, W), 4.0))
    assert _sample(_layers([flat], "m", True), 5, 4)["depthMm"] == 250.0
    # A layer's own depth takes the place of the channel, and the inverse does not apply to it.
    assert _sample(_layers([flat], "m", True, depth=2.5), 5, 4)["depthMm"] == 2500.0
    # An inverse of 0 lies at infinity.
    zero = _write(tmp_path / "zero.exr", np.zeros((H, W)))
    assert _sample(_layers([zero], "m", True), 5, 4)["depthMm"] is None


def test_the_nearest_layer_with_coverage_answers(tmp_path):
    near = _write(tmp_path / "near.exr", np.full((H, W), 0.8), alpha=_grid(lambda x, y: 1.0 if x < 4 else 0.0))
    mid = _write(tmp_path / "mid.exr", np.full((H, W), 4.0), alpha=_grid(lambda x, y: 0.5 if y < 4 else 0.0))
    far = _write(tmp_path / "far.exr", np.full((H, W), 40.0))
    spec = _layers([near, mid, far])
    assert (_sample(spec, 1, 1)["layer"], _sample(spec, 1, 1)["depthMm"]) == (0, 800.0)
    assert (_sample(spec, 7, 1)["layer"], _sample(spec, 7, 1)["depthMm"]) == (1, 4000.0)
    assert (_sample(spec, 7, 6)["layer"], _sample(spec, 7, 6)["depthMm"]) == (2, 40000.0)
    edge = _sample(spec, 3, 6)
    assert (edge["layer"], edge["depthMm"], edge["samples"]) == (0, 800.0, 6)


def test_a_pixel_no_layer_covers_has_no_depth(tmp_path):
    hole = _write(tmp_path / "hole.exr", np.full((H, W), 2.0), alpha=_grid(lambda x, y: 1.0 if x < 4 else 0.0))
    s = _sample(_layers([hole]), 8, 2)
    assert (s["layer"], s["covered"], s["depthMm"], s["samples"]) == (None, False, None, 0)


def test_background_depths(tmp_path):
    sky = _write(tmp_path / "sky.exr", _grid(lambda x, y: 1e10 if x >= 5 else (np.nan if x == 2 else 2.0)))
    spec = _layers([sky])
    assert _sample(spec, 8, 4)["depthMm"] == float(np.float32(np.float32(1e10) * 1000.0))
    assert _sample(spec, 4, 4)["depthMm"] == 2000.0
    assert _sample(spec, 2, 4)["depthMm"] == 2000.0
    assert _sample(spec, 1, 4)["depthMm"] == 2000.0


def test_the_edge_of_a_near_layer_takes_its_neighbors_depth(tmp_path):
    """Coverage without a finite depth in a layer that is not the last takes the nearest neighbor depth (fill_edge_depth)."""
    near = _write(tmp_path / "near.exr", _grid(lambda x, y: 3.0 if x < 3 else np.inf), alpha=_grid(lambda x, y: 1.0 if x < 5 else 0.0))
    far = _write(tmp_path / "far.exr", np.full((H, W), 40.0))
    s = _sample(_layers([near, far]), 4, 4)
    assert (s["layer"], s["depthMm"]) == (0, 3000.0)
    # Alone, the same layer is the last one and its uncovered depth stays at infinity.
    assert _sample(_layers([near]), 4, 4)["depthMm"] is None


def test_frame_tokens_and_frame_ranges(tmp_path):
    for frame, metres in ((1, 2.0), (2, 5.0)):
        _write(tmp_path / f"shot.{frame:04d}.exr", np.full((H, W), metres))
    spec = {**_layers([tmp_path / "shot.%04d.exr"]), "first": 1, "last": 2}
    from lensed_host.sequence import frame_path

    resolve = (lambda text, f: frame_path(text, f))
    u, v = _at(3, 3)
    assert depth.sample({"kind": "layers", "depth": spec, "u": u, "v": v, "frame": 2}, None, resolve)["depthMm"] == 5000.0
    assert depth.sample({"kind": "layers", "depth": spec, "u": u, "v": v}, None, resolve)["depthMm"] == 2000.0
    with pytest.raises(ValueError):
        depth.sample({"kind": "layers", "depth": spec, "u": u, "v": v, "frame": 3}, None, resolve)


def test_the_plate_kind_reads_the_plates_own_depth_channel(tmp_path):
    """A plate's depth comes from `<layer>.Z` of its color layer, else Z, and its alpha is not consulted."""
    plate = _write(
        tmp_path / "plate.exr", np.full((H, W), 7.0), alpha=np.zeros((H, W)), prefix="beauty", depth_name="beauty.Z",
        extra={"Z": np.full((H, W), 9.0, np.float32)},
    )
    u, v = _at(5, 5)
    body = {"kind": "plate", "path": str(plate), "u": u, "v": v, "layer": "beauty", "depthUnit": "m"}
    s = depth.sample(body, lambda text, f: text, None)
    assert (s["kind"], s["layer"], s["covered"], s["depthMm"]) == ("plate", None, True, 7000.0)
    # Without a layer the unnamed channels are none, so the first layer is read, and a named channel overrides the lookup.
    assert depth.sample({**body, "layer": None}, lambda text, f: text, None)["depthMm"] == 7000.0
    assert depth.sample({**body, "depthChannel": "Z", "depthUnit": "cm"}, lambda text, f: text, None)["depthMm"] == 90.0
    bare = exr.write(tmp_path / "bare.exr", {c: np.ones((H, W), np.float32) for c in "RGB"})
    with pytest.raises(ValueError, match="no depth channel"):
        depth.sample({**body, "path": str(bare), "layer": None}, lambda text, f: text, None)


def test_the_position_kind_takes_the_depth_along_the_view_axis(tmp_path):
    path = write_scene_exr(tmp_path / "scene.exr")
    rows, cols = BLOB_A
    x, y = cols.start + 1, rows.start + 1
    body = {"kind": "position", "path": str(path), "u": (x + 0.5) / 64, "v": (y + 0.5) / 48, "channels": ["P/P.X", "P/P.Y", "P/P.Z"], "cameraToWorld": camera_to_world().ravel().tolist(), "sceneUnitToMm": SCENE_UNIT_TO_MM}
    s = depth.sample(body, lambda text, f: text, None)
    assert s["depthMm"] == pytest.approx(-EMITTER_A[2] * SCENE_UNIT_TO_MM, rel=1e-6)
    # The background sits 1000 scene units in front of the camera.
    corner = depth.sample({**body, "u": 0.99, "v": 0.99}, lambda text, f: text, None)
    assert corner["depthMm"] == pytest.approx(1000.0 * SCENE_UNIT_TO_MM, rel=1e-6)


def test_the_route_answers_and_refuses(server, tmp_path):
    ramp = _write(tmp_path / "ramp.exr", _grid(lambda x, y: 1.0 + 0.1 * x))
    u, v = _at(4, 3)
    status, _, data = request(server, "POST", "/api/depth/sample", {"kind": "layers", "depth": _layers([ramp]), "u": u, "v": v})
    assert status == 200, data
    assert json.loads(data)["depthMm"] == float(np.float32(np.float32(1.4) * 1000.0))
    for body, expect in (
        ({"kind": "layers", "depth": _layers([tmp_path / "none.exr"]), "u": u, "v": v}, 404),
        ({"kind": "layers", "depth": _layers([ramp]), "u": 2.0, "v": v}, 400),
        ({"kind": "nope", "u": u, "v": v}, 400),
        ({"kind": "layers", "depth": {"layers": []}, "u": u, "v": v}, 400),
    ):
        status, _, data = request(server, "POST", "/api/depth/sample", body)
        assert status == expect, (body, data)
