"""Image inputs as renderers and compositors write them: naming schemes, parts, windows, tiling, compression, color encodings.

Every file holds three bright blobs at known pixel positions, and the tests check the paths the app uses on each: info, channel guess, read, emitters, preview.
"""

import copy
import math

import numpy as np
import OpenImageIO as oiio
import pytest
from conftest import RIG, camera_to_world, to_world

from lensed_host import channels, exr, sources

W, H = 64, 48
BACKGROUND = 0.05
# (row0, col0, size, linear color, camera space point in scene units)
BLOBS = [
    (8, 10, 3, (20.0, 15.0, 10.0), (-20.0, 10.0, -300.0)),
    (30, 40, 4, (8.0, 8.0, 8.0), (40.0, -5.0, -500.0)),
    (36, 6, 2, (5.0, 10.0, 20.0), (-60.0, -30.0, -400.0)),
]
CENTERS = [(c0 + size / 2.0, r0 + size / 2.0) for r0, c0, size, _, _ in BLOBS]
DISTANCES_MM = sorted(float(np.linalg.norm(point)) * RIG["camera"]["sceneUnitToMm"] for *_, point in BLOBS)


def planes():
    """Return (rgba, world positions, normals, depth) over W by H."""
    rgba = np.full((H, W, 4), BACKGROUND, np.float32)
    rgba[..., 3] = 1.0
    world = np.broadcast_to(to_world(np.array([0.0, 0.0, -1000.0])), (H, W, 3)).astype(np.float32).copy()
    normal = np.zeros((H, W, 3), np.float32)
    normal[..., 2] = 1.0
    depth = np.full((H, W, 1), 1000.0, np.float32)
    for r0, c0, size, color, point in BLOBS:
        region = (slice(r0, r0 + size), slice(c0, c0 + size))
        rgba[region + (slice(0, 3),)] = color
        world[region] = to_world(np.array(point))
        depth[region] = -point[2]
    return rgba, world, normal, depth


def spec(names, fmt=oiio.HALF, width=W, height=H, name=None, compression="zip", camera=True):
    result = oiio.ImageSpec(width, height, len(names), fmt)
    result.channelnames = tuple(names)
    result.attribute("compression", compression)
    if name:
        result.attribute("name", name)
    if camera:
        imath = np.linalg.inv(camera_to_world()).T.ravel()
        result.attribute("worldToCamera", oiio.TypeDesc("matrix"), tuple(float(v) for v in imath))
    return result


def write_parts(path, specs, arrays):
    out = oiio.ImageOutput.create(str(path))
    assert out.open(str(path), specs if len(specs) > 1 else specs[0]), out.geterror()
    for index, (part, array) in enumerate(zip(specs, arrays)):
        if index:
            assert out.open(str(path), part, "AppendSubimage"), out.geterror()
        assert out.write_image(np.ascontiguousarray(array, np.float32)), out.geterror()
    out.close()
    return path


def rig_for(mode="luminance", threshold=1.0, width=W, height=H):
    rig = copy.deepcopy(RIG)
    rig["sensor"]["cols"], rig["sensor"]["rows"] = width, height
    rig["sources"]["mode"] = mode
    rig["sources"]["threshold"] = threshold
    rig["sources"]["minPixels"] = 1
    return rig


def assert_blobs(emitters, scale=1.0):
    assert len(emitters) == len(BLOBS)
    for center in CENTERS:
        errors = [math.hypot(e["pixel"][0] - center[0] * scale, e["pixel"][1] - center[1] * scale) for e in emitters]
        assert min(errors) < 1e-6, (center, errors)


def luminance_emitters(path, threshold=1.0):
    described = exr.info(path)
    color = channels.guess(described["channels"])["color"]
    read = exr.read_channels(path, color)
    hint = (described["colorspace"] or {}).get("colorspace", "rec709")
    image = np.stack([read[n] for n in color], axis=-1)
    return sources.emitters_from_luminance(image, rig_for(threshold=threshold, width=described["width"], height=described["height"]), colorspace=hint)


def position_emitters(path, preset="generic"):
    described = exr.info(path)
    guess = channels.guess(described["channels"], preset)
    read = exr.read_channels(path, guess["position"] + guess["color"])
    return sources.emitters_from_positions(
        np.stack([read[n] for n in guess["position"]], axis=-1),
        np.stack([read[n] for n in guess["color"]], axis=-1),
        described["camera"]["cameraToWorld"], rig_for("position"),
    )


def assert_distances(emitters):
    np.testing.assert_allclose(sorted(e["distanceMm"] for e in emitters), DISTANCES_MM, rtol=1e-4)


# Single part files in the naming schemes of common renderers and compositors.
NAMING = {
    "flat_xyz": (["R", "G", "B", "A", "P.x", "P.y", "P.z", "N.x", "N.y", "N.z", "depth.Z"], "pnd"),
    "arnold": (["R", "G", "B", "A", "P.R", "P.G", "P.B", "N.R", "N.G", "N.B", "Z"], "pnd"),
    "vray": (["R", "G", "B", "A", "VRayLighting.R", "VRayLighting.G", "VRayLighting.B",
              "vrayextratex_samplerinfo.r", "vrayextratex_samplerinfo.g", "vrayextratex_samplerinfo.b"], "lp"),
    "vray_sampler_info": (["R", "G", "B", "VRaySamplerInfo.X", "VRaySamplerInfo.Y", "VRaySamplerInfo.Z"], "p"),
    "blender": (["ViewLayer.Combined.R", "ViewLayer.Combined.G", "ViewLayer.Combined.B", "ViewLayer.Combined.A",
                 "ViewLayer.Position.X", "ViewLayer.Position.Y", "ViewLayer.Position.Z"], "p"),
    "beauty_layer": (["beauty.R", "beauty.G", "beauty.B"], ""),
    "rgba_prefixed": (["rgba.R", "rgba.G", "rgba.B", "rgba.A"], ""),
}

EXPECTED_COLOR = {
    "flat_xyz": ["R", "G", "B"],
    "arnold": ["R", "G", "B"],
    "vray": ["R", "G", "B"],
    "vray_sampler_info": ["R", "G", "B"],
    "blender": ["ViewLayer.Combined.R", "ViewLayer.Combined.G", "ViewLayer.Combined.B"],
    "beauty_layer": ["beauty.R", "beauty.G", "beauty.B"],
    "rgba_prefixed": ["rgba.R", "rgba.G", "rgba.B"],
}


def write_named(path, names, extras):
    rgba, world, normal, depth = planes()
    color_count = len(names) - 3 * extras.count("p") - 3 * extras.count("n") - 3 * extras.count("l") - extras.count("d")
    stack = [rgba[..., :color_count]]
    for kind in extras:
        stack.append({"p": world, "n": normal, "d": depth, "l": rgba[..., :3] * 0.5}[kind])
    return write_parts(path, [spec(names, oiio.FLOAT)], [np.concatenate(stack, axis=-1)])


@pytest.mark.parametrize("scheme", sorted(NAMING))
def test_naming_schemes_guess_read_and_extract(tmp_path, scheme):
    names, extras = NAMING[scheme]
    path = write_named(tmp_path / f"{scheme}.exr", names, extras)
    described = exr.info(path)
    # OpenEXR stores channels sorted by name, and OpenImageIO lists R, G, B, A first.
    assert sorted(described["channels"]) == sorted(names)
    assert described["encoding"] == "linear"
    guess = channels.guess(described["channels"])
    assert guess["color"] == EXPECTED_COLOR[scheme]
    assert_blobs(luminance_emitters(path))
    if "p" in extras:
        assert guess["position"] is not None
        assert_distances(position_emitters(path))
    else:
        assert guess["position"] is None


def test_engine_presets_on_their_own_files(tmp_path):
    arnold = write_named(tmp_path / "arnold.exr", *NAMING["arnold"])
    vray = write_named(tmp_path / "vray.exr", *NAMING["vray"])
    assert channels.guess(exr.info(arnold)["channels"], "arnold")["position"] == ["P.R", "P.G", "P.B"]
    assert channels.guess(exr.info(vray)["channels"], "vray")["position"][0] == "vrayextratex_samplerinfo.r"
    assert channels.guess(exr.info(vray)["channels"], "arnold")["position"] is None
    assert_distances(position_emitters(arnold, "arnold"))
    assert_distances(position_emitters(vray, "vray"))


@pytest.mark.parametrize("bare", [False, True])
def test_karma_style_multipart(tmp_path, bare):
    rgba, world, _, _ = planes()
    p_names = ["x", "y", "z"] if bare else ["P.x", "P.y", "P.z"]
    cd_names = ["r", "g", "b"] if bare else ["Cd.r", "Cd.g", "Cd.b"]
    path = write_parts(tmp_path / "karma.exr", [
        spec(["R", "G", "B", "A"], name="rgba"),
        spec(p_names, oiio.FLOAT, name="P"),
        spec(cd_names, name="Cd"),
    ], [rgba, world, rgba[..., :3]])
    described = exr.info(path)
    assert [part["name"] for part in described["parts"]] == ["rgba", "P", "Cd"]
    karma = channels.guess(described["channels"], "karma")
    assert karma["position"] == [f"P/{n}" for n in p_names]
    assert karma["color"] == [f"Cd/{n}" for n in cd_names]
    assert channels.guess(described["channels"])["color"] == ["rgba/R", "rgba/G", "rgba/B"]
    assert_blobs(luminance_emitters(path))
    assert_distances(position_emitters(path, "karma"))
    # Bare names unique in the file resolve without the part.
    if not bare:
        np.testing.assert_array_equal(exr.read_channels(path, ["P.x"])["P.x"], world[..., 0])


@pytest.mark.parametrize("window", ["small", "overscan", "origin"])
def test_data_and_display_windows(tmp_path, window):
    rgba, _, _, _ = planes()
    rgba = rgba.astype(np.float16).astype(np.float32)
    if window == "small":
        dx, dy, dw, dh = 4, 6, 50, 36
        data = rgba[dy:dy + dh, dx:dx + dw]
        full = (0, 0)
    elif window == "overscan":
        pad = 5
        data = np.full((H + 2 * pad, W + 2 * pad, 4), 7.0, np.float32)
        data[pad:pad + H, pad:pad + W] = rgba
        dx, dy, dw, dh = -pad, -pad, W + 2 * pad, H + 2 * pad
        full = (0, 0)
    else:
        data = rgba
        dx, dy, dw, dh = 100, 50, W, H
        full = (100, 50)
    part = spec(["R", "G", "B", "A"], width=dw, height=dh)
    part.x, part.y = dx, dy
    part.full_x, part.full_y, part.full_width, part.full_height = full[0], full[1], W, H
    path = write_parts(tmp_path / f"{window}.exr", [part], [data])
    described = exr.info(path)
    assert (described["width"], described["height"]) == (W, H)
    read = exr.read_channels(path, ["R"])["R"]
    assert read.shape == (H, W)
    if window == "small":
        np.testing.assert_array_equal(read[dy:dy + dh, dx:dx + dw], rgba[dy:dy + dh, dx:dx + dw, 0])
        assert read[0, 0] == 0.0 and read[-1, -1] == 0.0
    else:
        np.testing.assert_array_equal(read, rgba[..., 0])
    assert_blobs(luminance_emitters(path))


@pytest.mark.parametrize("layout", ["tiled", "zip", "piz", "dwaa", "none", "half", "float"])
def test_storage_layouts(tmp_path, layout):
    rgba, _, _, _ = planes()
    fmt = oiio.FLOAT if layout == "float" else oiio.HALF
    compression = layout if layout in ("zip", "piz", "dwaa", "none") else "zip"
    part = spec(["R", "G", "B", "A"], fmt, compression=compression)
    if layout == "tiled":
        part.tile_width, part.tile_height = 16, 16
    path = write_parts(tmp_path / f"{layout}.exr", [part], [rgba])
    if layout == "tiled":
        assert exr.info(path)["parts"][0]["tile"] == [16, 16]
    read = exr.read_channels(path, ["R", "G", "B"])
    tolerance = 0.05 if layout == "dwaa" else 1e-2
    np.testing.assert_allclose(read["G"], rgba[..., 1], rtol=tolerance, atol=tolerance)
    assert_blobs(luminance_emitters(path))


def test_chunked_read_crosses_tiles_and_chunks(tmp_path, monkeypatch):
    rng = np.random.default_rng(3)
    values = rng.random((70, 33, 3), dtype=np.float32)
    for tiled in (False, True):
        part = spec(["R", "G", "B"], oiio.FLOAT, width=33, height=70, camera=False)
        if tiled:
            part.tile_width, part.tile_height = 8, 8
        path = write_parts(tmp_path / f"chunks{int(tiled)}.exr", [part], [values])
        monkeypatch.setattr(exr, "CHUNK_ROWS", 7)
        read = exr.read_channels(path, ["B", "R"])
        np.testing.assert_array_equal(read["R"], values[..., 0])
        np.testing.assert_array_equal(read["B"], values[..., 2])


def test_noncontiguous_channels_are_read_by_runs(tmp_path):
    names, extras = NAMING["flat_xyz"]
    path = write_named(tmp_path / "flat.exr", names, extras)
    rgba, world, _, depth = planes()
    read = exr.read_channels(path, ["depth.Z", "R", "P.y"])
    assert list(read) == ["depth.Z", "R", "P.y"]
    np.testing.assert_array_equal(read["depth.Z"], depth[..., 0])
    np.testing.assert_array_equal(read["P.y"], world[..., 1])


def test_box_average_step_matches_numpy(tmp_path):
    rng = np.random.default_rng(5)
    values = rng.random((H, W, 1), dtype=np.float32)
    part = spec(["Y"], oiio.FLOAT, width=50, height=37, camera=False)
    part.x, part.y = 3, 4
    part.full_x, part.full_y, part.full_width, part.full_height = 0, 0, W, H
    path = write_parts(tmp_path / "box.exr", [part], [values[4:41, 3:53]])
    full = exr.read_channels(path, ["Y"])["Y"].astype(np.float64)
    for step in (2, 3, 5):
        small = exr.read_channels(path, ["Y"], step=step)["Y"]
        assert small.shape == (math.ceil(H / step), math.ceil(W / step))
        for by in range(small.shape[0]):
            for bx in range(small.shape[1]):
                block = full[by * step:(by + 1) * step, bx * step:(bx + 1) * step]
                assert abs(small[by, bx] - block.mean()) < 1e-5


def test_aces_container_hint_and_extraction(tmp_path):
    rgba, _, _, _ = planes()
    ap0 = rgba.copy()
    ap0[..., :3] = rgba[..., :3] @ sources.conversion_matrix("rec709", "aces2065-1").T
    part = spec(["R", "G", "B", "A"], compression="none", camera=False)
    part.attribute("chromaticities", oiio.TypeDesc("float[8]"), (0.7347, 0.2653, 0.0, 1.0, 0.0001, -0.0770, 0.32168, 0.33767))
    part.attribute("acesImageContainerFlag", 1)
    path = write_parts(tmp_path / "aces.exr", [part], [ap0])
    assert exr.info(path)["colorspace"]["colorspace"] == "aces2065-1"
    emitters = luminance_emitters(path)
    assert_blobs(emitters)
    brightest = max(emitters, key=lambda e: e["radiance"][0])
    np.testing.assert_allclose(brightest["radiance"], BLOBS[0][3], rtol=1e-2)
    # The preview converts AP0 to Rec. 709, so the gray background stays gray.
    png = exr.preview_png(path)
    decoded = read_png(tmp_path, png)
    assert abs(int(decoded[0, 0, 0]) - int(decoded[0, 0, 2])) <= 1


def read_png(tmp_path, data):
    target = tmp_path / "preview.png"
    target.write_bytes(data)
    # Straight alpha as stored, since OpenImageIO premultiplies PNG alpha on read by default.
    config = oiio.ImageSpec()
    config.attribute("oiio:UnassociatedAlpha", 1)
    inp = oiio.ImageInput.open(str(target), config)
    pixels = inp.read_image(0, 0, 0, inp.spec().nchannels, oiio.UINT8)
    inp.close()
    return np.asarray(pixels)


def write_ldr(path, fmt, alpha=False):
    rgba, _, _, _ = planes()
    linear = np.minimum(rgba, 1.0)
    encoded = np.where(linear <= 0.0031308, 12.92 * linear, 1.055 * linear ** (1 / 2.4) - 0.055)
    count = 4 if alpha else 3
    if alpha:
        encoded[..., 3] = 1.0
        r0, c0, size = BLOBS[2][:3]
        encoded[r0:r0 + size, c0:c0 + size, 3] = 0.5
    scale = 65535 if fmt == oiio.UINT16 else 255
    out = oiio.ImageOutput.create(str(path))
    out.open(str(path), oiio.ImageSpec(W, H, count, fmt))
    out.write_image(np.round(encoded[..., :count] * scale).astype(np.uint16 if scale == 65535 else np.uint8))
    out.close()
    return path


@pytest.mark.parametrize("name,fmt", [("png8.png", oiio.UINT8), ("png16.png", oiio.UINT16), ("plate.jpg", oiio.UINT8)])
def test_png_and_jpg_are_linearized(tmp_path, name, fmt):
    path = write_ldr(tmp_path / name, fmt)
    described = exr.info(path)
    assert described["encoding"] == "srgb"
    read = exr.read_channels(path, ["R", "G", "B"])
    tolerance = 0.01 if name.endswith("jpg") else (2e-5 if fmt == oiio.UINT16 else 2e-3)
    assert abs(read["G"][0, 0] - BACKGROUND) < tolerance
    assert_blobs(luminance_emitters(path, threshold=0.5))


def test_png_alpha_is_applied_after_linearizing(tmp_path):
    path = write_ldr(tmp_path / "alpha.png", oiio.UINT8, alpha=True)
    r0, c0 = BLOBS[2][:2]
    read = exr.read_channels(path, ["R", "A"])
    assert abs(read["R"][r0, c0] - 128 / 255) < 1e-6
    assert abs(read["A"][r0, c0] - 128 / 255) < 1e-6
    assert abs(read["R"][0, 0] - BACKGROUND) < 2e-3


def test_gif_is_read_with_its_alpha(tmp_path):
    from PIL import Image
    # A palette image: entry 0 is the background, entry 1 the blobs.
    indices = np.zeros((H, W), np.uint8)
    for r0, c0, size, _, _ in BLOBS:
        indices[r0:r0 + size, c0:c0 + size] = 1
    image = Image.fromarray(indices, mode="P")
    image.putpalette([60, 60, 60, 255, 255, 255] + [0, 0, 0] * 254)
    path = tmp_path / "plate.gif"
    image.save(path)
    described = exr.info(path)
    assert described["encoding"] == "srgb"
    read = exr.read_channels(path, ["R", "G", "B"])
    expected = (60 / 255 + 0.055) / 1.055
    assert abs(read["G"][0, 0] - expected ** 2.4) < 1e-6
    assert read["G"][BLOBS[0][0], BLOBS[0][1]] == 1.0
    assert exr.preview_png(path, max_size=32).startswith(b"\x89PNG")
    assert_blobs(luminance_emitters(path, threshold=0.5))


def test_radiance_hdr_is_linear(tmp_path):
    rgba, _, _, _ = planes()
    path = tmp_path / "plate.hdr"
    out = oiio.ImageOutput.create(str(path))
    out.open(str(path), oiio.ImageSpec(W, H, 3, oiio.FLOAT))
    out.write_image(np.ascontiguousarray(rgba[..., :3]))
    out.close()
    assert exr.info(path)["encoding"] == "linear"
    assert abs(exr.read_channels(path, ["R"])["R"][0, 0] - BACKGROUND) < 1e-3
    assert_blobs(luminance_emitters(path))


def test_gray_exr_uses_luminance_for_color(tmp_path):
    rgba, _, _, _ = planes()
    path = write_parts(tmp_path / "gray.exr", [spec(["Y"], camera=False)], [rgba[..., 1:2]])
    assert channels.guess(exr.info(path)["channels"])["color"] == ["Y", "Y", "Y"]
    assert_blobs(luminance_emitters(path))


def test_preview_downsamples_before_tone_mapping(tmp_path):
    big_w, big_h = 400, 300
    values = np.full((big_h, big_w, 4), BACKGROUND, np.float32)
    values[..., 3] = 1.0
    # A single bright pixel at an odd position, which plain decimation by 2 would skip.
    values[101, 201, :3] = 40.0
    path = write_parts(tmp_path / "big.exr", [spec(["R", "G", "B", "A"], width=big_w, height=big_h, camera=False)], [values])
    decoded = read_png(tmp_path, exr.preview_png(path, max_size=200))
    assert decoded.shape == (150, 200, 3)
    assert decoded[50, 100, 0] == 255
    assert decoded[0, 0, 0] == round(exr._srgb_encode(BACKGROUND) * 255)


def test_preview_four_channels_unpremultiplies(tmp_path):
    values = np.zeros((4, 4, 4), np.float32)
    values[..., :3] = 0.25
    values[..., 3] = 0.5
    path = write_parts(tmp_path / "premult.exr", [spec(["R", "G", "B", "A"], width=4, height=4, camera=False)], [values])
    decoded = read_png(tmp_path, exr.preview_png(path, ["R", "G", "B", "A"]))
    assert decoded[0, 0, 0] == round(exr._srgb_encode(0.5) * 255)
    assert decoded[0, 0, 3] == 128


def test_write_round_trip_multipart(tmp_path):
    rgba, world, _, _ = planes()
    target = tmp_path / "written.exr"
    exr.write(target, {"rgba/R": rgba[..., 0], "rgba/G": rgba[..., 1], "rgba/B": rgba[..., 2],
                       "P/P.x": world[..., 0], "P/P.y": world[..., 1], "P/P.z": world[..., 2]},
              {"worldToCamera": np.linalg.inv(camera_to_world()).T.ravel()})
    assert [p["name"] for p in exr.info(target)["parts"]] == ["rgba", "P"]
    assert_blobs(luminance_emitters(target))
    assert_distances(position_emitters(target))


def test_part_name_falls_back_to_index():
    unnamed = oiio.ImageSpec(4, 4, 3, oiio.HALF)
    assert exr._part_name(unnamed, 2) == "part2"
    unnamed.attribute("oiio:subimagename", "beauty")
    assert exr._part_name(unnamed, 2) == "beauty"
