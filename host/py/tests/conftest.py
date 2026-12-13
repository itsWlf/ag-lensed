"""Synthetic scenes shared by the sidecar tests."""

import copy
import math

import numpy as np
import pytest

from lensed_host import exr

WIDTH, HEIGHT = 64, 48
SCENE_UNIT_TO_MM = 10.0

# Two emitters in camera space, in scene units.
EMITTER_A = np.array([-20.0, 10.0, -300.0])
EMITTER_B = np.array([40.0, -5.0, -500.0])
BLOB_A = (slice(10, 13), slice(10, 13))
BLOB_B = (slice(30, 32), slice(40, 44))
COLOR_A = np.array([8.0, 6.0, 4.0])
COLOR_B = np.array([3.0, 3.0, 3.0])
BACKGROUND = 0.05

RIG = {
    "lensed": 0,
    "name": "test",
    "lens": {
        "surfaces": [
            {"type": "sphere", "radius": 50.0, "thickness": 0.0, "glass": {"n": 1.5, "v": 60.0}, "semiDiameter": 10.0},
            {"type": "sphere", "radius": -50.0, "thickness": 50.0, "glass": "air", "semiDiameter": 10.0},
        ]
    },
    "sensor": {"width": 36.0, "height": 24.0, "cols": WIDTH, "rows": HEIGHT, "z": "auto", "focusDistanceMm": 1e9},
    "camera": {"sceneUnitToMm": SCENE_UNIT_TO_MM},
    "sources": {"mode": "position", "threshold": 1.0, "minPixels": 2, "maxEmitters": 512, "assumedDistanceMm": 1e9, "overscan": 0.5},
}


def camera_to_world():
    """A camera rotated 30 degrees about +y and translated, as a row major column vector matrix."""
    angle = math.radians(30.0)
    c, s = math.cos(angle), math.sin(angle)
    rotation = np.array([[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    translation = np.eye(4)
    translation[:3, 3] = [10.0, 20.0, 30.0]
    return translation @ rotation


def to_world(point):
    return (camera_to_world() @ np.append(point, 1.0))[:3]


def scene_planes():
    """Return (rgb, world positions), each of shape (HEIGHT, WIDTH, 3)."""
    rgb = np.full((HEIGHT, WIDTH, 3), BACKGROUND)
    world = np.broadcast_to(to_world(np.array([0.0, 0.0, -1000.0])), (HEIGHT, WIDTH, 3)).copy()
    for blob, point, color in ((BLOB_A, EMITTER_A, COLOR_A), (BLOB_B, EMITTER_B, COLOR_B)):
        rgb[blob] = color
        world[blob] = to_world(point)
    return rgb, world


def write_scene_exr(path):
    """Write a two part EXR (rgba and P) with an Imath worldToCamera header attribute."""
    rgb, world = scene_planes()
    imath_world_to_camera = np.linalg.inv(camera_to_world()).T
    channels = {f"rgba/{c}": rgb[..., k] for k, c in enumerate("RGB")}
    channels.update({f"P/P.{c}": world[..., k] for k, c in enumerate("XYZ")})
    exr.write(path, channels, {"worldToCamera": imath_world_to_camera.ravel(), "cameraFocalLength": 35.0})
    return path


@pytest.fixture
def rig():
    return copy.deepcopy(RIG)


@pytest.fixture
def scene_exr(tmp_path):
    return write_scene_exr(tmp_path / "scene.exr")
