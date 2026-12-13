"""EXR round trip and emitter extraction on a synthetic two blob scene."""

import math

import numpy as np
import pytest
from conftest import (
    BLOB_A,
    BLOB_B,
    COLOR_A,
    COLOR_B,
    EMITTER_A,
    EMITTER_B,
    HEIGHT,
    SCENE_UNIT_TO_MM,
    WIDTH,
    camera_to_world,
    scene_planes,
)

from lensed_host import channels, exr, sources


def _unit(v):
    v = np.asarray(v, dtype=np.float64)
    return v / np.linalg.norm(v)


def _blob_center(blob):
    rows, cols = blob
    return (cols.start + cols.stop) / 2.0, (rows.start + rows.stop) / 2.0


def test_multipart_info_qualifies_channels_and_reads_camera(scene_exr):
    described = exr.info(scene_exr)
    assert [p["name"] for p in described["parts"]] == ["rgba", "P"]
    assert described["channels"] == ["rgba/R", "rgba/G", "rgba/B", "P/P.X", "P/P.Y", "P/P.Z"]
    assert (described["width"], described["height"]) == (WIDTH, HEIGHT)
    camera = described["camera"]
    assert camera["focalLengthMm"] == 35.0
    assert camera["pixelAspect"] == 1.0
    np.testing.assert_allclose(np.reshape(camera["cameraToWorld"], (4, 4)), camera_to_world(), atol=1e-5)


def test_read_channels_round_trip(scene_exr):
    rgb, world = scene_planes()
    planes = exr.read_channels(scene_exr, ["rgba/G", "P/P.Z", "P.X"])
    assert planes["rgba/G"].dtype == np.float32
    assert planes["rgba/G"].shape == (HEIGHT, WIDTH)
    np.testing.assert_allclose(planes["rgba/G"], rgb[..., 1], rtol=1e-6)
    np.testing.assert_allclose(planes["P/P.Z"], world[..., 2], rtol=1e-6)
    np.testing.assert_allclose(planes["P.X"], world[..., 0], rtol=1e-6)


def test_read_channels_rejects_unknown_name(scene_exr):
    with pytest.raises(ValueError):
        exr.read_channels(scene_exr, ["nope"])


def test_single_part_write_keeps_bare_names(tmp_path):
    path = tmp_path / "single.exr"
    plane = np.arange(12, dtype=np.float32).reshape(3, 4)
    exr.write(path, {"R": plane, "G": plane * 2, "B": plane * 3}, {"note": "x", "count": 3})
    described = exr.info(path)
    assert described["channels"] == ["R", "G", "B"]
    assert described["metadata"]["note"] == "x"
    np.testing.assert_array_equal(exr.read_channels(path, ["B"])["B"], plane * 3)


def test_preview_png(scene_exr):
    png = exr.preview_png(scene_exr)
    assert png.startswith(b"\x89PNG\r\n\x1a\n")


def test_emitters_from_exr_positions(scene_exr, rig):
    described = exr.info(scene_exr)
    guess = channels.guess(described["channels"], "arnold")
    assert guess["position"] == ["P/P.X", "P/P.Y", "P/P.Z"]
    assert guess["color"] == ["rgba/R", "rgba/G", "rgba/B"]
    planes = exr.read_channels(scene_exr, guess["position"] + guess["color"])
    positions = np.stack([planes[n] for n in guess["position"]], axis=-1)
    colors = np.stack([planes[n] for n in guess["color"]], axis=-1)

    emitters = sources.emitters_from_positions(positions, colors, described["camera"]["cameraToWorld"], rig)

    assert len(emitters) == 2
    np.testing.assert_allclose(emitters[0]["dir"], _unit(EMITTER_A), atol=1e-5)
    np.testing.assert_allclose(emitters[1]["dir"], _unit(EMITTER_B), atol=1e-5)
    assert emitters[0]["distanceMm"] == pytest.approx(np.linalg.norm(EMITTER_A) * SCENE_UNIT_TO_MM, rel=1e-5)
    assert emitters[1]["distanceMm"] == pytest.approx(np.linalg.norm(EMITTER_B) * SCENE_UNIT_TO_MM, rel=1e-5)
    np.testing.assert_allclose(emitters[0]["radiance"], COLOR_A, rtol=1e-6)
    np.testing.assert_allclose(emitters[1]["radiance"], COLOR_B, rtol=1e-6)
    assert set(emitters[0]) == {"dir", "distanceMm", "radiance", "angularRadius", "pixel", "pixelCount", "inFrame", "edge", "hiddenFraction"}
    assert emitters[0]["inFrame"] and not emitters[0]["edge"]
    assert emitters[0]["pixelCount"] == 9


def test_emitters_from_luminance_directions(rig):
    rgb, _ = scene_planes()
    efl = 50.0
    emitters = sources.emitters_from_luminance(rgb, rig, efl_mm=efl)
    assert len(emitters) == 2
    width_mm, height_mm = rig["sensor"]["width"], rig["sensor"]["height"]
    for emitter, blob, color in ((emitters[0], BLOB_A, COLOR_A), (emitters[1], BLOB_B, COLOR_B)):
        col, row = _blob_center(blob)
        x = (0.5 - col / WIDTH) * width_mm
        y = (row / HEIGHT - 0.5) * height_mm
        np.testing.assert_allclose(emitter["dir"], _unit([-x, -y, -efl]), atol=1e-12)
        np.testing.assert_allclose(emitter["radiance"], color)
        assert emitter["distanceMm"] == rig["sources"]["assumedDistanceMm"]
    # Blob A sits in the upper left of the plate, so it lies up and to the left in the lens frame.
    assert emitters[0]["dir"][0] < 0 and emitters[0]["dir"][1] > 0
    rows, cols = BLOB_A
    solid_angle = 0.0
    for row in range(rows.start, rows.stop):
        for col in range(cols.start, cols.stop):
            x = (0.5 - (col + 0.5) / WIDTH) * width_mm
            y = ((row + 0.5) / HEIGHT - 0.5) * height_mm
            cosine = efl / math.sqrt(x * x + y * y + efl * efl)
            solid_angle += (width_mm / WIDTH) * (height_mm / HEIGHT) * cosine**3 / efl**2
    assert emitters[0]["angularRadius"] == pytest.approx(math.sqrt(solid_angle / math.pi), rel=1e-12)
    assert emitters[0]["pixel"] == list(_blob_center(BLOB_A))


def test_centered_blob_points_straight_ahead(rig):
    rgb = np.zeros((HEIGHT, WIDTH, 3))
    rgb[23:25, 31:33] = 5.0
    (emitter,) = sources.emitters_from_luminance(rgb, rig, efl_mm=50.0)
    np.testing.assert_allclose(emitter["dir"], [0.0, 0.0, -1.0], atol=1e-12)


def test_min_pixels_and_max_emitters(rig):
    rgb, _ = scene_planes()
    rig["sources"]["maxEmitters"] = 1
    (only,) = sources.emitters_from_luminance(rgb, rig, efl_mm=50.0)
    np.testing.assert_allclose(only["radiance"], COLOR_A)
    rig["sources"]["maxEmitters"] = 512
    rig["sources"]["minPixels"] = 9
    (big,) = sources.emitters_from_luminance(rgb, rig, efl_mm=50.0)
    np.testing.assert_allclose(big["radiance"], COLOR_A)


def test_diagonal_pixels_are_separate_components(rig):
    rgb = np.zeros((HEIGHT, WIDTH, 3))
    rgb[5, 5] = rgb[6, 6] = 4.0
    rig["sources"]["minPixels"] = 1
    assert len(sources.emitters_from_luminance(rgb, rig, efl_mm=50.0)) == 2


def test_paraxial_efl_of_thin_lens(rig):
    n = sources.glass_index({"n": 1.5, "v": 60.0}, 550.0)
    expected = 1.0 / ((n - 1.0) * (2.0 / 50.0))
    assert sources.paraxial_efl(rig["lens"]) == pytest.approx(expected, rel=1e-12)
    assert sources.glass_index({"n": 1.5, "v": 60.0}, 587.6) == pytest.approx(1.5)
    rgb = np.zeros((HEIGHT, WIDTH, 3))
    rgb[1:3, 1:3] = 5.0
    (emitter,) = sources.emitters_from_luminance(rgb, rig)
    x = (0.5 - 2.0 / WIDTH) * rig["sensor"]["width"]
    y = (2.0 / HEIGHT - 0.5) * rig["sensor"]["height"]
    np.testing.assert_allclose(emitter["dir"], _unit([-x, -y, -expected]), atol=1e-12)


def test_catalog_glass_needs_explicit_efl(rig):
    rig["lens"]["surfaces"][0]["glass"] = "N-BK7"
    with pytest.raises(ValueError, match="eflMm"):
        sources.emitters_from_luminance(np.zeros((4, 4, 3)), rig)


def test_camera_metadata_variants():
    world_to_camera = np.linalg.inv(camera_to_world())
    # A column vector matrix with its translation in the last column is accepted as is.
    column = exr.camera_metadata({"exr/worldToCamera": world_to_camera.ravel().tolist()})
    np.testing.assert_allclose(np.reshape(column["cameraToWorld"], (4, 4)), camera_to_world(), atol=1e-9)
    vray = exr.camera_metadata({
        "cameraTransform": camera_to_world().T.ravel().tolist(),
        "cameraAperture": 36.0,
        "cameraFov": 2.0 * math.degrees(math.atan(18.0 / 50.0)),
    })
    np.testing.assert_allclose(np.reshape(vray["cameraToWorld"], (4, 4)), camera_to_world(), atol=1e-9)
    assert vray["focalLengthMm"] == pytest.approx(50.0)
    assert exr.camera_metadata({"compression": "zip"}) is None


def test_anamorphic_efl_x_widens_the_horizontal_field(rig):
    rgb, _ = scene_planes()
    efl = 50.0
    efl_x = 25.0
    spherical = sources.emitters_from_luminance(rgb, rig, efl_mm=efl)
    anamorphic = sources.emitters_from_luminance(rgb, rig, efl_mm=efl, efl_x_mm=efl_x)
    width_mm, height_mm = rig["sensor"]["width"], rig["sensor"]["height"]
    for emitter, blob in ((anamorphic[0], BLOB_A), (anamorphic[1], BLOB_B)):
        col, row = _blob_center(blob)
        x = (0.5 - col / WIDTH) * width_mm
        y = (row / HEIGHT - 0.5) * height_mm
        np.testing.assert_allclose(emitter["dir"], _unit([-x / efl_x, -y / efl, -1.0]), atol=1e-12)
        position = sources.field_position(emitter["dir"], rig, efl, efl_x)
        np.testing.assert_allclose(position["sensor"], [x, y], atol=1e-9)
    # Each pixel covers twice the horizontal angle, so the solid angle doubles near the axis and the radiance is unchanged.
    rows, cols = BLOB_A
    solid_angle = 0.0
    for row in range(rows.start, rows.stop):
        for col in range(cols.start, cols.stop):
            x = (0.5 - (col + 0.5) / WIDTH) * width_mm
            y = ((row + 0.5) / HEIGHT - 0.5) * height_mm
            q = 1.0 + (x / efl_x) ** 2 + (y / efl) ** 2
            solid_angle += (width_mm / WIDTH) * (height_mm / HEIGHT) / (efl_x * efl * q**1.5)
    assert anamorphic[0]["angularRadius"] == pytest.approx(math.sqrt(solid_angle / math.pi), rel=1e-12)
    assert anamorphic[0]["angularRadius"] > spherical[0]["angularRadius"]
    np.testing.assert_allclose(anamorphic[0]["radiance"], spherical[0]["radiance"])


def test_color_values_that_are_not_finite_follow_the_plate_rule(rig):
    rgb, world = scene_planes()
    zeroed = rgb.copy()
    # A NaN component inside blob A, lone NaN and negative infinite pixels away from both blobs, and a positive infinite pixel, which reads as 65504.
    rgb[11, 11, 1] = np.nan
    zeroed[11, 11, 1] = 0.0
    for row, col, value, read in ((40, 5, np.inf, sources.PLATE_POSITIVE_INFINITY), (5, 60, -np.inf, 0.0), (44, 30, np.nan, 0.0)):
        rgb[row, col] = value
        zeroed[row, col] = read
    assert sources.PLATE_POSITIVE_INFINITY == 65504.0
    rig["sources"]["minPixels"] = 1
    for colorspace in ("rec709", "acescg"):
        ours = sources.emitters_from_luminance(rgb, rig, efl_mm=50.0, colorspace=colorspace)
        assert all(np.isfinite(e["radiance"]).all() for e in ours)
        assert ours == sources.emitters_from_luminance(zeroed, rig, efl_mm=50.0, colorspace=colorspace)
        placed = sources.emitters_from_positions(world, rgb, camera_to_world().ravel(), rig, efl_mm=50.0, colorspace=colorspace)
        assert placed == sources.emitters_from_positions(world, zeroed, camera_to_world().ravel(), rig, efl_mm=50.0, colorspace=colorspace)
