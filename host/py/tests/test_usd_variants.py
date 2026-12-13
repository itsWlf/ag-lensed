"""USD stages as DCCs write them: sphere, rect, and dome lights with a camera, the pre 21.02 light schema, instanced lights, and animation."""

import copy

import numpy as np
import pytest
from conftest import RIG, camera_to_world, to_world
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux

from lensed_host import sources, usd

# Camera space light positions in scene units.
POINTS = {"sphereA": (-20.0, 10.0, -300.0), "sphereB": (40.0, -5.0, -500.0), "rectC": (-60.0, -30.0, -400.0)}


def gf_matrix(column_major):
    """A rig matrix (column vector convention) as a Gf.Matrix4d (row vector convention)."""
    return Gf.Matrix4d(*np.asarray(column_major, dtype=float).T.ravel().tolist())


def build_stage(path, legacy=False):
    stage = Usd.Stage.CreateNew(str(path))
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    UsdGeom.Xform.Define(stage, "/World")
    camera = UsdGeom.Camera.Define(stage, "/World/cam")
    camera.AddTransformOp().Set(gf_matrix(camera_to_world()))
    camera.GetFocalLengthAttr().Set(35.0)
    camera.GetHorizontalApertureAttr().Set(36.0)
    for name, point in POINTS.items():
        kind = UsdLux.RectLight if name.startswith("rect") else UsdLux.SphereLight
        light = kind.Define(stage, f"/World/{name}")
        UsdGeom.XformCommonAPI(light.GetPrim()).SetTranslate(Gf.Vec3d(*to_world(np.array(point)).tolist()))
        prim = light.GetPrim()
        if legacy:
            prim.CreateAttribute("intensity", Sdf.ValueTypeNames.Float).Set(100.0)
            prim.CreateAttribute("color", Sdf.ValueTypeNames.Color3f).Set(Gf.Vec3f(1.0, 0.5, 0.25))
            if name.startswith("rect"):
                prim.CreateAttribute("width", Sdf.ValueTypeNames.Float).Set(4.0)
                prim.CreateAttribute("height", Sdf.ValueTypeNames.Float).Set(2.0)
            else:
                prim.CreateAttribute("radius", Sdf.ValueTypeNames.Float).Set(2.0)
        else:
            light.CreateIntensityAttr(100.0)
            light.CreateColorAttr(Gf.Vec3f(1.0, 0.5, 0.25))
            if name.startswith("rect"):
                light.CreateWidthAttr(4.0)
                light.CreateHeightAttr(2.0)
            else:
                light.CreateRadiusAttr(2.0)
    UsdLux.DomeLight.Define(stage, "/World/dome").CreateIntensityAttr(1.0)
    stage.GetRootLayer().Save()
    return stage


def rig():
    result = copy.deepcopy(RIG)
    result["sources"]["mode"] = "usd"
    return result


def check_emitters(scene):
    emitters = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], rig())
    assert len(emitters) == len(POINTS)
    scale = RIG["camera"]["sceneUnitToMm"]
    for point in POINTS.values():
        direction = np.array(point) / np.linalg.norm(point)
        best = min(emitters, key=lambda e: np.linalg.norm(np.array(e["dir"]) - direction))
        np.testing.assert_allclose(best["dir"], direction, atol=1e-9)
        assert abs(best["distanceMm"] - np.linalg.norm(point) * scale) < 1e-6
        np.testing.assert_allclose(best["radiance"], [100.0, 50.0, 25.0])
    return emitters


@pytest.mark.parametrize("legacy", [False, True])
def test_sphere_rect_dome_and_camera(tmp_path, legacy):
    build_stage(tmp_path / "stage.usda", legacy=legacy)
    scene = usd.lights_and_camera(tmp_path / "stage.usda")
    assert scene["camera"]["path"] == "/World/cam"
    assert scene["camera"]["focalLengthMm"] == 35.0
    np.testing.assert_allclose(scene["camera"]["cameraToWorld"], camera_to_world().ravel(), atol=1e-12)
    assert sorted(light["type"] for light in scene["lights"]) == ["DomeLight", "RectLight", "SphereLight", "SphereLight"]
    assert scene["metersPerUnit"] == 0.01
    assert scene["timeCode"] is None
    rect = next(light for light in scene["lights"] if light["type"] == "RectLight")
    assert (rect["width"], rect["height"]) == (4.0, 2.0)
    check_emitters(scene)


def test_instanced_lights_are_found(tmp_path):
    stage = Usd.Stage.CreateNew(str(tmp_path / "instanced.usda"))
    camera = UsdGeom.Camera.Define(stage, "/cam")
    camera.AddTransformOp().Set(gf_matrix(camera_to_world()))
    UsdLux.SphereLight.Define(stage, "/proto/light").CreateRadiusAttr(1.0)
    for k, point in enumerate(POINTS.values()):
        holder = UsdGeom.Xform.Define(stage, f"/rig{k}")
        holder.GetPrim().GetReferences().AddInternalReference("/proto")
        holder.GetPrim().SetInstanceable(True)
        UsdGeom.XformCommonAPI(holder.GetPrim()).SetTranslate(Gf.Vec3d(*to_world(np.array(point)).tolist()))
    stage.GetPrimAtPath("/proto").SetSpecifier(Sdf.SpecifierClass)
    stage.GetRootLayer().Save()
    scene = usd.lights_and_camera(tmp_path / "instanced.usda")
    assert len(scene["lights"]) == len(POINTS)


def test_animated_camera_uses_the_start_time(tmp_path):
    stage = build_stage(tmp_path / "animated.usda")
    stage.SetStartTimeCode(1001)
    stage.SetEndTimeCode(1010)
    camera = UsdGeom.Camera(stage.GetPrimAtPath("/World/cam"))
    op = camera.GetOrderedXformOps()[0]
    op.GetAttr().Clear()
    op.Set(gf_matrix(camera_to_world()), 1001)
    moved = camera_to_world().copy()
    moved[:3, 3] += [100.0, 0.0, 0.0]
    op.Set(gf_matrix(moved), 1010)
    camera.GetFocalLengthAttr().Clear()
    camera.GetFocalLengthAttr().Set(50.0, 1001)
    stage.GetRootLayer().Save()
    scene = usd.lights_and_camera(tmp_path / "animated.usda")
    assert scene["timeCode"] == 1001.0
    assert scene["camera"]["focalLengthMm"] == 50.0
    check_emitters(scene)
    later = usd.lights_and_camera(tmp_path / "animated.usda", time=1010)
    np.testing.assert_allclose(later["camera"]["cameraToWorld"], moved.ravel(), atol=1e-9)


def test_invisible_light_is_skipped(tmp_path):
    stage = build_stage(tmp_path / "hidden.usda")
    UsdGeom.Imageable(stage.GetPrimAtPath("/World/sphereB")).MakeInvisible()
    stage.GetRootLayer().Save()
    scene = usd.lights_and_camera(tmp_path / "hidden.usda")
    assert "/World/sphereB" not in [light["path"] for light in scene["lights"]]
