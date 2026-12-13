"""Cross check of the sidecar's image scale pinhole against core/sources.js at close focus, for an anamorphic lens, and at infinity.

The image scale and the paraxial focal lengths come from core/sources.js imageScale and core/sensor.js paraxialTrace, as host/web/panes/sourcesDetection.js sends them as imageScaleMm, eflMm, and eflXMm.
Tolerances follow test_crosscheck_core.py.
Skipped when Node or core/sources.js is not available.
"""

import json

import numpy as np
import pytest
from conftest import camera_to_world, scene_planes
from test_crosscheck_core import NODE, REPO_ROOT, RIG, _compare, _edge_plate, _image, _plate, _run_core

from lensed_host import sources

pytestmark = pytest.mark.skipif(
    NODE is None or not (REPO_ROOT / "core" / "sources.js").is_file(),
    reason="Node or core/sources.js not available",
)

# A positive cylinder in front of the cross check lens, with power in the x z section only.
CYLINDER = [
    {"type": "cylinder", "radius": 200.0, "thickness": 3.0, "glass": {"n": 1.5, "v": 60.0}, "semiDiameter": 15.0},
    {"type": "flat", "radius": 0.0, "thickness": 5.0, "glass": "air", "semiDiameter": 15.0},
]


def _rig(focus_mm, assumed_mm, anamorphic=False, mode="luminance", max_emitters=None, working=None):
    rig = json.loads(json.dumps(RIG))
    rig["sensor"]["focusDistanceMm"] = focus_mm
    rig["sources"]["assumedDistanceMm"] = assumed_mm
    rig["sources"]["mode"] = mode
    if max_emitters is not None:
        rig["sources"]["maxEmitters"] = max_emitters
    if anamorphic:
        rig["lens"]["surfaces"] = CYLINDER + rig["lens"]["surfaces"]
    if working is not None:
        rig["render"] = {"colorspace": working}
    return rig


def _pinhole(rig):
    """The page's arguments for the sidecar: (eflMm, eflXMm, imageScaleMm)."""
    got = _run_core({"kind": "scale", "rig": rig})
    return got["efl"], got["eflX"], got["imageScale"]


CASES = {
    "close": (400.0, 400.0, False),
    "close-near-source": (500.0, 300.0, False),
    "focus-close-source-far": (400.0, 1e9, False),
    "anamorphic-close": (400.0, 400.0, True),
}


@pytest.mark.parametrize("case", sorted(CASES))
def test_luminance_matches_core_at_close_focus(case):
    focus, assumed, anamorphic = CASES[case]
    rig = _rig(focus, assumed, anamorphic, max_emitters=10)
    efl, efl_x, scale = _pinhole(rig)
    assert abs(scale[1] / efl - 1.0) > 0.01
    if anamorphic:
        assert abs(scale[0] / scale[1] - 1.0) > 0.01
    for rgb in (_plate(), _edge_plate()):
        rgb = rgb.astype(np.float32)
        theirs = _run_core({"kind": "luminance", "rig": rig, "image": _image(rgb)})
        ours = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x, image_scale_mm=scale)
        _compare(ours, theirs)


@pytest.mark.parametrize("case", sorted(CASES))
def test_positions_match_core_at_close_focus(case):
    focus, assumed, anamorphic = CASES[case]
    rig = _rig(focus, assumed, anamorphic, mode="position")
    efl, efl_x, scale = _pinhole(rig)
    rgb, world = scene_planes()
    rgb = rgb.astype(np.float32)
    world = world.astype(np.float32)
    rgb[0:3, 50:53] = 5.0
    world[0:3, 50:53] = world[11, 11]
    matrix = camera_to_world().ravel().tolist()
    theirs = _run_core({"kind": "position", "rig": rig, "positions": _image(world), "colors": _image(rgb), "cameraToWorld": matrix})
    ours = sources.emitters_from_positions(world, rgb, matrix, rig, efl_mm=efl, efl_x_mm=efl_x, image_scale_mm=scale)
    assert len(ours) == 3
    _compare(ours, theirs)


@pytest.mark.parametrize("anamorphic", [False, True])
def test_acescg_plate_matches_core_on_the_converted_plate(anamorphic):
    rig = _rig(400.0, 400.0, anamorphic, max_emitters=10)
    efl, efl_x, scale = _pinhole(rig)
    ap1 = _edge_plate().astype(np.float32)
    converted = sources.to_rec709(ap1, "acescg").astype(np.float32)
    theirs = _run_core({"kind": "luminance", "rig": rig, "image": _image(converted)})
    ours = sources.emitters_from_luminance(ap1, rig, efl_mm=efl, efl_x_mm=efl_x, colorspace="acescg", image_scale_mm=scale)
    _compare(ours, theirs)


def test_acescg_working_space_matches_core_component_for_component():
    # The core thresholds and ranks on Rec. 709 luminance; every component here is lit in both spaces, so the emitters agree once sorted by pixel.
    rig = _rig(400.0, 400.0, True, max_emitters=50, working="acescg")
    efl, efl_x, scale = _pinhole(rig)
    rgb = _edge_plate().astype(np.float32)
    theirs = _run_core({"kind": "luminance", "rig": rig, "image": _image(rgb)})
    ours = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x, colorspace="acescg", image_scale_mm=scale)

    def by_pixel(emitters):
        return sorted(emitters, key=lambda e: tuple(e["pixel"]))

    _compare(by_pixel(ours), by_pixel(theirs))


@pytest.mark.parametrize("anamorphic", [False, True])
def test_infinity_keeps_the_efl_pinhole(anamorphic):
    rig = _rig(1e9, 1e9, anamorphic, max_emitters=10)
    efl, efl_x, scale = _pinhole(rig)
    assert scale == [abs(efl_x), efl]
    rgb = _edge_plate().astype(np.float32)
    old = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x)
    new = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x, image_scale_mm=scale)
    assert new == old
    _compare(new, _run_core({"kind": "luminance", "rig": rig, "image": _image(rgb)}))


def test_close_focus_moves_sources_from_the_efl_pinhole():
    rig = _rig(400.0, 400.0, max_emitters=10)
    efl, efl_x, scale = _pinhole(rig)
    rgb = _plate().astype(np.float32)
    pinhole = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x)
    scaled = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x, image_scale_mm=scale)
    bellows = scale[0] * scale[1] / (efl_x * efl)
    assert sorted(e["pixel"] for e in pinhole) == sorted(e["pixel"] for e in scaled)
    for b in scaled:
        a = next(e for e in pinhole if e["pixel"] == b["pixel"])
        # The off axis angle shrinks by efl over the image scale down, and the radiance of a source in the frame center grows by the bellows factor.
        assert np.hypot(*b["dir"][:2]) < np.hypot(*a["dir"][:2])
        assert b["angularRadius"] < a["angularRadius"]
    centered = min(scaled, key=lambda e: np.hypot(*e["dir"][:2]))
    reference = next(a for a in pinhole if a["pixel"] == centered["pixel"])
    np.testing.assert_allclose(np.asarray(centered["radiance"]) / np.asarray(reference["radiance"]), bellows, rtol=1e-2)


def test_image_scale_must_be_two_finite_numbers():
    rig = _rig(400.0, 400.0)
    rgb = _plate().astype(np.float32)
    for bad in ([50.0], [50.0, 0.0], [50.0, float("nan")]):
        with pytest.raises(ValueError):
            sources.emitters_from_luminance(rgb, rig, efl_mm=50.0, image_scale_mm=bad)
