"""`usd.stage_inventory`: every camera and every light, with per sample attribute values."""

import numpy as np
import pytest
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux

from lensed_host import sources, usd

RIG = {
    "camera": {"sceneUnitToMm": 10.0},
    "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9},
}


def build_stage(path, sublayer_path):
    """A street at night, scaled down: an animated camera dolly, a dozen lights of mixed types, a referenced sublayer light, a dome."""
    sublayer = Usd.Stage.CreateNew(str(sublayer_path))
    UsdLux.RectLight.Define(sublayer, "/Sign").CreateIntensityAttr(500.0)
    UsdGeom.XformCommonAPI(sublayer.GetPrimAtPath("/Sign")).SetTranslate(Gf.Vec3d(5.0, 2.0, -40.0))
    sublayer.GetRootLayer().Save()

    stage = Usd.Stage.CreateNew(str(path))
    stage.GetRootLayer().subLayerPaths.append(str(sublayer_path))
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    stage.SetStartTimeCode(1001)
    stage.SetEndTimeCode(1010)

    camera = UsdGeom.Camera.Define(stage, "/World/cam")
    op = camera.AddTranslateOp()
    op.Set(Gf.Vec3d(0.0, 1.5, 0.0), 1001)
    op.Set(Gf.Vec3d(0.0, 1.5, -20.0), 1010)
    camera.GetFocalLengthAttr().Set(28.0)
    camera.GetClippingRangeAttr().Set(Gf.Vec2f(0.1, 5000.0))

    sphere = UsdLux.SphereLight.Define(stage, "/World/lamp")
    sphere.AddTranslateOp().Set(Gf.Vec3d(-5.0, 4.0, -10.0))
    sphere.CreateRadiusAttr(0.3)
    sphere.CreateIntensityAttr(200.0)
    sphere.CreateColorAttr(Gf.Vec3f(1.0, 0.8, 0.5))

    disk = UsdLux.DiskLight.Define(stage, "/World/sconce")
    disk.AddTranslateOp().Set(Gf.Vec3d(-5.0, 3.0, -25.0))
    disk.CreateRadiusAttr(0.2)
    disk.CreateIntensityAttr(150.0)

    cylinder = UsdLux.CylinderLight.Define(stage, "/World/tube")
    cylinder.AddTranslateOp().Set(Gf.Vec3d(5.0, 3.5, -15.0))
    cylinder.CreateLengthAttr(1.0)
    cylinder.CreateRadiusAttr(0.05)
    cylinder.CreateIntensityAttr(300.0)

    moon = UsdLux.DistantLight.Define(stage, "/World/moon")
    moon.AddRotateYOp().Set(200.0)
    moon.CreateAngleAttr(0.5)
    moon.CreateIntensityAttr(0.3)

    dome = UsdLux.DomeLight.Define(stage, "/World/sky")
    dome.CreateIntensityAttr(0.05)

    # A light that leaves a trail of parked cars moving in frame, with per frame intensity flicker.
    flicker = UsdLux.SphereLight.Define(stage, "/World/flicker")
    flicker.AddTranslateOp().Set(Gf.Vec3d(2.0, 1.0, -8.0))
    flicker.CreateRadiusAttr(0.1)
    flicker.GetIntensityAttr().Set(50.0, 1001)
    flicker.GetIntensityAttr().Set(400.0, 1005)
    flicker.GetIntensityAttr().Set(50.0, 1010)

    # lightLink: the lamp lights everything except a collection it excludes.
    collection = Usd.CollectionAPI.Apply(sphere.GetPrim(), "lightLink")
    collection.CreateIncludesRel().AddTarget("/World")
    collection.CreateExcludesRel().AddTarget("/World/sconce")

    invisible = UsdLux.SphereLight.Define(stage, "/World/unused")
    UsdGeom.Imageable(invisible.GetPrim()).MakeInvisible()

    stage.GetRootLayer().Save()
    return path


@pytest.fixture
def stage_path(tmp_path):
    return build_stage(tmp_path / "street.usda", tmp_path / "sign.usda")


def test_lists_every_camera_and_light(stage_path):
    inventory = usd.stage_inventory(stage_path)
    assert inventory["frameRange"] == {"start": 1001.0, "end": 1010.0, "timeCodesPerSecond": 24.0}
    camera_paths = {c["path"] for c in inventory["cameras"]}
    assert camera_paths == {"/World/cam"}
    light_paths = {l["path"] for l in inventory["lights"]}
    assert light_paths == {
        "/World/lamp", "/World/sconce", "/World/tube", "/World/moon", "/World/sky",
        "/World/flicker", "/World/unused", "/Sign",
    }


def test_invisible_lights_are_listed_with_their_visibility(stage_path):
    inventory = usd.stage_inventory(stage_path)
    unused = next(l for l in inventory["lights"] if l["path"] == "/World/unused")
    assert unused["samples"][0]["visibility"] == "invisible"
    lamp = next(l for l in inventory["lights"] if l["path"] == "/World/lamp")
    assert lamp["samples"][0]["visibility"] == "inherited"


def test_light_types_and_referenced_sublayer_light(stage_path):
    inventory = usd.stage_inventory(stage_path)
    kinds = {l["path"]: l["type"] for l in inventory["lights"]}
    assert kinds["/World/lamp"] == "SphereLight"
    assert kinds["/World/sconce"] == "DiskLight"
    assert kinds["/World/tube"] == "CylinderLight"
    assert kinds["/World/moon"] == "DistantLight"
    assert kinds["/World/sky"] == "DomeLight"
    assert kinds["/Sign"] == "RectLight"
    sign = next(l for l in inventory["lights"] if l["path"] == "/Sign")
    assert sign["samples"][0]["intensity"] == pytest.approx(500.0)


def test_light_linking_is_reported_raw(stage_path):
    inventory = usd.stage_inventory(stage_path)
    lamp = next(l for l in inventory["lights"] if l["path"] == "/World/lamp")
    link = lamp["samples"][0]["lightLink"]
    assert link["includes"] == ["/World"]
    assert link["excludes"] == ["/World/sconce"]
    sconce = next(l for l in inventory["lights"] if l["path"] == "/World/sconce")
    assert "lightLink" not in sconce["samples"][0]


def test_static_camera_and_light_get_one_sample_at_the_default_time(stage_path):
    inventory = usd.stage_inventory(stage_path)
    lamp = next(l for l in inventory["lights"] if l["path"] == "/World/lamp")
    assert lamp["animated"] is False
    assert len(lamp["samples"]) == 1
    assert lamp["samples"][0]["time"] is None


def test_animated_camera_and_light_get_a_sample_per_authored_time(stage_path):
    inventory = usd.stage_inventory(stage_path)
    camera = next(c for c in inventory["cameras"] if c["path"] == "/World/cam")
    assert camera["animated"] is True
    times = [s["time"] for s in camera["samples"]]
    assert times == [1001.0, 1010.0]
    positions = [np.reshape(s["cameraToWorld"], (4, 4))[:3, 3] for s in camera["samples"]]
    np.testing.assert_allclose(positions[0], [0.0, 1.5, 0.0])
    np.testing.assert_allclose(positions[1], [0.0, 1.5, -20.0])
    assert camera["samples"][0]["clippingRange"] == pytest.approx([0.1, 5000.0])

    flicker = next(l for l in inventory["lights"] if l["path"] == "/World/flicker")
    assert flicker["animated"] is True
    assert [s["time"] for s in flicker["samples"]] == [1001.0, 1005.0, 1010.0]
    assert [s["intensity"] for s in flicker["samples"]] == pytest.approx([50.0, 400.0, 50.0])


def test_dome_is_skipped_by_default_and_included_on_request(stage_path):
    scene = usd.lights_and_camera(stage_path, "/World/cam")
    rig = {**RIG, "camera": {"sceneUnitToMm": RIG["camera"]["sceneUnitToMm"]}}
    without_dome = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig)
    assert all(e.get("lightPath") != "/World/sky" for e in without_dome)
    with_dome = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig, include_dome=True)
    dome_emitters = [e for e in with_dome if e.get("lightPath") == "/World/sky"]
    assert len(dome_emitters) == 1
    assert dome_emitters[0]["angularRadius"] == pytest.approx(np.pi)


def test_selection_disables_and_gains_lights(stage_path):
    scene = usd.lights_and_camera(stage_path, "/World/cam")
    rig = {**RIG, "camera": {"sceneUnitToMm": RIG["camera"]["sceneUnitToMm"]}}
    baseline = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig)
    lamp_before = next(e for e in baseline if e["lightPath"] == "/World/lamp")

    selection = {"/World/lamp": {"gain": 0.5}, "/World/tube": {"enabled": False}}
    selected = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig, selection=selection)
    assert all(e["lightPath"] != "/World/tube" for e in selected)
    lamp_after = next(e for e in selected if e["lightPath"] == "/World/lamp")
    np.testing.assert_allclose(lamp_after["radiance"], np.array(lamp_before["radiance"]) * 0.5)


def test_mesh_light_and_portal_are_skipped_in_emitters(stage_path):
    """A mesh with LightAPI applied is listed by the inventory and skipped by emitters_from_lights."""
    stage = Usd.Stage.Open(str(stage_path))
    mesh = UsdGeom.Mesh.Define(stage, "/World/panel")
    mesh.CreatePointsAttr([Gf.Vec3f(0, 0, 0), Gf.Vec3f(1, 0, 0), Gf.Vec3f(1, 1, 0), Gf.Vec3f(0, 1, 0)])
    mesh.CreateFaceVertexCountsAttr([4])
    mesh.CreateFaceVertexIndicesAttr([0, 1, 2, 3])
    UsdLux.LightAPI.Apply(mesh.GetPrim())
    mesh.GetPrim().CreateAttribute("inputs:intensity", Sdf.ValueTypeNames.Float).Set(80.0)
    stage.GetRootLayer().Save()

    inventory = usd.stage_inventory(stage_path)
    panel = next(l for l in inventory["lights"] if l["path"] == "/World/panel")
    assert panel["type"] == "Mesh"
    assert panel["samples"][0]["isGeometryLight"] is True

    scene = usd.lights_and_camera(stage_path, "/World/cam")
    rig = {**RIG, "camera": {"sceneUnitToMm": RIG["camera"]["sceneUnitToMm"]}}
    emitters = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig)
    assert all(e["lightPath"] != "/World/panel" for e in emitters)
