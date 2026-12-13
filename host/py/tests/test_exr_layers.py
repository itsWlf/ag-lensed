"""Layered EXRs as the web exports write them: `layer.R` channel names in one part, with string metadata."""

import json
from urllib.parse import quote

import numpy as np
from test_server import request, server  # noqa: F401

from lensed_host import exr

WIDTH, HEIGHT = 12, 8
LAYERS = ["primary", "ghosts", "ghost_3_7", "ghost_0_10"]
RIG_JSON = json.dumps({"lensed": 0, "name": "Double Gauss 50mm", "lens": {"surfaces": []}})


def layered_pixels():
    rng = np.random.default_rng(1)
    return {layer: rng.random((HEIGHT, WIDTH, 3), dtype=np.float32) for layer in LAYERS}


def check_layers(path, pixels):
    found = exr.info(path)
    assert (found["width"], found["height"]) == (WIDTH, HEIGHT)
    assert len(found["parts"]) == 1
    assert set(found["layers"]) == set(LAYERS)
    for layer in LAYERS:
        assert sorted(found["layers"][layer]) == ["B", "G", "R"]
        names = [f"{layer}.{c}" for c in "RGB"]
        read = exr.read_channels(path, names)
        for k, name in enumerate(names):
            np.testing.assert_array_equal(read[name], pixels[layer][..., k])
    assert found["metadata"]["lensed:rigName"] == "Double Gauss 50mm"
    assert json.loads(found["metadata"]["lensed:rig"])["name"] == "Double Gauss 50mm"


def test_write_layers_reads_back_by_name(tmp_path):
    pixels = layered_pixels()
    channels = {f"{layer}.{c}": pixels[layer][..., k] for layer in LAYERS for k, c in enumerate("RGB")}
    target = tmp_path / "layers.exr"
    exr.write(target, channels, {"lensed:rigName": "Double Gauss 50mm", "lensed:rig": RIG_JSON})
    check_layers(target, pixels)


def test_layers_groups_by_last_dot():
    assert exr.layers(["R", "G", "a.R", "a.b.G"]) == {"": ["R", "G"], "a": ["R"], "a.b": ["G"]}


def test_api_write_layers_with_metadata(server, tmp_path):  # noqa: F811
    pixels = layered_pixels()
    names = [f"{layer}.{c}" for layer in LAYERS for c in "RGB"]
    body = np.concatenate([pixels[layer] for layer in LAYERS], axis=-1).astype("<f4").tobytes()
    metadata = quote(json.dumps({"lensed:rigName": "Double Gauss 50mm", "lensed:rig": RIG_JSON}), safe="")
    headers = {
        "X-Width": str(WIDTH),
        "X-Height": str(HEIGHT),
        "X-Channels": ",".join(names),
        "X-Metadata": metadata,
        "Content-Type": "application/octet-stream",
    }
    target = tmp_path / "api_layers.exr"
    status, _, data = request(server, "POST", f"/api/exr/write?path={quote(str(target))}", body=body, headers=headers)
    assert status == 200, data
    check_layers(target, pixels)
    status, _, data = request(server, "GET", f"/api/exr/info?path={quote(str(target))}")
    assert status == 200
    assert set(json.loads(data)["layers"]) == set(LAYERS)


def test_api_write_rejects_bad_metadata(server, tmp_path):  # noqa: F811
    headers = {"X-Width": "1", "X-Height": "1", "X-Channels": "R", "X-Metadata": quote(json.dumps({"a": [1, 2]}))}
    status, _, _ = request(server, "POST", f"/api/exr/write?path={quote(str(tmp_path / 'bad.exr'))}", body=b"\0" * 4, headers=headers)
    assert status == 400


# Framed layer bodies as host/web/export/exr.js layersBody builds them: a sensor size frame with ghost layers at a quarter of its size.
SENSOR_W, SENSOR_H = 64, 48
GHOST_W, GHOST_H = 16, 12


def composite_upsample(src, width, height):
    """Bilinear upsampling as kernels/composite.wgsl fsLinear samples the ghost layer, written per output pixel from the shader."""
    h, w, _ = src.shape
    out = np.zeros((height, width, 3), dtype=np.float64)
    for y in range(height):
        for x in range(width):
            t = np.array([(x + 0.5) / width * w - 0.5, (y + 0.5) / height * h - 0.5])
            base = np.floor(t)
            f = t - base
            i0 = np.clip(base.astype(int), 0, [w - 1, h - 1])
            i1 = np.clip(base.astype(int) + 1, 0, [w - 1, h - 1])
            a, b = src[i0[1], i0[0]], src[i0[1], i1[0]]
            c, d = src[i1[1], i0[0]], src[i1[1], i1[0]]
            out[y, x] = (a * (1 - f[0]) + b * f[0]) * (1 - f[1]) + (c * (1 - f[0]) + d * f[0]) * f[1]
    return out


def framed_body(layers, dtype, metadata=None, png=None):
    """Build a VGLY body from [(name, array or None)] with arrays of shape (h, w, 3)."""
    item = np.dtype("<f2" if dtype == "half" else "<f4")
    entries, data = [], []
    for name, array in layers:
        if array is None:
            entries.append({"name": name, "width": GHOST_W, "height": GHOST_H, "bytes": 0})
            continue
        raw = np.ascontiguousarray(array, dtype=item).tobytes()
        entries.append({"name": name, "width": array.shape[1], "height": array.shape[0], "bytes": len(raw)})
        data.append(raw)
    header = json.dumps({"width": SENSOR_W, "height": SENSOR_H, "dtype": dtype, "layers": entries, "metadata": metadata or {}, "png": png}).encode()
    pad = b"\0" * ((-len(header)) % 4)
    return exr.LAYERS_MAGIC + len(header).to_bytes(4, "little") + header + pad + b"".join(data)


def frame_layers():
    rng = np.random.default_rng(2)
    beauty = rng.random((SENSOR_H, SENSOR_W, 3), dtype=np.float32)
    ghost = np.zeros((GHOST_H, GHOST_W, 3), dtype=np.float32)
    ghost[3:9, 5:12] = rng.random((6, 7, 3), dtype=np.float32)
    edge = rng.random((GHOST_H, GHOST_W, 3), dtype=np.float32)
    return [("", beauty), ("primary", beauty * 0.5), ("ghost_3_7", ghost), ("ghost_0_10", edge), ("ghost_1_2", None)]


def post_frame(server, target, dtype, png=None):  # noqa: F811
    body = framed_body(frame_layers(), dtype, {"lensed:rigName": "Double Gauss 50mm"}, png)
    headers = {"Content-Type": exr.LAYERS_CONTENT_TYPE}
    return request(server, "POST", f"/api/exr/write?path={quote(str(target))}", body=body, headers=headers)


def read_layer(path, layer):
    names = [f"{layer}.{c}" if layer else c for c in "RGB"]
    read = exr.read_channels(path, names)
    return np.stack([read[n] for n in names], axis=-1).astype(np.float64)


def test_upsample_matches_composite():
    for _, array in frame_layers()[2:4]:
        np.testing.assert_allclose(exr.upsample_bilinear(array, SENSOR_W, SENSOR_H), composite_upsample(array, SENSOR_W, SENSOR_H), atol=1e-6)


def test_api_write_framed_half_layers_match_float_reference(server, tmp_path):  # noqa: F811
    status, _, data = post_frame(server, tmp_path / "float.exr", "float")
    assert status == 200, data
    png = tmp_path / "half.png"
    status, _, data = post_frame(server, tmp_path / "half.exr", "half", {"path": str(png), "exposure": -1})
    assert status == 200, data
    assert json.loads(data)["png"] == str(png)
    found = exr.info(tmp_path / "half.exr")
    assert (found["width"], found["height"]) == (SENSOR_W, SENSOR_H)
    assert set(found["layers"]) == {"", "primary", "ghost_3_7", "ghost_0_10", "ghost_1_2"}
    assert found["metadata"]["lensed:rigName"] == "Double Gauss 50mm"
    layers = dict(frame_layers())
    for name in ("ghost_3_7", "ghost_0_10"):
        reference = composite_upsample(layers[name], SENSOR_W, SENSOR_H)
        np.testing.assert_allclose(read_layer(tmp_path / "float.exr", name), reference, atol=1e-6)
        np.testing.assert_allclose(read_layer(tmp_path / "half.exr", name), reference, atol=1e-3)
    assert not read_layer(tmp_path / "half.exr", "ghost_1_2").any()
    np.testing.assert_array_equal(read_layer(tmp_path / "float.exr", ""), layers[""])
    preview = exr.read_channels(png, ["R"])["R"]
    assert preview.shape == (SENSOR_H, SENSOR_W)


def test_api_write_framed_rejects_short_layer(server, tmp_path):  # noqa: F811
    body = framed_body(frame_layers(), "half")[:-2]
    headers = {"Content-Type": exr.LAYERS_CONTENT_TYPE}
    status, _, data = request(server, "POST", f"/api/exr/write?path={quote(str(tmp_path / 'short.exr'))}", body=body, headers=headers)
    assert status == 400, data


def test_api_reveal_missing_folder_is_404(server, tmp_path):  # noqa: F811
    status, _, _ = request(server, "POST", "/api/reveal", {"path": str(tmp_path / "missing" / "frame.exr")})
    assert status == 404
