"""The depth under a point of the plate, for the focus picker (docs/schema/depthoffield.md, Focus picker).

`sample` answers POST /api/depth/sample of serve.py; the desktop shell answers the layers and plate kinds in Rust (engine/lensed-session/src/api/depth.rs) the same way.
The layers kind reads a scene's inputs.depth (docs/SCENE.md) by the rules of `read_depth_plate` in engine/lensed-pack/src/plate.rs:
- the RGB (or Y) channels of the named part or layer, else the first unnamed ones, else the first layer that has them;
- alpha from `<prefix>.A`, 1 inside the data window without one and 0 outside it, a value that is not finite read as 0;
- depth from `depthChannel`, else the first of `<prefix>.Z`, `Z`, `depth.Z`, and `depth`, in the RGB part first, times the unit, or the unit over it with `depthInverse`, infinite where it is not finite or not positive;
- a layer's own `depth` in place of the channel, never read as an inverse;
- every layer but the last filled at its edges as `fill_edge_depth` does.
The plate kind reads one EXR the same way as a single layer whose alpha is not consulted.
The position kind reads three position channels and a camera to world matrix and takes the depth along the camera's view axis.
`sample_depth` then takes the median of the 3 by 3 neighborhood as engine/lensed-pack/src/plate.rs `sample_depth` does.
"""

import json
import os
from pathlib import Path

import numpy as np

from . import exr
from .sequence import frame_path
from .sources import PRIMARIES, _matrix, to_rec709

# Millimeters per unit of inputs.depth.depthUnit, DEPTH_UNITS of engine/lensed-pack/src/plate.rs.
DEPTH_UNITS = {"mm": 1.0, "cm": 10.0, "m": 1000.0, "in": 25.4, "ft": 304.8}
# Half the side of the square neighborhood whose median is the sampled depth, DEPTH_SAMPLE_RADIUS of engine/lensed-pack/src/plate.rs.
DEPTH_SAMPLE_RADIUS = 1
# Passes of the edge fill, as fill_edge_depth.
EDGE_FILL_PASSES = 8

# The layers read last: (key, (width, height, alpha planes, depth planes)).
_CACHE = {"key": None, "value": None}


def _finite_or_zero(values):
    """Values that are not finite read as 0, `depth_layer_value` of engine/lensed-core/src/sources.rs."""
    values = np.asarray(values, dtype=np.float32)
    return np.where(np.isfinite(values), values, np.float32(0.0)).astype(np.float32)


def _pick_rgb(found, layer):
    """The part index, the raw channel indices of R, G, B (or Y three times), and the channel name prefix, chosen as `pick_rgb` of plate.rs."""
    candidates = []
    for part in found:
        names = part["rawChannels"]
        prefixes = [""]
        for name in names:
            if "." in name:
                prefix = name[: name.rfind(".")]
                if prefix not in prefixes:
                    prefixes.append(prefix)
        part_name = part["name"] if len(found) > 1 else ""
        for prefix in prefixes:
            q = (lambda c, p=prefix: f"{p}.{c}" if p else c)
            if all(q(c) in names for c in "RGB"):
                rgb = [names.index(q(c)) for c in "RGB"]
            elif q("Y") in names:
                rgb = [names.index(q("Y"))] * 3
            else:
                continue
            label = prefix if not part_name else part_name if not prefix else f"{part_name}/{prefix}"
            if layer is None or layer in (label, prefix):
                candidates.append((part["index"], rgb, prefix))
    chosen = next((c for c in candidates if layer is not None or c[2] == ""), candidates[0] if candidates else None)
    if chosen is None:
        raise ValueError(f"no part or layer named {layer} with R, G, B or Y channels" if layer else "no R, G, B or Y channels")
    return chosen


def _inside(part, display):
    """A boolean plane over the display window, true inside the part's data window."""
    dx, dy, dw, dh = part["dataWindow"]
    fx, fy, fw, fh = display
    mask = np.zeros((fh, fw), dtype=bool)
    x0, x1 = max(dx, fx) - fx, min(dx + dw, fx + fw) - fx
    y0, y1 = max(dy, fy) - fy, min(dy + dh, fy + fh) - fy
    if x1 > x0 and y1 > y0:
        mask[y0:y1, x0:x1] = True
    return mask


def _qualified(found, part_index, raw):
    return f"{found[part_index]['name']}/{raw}" if len(found) > 1 else raw


def read_layer(path, layer=None, depth_channel=None, depth=None, unit_mm=1000.0, inverse=False, colorspace=None):
    """One layer as (alpha, depth in mm as float32, lit), each of shape (height, width); lit is true where the layer holds light or coverage."""
    path = Path(path)
    if path.suffix.lower() != ".exr":
        raise ValueError(f"{path}: depth plate layers are read from .exr files")
    if depth is not None and not (np.isfinite(depth) and depth > 0):
        raise ValueError(f"{path}: the layer's depth must be a number > 0, got {depth}")
    found = exr.parts(path)
    index, rgb, prefix = _pick_rgb(found, layer)
    display = found[0]["displayWindow"]
    part = found[index]
    q = (lambda c: f"{prefix}.{c}" if prefix else c)
    names = part["rawChannels"]
    alpha_index = names.index(q("A")) if q("A") in names else None
    wanted = [depth_channel] if depth_channel else [q("Z"), "Z", "depth.Z", "depth"]
    order = [index] + [p["index"] for p in found if p["index"] != index]
    channel = None
    if depth is None:
        channel = next(((i, w) for w in wanted for i in order if w in found[i]["rawChannels"]), None)
        if channel is None:
            raise ValueError(f"{path}: no depth channel (looked for {', '.join(wanted)}); give the layer a depth to read it without one")
    read = [_qualified(found, index, names[c]) for c in dict.fromkeys(rgb)]
    if alpha_index is not None:
        read.append(_qualified(found, index, names[alpha_index]))
    if channel is not None:
        read.append(_qualified(found, channel[0], channel[1]))
    planes = exr.read_channels(path, list(dict.fromkeys(read)))
    color = np.stack([_finite_or_zero(planes[_qualified(found, index, names[c])]) for c in rgb], axis=-1)
    hint = exr.colorspace_hint(part["attributes"])
    space = colorspace or (hint["colorspace"] if hint else "rec709")
    if space in PRIMARIES and space != "rec709":
        color = to_rec709(color, space)
    if alpha_index is not None:
        alpha = _finite_or_zero(planes[_qualified(found, index, names[alpha_index])])
    else:
        alpha = _inside(part, display).astype(np.float32)
    if depth is not None:
        depth_mm = np.full(alpha.shape, np.float32(depth * unit_mm), dtype=np.float32)
    else:
        values = planes[_qualified(found, channel[0], channel[1])].astype(np.float64)
        values[~_inside(found[channel[0]], display)] = np.inf
        with np.errstate(divide="ignore", invalid="ignore", over="ignore"):
            mm = unit_mm / values if inverse else values * unit_mm
        depth_mm = np.where(np.isfinite(mm) & (mm > 0), mm, np.inf).astype(np.float32)
    lit = (color > 0).any(axis=-1) | (alpha > 0)
    return alpha, depth_mm, lit


def fill_edge_depth(depths, lits):
    """Gives each pixel of every layer but the last that holds light or coverage and no finite depth the nearest depth among its 8 neighbors, up to EDGE_FILL_PASSES times, as fill_edge_depth of plate.rs."""
    for depth, lit in zip(depths[:-1], lits[:-1]):
        for _ in range(EDGE_FILL_PASSES):
            prev = depth.copy()
            need = ~np.isfinite(prev) & lit
            if not need.any():
                break
            padded = np.pad(prev, 1, constant_values=np.inf)
            h, w = prev.shape
            best = np.full(prev.shape, np.inf, dtype=np.float32)
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    if dx or dy:
                        best = np.minimum(best, padded[1 + dy:1 + dy + h, 1 + dx:1 + dx + w])
            update = need & np.isfinite(best)
            if not update.any():
                break
            depth[update] = best[update]


def _stamp(path):
    stat = os.stat(path)
    return [str(path), stat.st_size, stat.st_mtime_ns]


def _cached(key, read):
    if _CACHE["key"] != key:
        _CACHE["value"] = read()
        _CACHE["key"] = key
    return _CACHE["value"]


def read_layers(files, unit_mm, inverse, colorspace=None):
    """The layers of `files`, [{path, layer, depthChannel, depth}] nearest first, as (alphas, depths) through the one entry cache; every layer must have the size of the first."""
    key = json.dumps([[_stamp(f["path"]) for f in files], files, unit_mm, inverse, colorspace], default=str)

    def read():
        alphas, depths, lits = [], [], []
        for k, f in enumerate(files):
            alpha, depth, lit = read_layer(f["path"], f.get("layer"), f.get("depthChannel"), f.get("depth"), unit_mm, inverse, colorspace)
            if k and alpha.shape != alphas[0].shape:
                raise ValueError(f"{f['path']}: {alpha.shape[1]} by {alpha.shape[0]} pixels, the first depth layer is {alphas[0].shape[1]} by {alphas[0].shape[0]}")
            alphas.append(alpha)
            depths.append(depth)
            lits.append(lit)
        fill_edge_depth(depths, lits)
        return alphas, depths

    return _cached(key, read)


def sample_depth(alphas, depths, u, v, coverage):
    """The depth at plate point (u, v) as `sample_depth` of plate.rs: {x, y, layer, depthMm, samples}, depthMm infinite for no depth."""
    if not (np.isfinite(u) and np.isfinite(v) and 0.0 <= u <= 1.0 and 0.0 <= v <= 1.0):
        raise ValueError(f"the point ({u}, {v}) lies outside the plate")
    h, w = depths[0].shape
    x = min(int(np.floor(u * w)), w - 1)
    y = min(int(np.floor(v * h)), h - 1)
    covers = (lambda l, yy, xx: not coverage or alphas[l][yy, xx] > 0)
    layer = next((l for l in range(len(depths)) if covers(l, y, x)), None)
    if layer is None:
        return {"x": x, "y": y, "layer": None, "depthMm": float("inf"), "samples": 0}
    values = []
    r = DEPTH_SAMPLE_RADIUS
    for yy in range(y - r, y + r + 1):
        for xx in range(x - r, x + r + 1):
            if 0 <= xx < w and 0 <= yy < h and covers(layer, yy, xx):
                d = float(depths[layer][yy, xx])
                values.append(d if np.isfinite(d) and d > 0 else float("inf"))
    values.sort()
    return {"x": x, "y": y, "layer": layer, "depthMm": values[(len(values) - 1) // 2], "samples": len(values)}


def position_depths(path, channels, camera_to_world, scene_unit_mm):
    """The depth in mm along the camera's view axis (-z of the camera frame) of every pixel of a position pass, infinite behind the camera or where not finite."""
    key = json.dumps([_stamp(path), list(channels), list(camera_to_world), scene_unit_mm], default=str)

    def read():
        planes = exr.read_channels(path, list(channels))
        world = np.stack([planes[n].astype(np.float64) for n in channels], axis=-1)
        to_camera = np.linalg.inv(_matrix(camera_to_world))
        camera_z = world @ to_camera[2, :3] + to_camera[2, 3]
        with np.errstate(invalid="ignore", over="ignore"):
            mm = -camera_z * float(scene_unit_mm)
        return np.where(np.isfinite(mm) & (mm > 0), mm, np.inf).astype(np.float32)

    return _cached(key, read)


def sample(body, resolve_input, resolve_layer):
    """The answer of POST /api/depth/sample; resolve_input(path, frame) finds a plate, resolve_layer(path, frame) a depth layer."""
    kind = body.get("kind")
    u, v = body.get("u"), body.get("v")
    if not isinstance(u, (int, float)) or not isinstance(v, (int, float)) or isinstance(u, bool) or isinstance(v, bool):
        raise ValueError("u and v must be numbers")
    frame = body.get("frame")
    if kind == "layers":
        depth = body.get("depth")
        if not isinstance(depth, dict):
            raise ValueError("depth must be an object")
        layers = depth.get("layers")
        if not isinstance(layers, list) or not 1 <= len(layers) <= 3:
            raise ValueError("depth.layers must hold 1 to 3 layers")
        first, last = depth.get("first"), depth.get("last")
        f = frame if frame is not None else first if first is not None else 0
        if (first is not None and f < first) or (last is not None and f > last):
            raise ValueError(f"frame {f} is outside the depth layers' frames")
        unit = depth.get("depthUnit", "m")
        if unit not in DEPTH_UNITS:
            raise ValueError(f"inputs.depth.depthUnit: unknown unit {unit}")
        files = [{"path": resolve_layer(l.get("path") or "", int(f)), "layer": l.get("layer"), "depthChannel": l.get("depthChannel"), "depth": l.get("depth")} for l in layers]
        alphas, depths = read_layers(files, DEPTH_UNITS[unit], bool(depth.get("depthInverse", False)), depth.get("colorspace"))
        coverage = True
    elif kind == "plate":
        path = resolve_input(body.get("path"), frame)
        unit = body.get("depthUnit") or "m"
        if unit not in DEPTH_UNITS:
            raise ValueError(f"inputs.depth.depthUnit: unknown unit {unit}")
        files = [{"path": path, "layer": body.get("layer"), "depthChannel": body.get("depthChannel"), "depth": None}]
        alphas, depths = read_layers(files, DEPTH_UNITS[unit], bool(body.get("depthInverse", False)))
        coverage = False
    elif kind == "position":
        path = resolve_input(body.get("path"), frame)
        channels = body.get("channels")
        if not isinstance(channels, list) or len(channels) != 3:
            raise ValueError("channels must name the three position channels")
        if body.get("cameraToWorld") is None:
            raise ValueError("cameraToWorld is required")
        scene_unit_mm = body.get("sceneUnitToMm", 10.0)
        depths = [position_depths(path, channels, body["cameraToWorld"], scene_unit_mm)]
        alphas = None
        coverage = False
    else:
        raise ValueError(f"kind must be layers, plate, or position, got {kind!r}")
    s = sample_depth(alphas, depths, float(u), float(v), coverage)
    h, w = depths[0].shape
    return {
        "kind": kind,
        "x": s["x"],
        "y": s["y"],
        "width": w,
        "height": h,
        "layer": s["layer"] if kind == "layers" else None,
        "covered": s["layer"] is not None,
        "depthMm": s["depthMm"] if np.isfinite(s["depthMm"]) else None,
        "samples": s["samples"],
    }
