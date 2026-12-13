"""Lights and camera from a synthetic USD stage."""

import math

import numpy as np
import pytest
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux

from lensed_host import sources, usd

SCENE_UNIT_TO_MM = 10.0


def write_stage(path):
    """Camera at (0, 0, 100) looking down -z, a sphere light ahead and to the right, a distant light shining toward +z, a light behind the camera."""
    stage = Usd.Stage.CreateNew(str(path))
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    camera = UsdGeom.Camera.Define(stage, "/World/cam")
    camera.AddTranslateOp().Set(Gf.Vec3d(0.0, 0.0, 100.0))
    camera.GetFocalLengthAttr().Set(35.0)
    sphere = UsdLux.SphereLight.Define(stage, "/World/key")
    sphere.AddTranslateOp().Set(Gf.Vec3d(50.0, 0.0, 0.0))
    sphere.GetRadiusAttr().Set(5.0)
    sphere.GetIntensityAttr().Set(10.0)
    sphere.GetColorAttr().Set(Gf.Vec3f(1.0, 0.5, 0.25))
    sun = UsdLux.DistantLight.Define(stage, "/World/sun")
    sun.AddRotateYOp().Set(180.0)
    sun.GetAngleAttr().Set(0.53)
    behind = UsdLux.SphereLight.Define(stage, "/World/behind")
    behind.AddTranslateOp().Set(Gf.Vec3d(0.0, 0.0, 200.0))
    UsdLux.DomeLight.Define(stage, "/World/dome")
    stage.GetRootLayer().Save()
    return path


@pytest.fixture
def stage_path(tmp_path):
    return write_stage(tmp_path / "scene.usda")


def test_lights_and_camera(stage_path):
    scene = usd.lights_and_camera(stage_path)
    assert scene["camera"]["path"] == "/World/cam"
    assert scene["camera"]["focalLengthMm"] == pytest.approx(35.0)
    np.testing.assert_allclose(np.reshape(scene["camera"]["cameraToWorld"], (4, 4))[:3, 3], [0.0, 0.0, 100.0])
    assert scene["metersPerUnit"] == pytest.approx(0.01)
    kinds = {light["path"]: light["type"] for light in scene["lights"]}
    assert kinds["/World/key"] == "SphereLight"
    assert kinds["/World/sun"] == "DistantLight"


def test_open_stage_in_place_of_a_path(stage_path):
    """An in memory stage, as Nuke's node.getStage() returns, reads as the same stage from its file."""
    layer = Sdf.Layer.CreateAnonymous(".usda")
    layer.ImportFromString(Sdf.Layer.FindOrOpen(str(stage_path)).ExportToString())
    stage = Usd.Stage.Open(layer)
    assert stage.GetRootLayer().anonymous
    assert usd.lights_and_camera(stage) == usd.lights_and_camera(stage_path)
    assert usd.lights_and_camera(stage, "/World/cam", 0.0) == usd.lights_and_camera(stage_path, "/World/cam", 0.0)
    assert usd.stage_inventory(stage) == usd.stage_inventory(stage_path)
    with pytest.raises(ValueError):
        usd.lights_and_camera(stage, "/World/nope")


def test_missing_camera_prim(stage_path):
    with pytest.raises(ValueError):
        usd.lights_and_camera(stage_path, "/World/nope")


def test_emitters_from_lights(stage_path):
    scene = usd.lights_and_camera(stage_path, "/World/cam")
    rig = {
        "camera": {"sceneUnitToMm": SCENE_UNIT_TO_MM},
        "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9},
    }
    emitters = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig)
    assert len(emitters) == 2
    # The distant light uses the schema fallback intensity of 50000, so it ranks first.
    sun, key = emitters
    offset = np.array([50.0, 0.0, -100.0])
    np.testing.assert_allclose(key["dir"], offset / np.linalg.norm(offset), atol=1e-9)
    assert key["distanceMm"] == pytest.approx(np.linalg.norm(offset) * SCENE_UNIT_TO_MM)
    np.testing.assert_allclose(key["radiance"], [10.0, 5.0, 2.5], rtol=1e-6)
    assert key["angularRadius"] == pytest.approx(math.asin(5.0 / np.linalg.norm(offset)))
    np.testing.assert_allclose(sun["dir"], [0.0, 0.0, -1.0], atol=1e-9)
    assert sun["distanceMm"] == 1e9
    assert sun["angularRadius"] == pytest.approx(math.radians(0.53) / 2.0, rel=1e-6)


def _meter_camera_stage(authored):
    """A stage whose camera authors a 32 mm lens and a 20.955 mm aperture divided by 100, as the pipeline exports them."""
    stage = Usd.Stage.CreateInMemory()
    if authored:
        UsdGeom.SetStageMetersPerUnit(stage, 1.0)
    camera = UsdGeom.Camera.Define(stage, "/cam")
    camera.GetFocalLengthAttr().Set(0.32)
    camera.GetHorizontalApertureAttr().Set(0.20955)
    camera.GetVerticalApertureAttr().Set(0.11787)
    return stage


def test_camera_lens_values_are_hundredths():
    """Focal length and apertures are authored divided by 100, whatever metersPerUnit or the host's scene unit."""
    scene = usd.lights_and_camera(_meter_camera_stage(True))
    assert scene["lensUnitMm"] == pytest.approx(100.0)
    assert scene["lensUnitSource"] == "hundredths"
    assert scene["camera"]["focalLengthMm"] == pytest.approx(32.0)
    assert scene["camera"]["horizontalApertureMm"] == pytest.approx(20.955)
    unauthored = _meter_camera_stage(False)
    assert usd.lights_and_camera(unauthored)["camera"]["focalLengthMm"] == pytest.approx(32.0)
    scene = usd.lights_and_camera(unauthored, scene_unit_mm=1000.0)
    assert scene["camera"]["focalLengthMm"] == pytest.approx(32.0)
    assert scene["camera"]["verticalApertureMm"] == pytest.approx(11.787)
    inventory = usd.stage_inventory(unauthored, scene_unit_mm=1000.0)
    assert inventory["cameras"][0]["samples"][0]["horizontalApertureMm"] == pytest.approx(20.955)
    assert inventory["lensUnitSource"] == "hundredths"


def _millimeter_camera_stage(meters_per_unit):
    """A stage whose camera authors plain millimeters (50 mm lens, 20.955 mm aperture), as Nuke's USD camera does."""
    stage = Usd.Stage.CreateInMemory()
    if meters_per_unit is not None:
        UsdGeom.SetStageMetersPerUnit(stage, meters_per_unit)
    camera = UsdGeom.Camera.Define(stage, "/cam")
    camera.GetFocalLengthAttr().Set(50.0)
    camera.GetHorizontalApertureAttr().Set(20.955)
    camera.GetVerticalApertureAttr().Set(15.2908)
    return stage


def test_millimeter_camera_in_meter_stage_is_not_scaled():
    """A stage that authors metersPerUnit 1 but writes millimeter lens values keeps them."""
    stage = _millimeter_camera_stage(1.0)
    scene = usd.lights_and_camera(stage)
    assert scene["lensUnitMm"] == pytest.approx(1.0)
    assert scene["lensUnitSource"] == "millimeters"
    assert scene["camera"]["focalLengthMm"] == pytest.approx(50.0)
    assert scene["camera"]["horizontalApertureMm"] == pytest.approx(20.955)
    inventory = usd.stage_inventory(stage)
    assert inventory["lensUnitMm"] == pytest.approx(1.0)
    assert inventory["lensUnitSource"] == "millimeters"
    sample = inventory["cameras"][0]["samples"][0]
    assert sample["focalLengthMm"] == pytest.approx(50.0)
    assert sample["horizontalApertureMm"] == pytest.approx(20.955)


def test_centimeter_stage_reads_millimeters(stage_path):
    """A centimeter stage, authored or the fallback, keeps the authored values, whatever the host's scene unit."""
    assert usd.lights_and_camera(stage_path, scene_unit_mm=1000.0)["camera"]["focalLengthMm"] == pytest.approx(35.0)


def _tube_stage(segments=48, radius=2.0, depth=6.0):
    """A disk light of radius 1 at the origin facing +z (toward a camera on +z) at the bottom of an open tube of the given radius and depth along +z, like a lamp in its housing."""
    stage = Usd.Stage.CreateInMemory()
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    light = UsdLux.DiskLight.Define(stage, "/lamp/light")
    light.GetRadiusAttr().Set(1.0)
    # A disk light emits along its -z axis; turned half a turn about x it shines toward +z.
    light.AddRotateXOp().Set(180.0)
    points, counts, indices = [], [], []
    for i in range(segments):
        a = 2 * math.pi * i / segments
        points += [Gf.Vec3f(radius * math.cos(a), radius * math.sin(a), 0.0), Gf.Vec3f(radius * math.cos(a), radius * math.sin(a), depth)]
    for i in range(segments):
        j = (i + 1) % segments
        counts.append(4)
        indices += [2 * i, 2 * j, 2 * j + 1, 2 * i + 1]
    tube = UsdGeom.Mesh.Define(stage, "/lamp/tube")
    tube.GetPointsAttr().Set(points)
    tube.GetFaceVertexCountsAttr().Set(counts)
    tube.GetFaceVertexIndicesAttr().Set(indices)
    tube.GetExtentAttr().Set([Gf.Vec3f(-radius, -radius, 0.0), Gf.Vec3f(radius, radius, depth)])
    return stage


def _visible(stage, camera, ignore=()):
    cam = UsdGeom.Camera.Define(stage, "/cam")
    cam.ClearXformOpOrder()
    cam.AddTranslateOp().Set(Gf.Vec3d(*camera))
    scene = usd.lights_and_camera(stage, "/cam", occlusion=True, occlusion_ignore=ignore)
    return scene["lights"][0]


def test_occlusion_of_a_light_in_a_tube():
    """On the tube's axis the camera sees the whole disk; as it moves off axis the near rim cuts the disk, so the visible centroid moves to the far side of the tube; far off axis the disk is hidden."""
    stage = _tube_stage()
    on_axis = _visible(stage, (0.0, 0.0, 100.0))
    assert on_axis["visibleFraction"] == pytest.approx(1.0)
    np.testing.assert_allclose(on_axis["visiblePosition"], [0.0, 0.0, 0.0], atol=0.05)
    # At x = 30 for z = 100 the view slope is 0.3: a ray from x0 on the disk reaches the 6 deep rim at x0 + 1.8, inside the radius 2 only for x0 below 0.2, so the part of the disk toward the camera is cut.
    cut = _visible(stage, (30.0, 0.0, 100.0))
    assert 0.2 < cut["visibleFraction"] < 0.9
    assert cut["visiblePosition"][0] < -0.1
    hidden = _visible(stage, (100.0, 0.0, 20.0))
    assert hidden["visibleFraction"] == 0.0
    assert "visiblePosition" not in hidden
    # A mesh that matches an ignore pattern does not block.
    assert _visible(stage, (100.0, 0.0, 20.0), ignore=("*/tube",))["visibleFraction"] == pytest.approx(1.0)


def test_occlusion_off_leaves_the_lights_as_they_were(stage_path):
    scene = usd.lights_and_camera(stage_path, "/World/cam")
    assert all("visibleFraction" not in light for light in scene["lights"])
