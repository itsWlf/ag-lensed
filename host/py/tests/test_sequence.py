"""Frame sequence listing, per frame routes, uploads, and relative path errors."""

import json
import sys
import threading
from pathlib import Path
from urllib.parse import quote

import numpy as np
import pytest
from conftest import write_scene_exr

from lensed_host import sequence

REPO_ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO_ROOT))

import serve  # noqa: E402
from test_server import request  # noqa: E402


def touch(folder, *names):
    for name in names:
        (folder / name).write_bytes(b"")


@pytest.mark.parametrize(
    "name, expected",
    [
        ("plate.1001.exr", {"prefix": "plate.", "ext": ".exr", "padding": 4, "frame": 1001}),
        ("plate_v002_0077.exr", {"prefix": "plate_v002_", "ext": ".exr", "padding": 4, "frame": 77}),
        ("plate.%04d.exr", {"prefix": "plate.", "ext": ".exr", "padding": 4, "frame": None}),
        ("plate.%d.exr", {"prefix": "plate.", "ext": ".exr", "padding": 0, "frame": None}),
        ("plate.###.exr", {"prefix": "plate.", "ext": ".exr", "padding": 3, "frame": None}),
        ("plate.exr", None),
        ("plate1001.exr", None),
    ],
)
def test_split_name(name, expected):
    assert sequence.split_name(name) == expected


def test_list_sequence_from_a_frame(tmp_path):
    touch(tmp_path, "shot.1001.exr", "shot.1002.exr", "shot.1004.exr", "shot.999.exr", "shot_1003.exr", "other.1003.exr", "shot.1003.png")
    found = sequence.list_sequence(tmp_path / "shot.1002.exr")
    assert found["frames"] == [1001, 1002, 1004]
    assert (found["first"], found["last"], found["count"]) == (1001, 1004, 3)
    assert found["missing"] == [1003]
    assert found["frame"] == 1002
    assert found["padding"] == 4
    assert found["pattern"] == str(tmp_path / "shot.%04d.exr")
    assert sequence.frame_path(found["pattern"], 1004) == str(tmp_path / "shot.1004.exr")


def test_list_sequence_underscore_and_patterns(tmp_path):
    touch(tmp_path, "plate_0001.exr", "plate_0002.exr", "plate_0003.exr")
    for given in ("plate_0002.exr", "plate_%04d.exr", "plate_####.exr"):
        found = sequence.list_sequence(tmp_path / given)
        assert found["frames"] == [1, 2, 3], given
        assert found["pattern"] == str(tmp_path / "plate_%04d.exr")
    assert sequence.list_sequence(tmp_path / "plate_%04d.exr")["frame"] is None


def test_list_sequence_unpadded(tmp_path):
    touch(tmp_path, "a.8.exr", "a.9.exr", "a.10.exr", "a.0011.exr")
    found = sequence.list_sequence(tmp_path / "a.%d.exr")
    assert found["frames"] == [8, 9, 10]
    assert sequence.frame_path(found["pattern"], 12) == str(tmp_path / "a.12.exr")


def test_list_sequence_single_file_and_errors(tmp_path):
    touch(tmp_path, "still.exr")
    found = sequence.list_sequence(tmp_path / "still.exr")
    assert found["frames"] == [] and found["count"] == 1 and found["pattern"] == str(tmp_path / "still.exr")
    with pytest.raises(FileNotFoundError):
        sequence.list_sequence(tmp_path / "missing.1001.exr")
    with pytest.raises(FileNotFoundError):
        sequence.list_sequence(tmp_path / "nowhere" / "a.1001.exr")
    with pytest.raises(ValueError):
        sequence.format_frame(-1, 4)


@pytest.fixture(scope="module")
def project(tmp_path_factory):
    return tmp_path_factory.mktemp("project")


@pytest.fixture(scope="module")
def server(project):
    instance = serve.make_server(0, quiet=True, project=project)
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    yield instance.server_address[1]
    instance.shutdown()
    instance.server_close()


def test_sequence_route_and_per_frame_info(server, tmp_path):
    for frame in (1, 2, 3):
        write_scene_exr(tmp_path / f"seq.{frame:04d}.exr")
    status, _, data = request(server, "GET", f"/api/sequence?path={quote(str(tmp_path / 'seq.0002.exr'))}")
    assert status == 200, data
    found = json.loads(data)
    assert found["frames"] == [1, 2, 3]
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(found['pattern'])}&frame=3")
    assert status == 200, data
    assert json.loads(data)["path"] == str(tmp_path / "seq.0003.exr")
    status, _, data = request(server, "POST", "/api/exr/preview", {"path": found["pattern"], "frame": 2, "channels": ["rgba/R", "rgba/G", "rgba/B"]})
    assert status == 200 and data.startswith(b"\x89PNG")
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(found['pattern'])}&frame=9")
    assert status == 404


def test_upload_then_relative_lookup(server, project, scene_exr):
    payload = scene_exr.read_bytes()
    name = "upload test.0077.exr"
    headers = {"X-File-Name": quote(name), "Content-Type": "application/octet-stream"}
    status, _, data = request(server, "POST", "/api/upload", body=payload, headers=headers)
    assert status == 200, data
    stored = json.loads(data)
    assert Path(stored["path"]) == (project / "plates" / name).resolve()
    assert stored["bytes"] == len(payload)
    assert (project / "plates" / name).read_bytes() == payload
    assert not list((project / "plates").glob("*.part"))
    # A bare name now resolves through the plates folder.
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(name)}")
    assert status == 200, data
    status, _, data = request(server, "GET", f"/api/sequence?path={quote(name)}")
    assert status == 200 and json.loads(data)["frames"] == [77]


def test_upload_refuses_paths_and_types(server):
    for name in ("../escape.exr", "sub/dir.exr", "notes.txt", ""):
        status, _, _ = request(server, "POST", "/api/upload", body=b"x", headers={"X-File-Name": quote(name)})
        assert status == 400, name


def test_relative_path_not_found_names_both_places(server, project):
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote('ACES_OT_VWG_SampleFrames.0077.exr')}")
    assert status == 404
    message = json.loads(data)["error"]
    assert str(REPO_ROOT) in message
    assert str((project / "plates").resolve()) in message
    assert "Browse" in message


def test_browse_rejects_unknown_kind(server):
    status, _, _ = request(server, "POST", "/api/browse", {"kind": "png"})
    assert status == 400


def test_browse_source_lists_images_and_videos():
    # The sources pane's source row opens one dialog for plate images and videos; its first filter holds both.
    patterns = serve.BROWSE_TYPES["source"][0][1].split()
    assert "*.exr" in patterns
    assert {"*" + suffix for suffix in serve.VIDEO_TYPES} <= set(patterns)


@pytest.mark.parametrize(
    "text, expected",
    [
        (r'"C:\plates\shot.1001.exr"', r"C:\plates\shot.1001.exr"),
        ("  'plates/a b.exr'  ", "plates/a b.exr"),
        ("file:///C:/plates/a%20b.exr", "C:/plates/a b.exr"),
        ("file:///home/me/a.exr", "/home/me/a.exr"),
        ('"unbalanced.exr', '"unbalanced.exr'),
    ],
)
def test_clean_path(text, expected):
    assert serve.clean_path(text) == expected


def test_quoted_path_and_frame_routes(server, tmp_path):
    write_scene_exr(tmp_path / "q.0005.exr")
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(chr(34) + str(tmp_path / 'q.0005.exr') + chr(34))}")
    assert status == 200, data


def test_usd_camera_and_stage_units(server, tmp_path):
    from pxr import UsdGeom, Usd

    from test_usd import write_stage

    stage_path = write_stage(tmp_path / "scene.usda")
    status, _, data = request(server, "POST", "/api/usd/camera", {"path": str(stage_path)})
    assert status == 200, data
    assert len(json.loads(data)["camera"]["cameraToWorld"]) == 16
    rig = {"camera": {"sceneUnitToMm": 1.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}
    status, _, data = request(server, "POST", "/api/usd/emitters", {"path": str(stage_path), "rig": rig, "cameraPrim": "/World/cam"})
    result = json.loads(data)
    # The stage authors 0.01 meters per unit, so a unit is 10 mm whatever the rig says.
    assert (result["sceneUnitToMm"], result["sceneUnitSource"]) == (pytest.approx(10.0), "stage")
    key = min(result["emitters"], key=lambda e: e["distanceMm"])
    assert key["distanceMm"] == pytest.approx(float(np.hypot(50.0, 100.0)) * 10.0)
    # Without an authored metersPerUnit the rig's camera.sceneUnitToMm applies.
    stage = Usd.Stage.Open(str(stage_path))
    stage.GetRootLayer().ClearDefaultPrim()
    stage.GetRootLayer().pseudoRoot.ClearInfo(UsdGeom.Tokens.metersPerUnit)
    stage.GetRootLayer().Save()
    status, _, data = request(server, "POST", "/api/usd/emitters", {"path": str(stage_path), "rig": rig, "cameraPrim": "/World/cam"})
    result = json.loads(data)
    assert (result["sceneUnitToMm"], result["sceneUnitSource"]) == (1.0, "rig")


def _plate(path, width, height):
    from lensed_host import exr
    exr.write(path, {name: np.zeros((height, width), np.float32) for name in "RGB"})


def test_a_frame_that_differs_from_its_neighbors_opens_alone(server, tmp_path):
    _plate(tmp_path / "plate_1080.exr", 32, 18)
    _plate(tmp_path / "plate_1440.exr", 48, 27)
    for name in ("plate_1080.exr", "plate_1440.exr"):
        status, _, data = request(server, "GET", f"/api/sequence?path={quote(str(tmp_path / name))}")
        assert status == 200, data
        found = json.loads(data)
        assert found["count"] == 1 and found["frames"] == [int(name[6:10])], found
        assert found["pattern"] == str(tmp_path / name)
    # Frames of one size and channels stay one sequence, and a frame that matches one of its neighbors stays in it.
    for frame in (1, 2, 3):
        _plate(tmp_path / f"shot.{frame:04d}.exr", 32, 18)
    _plate(tmp_path / "shot.0004.exr", 48, 27)
    status, _, data = request(server, "GET", f"/api/sequence?path={quote(str(tmp_path / 'shot.0002.exr'))}")
    assert json.loads(data)["frames"] == [1, 2, 3, 4]
    status, _, data = request(server, "GET", f"/api/sequence?path={quote(str(tmp_path / 'shot.0004.exr'))}")
    assert json.loads(data)["count"] == 1


def test_apart_from_neighbors_compares_with_the_nearest_frames(tmp_path):
    touch(tmp_path, "a.0001.exr", "a.0002.exr", "a.0003.exr")
    listing = sequence.list_sequence(tmp_path / "a.0002.exr")
    sizes = {"a.0001.exr": 1, "a.0002.exr": 2, "a.0003.exr": 2}
    assert sequence.apart_from_neighbors(listing, tmp_path / "a.0002.exr", lambda p: sizes[Path(p).name]) is listing
    sizes["a.0003.exr"] = 3
    alone = sequence.apart_from_neighbors(listing, tmp_path / "a.0002.exr", lambda p: sizes[Path(p).name])
    assert alone["count"] == 1 and alone["frames"] == [2]
    # A file that cannot be described keeps the listing.
    assert sequence.apart_from_neighbors(listing, tmp_path / "a.0002.exr", lambda p: 1 / 0) is listing
