"""Occlusion of USD lights: the numpy path against the loop without numpy, the triangle cache, and stages kept open between reads."""

import math
import os

import numpy as np
import pytest
from pxr import Gf, Usd, UsdGeom, UsdLux

from lensed_host import usd


@pytest.fixture(autouse=True)
def fresh_caches():
    """Each test starts with no open stages and no cached triangles."""
    usd._open_stages.clear()
    usd._static_triangles.clear()
    usd._visibility_cache.clear()
    yield
    usd._open_stages.clear()
    usd._static_triangles.clear()
    usd._visibility_cache.clear()


def _mesh(stage, path, points, counts, indices, xform=None):
    mesh = UsdGeom.Mesh.Define(stage, path)
    mesh.GetPointsAttr().Set([Gf.Vec3f(*p) for p in points])
    mesh.GetFaceVertexCountsAttr().Set(counts)
    mesh.GetFaceVertexIndicesAttr().Set(indices)
    if xform:
        xform(mesh)
    return mesh


def _grid_wall(stage, path, z, size, cells, xform=None):
    """A square wall at height z of side `size`, split into cells by cells quads, with a hole in the middle cell."""
    points, counts, indices = [], [], []
    n = cells + 1
    for i in range(n):
        for j in range(n):
            points.append((-size / 2 + size * i / cells, -size / 2 + size * j / cells, z))
    for i in range(cells):
        for j in range(cells):
            if i == cells // 2 and j == cells // 2:
                continue
            counts.append(4)
            indices += [i * n + j, (i + 1) * n + j, (i + 1) * n + j + 1, i * n + j + 1]
    return _mesh(stage, path, points, counts, indices, xform)


def write_occluded_stage(path, wall_z=50.0):
    """A camera on +z looking down -z, disk, sphere, rect, cylinder, and distant lights below a wall with a hole and a smaller wall above it, a sphere light clear of both, and a mesh of a triangle, a quad, and a pentagon under a rotated and scaled transform."""
    stage = Usd.Stage.CreateNew(str(path))
    UsdGeom.SetStageMetersPerUnit(stage, 0.01)
    cam = UsdGeom.Camera.Define(stage, "/cam")
    cam.AddTranslateOp().Set(Gf.Vec3d(3.0, -2.0, 200.0))
    other = UsdGeom.Camera.Define(stage, "/cam2")
    other.AddTranslateOp().Set(Gf.Vec3d(-40.0, 30.0, 180.0))
    _grid_wall(stage, "/geo/wall", wall_z, 120.0, 12)
    _grid_wall(stage, "/geo/glass", wall_z + 20.0, 40.0, 10)

    def turned(mesh):
        mesh.AddTranslateOp().Set(Gf.Vec3d(10.0, 5.0, 20.0))
        mesh.AddRotateXYZOp().Set(Gf.Vec3f(20.0, 35.0, -10.0))
        mesh.AddScaleOp().Set(Gf.Vec3f(1.5, 0.75, 2.0))
    points = [(0, 0, 0), (8, 0, 0), (8, 6, 0), (0, 6, 0), (4, 9, 1), (-2, 4, 2), (3, 3, 5), (9, 9, 3)]
    _mesh(stage, "/geo/loose", points, [3, 4, 5], [0, 1, 2, 0, 1, 2, 3, 3, 2, 4, 5, 6], turned)
    disk = UsdLux.DiskLight.Define(stage, "/lights/disk")
    disk.AddTranslateOp().Set(Gf.Vec3d(0.0, 0.0, 0.0))
    disk.AddRotateXOp().Set(180.0)
    disk.GetRadiusAttr().Set(8.0)
    for k, (x, y) in enumerate([(30.0, 10.0), (-20.0, -25.0), (2.0, 1.0)]):
        sphere = UsdLux.SphereLight.Define(stage, f"/lights/sphere{k}")
        sphere.AddTranslateOp().Set(Gf.Vec3d(x, y, 10.0))
        sphere.GetRadiusAttr().Set(3.0)
    rect = UsdLux.RectLight.Define(stage, "/lights/rect")
    rect.AddTranslateOp().Set(Gf.Vec3d(-5.0, 4.0, 5.0))
    rect.AddRotateXOp().Set(170.0)
    rect.GetWidthAttr().Set(20.0)
    rect.GetHeightAttr().Set(10.0)
    cylinder = UsdLux.CylinderLight.Define(stage, "/lights/cylinder")
    cylinder.AddTranslateOp().Set(Gf.Vec3d(8.0, -6.0, 15.0))
    cylinder.GetLengthAttr().Set(30.0)
    cylinder.GetRadiusAttr().Set(1.5)
    clear = UsdLux.SphereLight.Define(stage, "/lights/clear")
    clear.AddTranslateOp().Set(Gf.Vec3d(90.0, 0.0, 10.0))
    clear.GetRadiusAttr().Set(3.0)
    sun = UsdLux.DistantLight.Define(stage, "/lights/sun")
    sun.AddRotateXOp().Set(185.0)
    stage.GetRootLayer().Save()
    return path


def _occlusion(path, ignore=(), camera="/cam", time=None, selection=None):
    scene = usd.lights_and_camera(path, camera, time, occlusion=True, occlusion_ignore=ignore, selection=selection)
    return {light["path"]: (light.get("visibleFraction"), light.get("visiblePosition")) for light in scene["lights"]}


@pytest.mark.parametrize("ignore", [(), ("*/glass",), ("/geo/wall", "*loose*")])
def test_numpy_path_gives_the_results_of_the_loop(tmp_path, monkeypatch, ignore):
    """Fractions and visible centroids are bit for bit those of the loop without numpy."""
    stage = write_occluded_stage(tmp_path / "occluded.usda")
    with_numpy = _occlusion(stage, ignore)
    usd._static_triangles.clear()
    usd._visibility_cache.clear()
    monkeypatch.setattr(usd, "_np", None)
    without = _occlusion(stage, ignore)
    assert with_numpy == without
    if not ignore:
        fractions = [f for f, _ in with_numpy.values()]
        assert any(f == 0.0 for f in fractions) and any(0.0 < f < 1.0 for f in fractions) and any(f == 1.0 for f in fractions)


def test_numpy_triangles_are_those_of_the_loop(tmp_path, monkeypatch):
    """Corners, centroids, radii, and grid cells of a fan triangulated mesh under a rotated, scaled transform are bit for bit the loop's."""
    stage, _ = usd._open_stage(write_occluded_stage(tmp_path / "occluded.usda"))
    code = Usd.TimeCode.Default()
    cache = UsdGeom.XformCache(code)
    for path in ("/geo/loose", "/geo/wall"):
        prim = stage.GetPrimAtPath(path)
        built = usd._mesh_triangles(prim, cache, code)
        usd._static_triangles.clear()
        monkeypatch.setattr(usd, "_np", None)
        loop = usd._mesh_triangles(prim, cache, code)
        monkeypatch.undo()
        usd._static_triangles.clear()
        arrays = built[4]
        corners = np.asarray(loop[0], dtype=np.float64)
        assert arrays["count"] == len(loop[0])
        np.testing.assert_array_equal(arrays["a"], corners[:, 0])
        np.testing.assert_array_equal(arrays["e1"], corners[:, 1] - corners[:, 0])
        np.testing.assert_array_equal(arrays["e2"], corners[:, 2] - corners[:, 0])
        np.testing.assert_array_equal(arrays["centers"], np.asarray(loop[1]))
        np.testing.assert_array_equal(arrays["radii"], np.asarray(loop[2]))
        if loop[3] is None:
            assert built[3] is None
        else:
            assert built[3][:3] == loop[3][:3]
            cells = {tuple(int(v) for v in c): [int(i) for i in found] for c, found in zip(arrays["cellCoords"], arrays["cellLists"])}
            assert cells == loop[3][3]


def test_the_loose_mesh_has_a_triangle_a_quad_and_a_pentagon(tmp_path):
    stage, _ = usd._open_stage(write_occluded_stage(tmp_path / "occluded.usda"))
    code = Usd.TimeCode.Default()
    entry = usd._mesh_triangles(stage.GetPrimAtPath("/geo/loose"), UsdGeom.XformCache(code), code)
    assert entry[4]["count"] == 1 + 2 + 3


def test_a_stage_file_stays_open_between_reads(tmp_path):
    """A second read of an unchanged file reuses the stage and the triangles read from it."""
    path = write_occluded_stage(tmp_path / "occluded.usda")
    first = _occlusion(path)
    stage, _ = usd._open_stage(path)
    cached = dict(usd._static_triangles)
    assert cached and all(key[0] == id(stage) for key in cached)
    second = _occlusion(path)
    assert second == first
    assert usd._open_stage(path)[0] is stage
    assert all(usd._static_triangles[key][1] is entry[1] for key, entry in cached.items())


def test_a_changed_stage_file_is_read_again(tmp_path):
    """Moving the wall above the camera in the file changes what a read sees, and the triangles of the old stage are dropped."""
    path = write_occluded_stage(tmp_path / "occluded.usda")
    before = _occlusion(path)
    old = usd._open_stage(path)[0]
    text = path.read_text(encoding="utf-8").replace(", 50)", ", 500)")
    assert text != path.read_text(encoding="utf-8")
    path.write_text(text, encoding="utf-8")
    later = path.stat().st_mtime_ns + 10_000_000
    os.utime(path, ns=(later, later))
    after = _occlusion(path)
    assert after != before
    assert before["/lights/sphere0"][0] == 0.0 and after["/lights/sphere0"][0] > 0.0
    assert not any(key[0] == id(old) and entry[0]() is old for key, entry in usd._static_triangles.items())


def test_a_stage_that_took_a_dead_stage_id_does_not_get_its_triangles():
    """The cache checks the stage itself, not only its id."""
    stage = Usd.Stage.CreateInMemory()
    _mesh(stage, "/m", [(0, 0, 0), (1, 0, 0), (0, 1, 0)], [3], [0, 1, 2])
    prim = stage.GetPrimAtPath("/m")
    code = Usd.TimeCode.Default()
    other = Usd.Stage.CreateInMemory()
    usd._static_triangles[(id(stage), "/m")] = (lambda: other, ["stale", None, None, None, {"count": 0}])
    entry = usd._mesh_triangles(prim, UsdGeom.XformCache(code), code)
    assert entry[0] != "stale"
    assert entry[4]["count"] == 1


def test_at_most_a_few_stage_files_stay_open(tmp_path):
    paths = [write_occluded_stage(tmp_path / f"s{k}.usda") for k in range(usd.OPEN_STAGES_MAX + 2)]
    for path in paths:
        usd.lights_and_camera(path, "/cam", occlusion=True)
    assert len(usd._open_stages) == usd.OPEN_STAGES_MAX
    kept = {id(stage) for _, stage in usd._open_stages.values()}
    assert {key[0] for key in usd._static_triangles} <= kept


def test_rays_through_the_hole_see_a_light_below_it(tmp_path):
    """The light below the hole of the wall is seen, the one beside it is hidden until the wall is ignored, and the one clear of the walls is seen whole."""
    path = write_occluded_stage(tmp_path / "occluded.usda")
    seen = _occlusion(path)
    assert seen["/lights/sphere0"][0] == 0.0
    assert seen["/lights/sphere2"][0] > 0.0
    assert seen["/lights/clear"][0] == 1.0
    assert _occlusion(path, ("/geo/wall",))["/lights/sphere0"][0] > 0.5
    assert math.isfinite(seen["/lights/sphere2"][1][0])


@pytest.fixture
def computed(monkeypatch):
    """The light paths light_visibility computes, in call order, and the most calls that ran at once."""
    import threading
    import time as clock

    calls = []
    state = {"active": 0, "most": 0}
    lock = threading.Lock()
    original = usd.light_visibility

    def counted(stage, light_prim, *args, **kwargs):
        with lock:
            state["active"] += 1
            state["most"] = max(state["most"], state["active"])
        try:
            clock.sleep(0.001)
            calls.append(str(light_prim.GetPath()))
            return original(stage, light_prim, *args, **kwargs)
        finally:
            with lock:
                state["active"] -= 1

    monkeypatch.setattr(usd, "light_visibility", counted)
    return calls, state


def test_visibility_is_kept_for_the_same_frame(tmp_path, computed):
    """A second read of the same frame takes every light's visibility from the cache, with the same results."""
    calls, _ = computed
    path = write_occluded_stage(tmp_path / "occluded.usda")
    first = _occlusion(path)
    assert len(calls) == len(first)
    calls.clear()
    assert _occlusion(path) == first
    assert calls == []


@pytest.mark.parametrize("change", ["camera", "time", "ignore"])
def test_a_changed_camera_time_or_ignore_misses_the_visibility_cache(tmp_path, computed, change):
    calls, _ = computed
    path = write_occluded_stage(tmp_path / "occluded.usda")
    _occlusion(path)
    lights = len(calls)
    calls.clear()
    arguments = {"camera": {"camera": "/cam2"}, "time": {"time": 2.0}, "ignore": {"ignore": ("*/glass",)}}[change]
    _occlusion(path, **arguments)
    assert len(calls) == lights


def test_a_changed_selection_misses_for_the_source_it_moves(tmp_path, computed):
    """A mesh source's radius places its samples, so a new radius computes that source again and only it."""
    calls, _ = computed
    path = write_occluded_stage(tmp_path / "occluded.usda")
    _occlusion(path, selection={"/geo/loose": {"enabled": True, "radius": 2.0}})
    calls.clear()
    _occlusion(path, selection={"/geo/loose": {"enabled": True, "radius": 2.0, "gain": 5.0}})
    assert calls == []
    _occlusion(path, selection={"/geo/loose": {"enabled": True, "radius": 3.0}})
    assert calls == ["/geo/loose"]


def test_a_changed_layer_file_misses_the_visibility_cache(tmp_path, computed):
    calls, _ = computed
    path = write_occluded_stage(tmp_path / "occluded.usda")
    before = _occlusion(path)
    lights = len(calls)
    calls.clear()
    path.write_text(path.read_text(encoding="utf-8").replace(", 50)", ", 500)"), encoding="utf-8")
    later = path.stat().st_mtime_ns + 10_000_000
    os.utime(path, ns=(later, later))
    after = _occlusion(path)
    assert len(calls) == lights
    assert after != before


def test_an_open_stage_passed_in_is_not_cached(tmp_path, computed):
    calls, _ = computed
    stage, _ = usd._open_stage(write_occluded_stage(tmp_path / "occluded.usda"))
    usd.lights_and_camera(stage, "/cam", occlusion=True)
    lights = len(calls)
    usd.lights_and_camera(stage, "/cam", occlusion=True)
    assert len(calls) == 2 * lights


def test_reads_at_once_share_one_stage_and_compute_one_at_a_time(tmp_path, computed):
    """Threads reading one file at once get one stage, never compute visibility at the same time, and get the serial results."""
    import threading

    calls, state = computed
    path = write_occluded_stage(tmp_path / "occluded.usda")
    out = {}

    def read(time):
        out[time] = _occlusion(path, time=time)

    threads = [threading.Thread(target=read, args=(float(t),)) for t in (1, 2, 3)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert state["most"] == 1
    assert len(usd._open_stages) == 1
    stage = usd._open_stage(path)[0]
    assert {key[0] for key in usd._static_triangles} == {id(stage)}
    usd._visibility_cache.clear()
    for time in (1.0, 2.0, 3.0):
        assert _occlusion(path, time=time) == out[time]
