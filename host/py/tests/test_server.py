"""serve.py routes on a thread based server bound to an ephemeral port."""

import base64
import http.client
import json
import sys
import threading
from urllib.parse import quote
from pathlib import Path

import numpy as np
import pytest
from conftest import EMITTER_A, EMITTER_B, HEIGHT, RIG, WIDTH
from test_usd import write_stage

REPO_ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO_ROOT))

import serve  # noqa: E402


@pytest.fixture(scope="module")
def server():
    instance = serve.make_server(0, quiet=True)
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    yield instance.server_address[1]
    instance.shutdown()
    instance.server_close()


def request(port, method, path, body=None, headers=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        payload = body
        all_headers = dict(headers or {})
        if isinstance(body, (dict, list)):
            payload = json.dumps(body).encode("utf-8")
            all_headers.setdefault("Content-Type", "application/json")
        connection.request(method, path, body=payload, headers=all_headers)
        response = connection.getresponse()
        data = response.read()
        return response.status, dict(response.getheaders()), data
    finally:
        connection.close()


def test_health(server):
    status, headers, data = request(server, "GET", "/api/health")
    assert status == 200
    health = json.loads(data)
    assert health["ok"] is True
    for name in ("numpy", "scipy", "OpenImageIO", "usd-core", "pxr"):
        assert health["versions"][name]
    assert "no-store" in headers["Cache-Control"]


def test_lenses(server):
    status, _, data = request(server, "GET", "/api/lenses")
    assert status == 200
    lenses = json.loads(data)["lenses"]
    assert isinstance(lenses, list)
    for entry in lenses:
        assert entry["path"].startswith("lenses/")
        assert len(entry["hash"]) == 16


WEBP = b"RIFF\x10\0\0\0WEBPVP8 " + b"\0" * 8


def _link_folder(link, target):
    """Makes `link` a junction (Windows) or a symbolic link to `target`, as a local lens collection is linked into lenses/."""
    if sys.platform == "win32":
        import _winapi

        _winapi.CreateJunction(str(target), str(link))
    else:
        link.symlink_to(target, target_is_directory=True)


def _lens_folders(tmp_path):
    """A lenses folder with one stored lens and a linked folder holding one private lens, all under tmp_path; returns (lenses folder, stored hash, linked hash)."""
    lenses = tmp_path / "lenses"
    lenses.mkdir()
    (lenses / "public.json").write_text('{"name": "Public"}', encoding="utf-8")
    collection = tmp_path / "collection"
    collection.mkdir()
    (collection / "private.json").write_text('{"name": "Private"}', encoding="utf-8")
    _link_folder(lenses / "linked", collection)
    stored = serve._file_hash(lenses / "public.json")
    linked = serve._file_hash(collection / "private.json")
    return lenses, stored, linked


@pytest.fixture
def thumb_server(tmp_path):
    """A server whose lenses and preview folders are under tmp_path, with no lens hashes known, as just after a restart."""
    lenses, stored, linked = _lens_folders(tmp_path)
    serve._LENS_HASHES.pop(lenses, None)
    instance = serve.make_server(0, quiet=True)
    instance.lenses_dir = lenses
    instance.thumbs_dir = tmp_path / "shared"
    instance.local_thumbs_dir = tmp_path / "local"
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    try:
        yield instance.server_address[1], stored, linked
    finally:
        serve._LENS_HASHES.pop(lenses, None)
        instance.shutdown()
        instance.server_close()
        link = lenses / "linked"
        link.unlink() if link.is_symlink() else link.rmdir()


def _post_thumb(port, hash_, webp=WEBP):
    return request(port, "POST", "/api/lenses/thumb", {"hash": hash_, "v": "v1", "webp": base64.b64encode(webp).decode()})[0]


def test_lens_thumb_store_and_read(thumb_server, tmp_path):
    port, stored, _ = thumb_server
    status, _, _ = request(port, "GET", f"/api/lenses/thumb?hash={stored}&v=v1")
    assert status == 404
    assert _post_thumb(port, stored) == 200
    status, headers, data = request(port, "GET", f"/api/lenses/thumb?hash={stored}&v=v1")
    assert status == 200 and data == WEBP and headers["Content-Type"] == "image/webp"
    assert (tmp_path / "shared" / "v1" / f"{stored}.webp").read_bytes() == WEBP
    assert _post_thumb(port, stored, b"not a webp") == 400
    status, _, _ = request(port, "GET", "/api/lenses/thumb?hash=../x&v=v1")
    assert status == 400


def test_lens_thumb_of_a_linked_lens_is_stored_in_the_project_folder(thumb_server, tmp_path):
    """A preview of a lens in a linked folder goes to the project folder, also when no listing was asked for since the server started."""
    port, _, linked = thumb_server
    assert _post_thumb(port, linked) == 200
    assert (tmp_path / "local" / "v1" / f"{linked}.webp").is_file()
    assert not (tmp_path / "shared" / "v1" / f"{linked}.webp").exists()
    status, _, data = request(port, "GET", f"/api/lenses/thumb?hash={linked}&v=v1")
    assert status == 200 and data == WEBP
    status, _, data = request(port, "GET", "/api/lenses?thumbs=v1")
    entries = {entry["hash"]: entry for entry in json.loads(data)["lenses"]}
    assert entries[linked]["linked"] is True and entries[linked]["thumb"] is True


def test_lens_thumb_of_a_file_no_lens_folder_holds_is_not_stored_beside_the_lenses(thumb_server, tmp_path):
    port, _, _ = thumb_server
    assert _post_thumb(port, "feed01") == 200
    assert (tmp_path / "local" / "v1" / "feed01.webp").is_file()
    assert not (tmp_path / "shared" / "v1").exists()


def test_write_lens_index_lists_the_stored_lenses_with_their_preview_flags(tmp_path, monkeypatch):
    """The static listing holds what GET /api/lenses returns, without linked lenses, and the preview version its flags are for."""
    monkeypatch.setattr(serve, "LENS_INDEX", tmp_path / "index.json")
    count = serve.write_lens_index("v3")
    index = json.loads((tmp_path / "index.json").read_text(encoding="utf-8"))
    assert index["thumbs"] == "v3"
    assert count == len(index["lenses"]) > 0
    for entry in index["lenses"]:
        assert entry["path"].startswith("lenses/")
        assert len(entry["hash"]) == 16
        assert isinstance(entry["thumb"], bool)
        assert not entry.get("linked")


def test_static_file_without_caching(server):
    status, headers, data = request(server, "GET", "/README.md")
    assert status == 200
    assert data == (REPO_ROOT / "README.md").read_bytes()
    assert "no-store" in headers["Cache-Control"]


def test_static_files_require_a_local_host(server):
    """A page whose name was rebound to the loopback address sends its own Host, and is refused the static files as it is the API."""
    for method in ("GET", "HEAD"):
        status, _, _ = request(server, method, "/README.md", headers={"Host": "attacker.test"})
        assert status == 403
        status, _, _ = request(server, method, "/README.md", headers={"Host": f"attacker.test:{server}"})
        assert status == 403
        status, _, _ = request(server, method, "/README.md", headers={"Host": f"localhost:{server}"})
        assert status == 200
        status, _, _ = request(server, method, "/README.md", headers={"Host": "127.0.0.1"})
        assert status == 200


def test_static_files_under_dot_folders_are_not_served(server):
    """Dot folders and files are refused, through any spelling of the path, except the gallery previews the page reads."""
    for path in ("/.git", "/.git/HEAD", "/.gitignore", "/.github/workflows/tests.yml", "/%2Egithub/workflows/tests.yml", "/lenses/../.gitignore", "/host/py/.venv/pyvenv.cfg", "/host/%2e%2e/.gitignore", "/lenses/.thumbs/../../.gitignore"):
        for method in ("GET", "HEAD"):
            status, _, _ = request(server, method, path)
            assert status == 404, (method, path, status)
    preview = sorted((REPO_ROOT / "lenses" / ".thumbs").glob("*/*.webp"))[0]
    status, _, data = request(server, "GET", "/" + preview.relative_to(REPO_ROOT).as_posix())
    assert status == 200 and data == preview.read_bytes()


def test_static_path_allowed_checks_the_resolved_file(tmp_path):
    """A URL path with no dot segment is still refused when the file it names resolves into a dot folder."""
    (tmp_path / ".private").mkdir()
    secret = tmp_path / ".private" / "secret.txt"
    secret.write_text("x", encoding="utf-8")
    assert not serve.static_path_allowed("/SHORTN~1/secret.txt", str(secret), str(tmp_path))
    assert serve.static_path_allowed("/lenses/.thumbs/v3/a.webp", str(tmp_path / "lenses" / ".thumbs" / "v3" / "a.webp"), str(tmp_path))
    assert not serve.static_path_allowed("/docs/.thumbs/a.webp", str(tmp_path / "docs" / ".thumbs" / "a.webp"), str(tmp_path))


def test_unknown_route(server):
    status, _, data = request(server, "GET", "/api/nope")
    assert status == 404
    assert "error" in json.loads(data)


def test_cross_origin_refused(server):
    status, _, _ = request(server, "GET", "/api/health", headers={"Origin": "http://example.com"})
    assert status == 403
    status, _, _ = request(server, "GET", "/api/health", headers={"Host": "attacker.test"})
    assert status == 403


def test_json_post_requires_json_content_type(server, scene_exr):
    body = json.dumps({"path": str(scene_exr)}).encode("utf-8")
    status, _, _ = request(server, "POST", "/api/exr/preview", body=body, headers={"Content-Type": "text/plain"})
    assert status == 415


def test_exr_info(server, scene_exr):
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(str(scene_exr))}")
    assert status == 200
    described = json.loads(data)
    assert described["channels"][:3] == ["rgba/R", "rgba/G", "rgba/B"]
    assert described["camera"]["focalLengthMm"] == 35.0


def test_exr_info_missing_file(server, tmp_path):
    status, _, _ = request(server, "GET", f"/api/exr/info?path={quote(str(tmp_path / 'missing.exr'))}")
    assert status == 404


def test_exr_preview(server, scene_exr):
    status, headers, data = request(server, "POST", "/api/exr/preview", {"path": str(scene_exr), "channels": ["rgba/R", "rgba/G", "rgba/B"]})
    assert status == 200
    assert headers["Content-Type"] == "image/png"
    assert data.startswith(b"\x89PNG")


def test_exr_emitters_position_mode(server, scene_exr):
    status, _, data = request(server, "POST", "/api/exr/emitters", {"path": str(scene_exr), "rig": RIG, "preset": "arnold"})
    assert status == 200, data
    result = json.loads(data)
    assert result["channels"]["position"] == ["P/P.X", "P/P.Y", "P/P.Z"]
    emitters = result["emitters"]
    assert len(emitters) == 2
    np.testing.assert_allclose(emitters[0]["dir"], EMITTER_A / np.linalg.norm(EMITTER_A), atol=1e-5)
    np.testing.assert_allclose(emitters[1]["dir"], EMITTER_B / np.linalg.norm(EMITTER_B), atol=1e-5)


def test_exr_emitters_luminance_mode(server, scene_exr):
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["mode"] = "luminance"
    body = {"path": str(scene_exr), "rig": rig, "channels": {"color": ["rgba/R", "rgba/G", "rgba/B"]}, "eflMm": 50.0}
    status, _, data = request(server, "POST", "/api/exr/emitters", body)
    assert status == 200, data
    assert len(json.loads(data)["emitters"]) == 2


def test_exr_emitters_read_values_that_are_not_finite_by_the_plate_rule(server, tmp_path):
    from conftest import scene_planes
    from lensed_host import exr
    rgb, _ = scene_planes()
    rgb[11, 11] = np.inf
    rgb[31, 41, 0] = np.nan
    path = tmp_path / "nonfinite.exr"
    exr.write(path, {name: rgb[:, :, k].astype(np.float32) for k, name in enumerate("RGB")})
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["mode"] = "luminance"
    status, _, data = request(server, "POST", "/api/exr/emitters", {"path": str(path), "rig": rig, "eflMm": 50.0})
    assert status == 200, data
    emitters = json.loads(data)["emitters"]
    assert len(emitters) == 2
    assert all(isinstance(v, float) for e in emitters for v in e["radiance"])


def test_exr_emitters_bad_rig(server, scene_exr):
    status, _, data = request(server, "POST", "/api/exr/emitters", {"path": str(scene_exr), "rig": {"sources": {"mode": "position"}}})
    assert status == 400
    assert "error" in json.loads(data)


def test_exr_write_then_info(server, tmp_path):
    target = tmp_path / "out" / "written.exr"
    pixels = np.random.default_rng(0).random((HEIGHT, WIDTH, 3), dtype=np.float32)
    headers = {"X-Width": str(WIDTH), "X-Height": str(HEIGHT), "X-Channels": "R,G,B", "Content-Type": "application/octet-stream"}
    status, _, data = request(server, "POST", f"/api/exr/write?path={quote(str(target))}", body=pixels.astype("<f4").tobytes(), headers=headers)
    assert status == 200, data
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(str(target))}")
    assert json.loads(data)["channels"] == ["R", "G", "B"]
    from lensed_host import exr

    np.testing.assert_array_equal(exr.read_channels(target, ["G"])["G"], pixels[..., 1])


def test_exr_write_rejects_short_body(server, tmp_path):
    headers = {"X-Width": "4", "X-Height": "4", "X-Channels": "R"}
    status, _, _ = request(server, "POST", f"/api/exr/write?path={quote(str(tmp_path / 'short.exr'))}", body=b"\0" * 8, headers=headers)
    assert status == 400


def test_usd_emitters(server, tmp_path):
    stage = write_stage(tmp_path / "scene.usda")
    rig = {"camera": {"sceneUnitToMm": 10.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}
    status, _, data = request(server, "POST", "/api/usd/emitters", {"path": str(stage), "rig": rig, "cameraPrim": "/World/cam"})
    assert status == 200, data
    result = json.loads(data)
    assert result["camera"]["path"] == "/World/cam"
    assert len(result["emitters"]) == 2
    # The dome and the light behind the camera are skipped and named with a reason.
    reasons = {s["path"]: s["reason"] for s in result["skipped"]}
    assert reasons["/World/dome"] == "dome"
    assert reasons["/World/behind"] == "behindCameraOrNoDirection"


def test_usd_emitters_selection_disables_a_light(server, tmp_path):
    stage = write_stage(tmp_path / "scene.usda")
    rig = {"camera": {"sceneUnitToMm": 10.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}
    body = {"path": str(stage), "rig": rig, "cameraPrim": "/World/cam", "lights": {"/World/key": {"enabled": False}}}
    status, _, data = request(server, "POST", "/api/usd/emitters", body)
    assert status == 200, data
    result = json.loads(data)
    assert all(e["lightPath"] != "/World/key" for e in result["emitters"])
    assert {"path": "/World/key", "type": "SphereLight", "reason": "disabled"} in result["skipped"]


def test_usd_emitters_from_scene_lights(server, tmp_path):
    from lensed_host import usd

    stage = write_stage(tmp_path / "scene.usda")
    rig = {"camera": {"sceneUnitToMm": 10.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}
    selection = {"/World/key": {"enabled": False}}
    status, _, data = request(server, "POST", "/api/usd/emitters", {"path": str(stage), "rig": rig, "cameraPrim": "/World/cam", "lights": selection})
    assert status == 200, data
    from_stage = json.loads(data)
    # A host sends the scene lights it read itself; the stage path is not needed.
    scene = json.loads(json.dumps(usd.lights_and_camera(stage, "/World/cam", None)))
    status, _, data = request(server, "POST", "/api/usd/emitters", {"scene": scene, "rig": rig, "lights": selection})
    assert status == 200, data
    from_scene = json.loads(data)
    assert from_scene["emitters"] == from_stage["emitters"]
    assert from_scene["skipped"] == from_stage["skipped"]
    assert from_scene["sceneUnitToMm"] == from_stage["sceneUnitToMm"]
    assert from_scene["camera"]["path"] == "/World/cam"
    status, _, data = request(server, "POST", "/api/usd/emitters", {"scene": scene, "rig": rig, "includeDome": True})
    assert status == 200, data
    assert any(e["lightPath"] == "/World/dome" for e in json.loads(data)["emitters"])


def test_usd_emitters_occlusion(server, tmp_path):
    """With occlusion a light the wall hides gives no emitter and is reported as occluded; ignoring the wall, or occlusion off, gives it back."""
    from test_usd_occlusion import write_occluded_stage

    stage = write_occluded_stage(tmp_path / "occluded.usda")
    rig = {"camera": {"sceneUnitToMm": 10.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}
    base = {"path": str(stage), "rig": rig, "cameraPrim": "/cam"}

    def emitted(extra):
        status, _, data = request(server, "POST", "/api/usd/emitters", {**base, **extra})
        assert status == 200, data
        result = json.loads(data)
        return {e["lightPath"] for e in result["emitters"]}, {s["path"]: s["reason"] for s in result["skipped"]}

    off, _ = emitted({})
    assert "/lights/sphere0" in off
    on, skipped = emitted({"occlusion": True})
    assert "/lights/sphere0" not in on and skipped["/lights/sphere0"] == "occluded"
    assert "/lights/clear" in on
    ignored, _ = emitted({"occlusion": True, "occlusionIgnore": " /geo/wall, */glass "})
    assert "/lights/sphere0" in ignored
    for bad in ({"occlusion": "yes"}, {"occlusionIgnore": ["/geo/wall"]}):
        status, _, _ = request(server, "POST", "/api/usd/emitters", {**base, **bad})
        assert status == 400


def test_usd_emitters_refuses_a_bad_scene(server):
    rig = {"camera": {"sceneUnitToMm": 10.0}, "sources": {}}
    status, _, _ = request(server, "POST", "/api/usd/emitters", {"scene": {"lights": "none"}, "rig": rig})
    assert status == 400
    status, _, _ = request(server, "POST", "/api/usd/emitters", {"scene": {"lights": [], "camera": {"cameraToWorld": [1, 0]}}, "rig": rig})
    assert status == 400
    status, _, _ = request(server, "POST", "/api/usd/emitters", {"scene": {"lights": [], "camera": None}, "rig": rig})
    assert status == 400


def test_usd_inventory(server, tmp_path):
    stage = write_stage(tmp_path / "scene.usda")
    status, _, data = request(server, "POST", "/api/usd/inventory", {"path": str(stage)})
    assert status == 200, data
    result = json.loads(data)
    assert {c["path"] for c in result["cameras"]} == {"/World/cam"}
    assert {l["path"] for l in result["lights"]} == {"/World/key", "/World/sun", "/World/behind", "/World/dome"}


def test_link_read_and_write(server, tmp_path):
    link = tmp_path / "Lensed1.lensedlink.json"
    link.write_text(json.dumps({"kind": "scene", "link": {"host": "nuke", "node": "Lensed1"}}), encoding="utf-8")
    status, _, data = request(server, "GET", "/api/link/read?path=" + quote(str(link)))
    assert status == 200
    assert json.loads(data)["link"]["node"] == "Lensed1"
    status, _, data = request(server, "POST", "/api/link/write", {"path": str(link), "scene": {"kind": "scene", "view": {"exposure": 1.5}}})
    assert status == 200
    out = tmp_path / "Lensed1.lensedreturn.json"
    assert json.loads(data)["path"] == str(out)
    assert json.loads(out.read_text(encoding="utf-8"))["view"]["exposure"] == 1.5
    assert not (tmp_path / "Lensed1.lensedreturn.json.tmp").exists()


def test_startup_scene_from_the_project_folder(server, tmp_path):
    instance = serve.make_server(0, quiet=True, project=str(tmp_path))
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    try:
        port = instance.server_address[1]
        status, _, _ = request(port, "GET", "/api/startup")
        assert status == 404
        (tmp_path / serve.STARTUP_SCENE).write_text(json.dumps({"kind": "scene", "view": {"exposure": 2}}), encoding="utf-8")
        status, _, data = request(port, "GET", "/api/startup")
        assert status == 200
        assert json.loads(data)["view"]["exposure"] == 2
    finally:
        instance.shutdown()
        instance.server_close()


def test_arguments_default_to_the_repository():
    args = serve.parse_args([])
    assert (args.port, Path(args.project), Path(args.output_root)) == (serve.DEFAULT_PORT, serve.DEFAULT_PROJECT, serve.REPO_ROOT)
    assert args.write_lens_index is None


def test_arguments_name_the_project_folder_and_the_output_root(tmp_path):
    args = serve.parse_args(["8300", "--project", str(tmp_path / "project"), "--output-root", str(tmp_path)])
    assert (args.port, Path(args.project), Path(args.output_root)) == (8300, tmp_path / "project", tmp_path)
    instance = serve.make_server(0, quiet=True, project=args.project, output_root=args.output_root)
    try:
        assert instance.project_dir == (tmp_path / "project").resolve()
        assert instance.output_root == tmp_path.resolve()
    finally:
        instance.server_close()


def test_relative_output_paths_resolve_against_the_output_root(tmp_path):
    instance = serve.make_server(0, quiet=True, project=tmp_path / "project", output_root=tmp_path)
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    try:
        port = instance.server_address[1]
        pixels = np.zeros((HEIGHT, WIDTH, 3), dtype=np.float32)
        headers = {"X-Width": str(WIDTH), "X-Height": str(HEIGHT), "X-Channels": "R,G,B", "Content-Type": "application/octet-stream"}
        status, _, data = request(port, "POST", "/api/exr/write?path=out/relative.exr", body=pixels.astype("<f4").tobytes(), headers=headers)
        assert status == 200, data
        assert json.loads(data)["path"] == str((tmp_path / "out" / "relative.exr").resolve())
        assert not (serve.REPO_ROOT / "out" / "relative.exr").exists()
    finally:
        instance.shutdown()
        instance.server_close()


def test_files_exist_as_files_or_as_frames_of_a_pattern(project_server):
    port, root = project_server
    shots = root / "shots"
    shots.mkdir()
    plates = root / "project" / "plates"
    plates.mkdir(parents=True)
    for path in (shots / "a.exr", shots / "seq.0001.exr", shots / "seq.0002.exr", plates / "up.exr"):
        path.write_bytes(b"")
    full = lambda name: (shots / name).as_posix()  # noqa: E731
    paths = [full("a.exr"), full("b.exr"), full("seq.%04d.exr"), full("seq.####.exr"), full("other.%04d.exr"), (root / "nowhere" / "seq.%04d.exr").as_posix(), "up.exr", "", 3]
    status, _, data = request(port, "POST", "/api/files/exist", {"paths": paths})
    assert status == 200
    assert json.loads(data)["exists"] == [True, False, True, True, False, False, True, False, False]
    status, _, _ = request(port, "POST", "/api/files/exist", {"paths": "a.exr"})
    assert status == 400


def test_link_refuses_other_files(server, tmp_path):
    other = tmp_path / "notes.json"
    other.write_text("{}", encoding="utf-8")
    status, _, _ = request(server, "GET", "/api/link/read?path=" + quote(str(other)))
    assert status == 400
    status, _, _ = request(server, "POST", "/api/link/write", {"path": str(other), "scene": {}})
    assert status == 400
    status, _, _ = request(server, "POST", "/api/link/write", {"path": str(tmp_path / "gone.lensedlink.json"), "scene": {}})
    assert status == 404


def test_link_view_lut(server, tmp_path):
    """The viewer transform a link names comes back as the OCIO display view transform through the log2 shaper, float32 RGB red fastest; a link without one is refused."""
    import PyOpenColorIO as OCIO

    config = "ocio://cg-config-latest"
    cfg = OCIO.Config.CreateFromFile(config)
    display = cfg.getDefaultDisplay()
    view = cfg.getDefaultView(display)
    size = 4
    link = tmp_path / "Lensed1.lensedlink.json"
    link.write_text(json.dumps({"kind": "scene", "link": {"view": {"config": config, "colorspace": "ACEScg", "display": display, "view": view, "size": size,
                                                                       "shaperMinStops": -12, "shaperRangeStops": 22}}}), encoding="utf-8")
    status, _, data = request(server, "GET", "/api/link/view?path=" + quote(str(link)))
    assert status == 200
    values = np.frombuffer(data, dtype="<f4").reshape(-1, 3)
    assert values.shape == (size ** 3, 3)
    # Point (1, 0, 0), red fastest: red at the shaper's second level, green and blue at its lowest.
    levels = 2.0 ** (np.arange(size) / (size - 1) * 22 - 12)
    want = np.array([[levels[1], levels[0], levels[0]]], dtype=np.float32)
    cfg.getProcessor(OCIO.DisplayViewTransform(src="ACEScg", display=display, view=view)).getDefaultCPUProcessor().applyRGB(want)
    np.testing.assert_allclose(values[1], want[0], atol=1e-6)
    link.write_text(json.dumps({"kind": "scene", "link": {}}), encoding="utf-8")
    status, _, _ = request(server, "GET", "/api/link/view?path=" + quote(str(link)))
    assert status == 404


@pytest.fixture
def disc_video(tmp_path):
    """A 5 frame clip of a bright disc that moves 3 pixels a frame (test_video.py)."""
    from test_video import _write_synthetic_video
    from lensed_host import video
    path = tmp_path / "disc.mkv"
    _write_synthetic_video(path, lambda i: 8 + i * 3)
    yield path
    video.close_all()


def test_a_video_file_is_listed_and_read_as_a_frame_sequence(server, disc_video):
    from test_video import FPS, FRAME_COUNT
    from test_video import HEIGHT as VIDEO_HEIGHT, WIDTH as VIDEO_WIDTH
    path = quote(str(disc_video))
    status, _, data = request(server, "GET", f"/api/sequence?path={path}")
    assert status == 200, data
    listed = json.loads(data)
    assert listed["frames"] == list(range(FRAME_COUNT)) and listed["video"] is True and listed["fps"] == FPS
    assert Path(listed["pattern"]) == disc_video.resolve()

    status, _, data = request(server, "GET", f"/api/exr/info?path={path}&frame=2&inputSpace=srgb")
    assert status == 200, data
    info = json.loads(data)
    assert (info["width"], info["height"]) == (VIDEO_WIDTH, VIDEO_HEIGHT)
    assert info["channels"] == ["R", "G", "B"]
    assert info["metadata"]["lensed:sourceFrame"] == 2 and info["metadata"]["lensed:framesPerSecond"] == FPS
    assert info["video"]["inputSpace"] == "srgb" and info["video"]["frames"] == FRAME_COUNT

    status, headers, data = request(server, "POST", "/api/exr/preview", {"path": str(disc_video), "frame": 2, "inputSpace": "srgb", "maxSize": 16})
    assert status == 200, data
    assert headers["Content-Type"] == "image/png" and data.startswith(b"\x89PNG")

    # Each frame's emitter is the disc of that frame: its center moves 3 pixels a frame.
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["mode"] = "luminance"
    rig["sources"]["threshold"] = 0.5
    rig["sensor"]["cols"], rig["sensor"]["rows"] = VIDEO_WIDTH, VIDEO_HEIGHT
    centers = []
    for frame in (0, 4, 1):
        body = {"path": str(disc_video), "frame": frame, "inputSpace": "srgb", "rig": rig, "eflMm": 50.0}
        status, _, data = request(server, "POST", "/api/exr/emitters", body)
        assert status == 200, data
        emitters = json.loads(data)["emitters"]
        assert len(emitters) == 1
        centers.append(emitters[0]["dir"][0])
    assert centers[0] != centers[1] != centers[2]
    # Frame 1's disc lies between those of frames 0 and 4.
    assert min(centers[0], centers[1]) < centers[2] < max(centers[0], centers[1])

    status, _, data = request(server, "GET", f"/api/exr/info?path={path}&frame=9")
    assert status == 400 and "no frame 9" in json.loads(data)["error"]


def test_video_frame_returns_the_linear_pixels(server, disc_video):
    from test_video import HEIGHT as VIDEO_HEIGHT, WIDTH as VIDEO_WIDTH
    from lensed_host import video
    status, headers, data = request(server, "GET", f"/api/video/frame?path={quote(str(disc_video))}&frame=3&inputSpace=srgb")
    assert status == 200, data
    width, height = np.frombuffer(data[:8], dtype="<u4")
    assert (width, height) == (VIDEO_WIDTH, VIDEO_HEIGHT)
    pixels = np.frombuffer(data[8:], dtype="<f4").reshape(height, width, 3)
    planes = video.frame_channels(video.Frame(disc_video, 3, "srgb"), ["R", "G", "B"])
    assert np.array_equal(pixels[:, :, 1], planes["G"])
    status, _, data = request(server, "GET", f"/api/video/frame?path={quote(str(Path(serve.REPO_ROOT) / 'serve.py'))}")
    assert status == 400


@pytest.fixture
def project_server(tmp_path):
    instance = serve.make_server(0, quiet=True, project=tmp_path / "project")
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    yield instance.server_address[1], tmp_path
    instance.shutdown()
    instance.server_close()
    from lensed_host import video
    video.close_all()


def _upload(port, name, data):
    return request(port, "POST", "/api/upload", data, {"X-File-Name": quote(name), "Content-Type": "application/octet-stream"})


def test_a_video_the_sidecar_holds_open_is_replaced_by_a_new_upload(project_server):
    from test_video import _write_synthetic_video
    from lensed_host import video
    port, folder = project_server
    first, second = folder / "first.mkv", folder / "second.mkv"
    _write_synthetic_video(first, lambda i: 8)
    _write_synthetic_video(second, lambda i: 24)
    status, _, data = _upload(port, "clip.mkv", first.read_bytes())
    assert status == 200, data
    stored = json.loads(data)["path"]
    # A frame read leaves the file open in the sidecar.
    status, _, before = request(port, "GET", f"/api/video/frame?path={quote(stored)}&frame=0&inputSpace=srgb")
    assert status == 200, before
    status, _, data = _upload(port, "clip.mkv", second.read_bytes())
    assert status == 200, data
    assert Path(stored).read_bytes() == second.read_bytes()
    status, _, after = request(port, "GET", f"/api/video/frame?path={quote(stored)}&frame=0&inputSpace=srgb")
    assert status == 200, after
    assert after != before, "the frame is read from the new file"
    assert np.array_equal(np.frombuffer(after[8:], dtype="<f4"), video.frame_pixels(video.Frame(second, 0, "srgb")).ravel())


def test_video_release_closes_the_open_reader(project_server):
    from test_video import _write_synthetic_video
    from lensed_host import video
    port, folder = project_server
    clip = folder / "clip.mkv"
    _write_synthetic_video(clip, lambda i: 8)
    video.frame_pixels(video.Frame(clip, 0, "srgb"))
    assert str(clip.resolve()) in video._READERS
    status, _, data = request(port, "POST", "/api/video/release", {"path": str(clip)})
    assert status == 200, data
    assert str(clip.resolve()) not in video._READERS
    assert not any(key[0] == str(clip.resolve()) for key in video._FRAMES)


def test_a_stage_that_cannot_be_read_is_a_400_that_names_the_file(server, tmp_path):
    garbage = tmp_path / "garbage.usda"
    garbage.write_text("#usda 1.0\n(\n  this is not valid\n", encoding="utf-8")
    empty = tmp_path / "zero.usda"
    empty.write_bytes(b"")
    rig = json.loads(json.dumps(RIG))
    for path in (garbage, empty):
        for route, body in (("/api/usd/inventory", {"path": str(path)}), ("/api/usd/emitters", {"path": str(path), "rig": rig}), ("/api/usd/camera", {"path": str(path)})):
            status, _, data = request(server, "POST", route, body)
            error = json.loads(data)["error"]
            assert status == 400, (route, data)
            assert error.startswith(f"{path.name} could not be read as a USD stage"), error
            assert "pxrInternal" not in error and "Error in" not in error, error


def test_a_stage_without_a_camera_is_named_in_the_message(server, tmp_path):
    from pxr import Usd, UsdLux
    path = tmp_path / "lamps.usda"
    stage = Usd.Stage.CreateNew(str(path))
    UsdLux.SphereLight.Define(stage, "/World/key")
    stage.GetRootLayer().Save()
    for route, body in (("/api/usd/emitters", {"path": str(path), "rig": json.loads(json.dumps(RIG))}), ("/api/usd/camera", {"path": str(path)})):
        status, _, data = request(server, "POST", route, body)
        assert status == 400
        assert json.loads(data)["error"] == "lamps.usda has no camera to place its lights from"


def test_connections_beyond_the_old_backlog_are_queued_until_the_server_accepts_them():
    import socket
    instance = serve.make_server(0, quiet=True)
    port = instance.server_address[1]
    sockets = []
    thread = None
    try:
        # The server accepts nothing yet, so every connection waits in the listen backlog.
        for _ in range(32):
            client = socket.create_connection(("127.0.0.1", port), timeout=5)
            sockets.append(client)
        thread = threading.Thread(target=instance.serve_forever, daemon=True)
        thread.start()
        for client in sockets:
            client.sendall(f"GET /api/health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n".encode())
        for client in sockets:
            assert client.recv(64).startswith(b"HTTP/1.0 200")
    finally:
        for client in sockets:
            client.close()
        if thread is not None:
            instance.shutdown()
        instance.server_close()


def test_uploads_take_the_image_types_the_sidecar_reads_and_refuse_an_empty_file(project_server):
    port, folder = project_server
    status, _, data = _upload(port, "plate.tif", b"II*\x00")
    assert status == 200, data
    assert Path(json.loads(data)["path"]).name == "plate.tif"
    for name in ("plate.dpx", "plate.webp", "plate.bmp", "plate.tga", "plate.gif", "plate.tiff"):
        assert _upload(port, name, b"x")[0] == 200, name
    status, _, data = _upload(port, "zero.exr", b"")
    assert status == 400 and json.loads(data)["error"] == "zero.exr is empty"
    assert not (folder / "project" / "plates" / "zero.exr").exists()


def test_video_import_refuses_a_bad_colorspace_or_range_before_it_starts(project_server):
    from test_video import FRAME_COUNT, _write_synthetic_video
    port, folder = project_server
    clip = folder / "clip.mkv"
    _write_synthetic_video(clip, lambda i: 8)
    for body, words in (
        ({"colorspace": "nope"}, "colorspace 'nope' is not available"),
        ({"colorspace": "srgb", "firstFrame": FRAME_COUNT + 3}, f"has {FRAME_COUNT} frames"),
        ({"colorspace": "srgb", "firstFrame": 3, "lastFrame": 1}, "lastFrame 1 is before firstFrame 3"),
        ({"colorspace": "srgb", "firstFrame": -1}, "firstFrame must be a whole number"),
    ):
        status, _, data = request(port, "POST", "/api/video/import", {"path": str(clip), "name": "clip", **body})
        assert status == 400, data
        assert words in json.loads(data)["error"], data
    status, _, data = request(port, "POST", "/api/video/import", {"path": str(clip), "name": "clip", "colorspace": "srgb", "firstFrame": 1, "lastFrame": 2})
    assert status == 200 and "job" in json.loads(data)
