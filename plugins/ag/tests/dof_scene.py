# The depth of field scene of plugins/ag/test.ps1 and the tools that compare the effect's frames with lensed render's.
#   uv run --no-project --with numpy --with OpenEXR --with pillow python -I dof_scene.py scene <lens file> <out dir> <width> <height>
#   uv run ... dof_scene.py split <plate.exr> <out dir>
#   uv run ... dof_scene.py compare <effect.raw> <lensed exr> [layer] [--json <out.json>] [--crop x0,y0,x1,y1]
#   uv run ... dof_scene.py rigs <lens file> <out dir>
#   uv run ... dof_scene.py count-below <z.raw> <factor> <mm>
#   uv run ... dof_scene.py png <in.raw or in.exr> <out.png> [layer]
#   uv run ... dof_scene.py point <lens file> <out dir> <width> <height> <point mm> <background mm>
#   uv run ... dof_scene.py matte <lens file> <out dir> <width> <height>
#   uv run ... dof_scene.py blur <frame.raw or exr> [layer]
#   uv run ... dof_scene.py alpha-check <rgba.raw> <background>
#   uv run ... dof_scene.py rig-patch <rig.json> <out.json> <merge patch.json>
#   uv run ... dof_scene.py build-override <rig.json> <build> <out.json>   the rig overrides the panel writes for a Build preset (its surface list)
#   uv run ... dof_scene.py holed <rgba.raw> <out.raw> <size>
#   uv run ... dof_scene.py alpha-variants <scene dir>
#   uv run ... dof_scene.py alpha-uniform <out.raw> <opaque out.raw> <a>
#   uv run ... dof_scene.py alpha-scale <out.raw> <out of the scaled Source.raw> <k>
#   uv run ... dof_scene.py alpha-bound <out.raw>
#   uv run ... dof_scene.py alpha-min <rgba.raw> <x0>
#   uv run ... dof_scene.py alpha-reference <ours rgba.raw> <reference.raw> <white.raw> <background>
# point writes a dark plate with one bright pixel at another depth (plate.exr, rgba.raw, z_mm.raw, rig.json); blur measures the diameter of its bokeh.
# matte writes a white disc 1 m away over nothing (rgba.raw, z_mm.raw); alpha-check measures an RGBA output of it.
# scene writes plate.exr (R, G, B, A, and Z in mm along the axis), the test host's raw files of it, and rig.json, the lens with the depth of field on at preview.
# split writes the raw files of an existing plate EXR with a Z channel in mm.
# The raw files are the test host's: width and height as two uint32, then float32 pixels, rows top first: rgba.raw (4 floats), and one float of depth per pixel in
# z_mm.raw (mm), z_m.raw (m), z_inv_m.raw (1 / m), z_norm.raw (0 at 0.5 m to 1 at 50 m), z_3d.raw (Autograph 3D units of 1 m), z_radial_3d.raw (the distance from the
# camera center in 3D units, for a field of view of 2 atan(18 / 50), the Double Gauss's 50 mm across 36 mm), z_half_mm.raw and rgba_half.raw (half the size, as a host hands them over at render scale 0.5), and z_pad_mm.raw (mm, with a
# border of 64 pixels at 1e10 on each side, the depth of a larger image that a by position read crops back to the plate), z_norm1.raw (normalized with 1 at 0.5 m and 0 at 50 m),
# z_half_up_mm.raw (z_half_mm.raw repeated two by two to the full size, the nearest stretch of it), and z_half_pad_mm.raw (z_half_mm.raw with a border of 32 pixels at 1e10).
# rigs writes rigA.json, the lens with lens.edgeFinish "inked", and rigB.json, the lens as it is, for the checks of a field one rig sets and the other leaves out.
# count-below prints how many depths of a raw file, times factor, are below mm, and of how many.
# compare --crop compares the rows y0 to y1 and columns x0 to x1 (top first, end excluded) alone.
import json
import math
import struct
import sys
from pathlib import Path

import numpy as np
import OpenEXR

FOCUS_MM = 3000.0


def write_raw(path, a):
    a = np.ascontiguousarray(a, dtype=np.float32)
    h, w = a.shape[:2]
    with open(path, "wb") as f:
        f.write(struct.pack("<II", w, h))
        f.write(a.tobytes())


def read_raw(path, channels):
    with open(path, "rb") as f:
        w, h = struct.unpack("<II", f.read(8))
        a = np.frombuffer(f.read(), dtype=np.float32)
    return a.reshape(h, w, channels) if channels > 1 else a.reshape(h, w)


def read_exr(path):
    with OpenEXR.File(str(path), separate_channels=True) as f:
        out = {}
        for part in f.parts:
            for name, ch in part.channels.items():
                out[name] = np.asarray(ch.pixels, dtype=np.float32)
        return out


def make_plate(w, h, seed=11):
    """A wall of small lights 25 m away, a floor from 1.3 m to 25 m, a card at the 3 m focus with four lights, and a post 0.9 m away with lights."""
    rng = np.random.default_rng(seed)
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float32)
    u, v = (xs + 0.5) / w, (ys + 0.5) / h
    px = w / 1920.0
    rgb = np.stack([0.04 + 0.05 * v, 0.05 + 0.05 * v, 0.09 + 0.04 * v], -1).astype(np.float32)
    z = np.full((h, w), 25000.0, np.float32)

    def disc(cx, cy, r, val, col, depth):
        d = np.hypot(xs + 0.5 - cx, ys + 0.5 - cy)
        m = np.clip(r + 0.5 - d, 0.0, 1.0)
        rgb[:] = rgb * (1 - m[..., None]) + (val * np.asarray(col, np.float32)) * m[..., None]
        z[m > 0.5] = depth

    for _ in range(90):
        disc(rng.uniform(0.02, 0.98) * w, rng.uniform(0.05, 0.45) * h, rng.uniform(1.5, 3.5) * px, rng.uniform(20, 120), [(1, 0.8, 0.5), (0.6, 0.8, 1), (1, 1, 1)][rng.integers(3)], 25000.0)
    floor = v > 0.5
    t = (v - 0.5) / 0.5
    zf = 1.0 / (1.0 / 25000.0 + t * (1.0 / 1300.0 - 1.0 / 25000.0))
    checker = ((np.floor(u * 16 / (0.2 + t)) + np.floor(1000.0 / np.maximum(zf, 1) * 8)) % 2).astype(np.float32)
    rgb[floor] = (np.stack([0.18, 0.16, 0.13]) * (0.4 + 0.6 * checker[..., None]))[floor]
    z[floor] = zf[floor]
    card = (np.abs(u - 0.42) < 0.12) & (np.abs(v - 0.5) < 0.16)
    rgb[card] = np.stack([0.7, 0.7, 0.68])[None, :] * (0.5 + 0.5 * ((np.floor(u * 40) + np.floor(v * 40)) % 2))[card][:, None]
    z[card] = FOCUS_MM
    for k in range(4):
        disc((0.33 + 0.06 * k) * w, 0.42 * h, 3 * px, 60.0, (1, 0.9, 0.7), FOCUS_MM)
    post = (np.abs(u - 0.82) < 0.04) & (v > 0.1)
    rgb[post] = np.array([0.03, 0.03, 0.03], np.float32)
    z[post] = 900.0
    for k in range(6):
        disc(0.82 * w, (0.2 + 0.12 * k) * h, 4 * px, 150.0, (1, 0.6, 0.3), 900.0)
    rgba = np.concatenate([rgb, np.ones((h, w, 1), np.float32)], -1)
    return rgba, z


def write_inputs(rgba, z, out):
    h, w = z.shape
    write_raw(out / "rgba.raw", rgba)
    write_raw(out / "z_mm.raw", z)
    write_raw(out / "z_m.raw", z / 1000.0)
    write_raw(out / "z_inv_m.raw", 1000.0 / z)
    near, far = 500.0, 50000.0
    write_raw(out / "z_norm.raw", np.clip((z - near) / (far - near), 0, 1))
    write_raw(out / "z_norm1.raw", 1.0 - np.clip((z - near) / (far - near), 0, 1))
    write_raw(out / "z_3d.raw", z / 1000.0)
    # The radial distance of each pixel's depth, for a camera whose field spans 36 mm at 50 mm across the image's width.
    f = 0.5 * w / (18.0 / 50.0)
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float64)
    r = np.sqrt(1.0 + ((xs + 0.5 - w / 2) ** 2 + (ys + 0.5 - h / 2) ** 2) / f ** 2)
    write_raw(out / "z_radial_3d.raw", (z / 1000.0 * r).astype(np.float32))
    write_raw(out / "z_half_mm.raw", z[::2, ::2])
    write_raw(out / "rgba_half.raw", rgba[::2, ::2])
    write_raw(out / "z_half_up_mm.raw", np.repeat(np.repeat(z[::2, ::2], 2, 0), 2, 1)[:h, :w])
    write_raw(out / "z_half_pad_mm.raw", np.pad(z[::2, ::2], 32, constant_values=1e10))
    write_raw(out / "z_pad_mm.raw", np.pad(z, 64, constant_values=1e10))
    # The radial distance of z_half_mm.raw for the same field across its own width, for a Depth input of half the size stretched over Source.
    zh = z[::2, ::2].astype(np.float64)
    hh, hw = zh.shape
    fh = 0.5 * hw / (18.0 / 50.0)
    yh, xh = np.mgrid[0:hh, 0:hw].astype(np.float64)
    write_raw(out / "z_radial_half_mm.raw", (zh * np.sqrt(1.0 + ((xh + 0.5 - hw / 2) ** 2 + (yh + 0.5 - hh / 2) ** 2) / fh ** 2)).astype(np.float32))


def scene(lens, out, w, h):
    out.mkdir(parents=True, exist_ok=True)
    rgba, z = make_plate(w, h)
    hdr = {"compression": OpenEXR.ZIP_COMPRESSION, "type": OpenEXR.scanlineimage}
    # OpenEXR takes each channel as a contiguous array; a strided view of rgba writes the wrong pixels.
    channels = {c: np.ascontiguousarray(rgba[..., k]) for k, c in enumerate("RGBA")}
    channels["Z"] = np.ascontiguousarray(z)
    with OpenEXR.File(hdr, channels) as o:
        o.write(str(out / "plate.exr"))
    write_inputs(rgba, z, out)
    rig = json.loads(Path(lens).read_text(encoding="utf-8"))
    rig.setdefault("sensor", {}).update({"width": 36, "height": 36 * h / w, "cols": w, "rows": h, "z": "auto", "focusDistanceMm": FOCUS_MM})
    rig["depthOfField"] = {"enabled": True, "useDepth": True, "quality": "preview", "fill": True, "compensateVignetting": True}
    rig.setdefault("render", {}).update({"plateEffectsOutput": 1, "ghosts": False})
    (out / "rig.json").write_text(json.dumps(rig, indent=1), encoding="utf-8")
    print(f"scene {w}x{h} in {out}")


def split(plate, out):
    out.mkdir(parents=True, exist_ok=True)
    ch = read_exr(plate)
    if "RGBA" in ch:
        rgba = ch["RGBA"]
    else:
        rgba = np.stack([ch["R"], ch["G"], ch["B"], ch.get("A", np.ones_like(ch["R"]))], -1)
    write_inputs(rgba, ch["Z"], out)
    print(f"split {plate}: {rgba.shape[1]}x{rgba.shape[0]}, Z {float(ch['Z'].min()):.4g} to {float(ch['Z'].max()):.4g} mm")


def layer_rgb(path, layer):
    p = Path(path)
    if p.suffix == ".raw":
        return read_raw(p, 3)
    ch = read_exr(p)
    pre = layer + "." if layer else ""
    return np.stack([ch[pre + c] for c in "RGB"], -1)


def rigs(lens, out):
    out.mkdir(parents=True, exist_ok=True)
    rig = json.loads(Path(lens).read_text(encoding="utf-8"))
    rig.get("lens", {}).pop("edgeFinish", None)
    (out / "rigB.json").write_text(json.dumps(rig, indent=1), encoding="utf-8")
    rig["lens"]["edgeFinish"] = "inked"
    (out / "rigA.json").write_text(json.dumps(rig, indent=1), encoding="utf-8")
    print(f"rigs in {out}")


def point(lens, out, w, h, z_point, z_back):
    """A dark plate at z_back mm with one bright pixel at its center at z_point mm, for the size of the bokeh of a point; and the rig of scene() for it."""
    out.mkdir(parents=True, exist_ok=True)
    rgba = np.zeros((h, w, 4), np.float32)
    rgba[..., 3] = 1.0
    z = np.full((h, w), z_back, np.float32)
    rgba[h // 2, w // 2, :3] = 400.0
    z[h // 2, w // 2] = z_point
    hdr = {"compression": OpenEXR.ZIP_COMPRESSION, "type": OpenEXR.scanlineimage}
    channels = {c: np.ascontiguousarray(rgba[..., k]) for k, c in enumerate("RGBA")}
    channels["Z"] = np.ascontiguousarray(z)
    with OpenEXR.File(hdr, channels) as o:
        o.write(str(out / "plate.exr"))
    write_raw(out / "rgba.raw", rgba)
    write_raw(out / "z_mm.raw", z)
    rig = json.loads(Path(lens).read_text(encoding="utf-8"))
    rig.setdefault("sensor", {}).update({"width": 36, "height": 36 * h / w, "cols": w, "rows": h, "z": "auto", "focusDistanceMm": z_back})
    rig["depthOfField"] = {"enabled": True, "useDepth": True, "quality": "preview"}
    rig.setdefault("render", {}).update({"plateEffectsOutput": 1, "ghosts": False})
    (out / "rig.json").write_text(json.dumps(rig, indent=1), encoding="utf-8")
    print(f"point {w}x{h} at {z_point} mm over {z_back} mm in {out}")


def matte(lens, out, w, h):
    """The alpha through the lens scenes.
    rgba.raw and z_mm.raw: a white disc of radius h/4 at the frame's center 1 m away over nothing (premultiplied RGBA 0).
    disc_rgba.raw, flat_mm.raw: a white and an orange disc (premultiplied, soft edged), one near a corner, over nothing, every pixel 1 m away;
    disc_over.raw: the same composited over a flat grey of 0.5, opaque; ones.raw: opaque white; rig_plain.json: the lens without vignetting compensation or fill, focused at 3 m."""
    out.mkdir(parents=True, exist_ok=True)
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float32)
    d = np.hypot(xs + 0.5 - w / 2, ys + 0.5 - h / 2)
    a = np.clip(h / 4 + 0.5 - d, 0.0, 1.0).astype(np.float32)
    rgba = np.stack([a, a, a, a], -1).astype(np.float32)
    z = np.where(a > 0, 1000.0, FOCUS_MM).astype(np.float32)
    write_raw(out / "rgba.raw", rgba)
    write_raw(out / "z_mm.raw", z)
    a1 = np.clip((h / 5 - np.hypot(xs + 0.5 - 0.4 * w, ys + 0.5 - 0.5 * h)) / 3.0 + 0.5, 0.0, 1.0)
    a2 = np.clip((h / 8 - np.hypot(xs + 0.5 - 0.85 * w, ys + 0.5 - 0.2 * h)) / 3.0 + 0.5, 0.0, 1.0)
    alpha = np.maximum(a1, a2)
    col = np.where((a2 > a1)[..., None], np.array([1.0, 0.5, 0.15]), np.array([1.0, 1.0, 1.0]))
    disc = np.concatenate([col * alpha[..., None], alpha[..., None]], -1).astype(np.float32)
    write_raw(out / "disc_rgba.raw", disc)
    over = disc.copy()
    over[..., :3] = disc[..., :3] + (1.0 - alpha[..., None]) * 0.5
    over[..., 3] = 1.0
    write_raw(out / "disc_over.raw", over)
    write_raw(out / "ones.raw", np.ones((h, w, 4), np.float32))
    write_raw(out / "flat_mm.raw", np.full((h, w), 1000.0, np.float32))
    rig = json.loads(Path(lens).read_text(encoding="utf-8"))
    rig.setdefault("sensor", {}).update({"width": 36, "height": 36 * h / w, "cols": w, "rows": h, "z": "auto", "focusDistanceMm": FOCUS_MM})
    rig["depthOfField"] = {"enabled": True, "useDepth": True, "quality": "preview"}
    rig.setdefault("render", {}).update({"plateEffectsOutput": 1, "ghosts": False})
    (out / "rig_plain.json").write_text(json.dumps(rig, indent=1), encoding="utf-8")
    print(f"matte {w}x{h} in {out}")


def holed(src, dst, size):
    """An RGBA raw file with the top left square of size pixels made empty (RGBA 0)."""
    x = read_raw(src, 4).copy()
    x[:size, :size] = 0.0
    write_raw(dst, x)
    print(f"holed {dst}")


def alpha_min(path, x0):
    """The lowest output alpha, and the share of pixels below 0.999, over the whole frame and over the columns from x0 on (away from a hole at the left)."""
    a = read_raw(path, 4)[..., 3].astype(np.float64)
    r = a[:, x0:]
    print(json.dumps({"min": float(a.min()), "below": float(np.mean(a < 0.999)), "minRight": float(r.min()), "belowRight": float(np.mean(r < 0.999))}))


def alpha_reference(ours, ref, ones, background):
    """Alpha through the lens against the lens render of the picture already composited over a flat background (every pixel at one depth, so the depth of field is linear in the plate):
    C + (1 - A) B must equal R + B (1 - L) (1 - A), where C, A are the effect's colour and alpha, R the lens render of the composited picture, and L the lens render of opaque white: the lens's own losses,
    which the background seen through the layer does not take. The matte is one channel and the lens images each colour channel a little differently (its colour aberration),
    so the identity holds for the mean of the channels; prints the largest difference of that mean over the frame, and the largest of any one channel."""
    o = read_raw(ours, 4).astype(np.float64)
    r = layer_rgb(ref, "").astype(np.float64)
    l = layer_rgb(ones, "").astype(np.float64)
    c, a = o[..., :3], o[..., 3:4]
    lhs = c + (1.0 - a) * background
    rhs = r + background * (1.0 - l) * (1.0 - a)
    dm = np.abs(lhs.mean(-1) - rhs.mean(-1))
    print(json.dumps({"maxDiff": float(dm.max()), "meanDiff": float(dm.mean()), "maxChannelDiff": float(np.abs(lhs - rhs).max()), "lensLossMax": float((1.0 - l).max()),
                      "partial": int(np.count_nonzero((a > 0.02) & (a < 0.98)))}))


def alpha_variants(d):
    """The alpha through the lens inputs made from the scene's rgba.raw in d: uniform alpha 0.02 and 0.5 (rgba_a002.raw, rgba_a05.raw); a varying alpha with an empty
    24 by 24 square (rgba_var.raw) and the same times 0.5 (rgba_var_half.raw); the scene's colour clamped to at most 1 under that alpha (rgba_bound.raw);
    one pixel at alpha 0.999 (rgba_near1.raw); and a 4 by 4 empty square (rgba_hole4.raw)."""
    d = Path(d)
    x = read_raw(d / "rgba.raw", 4).astype(np.float64)
    h, w = x.shape[:2]
    for name, a in (("rgba_a002.raw", 0.02), ("rgba_a05.raw", 0.5)):
        write_raw(d / name, x * a)
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float64)
    var = 0.2 + 0.8 * (0.5 + 0.5 * np.sin(xs / 37.0) * np.cos(ys / 23.0))
    var[200:224, 600:624] = 0.0
    v = x * var[..., None]
    write_raw(d / "rgba_var.raw", v)
    write_raw(d / "rgba_var_half.raw", v * 0.5)
    b = np.concatenate([np.minimum(x[..., :3], 1.0) * var[..., None], var[..., None]], -1)
    write_raw(d / "rgba_bound.raw", b)
    n = x.copy()
    n[10, 10] *= 0.999
    write_raw(d / "rgba_near1.raw", n)
    o = x.copy()
    o[300:304, 300:304] = 0.0
    write_raw(d / "rgba_hole4.raw", o)
    print(f"alpha variants in {d}")


def alpha_uniform(out, opaque, a):
    """A Source at uniform alpha a against the opaque Source: the output alpha over a, and the unpremultiplied colour's luminance over the opaque output's (where that is above 0.01)."""
    o = read_raw(out, 4).astype(np.float64)
    r = read_raw(opaque, 4).astype(np.float64)
    ratio = o[..., 3] / a
    lum = lambda c: c @ np.array([0.2126, 0.7152, 0.0722])
    lo = lum(r[..., :3])
    m = lo > 0.01
    u = lum(o[..., :3]) / np.maximum(o[..., 3], 1e-12)
    rel = np.abs(u[m] / lo[m] - 1.0)
    print(json.dumps({"alphaMin": float(ratio.min()), "alphaMax": float(ratio.max()), "colourMaxRel": float(rel.max()), "colourMeanRel": float(rel.mean())}))


def alpha_scale(first, second, k):
    """Two outputs whose Sources differ by a factor k in alpha and premultiplied colour: the largest difference of the second's alpha from k times the first's, and of its colour, over the first's largest colour."""
    p = read_raw(first, 4).astype(np.float64)
    q = read_raw(second, 4).astype(np.float64)
    print(json.dumps({"alphaMaxDiff": float(np.abs(q[..., 3] - k * p[..., 3]).max()), "colourMaxRel": float(np.abs(q[..., :3] - k * p[..., :3]).max() / max(float(np.abs(p[..., :3]).max()), 1e-12))}))


def alpha_bound(out):
    """The most any colour channel of an output exceeds its alpha (a Source whose unpremultiplied colour is at most 1 must give none)."""
    o = read_raw(out, 4).astype(np.float64)
    print(json.dumps({"maxExcess": float((o[..., :3] - o[..., 3:4]).max()), "alphaMin": float(o[..., 3].min())}))


def blur(path, layer):
    """The diameter in pixels of the bokeh of a point: of the area above half the median of the pixels above a tenth of the peak, and from the second moment of the light about its centroid, as for a uniform disc."""
    x = layer_rgb(path, layer).astype(np.float64).sum(-1)
    peak = float(x.max())
    level = 0.5 * float(np.median(x[x > 0.1 * peak]))
    area = float(np.count_nonzero(x > level))
    ys, xs = np.mgrid[0:x.shape[0], 0:x.shape[1]].astype(np.float64)
    m = x * (x > 0.01 * peak)
    s = m.sum()
    cx, cy = float((m * xs).sum() / s), float((m * ys).sum() / s)
    r2 = float((m * ((xs - cx) ** 2 + (ys - cy) ** 2)).sum() / s)
    r = {"areaDiameter": 2.0 * math.sqrt(area / math.pi), "momentDiameter": 2.0 * math.sqrt(2.0 * r2), "peak": peak, "centroid": [cx, cy]}
    print(json.dumps(r))


def alpha_check(path, background):
    """The output of the matte with Alpha through the lens: how far each colour channel is from the alpha (a white premultiplied layer has colour equal to alpha), its composite over a flat background's range, and how many pixels the alpha has partly covered."""
    x = read_raw(path, 4).astype(np.float64)
    c, a = x[..., :3], x[..., 3]
    over = c + (1.0 - a[..., None]) * background
    r = {"maxColourMinusAlpha": float(np.abs(c - a[..., None]).max()), "overMin": float(over.min()), "overMax": float(over.max()),
         "partial": int(np.count_nonzero((a > 0.02) & (a < 0.98))), "alphaMax": float(a.max()), "alphaMin": float(a.min())}
    print(json.dumps(r))


def build_override(rig, build, out):
    """The rig overrides the Lensed panel writes for a Build preset on a rig (plugins/ag/panel/lensed_ag_rig.py condition_overrides): the rig's whole surface list
    with the build's figure errors, and its rim finish, written to `out` on one line."""
    here = Path(__file__).resolve().parent
    sys.path.insert(0, str(here.parent / "panel"))
    sys.path.insert(0, str(here.parents[1] / "nuke"))
    import lensed_ag_rig
    import lensed_condition
    doc = json.loads(Path(rig).read_text(encoding="utf-8"))
    ov, _ = lensed_ag_rig.condition_overrides(lensed_condition, doc, {}, build=build)
    Path(out).write_text(json.dumps(ov, separators=(",", ":")), encoding="ascii")
    print(f"overrides {out}: {len(ov['lens']['surfaces'])} surfaces")


def rig_patch(rig, out, patch):
    """The rig file with the JSON merge patch of a file applied, for lensed render of the rig the effect renders with.
    The sensor's height then follows its width over the frame's columns and rows, as the effect's frame sets it on a spherical lens (lensed_scene_set_sensor_size)."""
    def merge(a, b):
        for k, v in b.items():
            if isinstance(v, dict) and isinstance(a.get(k), dict):
                merge(a[k], v)
            else:
                a[k] = v
        return a
    r = merge(json.loads(Path(rig).read_text(encoding="utf-8")), json.loads(Path(patch).read_text(encoding="utf-8")))
    s = r.get("sensor", {})
    if "cols" in s and "rows" in s and "width" in s:
        s["height"] = s["width"] * s["rows"] / s["cols"]
    Path(out).write_text(json.dumps(r, indent=1), encoding="utf-8")
    print(f"rig {out}")


def count_below(path, factor, mm):
    z = read_raw(path, 1).astype(np.float64) * factor
    print(f"{int(np.count_nonzero(z < mm))} {z.size} {float(z.min()):.9g}")


def compare(a_path, b_path, layer, json_out, crop=None):
    a = layer_rgb(a_path, "").astype(np.float64)
    b = layer_rgb(b_path, layer).astype(np.float64)
    if crop:
        x0, y0, x1, y1 = crop
        a, b = a[y0:y1, x0:x1], b[y0:y1, x0:x1]
    if a.shape != b.shape:
        print(f"FAIL shapes differ: {a.shape} and {b.shape}")
        return 1
    d = np.abs(a - b)
    mean = float(np.mean(np.abs(b)))
    r = {
        "effectSum": float(a.sum()), "lensedSum": float(b.sum()), "sumRelDiff": float(abs(a.sum() - b.sum()) / max(abs(b.sum()), 1e-30)),
        "meanAbsDiff": float(d.mean()), "meanAbsDiffRel": float(d.mean() / max(mean, 1e-30)), "maxAbsDiff": float(d.max()),
        "p999AbsDiff": float(np.quantile(d, 0.999)), "rmsDiff": float(np.sqrt((d ** 2).mean())), "lensedMean": mean,
        "pixelsOver1pct": float(np.mean(d > 0.01 * np.maximum(np.abs(b), mean))),
    }
    print(json.dumps(r, indent=1))
    if json_out:
        Path(json_out).write_text(json.dumps(r, indent=1), encoding="utf-8")
    return 0


def png(src, out, layer):
    from PIL import Image
    x = layer_rgb(src, layer)
    x = np.clip(np.nan_to_num(x), 0, None)
    x = x / (1 + x)
    x = np.where(x <= 0.0031308, 12.92 * x, 1.055 * np.power(x, 1 / 2.4) - 0.055)
    Image.fromarray((np.clip(x, 0, 1) * 255 + 0.5).astype(np.uint8)).save(out)


def main():
    a = sys.argv[1:]
    json_out = crop = None
    if "--crop" in a:
        i = a.index("--crop")
        crop = [int(v) for v in a[i + 1].split(",")]
        del a[i:i + 2]
    if "--json" in a:
        i = a.index("--json")
        json_out = a[i + 1]
        del a[i:i + 2]
    if a[0] == "scene":
        scene(a[1], Path(a[2]), int(a[3]), int(a[4]))
    elif a[0] == "split":
        split(a[1], Path(a[2]))
    elif a[0] == "compare":
        sys.exit(compare(a[1], a[2], a[3] if len(a) > 3 else "", json_out, crop))
    elif a[0] == "rigs":
        rigs(a[1], Path(a[2]))
    elif a[0] == "count-below":
        count_below(a[1], float(a[2]), float(a[3]))
    elif a[0] == "png":
        png(a[1], a[2], a[3] if len(a) > 3 else "")
    elif a[0] == "point":
        point(a[1], Path(a[2]), int(a[3]), int(a[4]), float(a[5]), float(a[6]))
    elif a[0] == "matte":
        matte(a[1], Path(a[2]), int(a[3]), int(a[4]))
    elif a[0] == "blur":
        blur(a[1], a[2] if len(a) > 2 else "")
    elif a[0] == "alpha-variants":
        alpha_variants(a[1])
    elif a[0] == "alpha-uniform":
        alpha_uniform(a[1], a[2], float(a[3]))
    elif a[0] == "alpha-scale":
        alpha_scale(a[1], a[2], float(a[3]))
    elif a[0] == "alpha-bound":
        alpha_bound(a[1])
    elif a[0] == "holed":
        holed(a[1], a[2], int(a[3]))
    elif a[0] == "alpha-min":
        alpha_min(a[1], int(a[2]))
    elif a[0] == "alpha-reference":
        alpha_reference(a[1], a[2], a[3], float(a[4]))
    elif a[0] == "alpha-check":
        alpha_check(a[1], float(a[2]))
    elif a[0] == "build-override":
        build_override(a[1], a[2], a[3])
    elif a[0] == "rig-patch":
        rig_patch(a[1], a[2], a[3])
    else:
        sys.exit(f"unknown command {a[0]}")


if __name__ == "__main__":
    main()
