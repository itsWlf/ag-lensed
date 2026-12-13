"""Mesh lights, meshes, and xforms as sources: placed at the center of their bounding box and sized by it or by a radius, switched on and tuned per source in `sources.usd.lights`."""

import math

import numpy as np
import pytest
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux

from lensed_host import sources, usd

RIG = {
    "camera": {"sceneUnitToMm": 10.0},
    "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9},
}

# A square of side 2 in the plane z = -10.
SQUARE = [(-1, -1, -10), (1, -1, -10), (1, 1, -10), (-1, 1, -10)]


def quad(stage, path, corners, offset=(0.0, 0.0, 0.0)):
    mesh = UsdGeom.Mesh.Define(stage, path)
    mesh.CreatePointsAttr([Gf.Vec3f(c[0] + offset[0], c[1] + offset[1], c[2] + offset[2]) for c in corners])
    mesh.CreateFaceVertexCountsAttr([4])
    mesh.CreateFaceVertexIndicesAttr([0, 1, 2, 3])
    return mesh


@pytest.fixture
def stage_path(tmp_path):
    stage = Usd.Stage.CreateNew(str(tmp_path / "scene.usda"))
    UsdGeom.Camera.Define(stage, "/cam")
    panel = quad(stage, "/panel", SQUARE)
    UsdLux.LightAPI.Apply(panel.GetPrim())
    panel.GetPrim().CreateAttribute("inputs:intensity", Sdf.ValueTypeNames.Float).Set(80.0)
    quad(stage, "/wall", SQUARE, offset=(-5.0, 0.0, 0.0))
    marker = UsdGeom.Xform.Define(stage, "/marker")
    marker.AddTranslateOp().Set(Gf.Vec3d(0.0, 3.0, -20.0))
    stage.GetRootLayer().Save()
    return tmp_path / "scene.usda"


def emitters(stage_path, selection=None):
    scene = usd.lights_and_camera(stage_path, "/cam", selection=selection)
    return scene, sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], RIG, selection=selection)


def emitter(found, path):
    return next(e for e in found if e["lightPath"] == path)


def test_mesh_light_sits_at_the_center_of_its_bounds_and_takes_its_size_from_them(stage_path):
    scene, found = emitters(stage_path)
    panel = emitter(found, "/panel")
    assert panel["distanceMm"] == pytest.approx(100.0)
    assert panel["dir"] == pytest.approx([0.0, 0.0, -1.0])
    assert panel["angularRadius"] == pytest.approx(math.atan(math.sqrt(4.0 / math.pi) * 10.0 / 100.0))
    assert panel["radiance"] == pytest.approx([80.0, 80.0, 80.0])
    assert next(l for l in scene["lights"] if l["path"] == "/panel")["position"] == pytest.approx([0.0, 0.0, -10.0])


def test_a_plain_mesh_is_not_a_source_until_enabled(stage_path):
    scene, found = emitters(stage_path)
    assert all(l["path"] != "/wall" for l in scene["lights"])
    assert all(e["lightPath"] != "/wall" for e in found)
    _, found = emitters(stage_path, {"/wall": {"enabled": True}})
    wall = emitter(found, "/wall")
    assert wall["radiance"] == pytest.approx([1.0, 1.0, 1.0])
    assert wall["dir"][0] < 0.0
    assert wall["angularRadius"] > 0.0


def test_color_intensity_exposure_and_gain_replace_and_scale_the_radiance(stage_path):
    selection = {
        "/wall": {"enabled": True, "color": [1.0, 0.5, 0.25], "intensity": 4.0, "exposure": 1.0, "gain": 0.5},
        "/panel": {"color": [0.0, 1.0, 0.0]},
    }
    _, found = emitters(stage_path, selection)
    assert emitter(found, "/wall")["radiance"] == pytest.approx([4.0, 2.0, 1.0])
    assert emitter(found, "/panel")["radiance"] == pytest.approx([0.0, 80.0, 0.0])


def test_an_xform_is_a_point_with_the_radius_given(stage_path):
    _, found = emitters(stage_path, {"/marker": {"enabled": True}})
    marker = emitter(found, "/marker")
    assert marker["angularRadius"] == 0.0
    assert marker["distanceMm"] == pytest.approx(math.hypot(3.0, 20.0) * 10.0)
    _, found = emitters(stage_path, {"/marker": {"enabled": True, "radius": 1.0}})
    assert emitter(found, "/marker")["angularRadius"] == pytest.approx(math.atan(10.0 / (math.hypot(3.0, 20.0) * 10.0)))


def test_a_radius_replaces_the_one_computed_from_the_mesh(stage_path):
    _, found = emitters(stage_path, {"/panel": {"radius": 0.5}})
    assert emitter(found, "/panel")["angularRadius"] == pytest.approx(math.atan(0.5 * 10.0 / 100.0))


def test_shape_point_reads_a_mesh_as_a_point_at_its_origin(stage_path):
    stage = Usd.Stage.Open(str(stage_path))
    moved = quad(stage, "/moved", [(-1, -1, 0), (1, -1, 0), (1, 1, 0), (-1, 1, 0)])
    moved.AddTranslateOp().Set(Gf.Vec3d(4.0, 0.0, -10.0))
    stage.GetRootLayer().Save()
    _, found = emitters(stage_path, {"/moved": {"enabled": True, "shape": "point"}})
    point = emitter(found, "/moved")
    assert point["angularRadius"] == 0.0
    assert point["dir"] == pytest.approx(np.array([4.0, 0.0, -10.0]) / math.hypot(4.0, 10.0))
    _, found = emitters(stage_path, {"/moved": {"enabled": True, "shape": "point", "radius": 1.0}})
    assert emitter(found, "/moved")["angularRadius"] > 0.0
    _, found = emitters(stage_path, {"/moved": {"enabled": True}})
    assert emitter(found, "/moved")["angularRadius"] == pytest.approx(math.atan(math.sqrt(4.0 / math.pi) * 10.0 / (math.hypot(4.0, 10.0) * 10.0)))


def test_the_inventory_lists_meshes_and_xforms_that_are_not_lights(stage_path):
    listed = {s["path"]: s["type"] for s in usd.stage_inventory(stage_path)["sources"]}
    assert listed == {"/wall": "Mesh", "/marker": "Xform"}


def test_a_source_behind_a_mesh_is_occluded(stage_path):
    stage = Usd.Stage.Open(str(stage_path))
    quad(stage, "/shade", [(-3, -3, -5), (3, -3, -5), (3, 3, -5), (-3, 3, -5)], offset=(-5.0, 0.0, 0.0))
    stage.GetRootLayer().Save()
    selection = {"/wall": {"enabled": True}}
    scene = usd.lights_and_camera(stage_path, "/cam", occlusion=True, selection=selection)
    assert next(l for l in scene["lights"] if l["path"] == "/wall")["visibleFraction"] == 0.0
    found = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], RIG, selection=selection)
    assert all(e["lightPath"] != "/wall" for e in found)
    np.testing.assert_allclose(emitter(found, "/panel")["dir"], [0.0, 0.0, -1.0], atol=1e-9)


def test_a_heavy_mesh_is_not_read_face_by_face(stage_path, monkeypatch):
    stage = Usd.Stage.Open(str(stage_path))
    count = 300000
    mesh = UsdGeom.Mesh.Define(stage, "/heavy")
    mesh.CreatePointsAttr([Gf.Vec3f(i % 100, (i // 100) % 100, -50.0) for i in range(count)])
    mesh.CreateFaceVertexCountsAttr([3] * (count // 3))
    mesh.CreateFaceVertexIndicesAttr(list(range(count)))
    UsdLux.LightAPI.Apply(mesh.GetPrim())
    stage.GetRootLayer().Save()

    def refuse(*args, **kwargs):
        raise AssertionError("the faces were read")

    monkeypatch.setattr(usd, "_mesh_triangles", refuse)
    _, found = emitters(stage_path, {"/heavy": {"radius": 3.0}})
    assert emitter(found, "/heavy")["angularRadius"] > 0.0


def test_bounds_come_from_the_points_not_a_stale_authored_extent(stage_path):
    stage = Usd.Stage.Open(str(stage_path))
    panel = UsdGeom.Mesh(stage.GetPrimAtPath("/panel"))
    panel.CreateExtentAttr([Gf.Vec3f(-0.5, -0.5, -0.5), Gf.Vec3f(0.5, 0.5, 0.5)])
    stage.GetRootLayer().Save()
    scene, found = emitters(stage_path)
    assert next(l for l in scene["lights"] if l["path"] == "/panel")["position"] == pytest.approx([0.0, 0.0, -10.0])
    assert emitter(found, "/panel")["distanceMm"] == pytest.approx(100.0)


def lamp_with_subsets(stage_path):
    """A mesh light of two squares, a housing at x = -2 and a lens at x = 2, with a GeomSubset for each."""
    stage = Usd.Stage.Open(str(stage_path))
    mesh = UsdGeom.Mesh.Define(stage, "/lamp")
    corners = [(-3, -1, -10), (-1, -1, -10), (-1, 1, -10), (-3, 1, -10), (1, -1, -10), (3, -1, -10), (3, 1, -10), (1, 1, -10)]
    mesh.CreatePointsAttr([Gf.Vec3f(*c) for c in corners])
    mesh.CreateFaceVertexCountsAttr([4, 4])
    mesh.CreateFaceVertexIndicesAttr([0, 1, 2, 3, 4, 5, 6, 7])
    UsdGeom.Subset.CreateGeomSubset(mesh, "housing", UsdGeom.Tokens.face, [0])
    UsdGeom.Subset.CreateGeomSubset(mesh, "lens", UsdGeom.Tokens.face, [1])
    UsdLux.LightAPI.Apply(mesh.GetPrim())
    stage.GetRootLayer().Save()


def test_a_subset_places_the_source_on_its_faces(stage_path):
    lamp_with_subsets(stage_path)
    scene, found = emitters(stage_path)
    lamp = next(l for l in scene["lights"] if l["path"] == "/lamp")
    assert lamp["subsets"] == ["housing", "lens"]
    assert lamp["bounds"]["center"] == pytest.approx([0.0, 0.0, -10.0])
    assert lamp["subsetBounds"]["lens"]["center"] == pytest.approx([2.0, 0.0, -10.0])
    assert emitter(found, "/lamp")["dir"][0] == pytest.approx(0.0, abs=1e-12)
    _, found = emitters(stage_path, {"/lamp": {"subset": "lens"}})
    lens = emitter(found, "/lamp")
    assert lens["dir"] == pytest.approx(np.array([2.0, 0.0, -10.0]) / math.hypot(2.0, 10.0))
    assert lens["angularRadius"] == pytest.approx(math.atan(math.sqrt(4.0 / math.pi) * 10.0 / (math.hypot(2.0, 10.0) * 10.0)))


def test_the_mapping_chooses_the_subset_without_reading_the_stage_again(stage_path):
    """A host hands over the scene once; the subset, shape, and radius of the selection still move the emitter."""
    lamp_with_subsets(stage_path)
    scene = usd.lights_and_camera(stage_path, "/cam")
    for selection, x in (({"/lamp": {"subset": "lens"}}, 2.0), ({"/lamp": {"subset": "housing"}}, -2.0), ({"/lamp": {"subset": "missing"}}, 0.0)):
        found = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], RIG, selection=selection)
        assert emitter(found, "/lamp")["dir"][0] == pytest.approx(x / math.hypot(x, 10.0), abs=1e-12)
    found = sources.emitters_from_lights(scene["lights"], scene["camera"]["cameraToWorld"], RIG, selection={"/lamp": {"subset": "lens", "radius": 0.5}})
    assert emitter(found, "/lamp")["angularRadius"] == pytest.approx(math.atan(0.5 * 10.0 / (math.hypot(2.0, 10.0) * 10.0)))
