"""Dumps scene lights cases and the emitters host/py/lensed_host/sources.py makes of them into tests/fixtures/scene_lights.json.

Run from host/py: uv run python ../../engine/lensed-core/tests/dump_scene_lights_fixture.py [stage.usda]
Each case is a scene lights document (the dict of usd.lights_and_camera) and a rig patch on the default rig.
The expected emitters come from the path of POST /api/usd/emitters in serve.py: _stage_unit_to_mm, then sources.emitters_from_lights with sources.usd.lights and sources.usd.includeDome.
A stage file given on the command line is read with usd.lights_and_camera and added as one more case.
"""

import copy
import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT / "host" / "py"))
sys.path.insert(0, str(ROOT))

import serve  # noqa: E402
from lensed_host import sources, usd  # noqa: E402

IDENTITY = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]


def camera(matrix=IDENTITY):
    return {
        "path": "/World/cam",
        "cameraToWorld": list(matrix),
        "focalLengthMm": 35.0,
        "horizontalApertureMm": 36.0,
        "verticalApertureMm": 24.0,
        "fNumber": 2.8,
        "focusDistance": 500.0,
        "projection": "perspective",
        "clippingRange": [1.0, 1000000.0],
    }


def scene(lights, matrix=IDENTITY, meters=0.01, authored=True):
    return {
        "camera": camera(matrix),
        "lights": lights,
        "metersPerUnit": meters,
        "metersPerUnitAuthored": authored,
        "upAxis": "Y",
        "timeCode": None,
    }


def light(path, kind, position=(0.0, 0.0, -100.0), direction=(0.0, 0.0, -1.0), **inputs):
    entry = {
        "path": path,
        "type": kind,
        "isGeometryLight": False,
        "position": list(position),
        "direction": list(direction),
        "color": [1.0, 1.0, 1.0],
        "intensity": 1.0,
        "exposure": 0.0,
        "visibility": "inherited",
        "purpose": "default",
    }
    entry.update(inputs)
    return entry


def rig(max_emitters=512, assumed=1e9, unit=10.0, colorspace="rec709", lights=None, include_dome=False):
    return {
        "camera": {"sceneUnitToMm": unit},
        "render": {"colorspace": colorspace},
        "sources": {
            "mode": "usd",
            "maxEmitters": max_emitters,
            "assumedDistanceMm": assumed,
            "usd": {"lights": lights or {}, "includeDome": include_dome},
        },
    }


def rotation(yaw_deg, pitch_deg, translation):
    """A column vector camera to world matrix: yaw about y, then pitch about x, then a translation."""
    a, b = math.radians(yaw_deg), math.radians(pitch_deg)
    ry = [[math.cos(a), 0.0, math.sin(a)], [0.0, 1.0, 0.0], [-math.sin(a), 0.0, math.cos(a)]]
    rx = [[1.0, 0.0, 0.0], [0.0, math.cos(b), -math.sin(b)], [0.0, math.sin(b), math.cos(b)]]
    r = [[sum(ry[i][k] * rx[k][j] for k in range(3)) for j in range(3)] for i in range(3)]
    return [r[0][0], r[0][1], r[0][2], translation[0], r[1][0], r[1][1], r[1][2], translation[1], r[2][0], r[2][1], r[2][2], translation[2], 0.0, 0.0, 0.0, 1.0]


def transpose(m):
    return [m[col * 4 + row] for row in range(4) for col in range(4)]


def every_type():
    return [
        light("/World/sphere", "SphereLight", (20.0, 5.0, -100.0), radius=3.0, intensity=40.0, color=[1.0, 0.8, 0.6]),
        light("/World/sphereInside", "SphereLight", (0.0, 0.0, -2.0), radius=5.0, intensity=2.0),
        light("/World/disk", "DiskLight", (-30.0, 10.0, -200.0), radius=4.0, intensity=25.0, exposure=1.5),
        light("/World/rect", "RectLight", (10.0, -20.0, -150.0), width=6.0, height=2.0, intensity=30.0, color=[0.2, 0.4, 1.0]),
        light("/World/cylinder", "CylinderLight", (0.0, 30.0, -120.0), length=8.0, radius=0.5, intensity=60.0),
        light("/World/sunAhead", "DistantLight", direction=(-0.1, 0.2, 0.97), angleDeg=0.53, intensity=50000.0),
        light("/World/sunBehind", "DistantLight", direction=(0.0, 0.0, -1.0), angleDeg=1.0, intensity=50000.0),
        light("/World/sunNoAngle", "DistantLight", direction=(0.3, -0.1, 0.9), intensity=10.0),
        light("/World/behind", "SphereLight", (0.0, 0.0, 50.0), radius=1.0, intensity=100.0),
        light("/World/onPlane", "SphereLight", (40.0, 0.0, 0.0), radius=1.0, intensity=100.0),
        light("/World/dome", "DomeLight", intensity=2.0),
        light("/World/dome1", "DomeLight_1", intensity=2.0),
        light("/World/portal", "PortalLight", width=1.0, height=1.0),
        light("/World/geometryLight", "GeometryLight"),
        light("/World/plugin", "PluginLight"),
        light("/World/mesh", "Mesh", (0.0, 0.0, -50.0), isGeometryLight=True, intensity=5.0),
        light("/World/unknownType", "PointLight", (5.0, 5.0, -80.0), intensity=7.0),
        light("/World/warm", "SphereLight", (-10.0, -10.0, -90.0), radius=0.5, intensity=8.0, colorTemperature=3200.0),
        {"path": "/World/bare", "type": "SphereLight", "position": [3.0, -4.0, -60.0]},
    ]


def cases(stage_path):
    out = []
    out.append({"name": "every-type", "scene": scene(every_type()), "rig": rig()})
    out.append({"name": "dome-included", "scene": scene(every_type()), "rig": rig(include_dome=True)})
    selection = {
        "/World/sphere": {"enabled": False, "gain": 1.0},
        "/World/disk": {"enabled": True, "gain": 3.0},
        "/World/rect": {"gain": 0.5},
        "/World/dome": {"enabled": True},
        "/World/notInScene": {"enabled": False},
    }
    out.append({"name": "selection", "scene": scene(every_type()), "rig": rig(lights=selection, include_dome=True)})
    out.append({"name": "meters-not-authored", "scene": scene(every_type(), authored=False), "rig": rig(unit=25.4)})
    out.append({"name": "meters-authored-1", "scene": scene(every_type(), meters=1.0), "rig": rig(unit=25.4)})
    moved = rotation(30.0, -12.0, (40.0, 15.0, 250.0))
    out.append({"name": "camera-transform", "scene": scene(every_type(), moved), "rig": rig(assumed=5e6)})
    out.append({"name": "camera-transform-row-layout", "scene": scene(every_type(), transpose(moved)), "rig": rig()})
    out.append({"name": "acescg", "scene": scene(every_type()), "rig": rig(colorspace="acescg", include_dome=True)})
    many = [light(f"/World/many{k:02d}", "SphereLight", (5.0 * (k % 5) - 10.0, 4.0 * (k // 5) - 6.0, -100.0 - 3.0 * k), radius=0.2 + 0.1 * (k % 4), intensity=10.0 + k) for k in range(12)]
    many += [light("/World/twinA", "SphereLight", (1.0, 1.0, -100.0), radius=2.0, intensity=50.0), light("/World/twinB", "SphereLight", (-1.0, -1.0, -100.0), radius=2.0, intensity=50.0)]
    many += [light("/World/dimDistant", "DistantLight", direction=(0.05, 0.0, 1.0), intensity=0.5), light("/World/pointA", "SphereLight", (2.0, 0.0, -100.0), intensity=9.0), light("/World/pointB", "SphereLight", (-2.0, 0.0, -100.0), intensity=9.0)]
    out.append({"name": "capped", "scene": scene(many), "rig": rig(max_emitters=7)})
    out.append({"name": "capped-one", "scene": scene(many), "rig": rig(max_emitters=1)})
    occluded = [
        light("/World/full", "SphereLight", (20.0, 5.0, -100.0), radius=3.0, intensity=40.0, visibleFraction=1.0),
        light("/World/quarter", "SphereLight", (20.0, 5.0, -100.0), radius=3.0, intensity=40.0, visibleFraction=0.25, visiblePosition=[22.0, 6.0, -100.0]),
        light("/World/gone", "SphereLight", (0.0, 10.0, -100.0), radius=3.0, intensity=40.0, visibleFraction=0.0, visiblePosition=[0.0, 10.0, -100.0]),
        light("/World/overOne", "DiskLight", (-30.0, 10.0, -200.0), radius=4.0, intensity=25.0, visibleFraction=1.5),
        light("/World/negative", "RectLight", (10.0, -20.0, -150.0), width=6.0, height=2.0, visibleFraction=-0.5),
        light("/World/halfRect", "RectLight", (10.0, -20.0, -150.0), width=6.0, height=2.0, visibleFraction=0.5, visiblePosition=[11.0, -20.0, -150.0]),
        light("/World/sunHalf", "DistantLight", direction=(-0.1, 0.2, 0.97), angleDeg=0.53, intensity=50000.0, visibleFraction=0.5),
        light("/World/sunGone", "DistantLight", direction=(-0.1, 0.2, 0.97), angleDeg=0.53, visibleFraction=0.0),
        light("/World/behindVisible", "SphereLight", (0.0, 0.0, 50.0), radius=1.0, visibleFraction=0.5, visiblePosition=[0.0, 0.0, -50.0]),
        light("/World/absent", "SphereLight", (-10.0, -10.0, -90.0), radius=0.5, intensity=8.0),
    ]
    out.append({"name": "occlusion", "scene": scene(occluded), "rig": rig()})
    out.append({"name": "occlusion-camera-transform", "scene": scene(occluded, moved), "rig": rig(assumed=5e6)})
    out.append({"name": "no-lights", "scene": scene([]), "rig": rig()})
    geometry = [
        light("/World/panel", "Mesh", (12.0, 4.0, -80.0), isGeometryLight=True, radius=3.5, intensity=60.0, color=[1.0, 0.9, 0.7]),
        light("/World/panelNoCamera", "Mesh", (0.0, 0.0, -50.0), isGeometryLight=True, intensity=5.0),
        light("/World/wall", "GeometrySource", (-15.0, 2.0, -120.0), primType="Mesh", radius=8.0),
        light("/World/marker", "GeometrySource", (3.0, 9.0, -60.0), primType="Xform", radius=0.0),
        light("/World/markerBig", "GeometrySource", (-3.0, -9.0, -60.0), primType="Xform", radius=2.0, visibleFraction=0.25, visiblePosition=[-3.5, -9.0, -60.0]),
    ]
    tuned = {
        "/World/panel": {"color": [0.0, 1.0, 0.0], "gain": 2.0},
        "/World/wall": {"color": [1.0, 0.5, 0.25], "intensity": 4.0, "exposure": 1.0, "gain": 0.5},
        "/World/marker": {"intensity": 9.0},
        "/World/sphere": {"exposure": -1.0, "intensity": 3.0},
        "/World/markerBig": {"enabled": False},
    }
    out.append({"name": "geometry-sources", "scene": scene(geometry), "rig": rig()})
    out.append({"name": "geometry-sources-tuned", "scene": scene(geometry + every_type()[:1]), "rig": rig(lights=tuned)})
    bounds = lambda center, radius: {"center": list(center), "radius": radius}
    placed = [
        light("/World/lamp", "Mesh", (0.0, 0.0, -90.0), isGeometryLight=True, radius=2.0, intensity=40.0, origin=[0.0, 0.0, -90.0],
              bounds=bounds((1.0, 2.0, -100.0), 4.0), subsetBounds={"lens": bounds((6.0, -3.0, -101.0), 0.7), "housing": bounds((-4.0, 2.0, -99.0), 3.0)}),
        light("/World/lampNoSubsets", "Mesh", (5.0, 5.0, -70.0), isGeometryLight=True, radius=1.0, origin=[5.0, 5.0, -70.0], bounds=bounds((5.5, 4.0, -72.0), 1.5)),
        light("/World/marker", "GeometrySource", (3.0, 9.0, -60.0), primType="Xform", radius=0.0, origin=[3.0, 9.0, -60.0], bounds=bounds((2.0, 8.0, -65.0), 5.0)),
        light("/World/bare", "GeometrySource", (-3.0, -9.0, -60.0), primType="Xform", radius=0.0, origin=[-3.0, -9.0, -60.0]),
        light("/World/occluded", "Mesh", (8.0, 1.0, -80.0), isGeometryLight=True, radius=1.0, origin=[8.0, 1.0, -80.0], bounds=bounds((8.0, 1.0, -80.0), 1.0),
              visibleFraction=0.5, visiblePosition=[8.5, 1.0, -80.0]),
    ]
    chosen = {
        "/World/lamp": {"subset": "lens"},
        "/World/lampNoSubsets": {"subset": "lens", "radius": 0.25},
        "/World/marker": {"shape": "point", "radius": 0.5},
        "/World/bare": {"radius": 1.5},
        "/World/occluded": {"shape": "point"},
    }
    out.append({"name": "geometry-candidates", "scene": scene(placed), "rig": rig()})
    out.append({"name": "geometry-candidates-chosen", "scene": scene(placed), "rig": rig(lights=chosen)})
    out.append({"name": "geometry-candidates-housing", "scene": scene(placed, moved), "rig": rig(lights={"/World/lamp": {"subset": "housing", "radius": 9.0}})})
    if stage_path is not None and Path(stage_path).is_file():
        out.append({"name": "stage:" + Path(stage_path).name, "scene": usd.lights_and_camera(stage_path), "rig": rig()})
    return out


def expected(case):
    """The emitters POST /api/usd/emitters returns for this scene and rig, without the stage read."""
    scene_lights, patch = case["scene"], copy.deepcopy(case["rig"])
    unit_to_mm, _ = serve._stage_unit_to_mm(scene_lights, patch)
    staged = {**patch, "camera": {**patch["camera"], "sceneUnitToMm": unit_to_mm}}
    usd_sources = patch["sources"]["usd"]
    emitters = sources.emitters_from_lights(
        scene_lights["lights"], scene_lights["camera"]["cameraToWorld"], staged, selection=usd_sources["lights"], include_dome=usd_sources["includeDome"]
    )
    return unit_to_mm, emitters


def main():
    stage_path = sys.argv[1] if len(sys.argv) > 1 else None
    out = []
    for case in cases(stage_path):
        unit_to_mm, emitters = expected(case)
        out.append({**case, "unitToMm": unit_to_mm, "expected": emitters})
    (HERE / "fixtures" / "scene_lights.json").write_text(json.dumps(out, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(", ".join(f"{c['name']}: {len(c['expected'])}" for c in out))


if __name__ == "__main__":
    main()
