"""The depth under a point of the plate, for the focus picker (docs/schema/depthoffield.md, Focus picker).

`sample` answers POST /api/depth/sample of serve.py; the desktop shell answers the layers and plate kinds in Rust (engine/lensed-session/src/api/depth.rs) the same way.
The layers kind reads a scene's inputs.depth (docs/SCENE.md) by the rules of `read_depth_plate` in engine/lensed-pack/src/plate.rs:
- the RGB (or Y) channels of the named part or layer, else the first unnamed ones, else the first layer that has them;
- alpha from `<prefix>.A`, 1 inside the data window without one and 0 outside it, a value that is not finite read as 0;
- depth from `depthChannel`, else the channel `find_depth_channel` finds (docs/SCENE.md, Depth channel), in the RGB part first, times the unit, or the unit over it with `depthInverse`, infinite where it is not finite or not positive;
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

# The depth channel rule (docs/SCENE.md, Depth channel), DEPTH_CHANNEL_NAMES, DEPTH_LAYER_CHANNELS, NOT_DEPTH_LAYERS, and DEPTH_RULE_TEXT of engine/lensed-pack/src/plate.rs.
DEPTH_CHANNEL_NAMES = ("Z", "depth.Z", "depth", "Depth.Z", "Pz", "z")
DEPTH_LAYER_CHANNELS = ("z", "y", "r")
NOT_DEPTH_LAYERS = ("p", "n", "pworld", "pref", "wp", "worldp", "vector", "motion", "velocity", "mist")
DEPTH_RULE_TEXT = "Z, depth.Z, depth, or a depth layer such as Depth.Z"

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


def _word(name):
    """A name component lowercased with `_`, `-`, and spaces removed."""
    return "".join(c for c in name if c not in "_- ").lower()


def _is_depth_word(name):
    """True for z, pz, or a word ending in depth (Depth, zDepth, Z-depth, WorldDepth)."""
    w = _word(name)
    return w in ("z", "pz") or w.endswith("depth")


def _is_not_depth_layer(name):
    """True for a layer name of a position, normal, motion, or mist pass."""
    w = _word(name)
    return w in NOT_DEPTH_LAYERS or "position" in w or "normal" in w


def _depth_pattern(name):
    """(rank, parent layer) of a channel the general pattern accepts, else None, as depth_pattern of plate.rs."""
    parts = name.split(".")
    if len(parts) == 1:
        return (0, "") if _is_depth_word(name) else None
    last, layer = parts[-1].lower(), parts[-2]
    if last not in DEPTH_LAYER_CHANNELS or not _is_depth_word(layer):
        return None
    return DEPTH_LAYER_CHANNELS.index(last), ".".join(parts[:-2])


def find_depth_channel(parts, prefix, named=None):
    """(index into parts, channel name) of the depth channel by the rule of `find_depth_channel` in plate.rs, or None.

    parts lists the channel names of each part, the part of the RGB first; prefix is the RGB layer's prefix ("" for bare R, G, B); named is the depth channel field.
    """

    def exact(w):
        return next(((i, w) for i, names in enumerate(parts) if w in names), None)

    if named:
        return exact(named)
    own = {f"{prefix}.{c}" for c in "RGBAY"} if prefix else set()

    def allowed(n):
        return n not in own and not any(_is_not_depth_layer(p) for p in n.split(".")[:-1])

    wanted = ([f"{prefix}.Z"] if prefix else []) + list(DEPTH_CHANNEL_NAMES)
    found = next((f for f in (exact(w) for w in wanted if allowed(w)) if f), None)
    if found:
        return found
    matches = []
    for i, names in enumerate(parts):
        for n in names:
            m = _depth_pattern(n) if allowed(n) else None
            if m:
                matches.append((i, m[0], n, m[1]))
    matches.sort(key=lambda m: (m[0], m[1], m[2].encode()))
    parent = prefix.rsplit(".", 1)[0] if "." in prefix else ""
    beside = next((m for m in matches if m[3] == parent), None) if prefix else None
    chosen = beside or (matches[0] if matches else None)
    return (chosen[0], chosen[2]) if chosen else None


# The renderer conventions of Depth from (docs/SCENE.md), DEPTH_CONVENTIONS of engine/lensed-pack/src/plate.rs, in the order Auto looks for their stamps and marks.
# software: the start of a software attribute's value, any case; attribute: the start of an attribute name; marks: lowercase text of a channel name; channels: names looked for first when chosen by name; unit: the unit Auto reads in and choosing it sets, None for the depth unit.
DEPTH_CONVENTIONS = (
    {"id": "blender", "label": "Blender", "software": "blender", "attribute": "", "marks": (), "channels": (), "encoding": "distance", "whiteNear": False, "unit": "m"},
    {"id": "arnold", "label": "Arnold", "software": "", "attribute": "arnold/", "marks": (), "channels": ("Z",), "encoding": "distance", "whiteNear": False, "unit": None},
    {"id": "karma", "label": "Karma", "software": "", "attribute": "", "marks": (), "channels": ("depth",), "encoding": "distance", "whiteNear": False, "unit": None},
    {"id": "redshift", "label": "Redshift", "software": "", "attribute": "rs/", "marks": (), "channels": (), "encoding": "distance", "whiteNear": False, "unit": None},
    {"id": "vray", "label": "V-Ray", "software": "", "attribute": "", "marks": ("vrayzdepth",), "channels": (), "encoding": "normalized", "whiteNear": False, "unit": None},
    {"id": "unreal", "label": "Unreal", "software": "", "attribute": "unreal/", "marks": ("movierenderqueue_worlddepth",), "channels": (), "encoding": "distance", "whiteNear": False, "unit": "cm"},
    {"id": "nuke", "label": "Nuke", "software": "", "attribute": "", "marks": (), "channels": ("depth.Z",), "encoding": "inverse", "whiteNear": False, "unit": None},
)
# The fields of inputs.depth that set how a channel is read beside depthUnit and depthInverse, DEPTH_READING_FIELDS of engine/lensed-session/src/api/depth.rs.
DEPTH_READING_FIELDS = ("depthFrom", "depthNormalized", "depthNear", "depthFar", "depthWhiteNear")


def depth_convention(conv_id):
    """The convention of a depthFrom id, None for auto, custom, and an unknown id."""
    return next((c for c in DEPTH_CONVENTIONS if c["id"] == conv_id), None)


def default_options():
    """The reading options of `DepthPlateOptions::default` in plate.rs: custom, meters, no switches."""
    return {"from": "custom", "unit_mm": 1000.0, "inverse": False, "normalized": False, "near": None, "far": None, "white_near": False}


def depth_from(depth):
    """The depth convention of a scene's inputs.depth, `depth_from` of engine/lensed-pack/src/document.rs: depthFrom, else custom for any explicit reading of an older scene, else auto."""
    if isinstance(depth.get("depthFrom"), str):
        return depth["depthFrom"]
    unit = isinstance(depth.get("depthUnit"), str) and depth["depthUnit"] != "m"
    switched = depth.get("depthInverse") is True or depth.get("depthNormalized") is True
    layers = depth.get("layers") if isinstance(depth.get("layers"), list) else []
    named = any(isinstance(l, dict) and isinstance(l.get("depthChannel"), str) and l["depthChannel"] for l in layers)
    return "custom" if unit or switched or named else "auto"


def _number_or_none(v):
    return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def depth_options(depth):
    """The reading options of a scene's inputs.depth, as `depth_files` of document.rs makes them."""
    unit = depth.get("depthUnit") or "m"
    if unit not in DEPTH_UNITS:
        raise ValueError(f"inputs.depth.depthUnit: unknown unit {unit}")
    return {
        "from": depth_from(depth),
        "unit_mm": DEPTH_UNITS[unit],
        "inverse": depth.get("depthInverse") is True,
        "normalized": depth.get("depthNormalized") is True,
        "near": _number_or_none(depth.get("depthNear")),
        "far": _number_or_none(depth.get("depthFar")),
        "white_near": depth.get("depthWhiteNear") is True,
    }


def depth_stats(values):
    """{finite, min, max} of the finite values, `depth_stats` of plate.rs, or None when none is finite."""
    v = np.asarray(values, dtype=np.float64).ravel()
    v = v[np.isfinite(v)]
    if v.size == 0:
        return None
    return {"finite": int(v.size), "min": float(v.min()), "max": float(v.max())}


def _stats_agree(encoding, stats):
    """`depth_stats_agree` of plate.rs: a distance has a value above 1, a normalized depth lies within 0 to 1."""
    if stats is None:
        return True
    if encoding == "distance":
        return stats["max"] > 1.0
    if encoding == "normalized":
        return stats["min"] >= 0.0 and stats["max"] <= 1.0
    return True


def depth_unit_name(unit_mm):
    """`depth_unit_name` of plate.rs."""
    return next((n for n, mm in DEPTH_UNITS.items() if mm == unit_mm), f"{unit_mm} mm")


def reading_ready(r):
    """`DepthReading::ready` of plate.rs: false for a normalized depth without a near and a far that are finite, not negative, and different."""
    ok = (lambda x: x is not None and np.isfinite(x) and x >= 0.0)
    return r["encoding"] != "normalized" or (ok(r["near"]) and ok(r["far"]) and r["near"] != r["far"])


def _readout(r, auto):
    unit = depth_unit_name(r["unit_mm"])
    body = f"{r['encoding']}, {unit}" if reading_ready(r) else "normalized: enter near and far"
    conv = depth_convention(r["convention"]) if r["convention"] else None
    if conv and r["encoding"] == "distance":
        text = f"{conv['label']}, {unit}"
    elif conv:
        text = f"{conv['label']}, {body}"
    else:
        text = body
    return ("Auto: " if auto else "") + text + ("" if r["confident"] else " (unconfirmed)")


def depth_reading(options, attributes, channel, stats):
    """How a layer's depth channel is read, `depth_reading` of plate.rs: {convention, encoding, white_near, unit_mm, near, far, confident, readout}.

    attributes is a list of (name, text) pairs, a value that is not text as ""; channel the depth channel found or None; stats {finite, min, max} or None.
    """
    named = depth_convention(options["from"])
    auto = named is None and options["from"] != "custom"
    if auto:
        stamped = next((c for c in DEPTH_CONVENTIONS if any(
            (c["software"] and n.lower() == "software" and v.lower().startswith(c["software"])) or (c["attribute"] and n.startswith(c["attribute"]))
            for n, v in attributes)), None)
        lower = (channel or "").lower()
        marked = next((c for c in DEPTH_CONVENTIONS if any(m in lower for m in c["marks"])), None)
        found = None if (stamped and marked and stamped["id"] != marked["id"]) else (stamped or marked)
        conv, confident = (found, True) if found and _stats_agree(found["encoding"], stats) else (None, False)
    else:
        conv, confident = named, True
    if conv:
        encoding, white_near = conv["encoding"], conv["whiteNear"]
    elif options["from"] == "custom" and options["normalized"]:
        encoding, white_near = "normalized", options["white_near"]
    elif options["from"] == "custom" and options["inverse"]:
        encoding, white_near = "inverse", False
    else:
        encoding, white_near = "distance", False
    unit_mm = DEPTH_UNITS[conv["unit"]] if auto and conv and conv["unit"] else options["unit_mm"]
    r = {"convention": conv["id"] if conv else None, "encoding": encoding, "white_near": white_near, "unit_mm": unit_mm, "near": options["near"], "far": options["far"], "confident": confident}
    r["readout"] = _readout(r, auto)
    return r


def depth_mm_of(r, values):
    """Depths in mm of channel values by a reading as float32, infinite where not finite or not positive, `DepthReading::depth_mm` of plate.rs."""
    v = np.asarray(values, dtype=np.float64)
    with np.errstate(divide="ignore", invalid="ignore", over="ignore"):
        if r["encoding"] == "inverse":
            mm = r["unit_mm"] / v
        elif r["encoding"] == "normalized":
            near = r["near"] if r["near"] is not None else np.nan
            far = r["far"] if r["far"] is not None else np.nan
            t = 1.0 - v if r["white_near"] else v
            mm = (near + t * (far - near)) * r["unit_mm"]
        else:
            mm = v * r["unit_mm"]
    return np.where(np.isfinite(mm) & (mm > 0), mm, np.inf).astype(np.float32)


def find_layer_channel(parts, prefix, named, conv_from):
    """`find_layer_channel` of plate.rs: the named channel, else a convention's channels chosen by name, else `find_depth_channel`."""
    if not named:
        conv = depth_convention(conv_from)
        for w in conv["channels"] if conv else ():
            i = next((i for i, names in enumerate(parts) if w in names), None)
            if i is not None:
                return i, w
    return find_depth_channel(parts, prefix, named)


def _text(value):
    return value if isinstance(value, str) else ""


def _attributes(found, index):
    """The header attributes of an EXR as (name, text) pairs, the part `index` first, each name once, `exr_attributes` of plate.rs."""
    out, seen = [], set()
    for part in [found[index]] + [p for p in found if p["index"] != index]:
        for name, value in part["attributes"].items():
            if name not in seen:
                seen.add(name)
                out.append((name, _text(value)))
    return out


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


def read_layer(path, layer=None, depth_channel=None, depth=None, unit_mm=1000.0, inverse=False, colorspace=None, options=None):
    """One layer as (alpha, depth in mm as float32, lit), each of shape (height, width); lit is true where the layer holds light or coverage.

    options holds the reading options of `depth_options`; without them the layer is read as custom with unit_mm and inverse.
    """
    if options is None:
        options = {**default_options(), "unit_mm": unit_mm, "inverse": inverse}
    unit_mm = options["unit_mm"]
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
    order = [index] + [p["index"] for p in found if p["index"] != index]
    channel = None
    if depth is None:
        hit = find_layer_channel([found[i]["rawChannels"] for i in order], prefix, depth_channel, options["from"])
        channel = (order[hit[0]], hit[1]) if hit else None
        if channel is None:
            looked = depth_channel or (f"{q('Z')}, {DEPTH_RULE_TEXT}" if prefix else DEPTH_RULE_TEXT)
            raise ValueError(f"{path}: no depth channel (looked for {looked}); give the layer a depth to read it without one")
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
        reading = depth_reading(options, _attributes(found, index), channel[1], depth_stats(values))
        if not reading_ready(reading):
            raise ValueError(f"{path}: {reading['readout']}")
        depth_mm = depth_mm_of(reading, values)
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


def read_layers(files, options, colorspace=None):
    """The layers of `files`, [{path, layer, depthChannel, depth}] nearest first, read with the options of `depth_options`, as (alphas, depths) through the one entry cache; every layer must have the size of the first."""
    key = json.dumps([[_stamp(f["path"]) for f in files], files, options, colorspace], default=str)

    def read():
        alphas, depths, lits = [], [], []
        for k, f in enumerate(files):
            alpha, depth, lit = read_layer(f["path"], f.get("layer"), f.get("depthChannel"), f.get("depth"), colorspace=colorspace, options=options)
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
        options = depth_options(depth)
        files = [{"path": resolve_layer(l.get("path") or "", int(f)), "layer": l.get("layer"), "depthChannel": l.get("depthChannel"), "depth": l.get("depth")} for l in layers]
        alphas, depths = read_layers(files, options, depth.get("colorspace"))
        coverage = True
    elif kind == "plate":
        path = resolve_input(body.get("path"), frame)
        spec = {"layers": [{"depthChannel": body.get("depthChannel")}], "depthUnit": body.get("depthUnit") or "m", "depthInverse": bool(body.get("depthInverse", False))}
        spec.update({k: body[k] for k in DEPTH_READING_FIELDS if k in body})
        files = [{"path": path, "layer": body.get("layer"), "depthChannel": body.get("depthChannel"), "depth": None}]
        alphas, depths = read_layers(files, depth_options(spec))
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


def layer_evidence(path, layer=None, depth_channel=None, depth=None, options=None):
    """What `depth_reading` reads from one layer's file, `depth_layer_evidence` of plate.rs: {attributes, channel, stats}, attributes as name to text."""
    options = options or default_options()
    found = exr.parts(path)
    index, _, prefix = _pick_rgb(found, layer)
    attributes = dict(_attributes(found, index))
    if depth is not None:
        return {"attributes": attributes, "channel": None, "stats": None}
    order = [index] + [p["index"] for p in found if p["index"] != index]
    hit = find_layer_channel([found[i]["rawChannels"] for i in order], prefix, depth_channel, options["from"])
    if hit is None:
        return {"attributes": attributes, "channel": None, "stats": None}
    part = order[hit[0]]
    values = exr.read_channels(path, [_qualified(found, part, hit[1])])[_qualified(found, part, hit[1])].astype(np.float64)
    values[~_inside(found[part], found[0]["displayWindow"])] = np.inf
    return {"attributes": attributes, "channel": hit[1], "stats": depth_stats(values)}


def evidence(body, resolve_layer):
    """The answer of POST /api/depth/reading {depth, frame}: {layers: [{attributes, channel, stats} or {error}]}, as reading_route of engine/lensed-session/src/api/depth.rs."""
    depth = body.get("depth")
    if not isinstance(depth, dict) or not isinstance(depth.get("layers"), list):
        raise ValueError("depth must be an object")
    options = depth_options(depth)
    first = depth.get("first")
    f = body.get("frame") if body.get("frame") is not None else first if first is not None else 0
    out = []
    for l in depth["layers"]:
        try:
            path = resolve_layer(l.get("path") or "", int(f))
            out.append(layer_evidence(path, l.get("layer"), l.get("depthChannel"), l.get("depth"), options))
        except Exception as err:
            out.append({"error": f"{l.get('path')}: {err}" if str(l.get("path") or "") not in str(err) else str(err)})
    return {"layers": out}
