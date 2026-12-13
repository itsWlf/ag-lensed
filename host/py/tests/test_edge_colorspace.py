"""Plate edge rule (docs/EDGE.md) and colorspace conversion before extraction."""

import copy
import json
import math
import threading

import numpy as np
import pytest
from conftest import RIG

from lensed_host import exr, sources

PLATE_WIDTH, PLATE_HEIGHT = 360, 240


def _edge_rig():
    rig = copy.deepcopy(RIG)
    rig["sensor"].update({"cols": PLATE_WIDTH, "rows": PLATE_HEIGHT})
    rig["sources"].update({"mode": "luminance", "minPixels": 1})
    return rig


def _disk_plate(cx, cy, radius, value=4.0):
    rgb = np.zeros((PLATE_HEIGHT, PLATE_WIDTH, 3))
    rows, cols = np.indices(rgb.shape[:2], dtype=np.float64)
    rgb[(cols + 0.5 - cx) ** 2 + (rows + 0.5 - cy) ** 2 <= radius * radius] = value
    return rgb


def _flux(emitter):
    return sources.luminance(emitter["radiance"]) * emitter["angularRadius"] ** 2


def test_disk_leaving_right_edge_keeps_flux():
    rig = _edge_rig()
    radius = 8.0
    (reference,) = sources.emitters_from_luminance(_disk_plate(PLATE_WIDTH - radius, 120.3, radius), rig, efl_mm=50.0)
    checked = 0
    for cx in np.arange(PLATE_WIDTH - radius + 1.0, PLATE_WIDTH + 5.0, 1.0):
        (emitter,) = sources.emitters_from_luminance(_disk_plate(cx, 120.3, radius), rig, efl_mm=50.0)
        assert emitter["edge"]
        if emitter["hiddenFraction"] > 0.87:
            continue
        assert _flux(emitter) / _flux(reference) == pytest.approx(1.0, abs=0.08)
        assert emitter["pixel"][0] == pytest.approx(cx, abs=0.6)
        checked += 1
    assert checked >= 10


def test_center_outside_plate_is_not_in_frame():
    (emitter,) = sources.emitters_from_luminance(_disk_plate(PLATE_WIDTH + 3.0, 120.0, 8.0), _edge_rig(), efl_mm=50.0)
    assert emitter["edge"]
    assert emitter["pixel"][0] > PLATE_WIDTH
    assert emitter["inFrame"] is False
    assert emitter["hiddenFraction"] > 0.5


def test_extrapolation_is_bounded_by_overscan():
    rig = _edge_rig()
    rig["sources"]["overscan"] = 0.0
    (emitter,) = sources.emitters_from_luminance(_disk_plate(PLATE_WIDTH + 3.0, 120.0, 8.0), rig, efl_mm=50.0)
    assert emitter["pixel"][0] <= PLATE_WIDTH


def test_interior_component_is_untouched():
    (emitter,) = sources.emitters_from_luminance(_disk_plate(100.0, 100.0, 6.0), _edge_rig(), efl_mm=50.0)
    assert not emitter["edge"]
    assert emitter["hiddenFraction"] == 0.0
    assert emitter["pixel"] == pytest.approx([100.0, 100.0])


def test_fit_circle_recovers_circle():
    angles = np.linspace(0.0, math.pi, 12)
    fit = sources.fit_circle(3.0 + 5.0 * np.cos(angles), -2.0 + 5.0 * np.sin(angles))
    assert fit == pytest.approx((3.0, -2.0, 5.0))
    assert sources.fit_circle([0.0, 1.0, 2.0], [0.0, 1.0, 2.0]) is None


def test_acescg_matrix_matches_published_values():
    published = [[1.70505, -0.62179, -0.08326], [-0.13026, 1.14080, -0.01055], [-0.02400, -0.12897, 1.15297]]
    np.testing.assert_allclose(sources.conversion_matrix("acescg"), published, atol=5e-5)
    np.testing.assert_allclose(sources.to_rec709(np.ones(3), "acescg"), np.ones(3), atol=1e-9)
    with pytest.raises(ValueError):
        sources.to_rec709(np.ones(3), "p3")


def test_acescg_plate_is_converted_before_extraction():
    rig = _edge_rig()
    ap1 = np.array([0.5, 3.0, 1.0])
    plate = _disk_plate(100.0, 100.0, 4.0, value=ap1)
    (emitter,) = sources.emitters_from_luminance(plate, rig, efl_mm=50.0, colorspace="acescg")
    np.testing.assert_allclose(emitter["radiance"], sources.conversion_matrix("acescg") @ ap1, rtol=1e-9)


def test_luminance_takes_a_working_space():
    rgb = np.array([1.0, 0.0, 0.0])
    assert sources.luminance(rgb) == pytest.approx(sources.REC709_LUMA[0])
    assert sources.luminance(rgb, "acescg") == pytest.approx(sources.ACESCG_LUMA[0])
    assert sources.luminance(rgb) != sources.luminance(rgb, "acescg")
    with pytest.raises(ValueError):
        sources.luminance(rgb, "rec2020")


def test_to_working_targets_the_given_space_instead_of_always_rec709():
    # sources.to_working (numpy @ matrix) returns a fresh array each call, unlike color.to_scene_linear.
    red = np.array([1.0, 0.0, 0.0])
    to_rec709 = sources.to_working(red, "aces2065-1", "rec709")
    to_acescg = sources.to_working(red, "aces2065-1", "acescg")
    np.testing.assert_allclose(to_rec709, sources.to_rec709(red, "aces2065-1"))
    assert not np.allclose(to_rec709, to_acescg)
    # Converting a space to itself is the identity, whichever working space it is.
    np.testing.assert_allclose(sources.to_working(red, "acescg", "acescg"), red)


def test_a_plate_is_converted_to_the_rigs_working_space_not_always_rec709():
    rig = _edge_rig()
    rig["render"] = {"colorspace": "acescg"}
    ap0 = np.array([0.5, 3.0, 1.0])
    plate = _disk_plate(100.0, 100.0, 4.0, value=ap0)
    (emitter,) = sources.emitters_from_luminance(plate, rig, efl_mm=50.0, colorspace="aces2065-1")
    np.testing.assert_allclose(emitter["radiance"], sources.conversion_matrix("aces2065-1", "acescg") @ ap0, rtol=1e-9)


def test_working_space_defaults_to_rec709_when_the_rig_has_no_render_section():
    rig = _edge_rig()
    assert "render" not in rig
    ap1 = np.array([0.5, 3.0, 1.0])
    plate = _disk_plate(100.0, 100.0, 4.0, value=ap1)
    (emitter,) = sources.emitters_from_luminance(plate, rig, efl_mm=50.0, colorspace="acescg")
    np.testing.assert_allclose(emitter["radiance"], sources.conversion_matrix("acescg", "rec709") @ ap1, rtol=1e-9)


@pytest.mark.parametrize(
    ("attributes", "expected"),
    [
        ({"acesImageContainerFlag": 1}, "aces2065-1"),
        ({"chromaticities": [0.713, 0.293, 0.165, 0.830, 0.128, 0.044, 0.32168, 0.33767]}, "acescg"),
        ({"chromaticities": [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290]}, "rec709"),
        ({"oiio:ColorSpace": "ACEScg"}, "acescg"),
        ({"interchange/colorSpace": "lin_rec709"}, "rec709"),
        ({"compression": "zip"}, None),
    ],
)
def test_colorspace_hint(attributes, expected):
    hint = exr.colorspace_hint(attributes)
    assert (hint["colorspace"] if hint else None) == expected


def test_server_reads_colorspace_hint(tmp_path):
    import http.client
    import sys
    from pathlib import Path

    sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
    import serve

    ap1 = np.array([0.5, 3.0, 1.0])
    plate = _disk_plate(100.0, 100.0, 4.0, value=ap1).astype(np.float32)
    path = tmp_path / "acescg.exr"
    exr.write(path, {c: plate[..., k] for k, c in enumerate("RGB")}, {"colorspace": "ACEScg"})
    server = serve.make_server(0, quiet=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        body = json.dumps({"path": str(path), "rig": _edge_rig(), "eflMm": 50.0})
        connection = http.client.HTTPConnection("127.0.0.1", server.server_address[1], timeout=30)
        connection.request("POST", "/api/exr/emitters", body=body, headers={"Content-Type": "application/json"})
        result = json.loads(connection.getresponse().read())
        connection.close()
    finally:
        server.shutdown()
        server.server_close()
    assert result["colorspace"] == "acescg"
    assert result["colorspaceHint"]["attribute"] == "colorspace"
    np.testing.assert_allclose(result["emitters"][0]["radiance"], sources.conversion_matrix("acescg") @ ap1, rtol=1e-6)
