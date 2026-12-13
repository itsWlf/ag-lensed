"""EXR reading and writing through OpenImageIO.

Channel names are qualified as `part/channel` when a file has more than one part, and left bare otherwise.
Arrays are float32 with shape (height, width), row 0 at the top, covering the display window.
Reading goes through OpenImageIO, so any format it reads works; docs/INPUTS.md lists the supported inputs.
Files of the formats in `SRGB_FORMATS` are taken as sRGB encoded (IEC 61966-2-1) with straight alpha: color is linearized and then multiplied by alpha on read.
Every other format (EXR, Radiance HDR) is taken as linear with premultiplied alpha and read as stored.
Matrices are returned as 16 numbers, row major.
`cameraToWorld` and `worldToCamera` use the column vector convention of the rig (translation in elements 3, 7, 11).
Matrices stored in EXR headers use the Imath row vector convention (translation in elements 12, 13, 14) and are transposed on read.
"""

import json
import math
import struct
import zlib
from pathlib import Path

import numpy as np
import OpenImageIO as oiio

from . import channels as channel_presets
from .sources import PRIMARIES, plate_values, to_rec709

# Candidate header names for each camera field, in priority order.
# Names are matched case insensitively after removing an `exr/` prefix.
FOCAL_LENGTH_KEYS = (
    "cameraFocalLength",
    "focalLength",
    "camera:focalLength",
    "camera:focal",
    "cameraFocal",
    "focal",
)
HORIZONTAL_APERTURE_KEYS = (
    "cameraAperture",
    "horizontalAperture",
    "camera:horizontalAperture",
    "camera:aperture",
    "cameraFilmWidth",
    "haperture",
)
FOV_DEGREES_KEYS = ("cameraFov", "camera:fov", "fov")
WORLD_TO_CAMERA_KEYS = ("worldToCamera", "camera:worldToCamera")
CAMERA_TO_WORLD_KEYS = ("cameraTransform", "cameraToWorld", "camera:cameraToWorld")
PIXEL_ASPECT_KEYS = ("PixelAspectRatio", "pixelAspectRatio", "pixelAspect")
FNUMBER_KEYS = ("cameraFNumber", "FNumber", "aperture", "fStop")
FOCUS_DISTANCE_KEYS = ("cameraTargetDistance", "focus", "focusDistance")

# OpenImageIO format names whose pixel values are sRGB encoded.
SRGB_FORMATS = frozenset({"png", "jpeg", "webp", "bmp", "targa", "gif"})

# Rows read per call when streaming a part; tiled parts round this up to whole tile rows.
CHUNK_ROWS = 256


def _open(path):
    """Open an image, asking sRGB formats for straight alpha so that alpha is applied after linearizing."""
    path = Path(path)
    if not path.is_file():
        raise FileNotFoundError(f"no such file: {path}")
    inp = oiio.ImageInput.open(str(path))
    if inp is None:
        raise ValueError(f"cannot open {path}: {oiio.geterror()}")
    if inp.format_name() in SRGB_FORMATS:
        inp.close()
        config = oiio.ImageSpec()
        config.attribute("oiio:UnassociatedAlpha", 1)
        inp = oiio.ImageInput.open(str(path), config)
        if inp is None:
            raise ValueError(f"cannot open {path}: {oiio.geterror()}")
    return inp


def _jsonable(value):
    if isinstance(value, (tuple, list)):
        return [_jsonable(v) for v in value]
    if isinstance(value, float):
        return value if math.isfinite(value) else None
    if isinstance(value, (int, str, bool)) or value is None:
        return value
    return str(value)


def _part_name(spec, index):
    for key in ("name", "oiio:subimagename"):
        value = spec.getattribute(key)
        if isinstance(value, str) and value:
            return value
    return f"part{index}"


def _alpha_channel(spec):
    """The index of a part's alpha channel, or -1: the spec's `alpha_channel` when it names one of its channels, else the channel named A.

    OpenImageIO's GIF reader reports an `alpha_channel` one past its last channel.
    """
    names = list(spec.channelnames)
    if 0 <= spec.alpha_channel < len(names):
        return spec.alpha_channel
    return names.index("A") if "A" in names else -1


def _read_parts(inp):
    found = []
    index = 0
    encoding = "srgb" if inp.format_name() in SRGB_FORMATS else "linear"
    while inp.seek_subimage(index, 0):
        spec = inp.spec()
        found.append({
            "index": index,
            "name": _part_name(spec, index),
            "rawChannels": list(spec.channelnames),
            "dataWindow": [spec.x, spec.y, spec.width, spec.height],
            "displayWindow": [spec.full_x, spec.full_y, spec.full_width, spec.full_height],
            "format": str(spec.format),
            "deep": bool(spec.deep),
            "tile": [spec.tile_width, spec.tile_height],
            "alphaChannel": _alpha_channel(spec),
            "encoding": encoding,
            "attributes": {a.name: _jsonable(a.value) for a in spec.extra_attribs},
        })
        index += 1
    qualify = len(found) > 1
    for part in found:
        part["channels"] = [f"{part['name']}/{c}" if qualify else c for c in part["rawChannels"]]
    return found


def parts(path):
    """Return the parts of an EXR with their raw and qualified channel names, windows, and header attributes."""
    inp = _open(path)
    try:
        return _read_parts(inp)
    finally:
        inp.close()


def _lookup(attributes, keys):
    folded = {}
    for name, value in attributes.items():
        short = name[4:] if name.lower().startswith("exr/") else name
        folded.setdefault(short.lower(), (name, value))
    for key in keys:
        hit = folded.get(key.lower())
        if hit is not None and hit[1] is not None:
            return hit
    return None


def _number(value):
    if isinstance(value, list) and len(value) == 1:
        value = value[0]
    if isinstance(value, str):
        try:
            value = float(value)
        except ValueError:
            return None
    if isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value):
        return float(value)
    return None


def _matrix(value):
    if isinstance(value, str):
        try:
            value = [float(v) for v in value.replace(",", " ").replace("[", " ").replace("]", " ").split()]
        except ValueError:
            return None
    if not isinstance(value, list):
        return None
    flat = np.asarray(value, dtype=np.float64).ravel()
    if flat.size != 16 or not np.all(np.isfinite(flat)):
        return None
    return flat.reshape(4, 4)


def _to_column_convention(m):
    """Convert a header matrix to the column vector convention.

    A matrix with translation in the last column and a last row of (0, 0, 0, 1) is taken as already column vector.
    Every other matrix is taken as Imath row vector and transposed.
    """
    last_row_is_affine = np.allclose(m[3, :3], 0.0) and math.isclose(m[3, 3], 1.0)
    has_column_translation = not np.allclose(m[:3, 3], 0.0)
    if last_row_is_affine and has_column_translation:
        return m
    return m.T


def camera_metadata(attributes):
    """Extract camera fields from header attributes, or return None when no field is present.

    Fields: `focalLengthMm`, `horizontalApertureMm`, `fovDegrees`, `pixelAspect`, `fNumber`, `focusDistance`, `worldToCamera`, `cameraToWorld`.
    `sources` maps each field to the attribute it came from.
    A missing focal length or aperture is derived from the other one and the horizontal field of view when both are present.
    """
    camera = {}
    sources = {}
    for field, keys in (
        ("focalLengthMm", FOCAL_LENGTH_KEYS),
        ("horizontalApertureMm", HORIZONTAL_APERTURE_KEYS),
        ("fovDegrees", FOV_DEGREES_KEYS),
        ("pixelAspect", PIXEL_ASPECT_KEYS),
        ("fNumber", FNUMBER_KEYS),
        ("focusDistance", FOCUS_DISTANCE_KEYS),
    ):
        hit = _lookup(attributes, keys)
        if hit is not None and _number(hit[1]) is not None:
            camera[field] = _number(hit[1])
            sources[field] = hit[0]

    fov = camera.get("fovDegrees")
    if fov is not None and 0.0 < fov < 180.0:
        half = math.tan(math.radians(fov) / 2.0)
        if "focalLengthMm" not in camera and "horizontalApertureMm" in camera:
            camera["focalLengthMm"] = camera["horizontalApertureMm"] / (2.0 * half)
            sources["focalLengthMm"] = sources["fovDegrees"]
        elif "horizontalApertureMm" not in camera and "focalLengthMm" in camera:
            camera["horizontalApertureMm"] = 2.0 * camera["focalLengthMm"] * half
            sources["horizontalApertureMm"] = sources["fovDegrees"]

    hit = _lookup(attributes, WORLD_TO_CAMERA_KEYS)
    raw = _matrix(hit[1]) if hit else None
    if raw is not None:
        world_to_camera = _to_column_convention(raw)
        camera["worldToCamera"] = world_to_camera.ravel().tolist()
        camera["cameraToWorld"] = np.linalg.inv(world_to_camera).ravel().tolist()
        sources["worldToCamera"] = sources["cameraToWorld"] = hit[0]
    else:
        hit = _lookup(attributes, CAMERA_TO_WORLD_KEYS)
        raw = _matrix(hit[1]) if hit else None
        if raw is not None:
            camera_to_world = _to_column_convention(raw)
            camera["cameraToWorld"] = camera_to_world.ravel().tolist()
            camera["worldToCamera"] = np.linalg.inv(camera_to_world).ravel().tolist()
            sources["worldToCamera"] = sources["cameraToWorld"] = hit[0]

    if not camera:
        return None
    camera["sources"] = sources
    return camera


def layers(names):
    """Group channel names of the form `layer.channel` by layer, in first seen order.

    This is the naming Nuke reads as layers: `primary.R` is channel `red` of layer `primary`.
    The layer is everything before the last dot, so `a.b.R` is channel `R` of layer `a.b`.
    Names without a dot belong to the layer `""`; a `part/` prefix stays part of the layer name.
    """
    grouped = {}
    for name in names:
        layer, dot, channel = name.rpartition(".")
        if not dot:
            layer, channel = "", name
        grouped.setdefault(layer, []).append(channel)
    return grouped


def _colorspace_from_text(text):
    folded = "".join(ch for ch in text.lower() if ch.isalnum())
    if "acescg" in folded or "ap1" in folded:
        return "acescg"
    if "2065" in folded or "ap0" in folded or folded == "aces":
        return "aces2065-1"
    if "709" in folded or "srgb" in folded:
        return "rec709"
    return None


def colorspace_hint(attributes):
    """Guess the primaries of an EXR from its header, or return None.

    Returns `{"colorspace", "attribute"}` with colorspace one of `rec709`, `acescg`, `aces2065-1`.
    Checked in order: `acesImageContainerFlag` equal to 1 (an ACES container holds ACES2065-1, SMPTE ST 2065-4), the standard `chromaticities` attribute matched against the known primaries within 0.001, then string attributes whose name ends in `colorspace` (case insensitive, letters and digits only).
    """
    for name, value in attributes.items():
        if name.lower() == "acesimagecontainerflag" and _number(value) == 1.0:
            return {"colorspace": "aces2065-1", "attribute": name}
    for name, value in attributes.items():
        if name.lower() != "chromaticities" or not isinstance(value, list) or len(value) != 8:
            continue
        for space, (red, green, blue, white) in PRIMARIES.items():
            if np.allclose(value, [*red, *green, *blue, *white], atol=1e-3):
                return {"colorspace": space, "attribute": name}
    for name, value in attributes.items():
        folded = "".join(ch for ch in name.lower() if ch.isalnum())
        if folded.endswith("colorspace") and isinstance(value, str):
            space = _colorspace_from_text(value)
            if space is not None:
                return {"colorspace": space, "attribute": name}
    return None


def info(path):
    """Return parts, qualified channel names, resolution, header attributes, and camera metadata of an EXR.

    Resolution is the display window of the first part.
    `fileFormat` is the OpenImageIO format name, and `encoding` is `srgb` for the formats in `SRGB_FORMATS` and `linear` otherwise.
    Camera metadata is taken from the first part that carries any camera field.
    `colorspace` is the hint of `colorspace_hint` for the first part, or None.
    """
    inp = _open(path)
    try:
        file_format = inp.format_name()
        found = _read_parts(inp)
    finally:
        inp.close()
    if not found:
        raise ValueError(f"{path} has no image parts")
    camera = None
    for part in found:
        camera = camera_metadata(part["attributes"])
        if camera is not None:
            break
    display = found[0]["displayWindow"]
    return {
        "path": str(path),
        "width": display[2],
        "height": display[3],
        "fileFormat": file_format,
        "encoding": found[0]["encoding"],
        "channels": [c for part in found for c in part["channels"]],
        "layers": layers([c for part in found for c in part["channels"]]),
        "parts": [
            {key: part[key] for key in ("index", "name", "channels", "dataWindow", "displayWindow", "format", "deep", "tile")}
            for part in found
        ],
        "metadata": found[0]["attributes"],
        "camera": camera,
        "colorspace": colorspace_hint(found[0]["attributes"]),
    }


def _resolve(found, name):
    """Return (part, channel index) for a qualified or bare channel name."""
    for part in found:
        if name in part["channels"]:
            return part, part["channels"].index(name)
    matches = [(part, part["rawChannels"].index(name)) for part in found if name in part["rawChannels"]]
    if len(matches) == 1:
        return matches[0]
    if not matches:
        raise ValueError(f"channel {name!r} not found")
    raise ValueError(f"channel {name!r} is ambiguous, qualify it as part/channel: {[p['name'] for p, _ in matches]}")


def _runs(indices):
    """Group channel indices into sorted, contiguous [begin, end) runs."""
    runs = []
    for index in sorted(set(indices)):
        if runs and runs[-1][1] == index:
            runs[-1][1] = index + 1
        else:
            runs.append([index, index + 1])
    return runs


def _read_rows(inp, part, y0, y1, begin, end):
    """Read data window rows [y0, y1) of channels [begin, end) of a part as float32 of shape (rows, data width, channels)."""
    x, _, width, _ = part["dataWindow"]
    if part["tile"][0] > 0:
        # read_scanlines on a tiled part crashes OpenImageIO 3.1 (integer divide by zero), so tiled parts are read by tile rows.
        pixels = inp.read_tiles(part["index"], 0, x, x + width, y0, y1, 0, 1, begin, end, oiio.FLOAT)
    else:
        pixels = inp.read_scanlines(part["index"], 0, y0, y1, 0, begin, end, oiio.FLOAT)
    if pixels is None:
        raise ValueError(f"cannot read part {part['name']!r}: {inp.geterror()}")
    return np.asarray(pixels, dtype=np.float32).reshape(y1 - y0, width, end - begin)


def _srgb_decode(encoded):
    """Invert the sRGB transfer function (IEC 61966-2-1)."""
    curve = np.power((np.maximum(encoded, 0.04045) + 0.055) / 1.055, 2.4)
    return np.where(encoded <= 0.04045, encoded / 12.92, curve).astype(np.float32)


def _block_sums(plane, start, step, axis):
    """Sum `plane` along `axis` over blocks of `step` display pixels, where index 0 sits at display offset `start`.

    Returns the block indices and the sums.
    """
    lead = start % step
    trail = -(lead + plane.shape[axis]) % step
    padded = np.moveaxis(plane, axis, 0)
    if lead or trail:
        padded = np.pad(padded, [(lead, trail)] + [(0, 0)] * (plane.ndim - 1))
    sums = padded[0::step].copy()
    for offset in range(1, step):
        sums += padded[offset::step]
    sums = np.moveaxis(sums, 0, axis)
    first = start // step
    return np.arange(first, first + sums.shape[axis]), sums


def read_channels(path, names, step=1):
    """Read the named channels as float32 arrays of shape (height, width) over the display window of the first part.

    Names may be qualified (`part/channel`) or bare when the bare name is unique in the file.
    Pixels outside a part's data window are zero.
    Parts are read in chunks of rows, and only the runs of channels that are asked for are read.
    With `step` above 1, each array holds box averages of `step` by `step` display pixels, with shape (ceil(height / step), ceil(width / step)), and non finite values count as zero.
    Files in `SRGB_FORMATS` are linearized and their color channels multiplied by alpha (see the module docstring).
    """
    step = max(1, int(step))
    inp = _open(path)
    try:
        found = _read_parts(inp)
        wanted = {}
        for name in names:
            part, index = _resolve(found, name)
            wanted.setdefault(part["index"], []).append((name, index))
        fx, fy, fw, fh = found[0]["displayWindow"]
        out_h, out_w = -(-fh // step), -(-fw // step)
        result = {}
        for part_index, items in wanted.items():
            part = found[part_index]
            if part["deep"]:
                raise ValueError(f"part {part['name']!r} is deep, which is not supported")
            alpha = part["alphaChannel"]
            srgb = part["encoding"] == "srgb"
            indices = [i for _, i in items]
            if srgb and alpha >= 0:
                indices.append(alpha)
            runs = _runs(indices)
            if step == 1:
                planes = {i: np.zeros((fh, fw), dtype=np.float32) for _, i in items}
            else:
                planes = {i: np.zeros((out_h, out_w), dtype=np.float64) for _, i in items}
            dx, dy, dw, dh = part["dataWindow"]
            # Display window columns covered by the data window.
            x0, x1 = max(dx, fx), min(dx + dw, fx + fw)
            tile_height = part["tile"][1] if part["tile"][0] > 0 else 0
            rows = tile_height * -(-CHUNK_ROWS // tile_height) if tile_height else CHUNK_ROWS
            for y in range(dy, dy + dh, rows):
                y_end = min(y + rows, dy + dh)
                r0, r1 = max(y, fy), min(y_end, fy + fh)
                if r1 <= r0 or x1 <= x0:
                    continue
                chunk = {}
                for begin, end in runs:
                    pixels = _read_rows(inp, part, y, y_end, begin, end)
                    for k in range(begin, end):
                        chunk[k] = pixels[r0 - y:r1 - y, x0 - dx:x1 - dx, k - begin]
                if srgb:
                    for k in list(chunk):
                        if k != alpha:
                            chunk[k] = _srgb_decode(chunk[k]) * (chunk[alpha] if alpha >= 0 else 1.0)
                for k, plane in planes.items():
                    values = chunk[k]
                    if step == 1:
                        plane[r0 - fy:r1 - fy, x0 - fx:x1 - fx] = values
                        continue
                    values = plate_values(values).astype(np.float32, copy=False)
                    row_blocks, values = _block_sums(values, r0 - fy, step, 0)
                    col_blocks, values = _block_sums(values, x0 - fx, step, 1)
                    plane[np.ix_(row_blocks, col_blocks)] += values
            for name, index in items:
                result[name] = planes[index]
        if step > 1:
            row_count = np.minimum(step, fh - np.arange(out_h) * step)
            col_count = np.minimum(step, fw - np.arange(out_w) * step)
            area = np.outer(row_count, col_count).astype(np.float64)
            result = {name: (plane / area).astype(np.float32) for name, plane in result.items()}
        return {name: result[name] for name in names}
    finally:
        inp.close()


def _set_attribute(spec, key, value):
    if isinstance(value, np.generic):
        value = value.item()
    if isinstance(value, bool):
        spec.attribute(key, int(value))
    elif isinstance(value, (int, float, str)):
        spec.attribute(key, value)
    else:
        flat = np.asarray(value, dtype=np.float64).ravel()
        values = tuple(float(v) for v in flat)
        if flat.size == 16:
            spec.attribute(key, oiio.TypeDesc("matrix"), values)
        elif flat.size == 9:
            spec.attribute(key, oiio.TypeDesc("matrix33"), values)
        elif flat.size == 3:
            spec.attribute(key, oiio.TypeDesc("vector"), values)
        elif flat.size == 2:
            spec.attribute(key, oiio.TypeDesc("float2"), values)
        else:
            spec.attribute(key, oiio.TypeDesc(f"float[{flat.size}]"), values)


def write(path, channels, metadata=None, compression="zip"):
    """Write float32 channels to an EXR and return the path.

    `channels` maps names to arrays of shape (height, width), all the same shape.
    Names of the form `part/channel` are written as separate parts, and bare names then go to a part named `rgba`.
    When no name has a part, a single part file is written.
    Names of the form `layer.channel` (such as `primary.R`) are kept as is in that single part, which Nuke reads as layers.
    `metadata` maps header attribute names to numbers, strings, or number sequences (16 values are written as a 4x4 matrix).
    Metadata is written to every part.
    """
    if not channels:
        raise ValueError("no channels to write")
    arrays = {name: np.asarray(a, dtype=np.float32) for name, a in channels.items()}
    shapes = {a.shape for a in arrays.values()}
    if len(shapes) != 1 or len(next(iter(shapes))) != 2:
        raise ValueError(f"channels must share one (height, width) shape, got {sorted(shapes)}")
    height, width = next(iter(shapes))

    multipart = any("/" in name for name in arrays)
    grouped = {}
    for name, array in arrays.items():
        if multipart:
            part, _, channel = name.rpartition("/")
            part = part or "rgba"
        else:
            part, channel = "", name
        grouped.setdefault(part, {})[channel] = array

    specs = []
    planes = []
    for part, members in grouped.items():
        spec = oiio.ImageSpec(width, height, len(members), oiio.FLOAT)
        spec.channelnames = tuple(members)
        spec.attribute("compression", compression)
        if multipart:
            spec.attribute("name", part)
        for key, value in (metadata or {}).items():
            _set_attribute(spec, key, value)
        specs.append(spec)
        planes.append(np.ascontiguousarray(np.stack(list(members.values()), axis=-1)))

    path = Path(path)
    out = oiio.ImageOutput.create(str(path))
    if out is None:
        raise ValueError(f"cannot create {path}: {oiio.geterror()}")
    try:
        if not out.open(str(path), specs if multipart else specs[0]):
            raise ValueError(f"cannot open {path} for writing: {out.geterror()}")
        for index, (spec, plane) in enumerate(zip(specs, planes)):
            if index > 0 and not out.open(str(path), spec, "AppendSubimage"):
                raise ValueError(f"cannot append part to {path}: {out.geterror()}")
            if not out.write_image(plane):
                raise ValueError(f"cannot write {path}: {out.geterror()}")
    finally:
        out.close()
    return str(path)


def _srgb_encode(linear):
    """Apply the sRGB transfer function (IEC 61966-2-1) to linear values clipped to [0, 1]."""
    linear = np.clip(linear, 0.0, 1.0)
    return np.where(linear <= 0.0031308, 12.92 * linear, 1.055 * np.power(linear, 1.0 / 2.4) - 0.055)


def encode_png(pixels, level=6):
    """Encode a uint8 array of shape (height, width, channels) with 1, 3, or 4 channels as PNG bytes, with zlib compression `level`."""
    pixels = np.ascontiguousarray(pixels, dtype=np.uint8)
    height, width, count = pixels.shape
    color_type = {1: 0, 3: 2, 4: 6}[count]
    rows = np.concatenate([np.zeros((height, 1), dtype=np.uint8), pixels.reshape(height, width * count)], axis=1)

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    header = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows.tobytes(), level))
        + chunk(b"IEND", b"")
    )


def preview_png(path, names=None, exposure=0.0, max_size=None, colorspace=None, describe=None, read=None):
    """Render channels of an image to an sRGB PNG for display.

    `names` lists one, three, or four channels.
    When omitted, the generic color guess is used, then the first three channels of the first part.
    Values are scaled by 2 to the power `exposure` before encoding.
    `max_size` limits the longer side: the image is box averaged by the smallest integer step that fits, before tone mapping.
    Three or four channels are converted to Rec. 709 from `colorspace`, which defaults to the header hint of `colorspace_hint`, then Rec. 709.
    A fourth channel is alpha: color is divided by it where it is above zero, and the PNG carries it as straight alpha.
    `describe` and `read` replace `info` and `read_channels` for a source this module does not open (`footage.py`).
    """
    described = (describe or info)(path)
    if not names:
        names = channel_presets.guess(described["channels"])["color"] or described["parts"][0]["channels"][:3]
    if len(names) == 2:
        names = names[:1]
    if len(names) not in (1, 3, 4):
        raise ValueError(f"preview takes 1, 3, or 4 channels, got {len(names)}")
    step = 1
    if max_size:
        step = max(1, math.ceil(max(described["width"], described["height"]) / int(max_size)))
    planes = (read or read_channels)(path, names, step=step)
    stack = plate_values(np.stack([planes[n] for n in names], axis=-1))
    color = stack[..., :1] if stack.shape[-1] == 1 else stack[..., :3]
    if color.shape[-1] == 3:
        space = colorspace or (described["colorspace"] or {}).get("colorspace", "rec709")
        if space != "rec709":
            color = to_rec709(color, space)
    if stack.shape[-1] == 4:
        alpha = stack[..., 3:4]
        color = np.where(alpha > 0.0, color / np.where(alpha > 0.0, alpha, 1.0), color)
    color = _srgb_encode(color * (2.0 ** float(exposure)))
    if stack.shape[-1] == 4:
        color = np.concatenate([color, np.clip(stack[..., 3:4], 0.0, 1.0)], axis=-1)
    # Previews are served locally, so speed matters more than size.
    return encode_png(np.round(color * 255.0).astype(np.uint8), level=1)


# Framed body of POST /api/exr/write with Content-Type LAYERS_CONTENT_TYPE (host/web/export/exr.js postLayers).
# Bytes 0 to 3 are LAYERS_MAGIC, bytes 4 to 7 the length of a UTF-8 JSON header as a little endian uint32.
# The header is zero padded to a multiple of 4 bytes and followed by the pixel data of each layer with `bytes` above 0, in header order.
# Header: {width, height, dtype: "half" | "float", layers: [{name, width, height, bytes}], metadata, png}.
# Each layer holds width * height RGB values of dtype, pixel interleaved, row 0 at the top; a layer with bytes 0 is black.
# `png` is null or {path, exposure}.
LAYERS_CONTENT_TYPE = "application/x-lensed-layers"
LAYERS_MAGIC = b"VGLY"
_DTYPES = {"half": np.dtype("<f2"), "float": np.dtype("<f4")}


def parse_layers_body(body):
    """Split a framed layers body into its header and a list of (name, array or None), arrays of shape (height, width, 3)."""
    view = memoryview(body)
    if len(view) < 8 or bytes(view[:4]) != LAYERS_MAGIC:
        raise ValueError("layers body must start with VGLY")
    size = struct.unpack("<I", view[4:8])[0]
    if 8 + size > len(view):
        raise ValueError("layers header runs past the end of the body")
    header = json.loads(bytes(view[8:8 + size]).decode("utf-8"))
    dtype = _DTYPES.get(header.get("dtype"))
    if dtype is None:
        raise ValueError("dtype must be half or float")
    width, height = int(header.get("width", 0)), int(header.get("height", 0))
    if width <= 0 or height <= 0:
        raise ValueError("width and height must be positive")
    offset = 8 + size + (-size) % 4
    layers = []
    for entry in header.get("layers") or []:
        w, h, count = int(entry.get("width", 0)), int(entry.get("height", 0)), int(entry.get("bytes", 0))
        name = str(entry.get("name", ""))
        if w <= 0 or h <= 0 or w > width or h > height:
            raise ValueError(f"layer {name!r} is {w} by {h}, which must be positive and at most {width} by {height}")
        if count == 0:
            layers.append((name, None, w, h))
            continue
        if count != w * h * 3 * dtype.itemsize:
            raise ValueError(f"layer {name!r} has {count} bytes, expected {w * h * 3 * dtype.itemsize}")
        if offset + count > len(view):
            raise ValueError(f"layer {name!r} runs past the end of the body")
        layers.append((name, np.frombuffer(view[offset:offset + count], dtype=dtype).reshape(h, w, 3), w, h))
        offset += count
    if offset != len(view):
        raise ValueError(f"layers body has {len(view) - offset} bytes after the last layer")
    if not layers:
        raise ValueError("no layers")
    return header, layers


def _bilinear_axis(n_out, n_in):
    """Source indices and weights of the composite's bilinear upsampling along one axis (kernels/composite.wgsl fsLinear)."""
    t = (np.arange(n_out, dtype=np.float64) + 0.5) * (n_in / n_out) - 0.5
    base = np.floor(t)
    i0 = np.clip(base, 0, n_in - 1).astype(np.intp)
    i1 = np.clip(base + 1, 0, n_in - 1).astype(np.intp)
    return i0, i1, (t - base).astype(np.float32)


def upsample_bilinear(src, width, height, out=None):
    """Upsample an (h, w, c) layer to (height, width, c) as the composite does: texel centers at (i + 0.5) / size, clamp to edge.

    Only the output rows and columns that read a nonzero source texel are computed; `out`, when given, must be zero there beforehand.
    """
    src = np.asarray(src, dtype=np.float32)
    h, w, c = src.shape
    if out is None:
        out = np.zeros((height, width, c), dtype=np.float32)
    live = np.any(src != 0, axis=2)
    rows = np.flatnonzero(live.any(axis=1))
    if rows.size == 0:
        return out
    cols = np.flatnonzero(live.any(axis=0))
    yi0, yi1, fy = _bilinear_axis(height, h)
    xi0, xi1, fx = _bilinear_axis(width, w)

    def span(i0, i1, lo, hi):
        hit = np.flatnonzero(((i0 >= lo) & (i0 <= hi)) | ((i1 >= lo) & (i1 <= hi)))
        return hit[0], hit[-1] + 1

    y0, y1 = span(yi0, yi1, rows[0], rows[-1])
    x0, x1 = span(xi0, xi1, cols[0], cols[-1])
    fxs = fx[x0:x1, None]
    a = src[yi0[y0:y1]]
    b = src[yi1[y0:y1]]
    top = a[:, xi0[x0:x1]] * (1 - fxs) + a[:, xi1[x0:x1]] * fxs
    bottom = b[:, xi0[x0:x1]] * (1 - fxs) + b[:, xi1[x0:x1]] * fxs
    fys = fy[y0:y1, None, None]
    out[y0:y1, x0:x1] = top * (1 - fys) + bottom * fys
    return out


def _image_buf(array, pixel_type):
    """An ImageBuf holding an (h, w, c) array, stored as `pixel_type`."""
    height, width, channels = array.shape
    buf = oiio.ImageBuf(oiio.ImageSpec(width, height, channels, pixel_type))
    if not buf.set_pixels(oiio.ROI(), np.ascontiguousarray(array)):
        raise ValueError(f"cannot fill an image buffer: {buf.geterror()}")
    return buf


def write_layers(path, width, height, layers, half=False, metadata=None, compression="zips"):
    """Write RGB layers to one single part EXR at `width` by `height`, as float16 when `half` and float32 otherwise; return the path.

    `layers` is a list of (name, array or None) with arrays of shape (h, w, 3); a layer named "" writes bare R, G, B and others write `name.R`, `name.G`, `name.B`.
    A layer smaller than the image is upsampled bilinearly as the composite does, with OpenImageIO's resample (texel centers at (i + 0.5) / size, clamp to edge), which matches `upsample_bilinear`.
    A layer given as None is black.
    The default compression, zips, is lossless zip with one scanline per block, which OpenEXR compresses in parallel faster than zip's 16 scanline blocks for wide layered images.
    """
    if not layers:
        raise ValueError("no layers to write")
    names = [f"{name}.{c}" if name else c for name, _ in layers for c in "RGB"]
    if len(set(names)) != len(names):
        raise ValueError("layer names must be distinct")
    pixel_type = oiio.HALF if half else oiio.FLOAT
    dtype = np.float16 if half else np.float32
    # Layers with data are stacked by size, smaller sizes resampled to the image size, and the stacks appended into one buffer.
    sizes = {}
    for k, (_, array) in enumerate(layers):
        if array is not None:
            sizes.setdefault(array.shape[:2], []).append(k)
    source = {}
    buffers = []
    base = 0
    for size, members in sizes.items():
        stack = np.concatenate([np.asarray(layers[k][1], dtype=dtype) for k in members], axis=-1)
        buf = _image_buf(stack, pixel_type)
        if size != (height, width):
            full = oiio.ImageBuf(oiio.ImageSpec(width, height, stack.shape[2], pixel_type))
            if not oiio.ImageBufAlgo.resample(full, buf, True):
                raise ValueError(f"cannot upsample layers: {oiio.geterror()}")
            buf = full
        buffers.append(buf)
        for i, k in enumerate(members):
            source[k] = base + 3 * i
        base += stack.shape[2]
    if buffers:
        combined = buffers[0]
        for buf in buffers[1:]:
            combined = oiio.ImageBufAlgo.channel_append(combined, buf)
    else:
        combined = oiio.ImageBuf(oiio.ImageSpec(width, height, 1, pixel_type))
        oiio.ImageBufAlgo.zero(combined)
    order = tuple(source[k] + c if k in source else 0.0 for k in range(len(layers)) for c in range(3))
    image = oiio.ImageBufAlgo.channels(combined, order, tuple(names))
    if image.has_error:
        raise ValueError(f"cannot arrange channels: {image.geterror()}")
    spec = image.specmod()
    spec.attribute("compression", compression)
    for key, value in (metadata or {}).items():
        _set_attribute(spec, key, value)
    image.set_write_format(pixel_type)
    path = Path(path)
    if not image.write(str(path), "openexr"):
        raise ValueError(f"cannot write {path}: {image.geterror()}")
    return str(path)


def write_preview(path, rgb, exposure=0.0):
    """Write linear Rec. 709 `rgb` (height, width, 3) as an 8 bit sRGB PNG after multiplying by 2 ** exposure; return the path."""
    encoded = _srgb_encode(np.asarray(rgb, dtype=np.float32) * np.float32(2.0 ** float(exposure)))
    pixels = np.ascontiguousarray(np.round(encoded * 255.0).astype(np.uint8))
    path = Path(path)
    out = oiio.ImageOutput.create(str(path))
    if out is None:
        raise ValueError(f"cannot create {path}: {oiio.geterror()}")
    try:
        if not out.open(str(path), oiio.ImageSpec(pixels.shape[1], pixels.shape[0], 3, oiio.UINT8)):
            raise ValueError(f"cannot open {path} for writing: {out.geterror()}")
        if not out.write_image(pixels):
            raise ValueError(f"cannot write {path}: {out.geterror()}")
    finally:
        out.close()
    return str(path)
