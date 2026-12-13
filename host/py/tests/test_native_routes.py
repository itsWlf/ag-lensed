"""The desktop shell's Rust routes against serve.py's, on small generated files.

The Rust routes (engine/lensed-session/src/api) run in the `routes` example of the lensed-session crate, one JSON request per line.
Build it with `cargo build --release -p lensed-session --example routes` in engine/; the tests are skipped when it is absent, or fail with LENSED_REQUIRE_ROUTES=1.
LENSED_ROUTES names another binary.

Tolerances:
- JSON fields are equal, except the ones named in each test.
- Preview PNGs differ by at most PREVIEW_CODES code values of 255 per channel.
- JPEG files go to the sidecar; read by the Rust routes (when no sidecar can start) their previews differ by at most JPEG_CODES code values.
- Emitters follow test_crosscheck_core.py: counts and flags equal, positions and directions to 1e-9, radiance to 1e-6.
- Written EXR files hold the same channel names and the same values, bit for bit; a layer the route upsamples agrees to UPSAMPLED relative, since serve.py upsamples with OpenImageIO's resample.
"""

import base64
import io
import json
import os
import subprocess
import sys
import threading
from pathlib import Path
from urllib.parse import quote

import numpy as np
import OpenImageIO as oiio
import pytest
from PIL import Image
from test_server import request

from lensed_host import exr

REPO_ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO_ROOT))

import serve  # noqa: E402
import test_crosscheck_core as crosscheck  # noqa: E402

PREVIEW_CODES = 1
UPSAMPLED = 1e-6
JPEG_CODES = 4
WIDTH, HEIGHT = 40, 28


def _routes_binary():
    named = os.environ.get("LENSED_ROUTES")
    if named:
        return Path(named)
    for name in ("routes.exe", "routes"):
        candidate = REPO_ROOT / "engine" / "target" / "release" / "examples" / name
        if candidate.is_file():
            return candidate
    return None


ROUTES = _routes_binary()
if ROUTES is None and os.environ.get("LENSED_REQUIRE_ROUTES"):
    raise RuntimeError("the routes example is not built: cargo build --release -p lensed-session --example routes")
pytestmark = pytest.mark.skipif(ROUTES is None, reason="the routes example of lensed-session is not built")


class Native:
    """The Rust routes, as a child process answering one request per line."""

    def __init__(self, project, env=None):
        self.process = subprocess.Popen(
            [str(ROUTES), str(REPO_ROOT), str(project)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env
        )

    def ask(self, method, target, body=None, headers=None, python=True):
        """Returns (status, content type, body bytes), or ("python", reason, b"") for a request the routes send to the sidecar."""
        all_headers = dict(headers or {})
        payload = body if body is not None else b""
        if isinstance(body, (dict, list)):
            payload = json.dumps(body).encode("utf-8")
            all_headers.setdefault("Content-Type", "application/json")
        line = json.dumps({"method": method, "target": target, "headers": all_headers, "body": base64.b64encode(payload).decode(), "python": python})
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()
        answer = json.loads(self.process.stdout.readline())
        if "python" in answer:
            return "python", answer["python"], b""
        return answer["status"], answer["contentType"], base64.b64decode(answer["body"])

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=10)


@pytest.fixture(scope="module")
def project(tmp_path_factory):
    return tmp_path_factory.mktemp("project")


@pytest.fixture(scope="module")
def native(project):
    instance = Native(project)
    yield instance
    instance.close()


@pytest.fixture(scope="module")
def server(project):
    instance = serve.make_server(0, quiet=True, project=project)
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    yield instance.server_address[1]
    instance.shutdown()
    instance.server_close()


def both(server, native, method, target, body=None, headers=None, python=True):
    """The same request to serve.py and to the Rust routes: ((status, data), (status, data))."""
    status, _, data = request(server, method, target, body, headers)
    native_status, reason, native_data = native.ask(method, target, body, headers, python)
    assert native_status != "python", f"{target} went to the sidecar: {reason}"
    return (status, data), (native_status, native_data)


def _write(path, pixels, kind, names=None, attributes=None, tile=None):
    spec = oiio.ImageSpec(pixels.shape[1], pixels.shape[0], pixels.shape[2], kind)
    if names:
        spec.channelnames = names
    if tile:
        spec.tile_width = spec.tile_height = tile
    for key, value in (attributes or {}).items():
        if isinstance(value, tuple) and len(value) == 2 and isinstance(value[0], oiio.TypeDesc):
            spec.attribute(key, value[0], value[1])
        else:
            spec.attribute(key, value)
    out = oiio.ImageOutput.create(str(path))
    assert out is not None, oiio.geterror()
    assert out.open(str(path), spec), out.geterror()
    assert out.write_image(pixels), out.geterror()
    out.close()
    return path


def _plate():
    """A plate with a noise floor below 0.5 and three lit blobs, one of them on the right edge."""
    rng = np.random.default_rng(11)
    rgb = rng.random((HEIGHT, WIDTH, 3), dtype=np.float32) * 0.4
    rgb[5:9, 6:11] = [6.0, 4.5, 3.0]
    rgb[16:19, 20:22] = [2.5, 3.5, 5.0]
    rgb[20:25, WIDTH - 3:] = [8.0, 8.0, 7.0]
    return rgb


@pytest.fixture(scope="module")
def files(tmp_path_factory):
    """The generated files, by name."""
    folder = tmp_path_factory.mktemp("native routes")
    rng = np.random.default_rng(5)
    plate = _plate()
    alpha = np.clip(rng.random((HEIGHT, WIDTH, 1), dtype=np.float32) * 1.3, 0.0, 1.0)
    encoded = np.clip(plate / 8.0, 0.0, 1.0) ** (1 / 2.2)
    rgba = np.concatenate([encoded, alpha], axis=-1)
    world = np.eye(4, dtype=np.float32)
    world[3, :3] = [1.0, 2.0, 3.0]
    made = {
        "float": _write(folder / "float.exr", plate, oiio.FLOAT, attributes={"cameraFocalLength": 35.0, "cameraAperture": 24.89, "worldToCamera": (oiio.TypeDesc("matrix"), tuple(world.ravel()))}),
        "half": _write(folder / "half.exr", np.concatenate([plate, alpha], axis=-1), oiio.HALF, attributes={"compression": "piz", "FramesPerSecond": (oiio.TypeDesc("rational"), (24000, 1001))}),
        "layers": _write(
            folder / "layers.exr", rng.random((HEIGHT, WIDTH, 11), dtype=np.float32), oiio.FLOAT,
            names=("spec.R", "spec.G", "spec.B", "P.X", "P.Y", "P.Z", "B", "G", "R", "A", "Z"),
            attributes={"compression": "zips", "Copyright": "nobody", "ImageDescription": "a test", "Software": "pytest", "ExposureTime": 0.02, "FNumber": 2.8, "PixelAspectRatio": 2.0, "note": "plain text", "count": 3},
        ),
        "tiled": _write(folder / "tiled.exr", plate, oiio.FLOAT, tile=16, attributes={"compression": "rle"}),
        "gray": _write(folder / "gray.exr", plate[..., 1:2], oiio.HALF, names=("Y",), attributes={"compression": "none"}),
        "acescg": _write(folder / "acescg.exr", plate, oiio.FLOAT, attributes={"chromaticities": (oiio.TypeDesc("float[8]"), (0.713, 0.293, 0.165, 0.830, 0.128, 0.044, 0.32168, 0.33767))}),
        "dwaa": _write(folder / "dwaa.exr", plate, oiio.HALF, attributes={"compression": "dwaa"}),
        "pxr24": _write(folder / "pxr24.exr", plate, oiio.FLOAT, attributes={"compression": "pxr24"}),
        "png8": _write(folder / "rgb8.png", np.round(encoded * 255).astype(np.uint8), oiio.UINT8),
        "png8a": _write(folder / "rgba8.png", np.round(rgba * 255).astype(np.uint8), oiio.UINT8),
        "png16": _write(folder / "rgb16.png", np.round(encoded * 65535).astype(np.uint16), oiio.UINT16),
        "png16a": _write(folder / "rgba16.png", np.round(rgba * 65535).astype(np.uint16), oiio.UINT16),
        "pnggray": _write(folder / "gray8.png", np.round(encoded[..., :1] * 255).astype(np.uint8), oiio.UINT8),
        "pnggraya": _write(folder / "graya16.png", np.round(rgba[..., 2:] * 65535).astype(np.uint16), oiio.UINT16),
        "jpeg": _write(folder / "rgb.jpg", np.round(encoded * 255).astype(np.uint8), oiio.UINT8, attributes={"CompressionQuality": 95}),
        "jpeg444": _write(folder / "rgb444.jpeg", np.round(encoded * 255).astype(np.uint8), oiio.UINT8, attributes={"jpeg:subsampling": "4:4:4"}),
        "jpeggray": _write(folder / "gray.jpg", np.round(encoded[..., :1] * 255).astype(np.uint8), oiio.UINT8),
    }
    # A data window that is offset inside a larger display window, and one that crosses its edge.
    spec = oiio.ImageSpec(12, 10, 3, oiio.FLOAT)
    spec.x, spec.y = 9, 4
    spec.full_x, spec.full_y, spec.full_width, spec.full_height = 0, 0, WIDTH, HEIGHT
    out = oiio.ImageOutput.create(str(folder / "window.exr"))
    assert out.open(str(folder / "window.exr"), spec) and out.write_image(plate[:10, :12]), out.geterror()
    out.close()
    made["window"] = folder / "window.exr"
    spec = oiio.ImageSpec(20, 12, 3, oiio.HALF)
    spec.x, spec.y = -5, -3
    spec.full_x, spec.full_y, spec.full_width, spec.full_height = 0, 0, 12, 7
    out = oiio.ImageOutput.create(str(folder / "overscan.exr"))
    assert out.open(str(folder / "overscan.exr"), spec) and out.write_image(plate[:12, :20]), out.geterror()
    out.close()
    made["overscan"] = folder / "overscan.exr"
    channels = {f"rgba/{c}": plate[..., k] for k, c in enumerate("RGB")}
    channels.update({f"P/P.{c}": plate[..., k] * 100.0 for k, c in enumerate("XYZ")})
    made["multi"] = Path(exr.write(folder / "multi.exr", channels, {"cameraFocalLength": 50.0}))
    return made


IMAGES = ("float", "half", "layers", "tiled", "gray", "acescg", "dwaa", "pxr24", "window", "overscan", "multi", "png8", "png8a", "png16", "png16a", "pnggray", "pnggraya", "jpeg", "jpeg444", "jpeggray")
JPEGS = tuple(name for name in IMAGES if name.startswith("jpeg"))
EXACT = tuple(name for name in IMAGES if name not in JPEGS)


def _close(a, b, rel=1e-9):
    """Equal JSON values, numbers within `rel`."""
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(_close(a[k], b[k], rel) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(_close(x, y, rel) for x, y in zip(a, b))
    if isinstance(a, bool) or isinstance(b, bool) or a is None or b is None or isinstance(a, str) or isinstance(b, str):
        return a == b
    return abs(a - b) <= rel * max(abs(a), abs(b), 1e-300) or a == b


@pytest.mark.parametrize("name", IMAGES)
def test_info_matches(server, native, files, name):
    target = f"/api/exr/info?path={quote(str(files[name]))}"
    (status, data), (native_status, native_data) = both(server, native, "GET", target, python=name not in JPEGS)
    assert status == native_status == 200, (data, native_data)
    ours, theirs = json.loads(native_data), json.loads(data)
    assert os.path.samefile(ours.pop("path"), theirs.pop("path"))
    assert list(ours["layers"]) == list(theirs["layers"])
    assert _close(ours, theirs), f"\nrust   {json.dumps(ours, sort_keys=True)}\npython {json.dumps(theirs, sort_keys=True)}"


def _png(data):
    image = Image.open(io.BytesIO(data))
    return image.mode, np.asarray(image).astype(np.int16)


def _preview_cases(name):
    yield {}
    yield {"maxSize": 9, "exposure": 1.5}
    yield {"maxSize": 16, "exposure": -2.0}
    if name == "layers":
        yield {"channels": ["spec.R", "spec.G", "spec.B"]}
        yield {"channels": ["R", "G", "B", "A"], "maxSize": 13}
        yield {"channels": ["Z"]}
        yield {"channels": ["P.X", "P.Y"]}
    if name in ("half", "png8a", "png16a"):
        yield {"channels": ["R", "G", "B", "A"]}
        yield {"channels": ["A"], "maxSize": 10}
    if name == "pnggraya":
        yield {"channels": ["Y", "Y", "Y", "A"], "maxSize": 20}
    if name == "multi":
        yield {"channels": ["P/P.X", "P/P.Y", "P/P.Z"], "exposure": -6.0}
        yield {"channels": ["P.Z"]}
    if name == "float":
        yield {"colorspace": "acescg"}
        yield {"colorspace": "aces2065-1", "exposure": -1.0}


@pytest.mark.parametrize("name", EXACT)
def test_preview_matches(server, native, files, name):
    for case in _preview_cases(name):
        body = {"path": str(files[name]), **case}
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/preview", body)
        assert status == native_status == 200, (case, data, native_data)
        (mode, theirs), (native_mode, ours) = _png(data), _png(native_data)
        assert mode == native_mode and theirs.shape == ours.shape, case
        assert np.abs(ours - theirs).max() <= PREVIEW_CODES, (case, int(np.abs(ours - theirs).max()))


@pytest.mark.parametrize("name", JPEGS)
def test_jpeg_files_go_to_the_sidecar(server, native, files, name):
    """A JPEG is the sidecar's when it can start; without one the Rust reader's samples stay within JPEG_CODES of the sidecar's."""
    body = {"path": str(files[name])}
    assert native.ask("POST", "/api/exr/preview", body)[0] == "python"
    assert native.ask("GET", f"/api/exr/info?path={quote(str(files[name]))}")[0] == "python"
    (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/preview", body, python=False)
    assert status == native_status == 200
    (mode, theirs), (native_mode, ours) = _png(data), _png(native_data)
    assert mode == native_mode and theirs.shape == ours.shape
    assert np.abs(ours - theirs).max() <= JPEG_CODES


def test_preview_refuses_as_the_sidecar_does(server, native, files):
    for body in ({"path": str(files["layers"]), "channels": ["R", "G", "B", "A", "Z"]}, {"path": str(files["float"]), "channels": ["nope"]}, {"path": str(files["float"]), "colorspace": "p3"}):
        (status, _), (native_status, _) = both(server, native, "POST", "/api/exr/preview", body)
        assert status == native_status == 400, body
    (status, _), (native_status, _) = both(server, native, "POST", "/api/exr/preview", {"path": str(files["float"].with_name("missing.exr"))})
    assert status == native_status == 404


RIG = {
    "lensed": 1,
    "name": "native routes",
    "lens": {
        "surfaces": [
            {"type": "sphere", "radius": 40.0, "thickness": 4.0, "glass": {"n": 1.6, "v": 50.0}, "semiDiameter": 12.0},
            {"type": "sphere", "radius": -120.0, "thickness": 3.0, "glass": "air", "semiDiameter": 12.0},
            {"type": "stop", "radius": 0.0, "thickness": 40.0, "glass": "air", "semiDiameter": 8.0},
        ]
    },
    # The sensor sits on the paraxial image, where the image scale at infinity focus is the efl of the sidecar's pinhole.
    "sensor": {"width": 36.0, "height": 24.0, "cols": WIDTH, "rows": HEIGHT, "z": "auto", "focusDistanceMm": 1e9, "focusPlane": "paraxial"},
    "camera": {"sceneUnitToMm": 10.0},
    "sources": {"mode": "luminance", "threshold": 1.0, "minPixels": 2, "maxEmitters": 16, "assumedDistanceMm": 1e9, "overscan": 0.5},
}


def _compare_emitters(ours, theirs):
    assert len(ours) == len(theirs) > 0
    for a, b in zip(ours, theirs):
        assert sorted(a) == sorted(b)
        assert a["pixelCount"] == b["pixelCount"]
        assert a["edge"] == b["edge"]
        assert a["inFrame"] == b["inFrame"]
        np.testing.assert_allclose(a["hiddenFraction"], b["hiddenFraction"], rtol=1e-9, atol=1e-12)
        np.testing.assert_allclose(a["pixel"], b["pixel"], rtol=1e-9)
        np.testing.assert_allclose(a["dir"], b["dir"], rtol=1e-9, atol=1e-12)
        np.testing.assert_allclose(a["distanceMm"], b["distanceMm"], rtol=1e-9)
        np.testing.assert_allclose(a["radiance"], b["radiance"], rtol=1e-6)
        np.testing.assert_allclose(a["angularRadius"], b["angularRadius"], rtol=1e-9)


@pytest.mark.parametrize("name", ("float", "half", "tiled", "gray", "acescg", "pxr24", "window", "multi", "png8", "png16", "png16a", "pnggray"))
def test_luminance_emitters_match(server, native, files, name):
    rig = json.loads(json.dumps(RIG))
    if name.startswith("png"):
        rig["sources"]["threshold"] = 0.3
    body = {"path": str(files[name]), "rig": rig}
    (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/emitters", body)
    assert status == native_status == 200, (data, native_data)
    ours, theirs = json.loads(native_data), json.loads(data)
    _compare_emitters(ours.pop("emitters"), theirs.pop("emitters"))
    assert os.path.samefile(ours.pop("path"), theirs.pop("path"))
    assert _close(ours, theirs), f"\nrust   {json.dumps(ours, sort_keys=True)}\npython {json.dumps(theirs, sort_keys=True)}"


def test_emitters_take_named_channels_and_a_colorspace(server, native, files):
    rig = json.loads(json.dumps(RIG))
    rig["sources"]["threshold"] = 0.6
    for body in (
        {"path": str(files["layers"]), "rig": rig, "channels": {"color": ["spec.R", "spec.G", "spec.B"]}},
        {"path": str(files["layers"]), "rig": rig, "channels": ["P.X", "P.Y", "P.Z"], "preset": "arnold"},
        {"path": str(files["float"]), "rig": rig, "colorspace": "acescg"},
    ):
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/emitters", body)
        assert status == native_status == 200, (data, native_data)
        ours, theirs = json.loads(native_data), json.loads(data)
        _compare_emitters(ours["emitters"], theirs["emitters"])
        assert ours["channels"] == theirs["channels"] and ours["colorspace"] == theirs["colorspace"]


@pytest.mark.skipif(crosscheck.NODE is None, reason="Node not available")
def test_close_focus_emitters_match_with_the_pages_image_scale(server, native, files):
    """At close focus the page sends the image scale and focal lengths of core/sources.js; the Rust route computes the same image scale itself."""
    rig = json.loads(json.dumps(RIG))
    rig["sensor"]["focusDistanceMm"] = 400.0
    rig["sources"]["assumedDistanceMm"] = 400.0
    pinhole = crosscheck._run_core({"kind": "scale", "rig": rig})
    body = {"path": str(files["float"]), "rig": rig, "eflMm": pinhole["efl"], "eflXMm": pinhole["eflX"], "imageScaleMm": pinhole["imageScale"]}
    (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/emitters", body)
    assert status == native_status == 200, (data, native_data)
    _compare_emitters(json.loads(native_data)["emitters"], json.loads(data)["emitters"])


def test_emitter_requests_the_sidecar_answers(native, files):
    """Position mode, an ACEScg working space, and a focal length or image scale that is not the lens's own go to the sidecar."""
    position = json.loads(json.dumps(RIG))
    position["sources"]["mode"] = "position"
    acescg = json.loads(json.dumps(RIG))
    acescg["render"] = {"colorspace": "acescg"}
    for body in (
        {"path": str(files["multi"]), "rig": position},
        {"path": str(files["float"]), "rig": acescg},
        {"path": str(files["float"]), "rig": RIG, "eflMm": 50.0},
        {"path": str(files["float"]), "rig": RIG, "imageScaleMm": [50.0, 50.0]},
    ):
        status, reason, _ = native.ask("POST", "/api/exr/emitters", body)
        assert status == "python", (body.get("eflMm"), body.get("imageScaleMm"), reason)
    status, _, _ = native.ask("POST", "/api/exr/emitters", {"path": str(files["float"]), "rig": {"sources": {"mode": "usd"}}})
    assert status == 400


def _read_back(path):
    described = exr.info(path)
    return described, exr.read_channels(path, described["channels"])


def test_written_files_match(server, native, tmp_path):
    rng = np.random.default_rng(3)
    width, height = 16, 10
    pixels = (rng.random((height, width, 6), dtype=np.float32) * 4.0 - 1.0).astype("<f4")
    metadata = {"lensed:rigName": "a rig", "lensed:frame": 12, "lensed:exposure": 1.5}
    headers = {"Content-Type": "application/octet-stream", "X-Width": str(width), "X-Height": str(height), "X-Channels": "R,G,B,ghosts.R,ghosts.G,ghosts.B", "X-Metadata": quote(json.dumps(metadata))}
    results = {}
    for label, ask in (("python", lambda *a: request(server, *a)), ("rust", lambda *a: native.ask(*a))):
        path = tmp_path / label / "raw.exr"
        status, _, data = ask("POST", f"/api/exr/write?path={quote(str(path))}", pixels.tobytes(), headers)
        assert status == 200, data
        answer = json.loads(data)
        assert os.path.samefile(answer.pop("path"), path)
        results[label] = (answer, *_read_back(path))
    (a, described_a, planes_a), (b, described_b, planes_b) = results["rust"], results["python"]
    assert a == b
    assert described_a["channels"] == described_b["channels"] and described_a["parts"][0]["format"] == described_b["parts"][0]["format"] == "float"
    for key, value in metadata.items():
        assert described_a["metadata"][key] == described_b["metadata"][key] == value
    assert described_a["metadata"]["compression"] == described_b["metadata"]["compression"]
    for name in planes_b:
        assert np.array_equal(planes_a[name], planes_b[name])

    # The framed layers form: a full size layer, a quarter size layer that is upsampled, and a black layer.
    for dtype, kind in (("half", "<f2"), ("float", "<f4")):
        beauty = (rng.random((height, width, 3), dtype=np.float32) * 2.0).astype(kind)
        small = np.zeros((height // 2, width // 2, 3), dtype=kind)
        small[1:3, 2:5] = (rng.random((2, 3, 3), dtype=np.float32) * 3.0).astype(kind)
        results = {}
        for label, ask in (("python", lambda *a: request(server, *a)), ("rust", lambda *a: native.ask(*a))):
            path = tmp_path / label / f"layers_{dtype}.exr"
            header = {
                "width": width, "height": height, "dtype": dtype,
                "layers": [
                    {"name": "", "width": width, "height": height, "bytes": beauty.nbytes},
                    {"name": "ghost_1_2", "width": width // 2, "height": height // 2, "bytes": small.nbytes},
                    {"name": "bloom", "width": width, "height": height, "bytes": 0},
                ],
                "metadata": metadata, "png": {"path": str(path.with_suffix(".png")), "exposure": -1.0},
            }
            text = json.dumps(header).encode("utf-8")
            body = b"VGLY" + len(text).to_bytes(4, "little") + text + b"\0" * (-len(text) % 4) + beauty.tobytes() + small.tobytes()
            status, _, data = ask("POST", f"/api/exr/write?path={quote(str(path))}", body, {"Content-Type": "application/x-lensed-layers"})
            assert status == 200, data
            answer = json.loads(data)
            assert os.path.samefile(answer.pop("path"), path) and os.path.samefile(answer.pop("png"), path.with_suffix(".png"))
            results[label] = (answer, *_read_back(path), np.asarray(Image.open(path.with_suffix(".png"))).astype(np.int16))
        (a, described_a, planes_a, png_a), (b, described_b, planes_b, png_b) = results["rust"], results["python"]
        assert a == b
        assert described_a["channels"] == described_b["channels"]
        assert described_a["parts"][0]["format"] == described_b["parts"][0]["format"] == dtype
        assert described_a["metadata"]["compression"] == described_b["metadata"]["compression"] == "zips"
        for key, value in metadata.items():
            assert described_a["metadata"][key] == described_b["metadata"][key] == value
        for name in planes_b:
            if name.startswith("ghost_1_2."):
                np.testing.assert_allclose(planes_a[name], planes_b[name], rtol=UPSAMPLED, atol=1e-7)
                assert planes_b[name].max() > 0.5
            else:
                assert np.array_equal(planes_a[name], planes_b[name]), (dtype, name)
        assert np.abs(png_a - png_b).max() <= PREVIEW_CODES


def test_write_refuses_as_the_sidecar_does(server, native, tmp_path):
    target = f"/api/exr/write?path={quote(str(tmp_path / 'x.exr'))}"
    cases = (
        (f"/api/exr/write?path={quote(str(tmp_path / 'x.png'))}", b"", {"X-Width": "1", "X-Height": "1", "X-Channels": "R"}),
        (target, b"\0" * 4, {"X-Width": "2", "X-Height": "1", "X-Channels": "R"}),
        (target, b"\0" * 4, {"X-Width": "1", "X-Height": "1", "X-Channels": ""}),
        (target, b"\0" * 4, {"X-Width": "1", "X-Height": "1", "X-Channels": "R", "X-Metadata": quote(json.dumps({"a": [1]}))}),
        (target, b"nope", {"Content-Type": "application/x-lensed-layers"}),
    )
    for where, body, headers in cases:
        (status, _), (native_status, _) = both(server, native, "POST", where, body, headers)
        assert status == native_status == 400, headers


def test_lens_listing_matches(server, native):
    for target in ("/api/lenses", "/api/lenses?thumbs=v3"):
        (status, data), (native_status, native_data) = both(server, native, "GET", target)
        assert status == native_status == 200
        ours, theirs = json.loads(native_data)["lenses"], json.loads(data)["lenses"]
        assert [e["path"] for e in ours] == [e["path"] for e in theirs]
        assert len(ours) > 100
        for a, b in zip(ours, theirs):
            # The message of a file that does not parse comes from each JSON reader.
            if "error" in a or "error" in b:
                assert ("error" in a) == ("error" in b)
                a, b = {**a, "error": ""}, {**b, "error": ""}
            assert _close(a, b, rel=0.0), (a["path"], a, b)


def test_lens_pack_routes_match(server, project, tmp_path, monkeypatch):
    """Install, list, read, and remove the fixture pack in a temporary user folder through both; serve.py installs and removes through the lensed command line."""
    if not serve.LENSED_CLI.is_file():
        pytest.skip("serve.py installs packs through engine/target/release/lensed, which is not built")
    appdata = tmp_path / "appdata"
    for name in ("APPDATA", "HOME", "XDG_DATA_HOME"):
        monkeypatch.setenv(name, str(appdata))
    monkeypatch.delenv("LENSED_LENS_PATH", raising=False)
    native = Native(project, env=dict(os.environ))
    try:
        zip_bytes = (REPO_ROOT / "tests" / "fixtures" / "packs" / "lensed-test.fixture-1.0.0.zip").read_bytes()
        headers = {"Content-Type": "application/zip", "X-File-Name": "lensed-test.fixture-1.0.0.zip"}
        status, _, data = request(server, "POST", "/api/packs/install", zip_bytes, headers)
        assert status == 200, data
        installed = json.loads(data)
        assert installed["summary"] == "Installed Lensed Test Fixture 1.0.0 (1 lens)"
        user = quote(serve.LENSLIB.shown(serve.LENSLIB.Roots.from_env().user))
        readmes = ("/api/packs/readme?id=lensed-test.fixture", f"/api/packs/readme?id=lensed-test.fixture&root={user}")
        for target in (*readmes,"/api/packs", "/api/lenses?thumbs=v3", "/api/lenses/file?ref=pack:lensed-test.fixture/tessar.50mm.json"):
            (status, data), (native_status, native_data) = both(server, native, "GET", target)
            assert status == native_status == 200, (target, data, native_data)
            assert json.loads(data) == json.loads(native_data), target
            if target.startswith("/api/packs/readme"):
                assert json.loads(data)["text"].startswith("# Lensed Test Fixture"), target
        listed = json.loads(data)
        assert listed["meta"]["pack"]["id"] == "lensed-test.fixture"
        lenses = json.loads(both(server, native, "GET", "/api/lenses")[0][1])["lenses"]
        entry = next(e for e in lenses if e.get("pack"))
        (status, data), (native_status, native_data) = both(server, native, "GET", f"/api/lenses/thumb?hash={entry['hash']}&v=v3")
        assert status == native_status == 200 and data == native_data and data[:4] == b"RIFF"
        status, _, data = native.ask("POST", "/api/packs/remove", {"id": "lensed-test.fixture"})
        assert status == 200, data
        removed = json.loads(data)
        status, _, data = native.ask("POST", "/api/packs/install", zip_bytes, headers)
        assert (status, json.loads(data)) == (200, installed)
        status, _, data = request(server, "POST", "/api/packs/remove", {"id": "lensed-test.fixture"})
        assert (status, json.loads(data)) == (200, removed)
        for target in ("/api/lenses/file?ref=pack:lensed-test.fixture/tessar.50mm.json", "/api/lenses/file?ref=pack:../x.json", "/api/packs/readme?id=lensed-test.fixture", "/api/packs/readme?id=../x"):
            (status, data), (native_status, native_data) = both(server, native, "GET", target)
            assert status == native_status and status in (400, 404), target
            assert json.loads(data) == json.loads(native_data), target
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/packs/install", b"not a zip", headers)
        assert status == native_status == 400
        assert "refused" in json.loads(data)["error"] and "refused" in json.loads(native_data)["error"]
    finally:
        native.close()


def test_pack_remove_refuses_an_id_that_is_not_a_pack_id(server, native):
    """serve.py refuses an id that is not a pack id before it runs the command line, so an id such as --from is never read as an option."""
    for id_ in ("--from", "--to", "--json", "../x", "a/b", "C:/x"):
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/packs/remove", {"id": id_})
        assert status == native_status == 400, (id_, data, native_data)
        assert json.loads(data) == json.loads(native_data), id_


def test_sequence_listing_matches(server, native, tmp_path):
    for name in ("p.0001.exr", "p.0002.exr", "p.0004.exr", "p.5.exr", "p_0003.exr", "q.exr"):
        (tmp_path / name).write_bytes(b"")
    for name, expect in (("p.0002.exr", 200), ("p.%04d.exr", 200), ("p.####.exr", 200), ("p.%d.exr", 200), ("p_0003.exr", 200), ("q.exr", 200), ("r.0001.exr", 404), ("missing/p.0001.exr", 404)):
        target = f"/api/sequence?path={quote(str(tmp_path / name))}"
        (status, data), (native_status, native_data) = both(server, native, "GET", target)
        assert status == native_status == expect, (name, data, native_data)
        if expect == 200:
            ours, theirs = json.loads(native_data), json.loads(data)
            for key in ("pattern", "directory"):
                assert os.path.normcase(ours.pop(key)) == os.path.normcase(theirs.pop(key))
            assert ours == theirs, name
    (status, _), (native_status, _) = both(server, native, "GET", "/api/sequence?path=no%20such%20plate.0001.exr")
    assert status == native_status == 404
    assert native.ask("GET", f"/api/sequence?path={quote(str(tmp_path / 'clip.mov'))}")[0] == "python"


def test_project_and_link_files_match(server, native, project, tmp_path):
    (status, _), (native_status, _) = both(server, native, "GET", "/api/startup")
    assert status == native_status == 404
    scene = {"lensed": 1, "rig": {"name": "start"}, "values": [1, 2.5, None, True], "text": "café"}
    (project / "startup.lensedscene.json").write_text(json.dumps(scene), encoding="utf-8")
    (status, data), (native_status, native_data) = both(server, native, "GET", "/api/startup")
    assert status == native_status == 200 and json.loads(data) == json.loads(native_data) == scene

    link = tmp_path / "Lens1.lensedlink.json"
    link.write_text(json.dumps({"link": {"host": "nuke"}, "scene": scene}), encoding="utf-8")
    target = f"/api/link/read?path={quote(str(link))}"
    (status, data), (native_status, native_data) = both(server, native, "GET", target)
    assert status == native_status == 200 and json.loads(data) == json.loads(native_data)
    written = {}
    for label, ask in (("python", lambda *a: request(server, *a)), ("rust", lambda *a: native.ask(*a))):
        status, _, data = ask("POST", "/api/link/write", {"path": str(link), "scene": scene})
        assert status == 200, data
        out = Path(json.loads(data)["path"])
        assert out.name == "Lens1.lensedreturn.json"
        written[label] = out.read_text(encoding="utf-8")
        out.unlink()
    assert json.loads(written["rust"]) == json.loads(written["python"]) == scene
    for path, expect in ((tmp_path / "other.json", 400), (tmp_path / "gone.lensedlink.json", 404)):
        (status, _), (native_status, _) = both(server, native, "GET", f"/api/link/read?path={quote(str(path))}")
        assert status == native_status == expect
    assert native.ask("GET", target.replace("/read", "/view"))[0] == "python"


def test_uploads_land_in_the_plates_folder(native, project):
    """The upload itself is streamed by the shell's server (Api::upload); the route table has no entry for it."""
    status, _, _ = native.ask("POST", "/api/upload", b"1234", {"X-File-Name": "a.exr"})
    assert status == 404


def test_health_names_the_presets(native):
    status, _, data = native.ask("GET", "/api/health")
    health = json.loads(data)
    assert status == 200 and health["ok"] is True
    assert health["channelPresets"] == sorted(serve.SIDECAR["channels"].PRESETS)
    listed = {space["id"]: space["label"] for space in serve.SIDECAR["color"].input_spaces()[0]}
    for space in health["colorspaces"]:
        assert listed[space["id"]] == space["label"]


@pytest.mark.parametrize("name", ("clip.mov", "plate.hdr", "plate.tif", "stage.usd"))
def test_other_formats_go_to_the_sidecar(native, tmp_path, name):
    path = tmp_path / name
    path.write_bytes(b"x")
    assert native.ask("GET", f"/api/exr/info?path={quote(str(path))}")[0] == "python"
    assert native.ask("POST", "/api/exr/preview", {"path": str(path)})[0] == "python"


def test_sidecar_routes_are_named(native):
    for method, target in (("POST", "/api/usd/emitters"), ("POST", "/api/usd/camera"), ("POST", "/api/usd/inventory"), ("GET", "/api/video/frame?path=x.mov"), ("GET", "/api/link/view?path=x")):
        assert native.ask(method, target, {} if method == "POST" else None)[0] == "python"
    assert native.ask("GET", "/api/nope")[0] == 404


def _pillow_image():
    rng = np.random.default_rng(8)
    return Image.fromarray((rng.random((18, 26, 3)) * 255).astype(np.uint8))


def _chunk(kind, data):
    from PIL import PngImagePlugin

    info = PngImagePlugin.PngInfo()
    info.add(kind, data)
    return {"pnginfo": info}


def test_png_color_chunks_do_not_change_the_samples(server, native, tmp_path):
    """OpenImageIO reads a PNG's samples as stored whatever its gAMA, sRGB, cHRM, and iCCP chunks say, and names the color space after the gAMA chunk; the Rust reader does the same.

    The text, resolution, and ICC entries OpenImageIO adds to the metadata are not in the Rust answer, so the metadata is compared on the keys the Rust answer holds.
    """
    from PIL import ImageCms

    image = _pillow_image()
    profile = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
    cases = {
        "plain": ({}, "srgb_rec709_scene"),
        "gamma22": (_chunk(b"gAMA", (45455).to_bytes(4, "big")), "g22_rec709_scene"),
        "gamma18": (_chunk(b"gAMA", (55556).to_bytes(4, "big")), "g18_rec709_scene"),
        "gamma10": (_chunk(b"gAMA", (100000).to_bytes(4, "big")), "lin_rec709_scene"),
        "srgb": (_chunk(b"sRGB", b"\0"), "srgb_rec709_scene"),
        "chrm": (_chunk(b"cHRM", b"".join(v.to_bytes(4, "big") for v in (31270, 32900, 68000, 32000, 26500, 69000, 15000, 6000))), "srgb_rec709_scene"),
        "text": (_chunk(b"tEXt", b"Comment\0hello"), "srgb_rec709_scene"),
        "icc": ({"icc_profile": profile}, "srgb_rec709_scene"),
    }
    plain = None
    for name, (options, space) in cases.items():
        path = tmp_path / f"{name}.png"
        image.save(path, **options)
        (status, data), (native_status, native_data) = both(server, native, "GET", f"/api/exr/info?path={quote(str(path))}")
        assert status == native_status == 200, name
        ours, theirs = json.loads(native_data), json.loads(data)
        assert ours["metadata"]["oiio:ColorSpace"] == space, name
        for key, value in ours.pop("metadata").items():
            assert _close(theirs["metadata"][key], value, rel=1e-7), (name, key)
        theirs.pop("metadata")
        assert os.path.samefile(ours.pop("path"), theirs.pop("path"))
        assert ours == theirs, name
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/exr/preview", {"path": str(path)})
        (_, theirs), (_, ours) = _png(data), _png(native_data)
        assert np.abs(ours - theirs).max() <= PREVIEW_CODES, name
        plain = theirs if plain is None else plain
        assert np.array_equal(theirs, plain), f"{name}: the sidecar's samples follow the chunk"


def test_png_and_jpeg_features_the_sidecar_reads(native, tmp_path):
    """A palette, a transparent color, 1 bit samples, another gamma, CMYK, and pixels that are not square go to the sidecar."""
    image = _pillow_image()
    image.convert("P", palette=Image.ADAPTIVE).save(tmp_path / "palette.png")
    image.save(tmp_path / "transparent.png", transparency=(1, 2, 3))
    image.convert("1").save(tmp_path / "bit.png")
    image.save(tmp_path / "gamma15.png", **_chunk(b"gAMA", (66667).to_bytes(4, "big")))
    image.convert("CMYK").save(tmp_path / "cmyk.jpg")
    image.save(tmp_path / "wide.jpg", dpi=(300, 150))
    for name in ("palette.png", "transparent.png", "bit.png", "gamma15.png", "cmyk.jpg", "wide.jpg"):
        for python in (True, False):
            assert native.ask("GET", f"/api/exr/info?path={quote(str(tmp_path / name))}", python=python)[0] == "python", name


def test_jpeg_orientation_is_not_applied(server, native, tmp_path):
    """Neither reader turns a JPEG by its EXIF orientation: both report the stored size."""
    image = _pillow_image()
    exif = Image.Exif()
    exif[0x0112] = 6
    path = tmp_path / "turned.jpg"
    image.save(path, quality=92, exif=exif)
    (status, data), (native_status, native_data) = both(server, native, "GET", f"/api/exr/info?path={quote(str(path))}", python=False)
    ours, theirs = json.loads(native_data), json.loads(data)
    assert status == native_status == 200
    assert (ours["width"], ours["height"]) == (theirs["width"], theirs["height"]) == image.size
    assert theirs["metadata"]["Orientation"] == 6 and "Orientation" not in ours["metadata"]


def test_png_pixel_density_gives_the_pixel_aspect(server, native, tmp_path):
    """A pHYs chunk without a unit whose densities differ gives PixelAspectRatio and the camera's pixelAspect in both answers; one in pixels per meter goes to the sidecar."""
    import struct
    import zlib

    def with_density(name, x, y, unit):
        path = tmp_path / name
        _pillow_image().save(path)
        data = path.read_bytes()
        body = b"pHYs" + struct.pack(">IIB", x, y, unit)
        path.write_bytes(data[:33] + struct.pack(">I", 9) + body + struct.pack(">I", zlib.crc32(body)) + data[33:])
        return path

    for x, y in ((2049, 2048), (3, 7), (1000, 2000), (300, 300)):
        path = with_density(f"d{x}_{y}.png", x, y, 0)
        (status, data), (native_status, native_data) = both(server, native, "GET", f"/api/exr/info?path={quote(str(path))}")
        ours, theirs = json.loads(native_data), json.loads(data)
        assert status == native_status == 200
        assert ours["camera"] == theirs["camera"], (x, y)
        assert ours["metadata"].get("PixelAspectRatio") == theirs["metadata"].get("PixelAspectRatio"), (x, y)
        assert (ours["camera"] is None) == (x == y)
    path = with_density("meters.png", 2835, 5670, 1)
    assert native.ask("GET", f"/api/exr/info?path={quote(str(path))}")[0] == "python"


def test_a_frame_that_differs_from_its_neighbors_is_listed_alone_in_both(server, native, tmp_path):
    for name, (width, height) in (("plate_1080.exr", (32, 18)), ("plate_1440.exr", (48, 27)), ("shot.0001.exr", (32, 18)), ("shot.0002.exr", (32, 18))):
        _write(tmp_path / name, np.zeros((height, width, 3), np.float32), "float")
    for name, count in (("plate_1440.exr", 1), ("plate_1080.exr", 1), ("shot.0002.exr", 2)):
        (status, data), (native_status, native_data) = both(server, native, "GET", f"/api/sequence?path={quote(str(tmp_path / name))}")
        assert status == native_status == 200, (name, data, native_data)
        ours, theirs = json.loads(native_data), json.loads(data)
        assert ours["count"] == theirs["count"] == count, (name, ours, theirs)
        assert os.path.normcase(ours.pop("pattern")) == os.path.normcase(theirs.pop("pattern"))
        ours.pop("directory"), theirs.pop("directory")
        assert ours == theirs, name


def _depth_layer(path, depth_plane, alpha=None, depth_name="Z", prefix=""):
    """A W by H EXR of gray color with a depth channel and an optional alpha, written in one part."""
    q = (lambda c: f"{prefix}.{c}" if prefix else c)
    channels = {q(c): np.full((HEIGHT, WIDTH), 0.25, np.float32) for c in "RGB"}
    if alpha is not None:
        channels[q("A")] = np.asarray(alpha, np.float32)
    channels[depth_name] = np.asarray(depth_plane, np.float32)
    return Path(exr.write(path, channels))


def test_depth_samples_match(server, native, tmp_path):
    """POST /api/depth/sample: the depth layers and a plate's depth channel, read by lensed_pack in the shell and by lensed_host.depth in the sidecar."""
    ys, xs = np.mgrid[0:HEIGHT, 0:WIDTH]
    near = _depth_layer(tmp_path / "near.exr", np.where(xs < 12, 0.8, np.inf), alpha=np.where(xs < 14, 1.0, 0.0))
    mid = _depth_layer(tmp_path / "mid.exr", np.full((HEIGHT, WIDTH), 4.0), alpha=np.where(ys < 10, 0.5, 0.0))
    sky = _depth_layer(tmp_path / "far.0007.exr", np.where(xs > 30, 1e10, np.where(xs == 20, np.nan, 2.0 + 0.01 * xs + 0.1 * ys)))
    plate = _depth_layer(tmp_path / "plate.exr", 1.0 + 0.05 * xs, alpha=np.zeros((HEIGHT, WIDTH)), prefix="beauty", depth_name="beauty.Z")
    layers = {"layers": [{"path": str(near)}, {"path": str(mid)}, {"path": str(tmp_path / "far.%04d.exr")}], "depthUnit": "m"}
    points = [(0.0, 0.0), (1.0, 1.0), (0.31, 0.12), (0.5, 0.5), (0.52, 0.9), (0.9, 0.4), (0.6, 0.2), (0.33, 0.6), (0.27, 0.95)]
    bodies = [{"kind": "layers", "depth": layers, "frame": 7, "u": u, "v": v} for u, v in points]
    bodies += [{"kind": "layers", "depth": {**layers, "depthUnit": unit, "depthInverse": inverse}, "frame": 7, "u": 0.6, "v": 0.7} for unit in ("mm", "ft") for inverse in (False, True)]
    bodies += [{"kind": "layers", "depth": {"layers": [{"path": str(near), "depth": 1.5}], "depthUnit": "in"}, "u": 0.1, "v": 0.5}]
    bodies += [{"kind": "layers", "depth": {"layers": layers["layers"][:2]}, "u": 0.9, "v": 0.9}]
    bodies += [{"kind": "plate", "path": str(plate), "layer": layer, "depthUnit": "cm", "u": u, "v": v} for layer in ("beauty", None) for u, v in points[:4]]
    for body in bodies:
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/depth/sample", body)
        assert status == native_status == 200, (body, data, native_data)
        ours, theirs = json.loads(native_data), json.loads(data)
        assert ours == theirs, (body, ours, theirs)
    answered = [json.loads(native.ask("POST", "/api/depth/sample", b)[2]) for b in bodies]
    assert {a["layer"] for a in answered[:len(points)]} == {0, 1, 2}
    assert any(a["depthMm"] is not None and a["depthMm"] > 1e12 for a in answered[:len(points)]), "a sky pixel at 1e10 m"
    assert [a["covered"] for a in answered if a["kind"] == "layers"].count(False) == 1
    for body, expect in (
        ({"kind": "layers", "depth": {"layers": [{"path": str(tmp_path / "none.exr")}]}, "u": 0.5, "v": 0.5}, 404),
        ({"kind": "plate", "path": str(tmp_path / "none.exr"), "u": 0.5, "v": 0.5}, 404),
        ({"kind": "layers", "depth": layers, "frame": 7, "u": 1.5, "v": 0.5}, 400),
        ({"kind": "layers", "depth": {"layers": []}, "u": 0.5, "v": 0.5}, 400),
        ({"kind": "plate", "path": str(files_without_depth(tmp_path)), "u": 0.5, "v": 0.5}, 400),
        ({"kind": "nope", "u": 0.5, "v": 0.5}, 400),
    ):
        (status, data), (native_status, native_data) = both(server, native, "POST", "/api/depth/sample", body)
        assert status == native_status == expect, (body, data, native_data)
    assert native.ask("POST", "/api/depth/sample", {"kind": "position", "path": str(plate), "u": 0.5, "v": 0.5})[0] == "python"


def files_without_depth(folder):
    """A plate with color and no depth channel."""
    return Path(exr.write(folder / "flat.exr", {c: np.ones((HEIGHT, WIDTH), np.float32) for c in "RGB"}))
