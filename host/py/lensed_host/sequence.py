"""Frame sequences on disk: one file per frame, with the frame number in the file name.

A frame file name is `<prefix><separator><digits><extension>` with separator `.` or `_`, for example `plate.1001.exr` or `plate_1001.exr`.
A pattern names the whole sequence with a printf token in place of the digits, `plate.%04d.exr` (padded to four digits) or `plate.%d.exr` (unpadded), or with `#` characters, one per digit, `plate.####.exr`.
The padding of a sequence is the digit count of the frame number given, or the width of the pattern token.
A file belongs to the sequence when its name is the prefix, the frame number formatted with that padding, and the extension, so `plate.0999.exr` and `plate.999.exr` are not mixed.
Frame numbers are non negative integers.
This module only lists names; it does not open the files.
`apart_from_neighbors` takes a function that describes a file, so a caller that reads image headers can open a frame that differs from its neighbors alone.
"""

import os
import re
from pathlib import Path

FRAME_NAME = re.compile(r"^(?P<prefix>.*[._])(?P<digits>\d+)(?P<ext>\.[^._]+)$")
PRINTF_NAME = re.compile(r"^(?P<prefix>.*[._])%(?P<width>0\d+)?d(?P<ext>\.[^._]+)$")
HASH_NAME = re.compile(r"^(?P<prefix>.*[._])(?P<hashes>#+)(?P<ext>\.[^._]+)$")


def split_name(name):
    """Split a file name or pattern into `{prefix, ext, padding, frame}`, or return None when it carries no frame number.

    `frame` is the frame number of a file name and None for a pattern.
    `padding` is the digit count of the frame number, the width of a `%0Nd` token (0 for `%d`), or the number of `#` characters.
    """
    match = FRAME_NAME.match(name)
    if match:
        digits = match["digits"]
        return {"prefix": match["prefix"], "ext": match["ext"], "padding": len(digits), "frame": int(digits)}
    match = PRINTF_NAME.match(name)
    if match:
        width = int(match["width"]) if match["width"] else 0
        return {"prefix": match["prefix"], "ext": match["ext"], "padding": width, "frame": None}
    match = HASH_NAME.match(name)
    if match:
        return {"prefix": match["prefix"], "ext": match["ext"], "padding": len(match["hashes"]), "frame": None}
    return None


def format_frame(frame, padding):
    """Return a frame number as digits padded with zeros to `padding` characters."""
    if not isinstance(frame, int) or isinstance(frame, bool) or frame < 0:
        raise ValueError(f"frame must be an integer >= 0, got {frame!r}")
    return f"{frame:0{padding}d}" if padding else str(frame)


def frame_path(pattern, frame):
    """Return the path of one frame of a sequence pattern (`%0Nd`, `%d`, or `#` characters), or `pattern` unchanged when it has no token."""
    pattern = str(pattern)
    head, name = os.path.split(pattern)
    parts = split_name(name)
    if parts is None or parts["frame"] is not None:
        return pattern
    return os.path.join(head, parts["prefix"] + format_frame(int(frame), parts["padding"]) + parts["ext"])


def list_sequence(path):
    """List the frames on disk of the sequence that a frame file or a pattern belongs to.

    Returns `{pattern, directory, prefix, ext, padding, frames, first, last, missing, frame, count}`.
    `pattern` is the absolute path with `%0Nd` (or `%d` when unpadded) in place of the frame number, for `frame_path`.
    `frames` lists the frame numbers found, ascending; `missing` lists the numbers between first and last with no file.
    `frame` is the frame number of `path` when it names a frame file, else None.
    A file name without a frame number is a sequence of one file with `frames` empty and `pattern` the path itself.
    Raises FileNotFoundError when the directory does not exist, or when no frame of the sequence exists.
    """
    path = Path(path)
    directory = path.parent
    if not directory.is_dir():
        raise FileNotFoundError(f"no such directory: {directory}")
    parts = split_name(path.name)
    if parts is None:
        if not path.is_file():
            raise FileNotFoundError(f"no such file: {path}")
        return {
            "pattern": str(path), "directory": str(directory), "prefix": path.name, "ext": "", "padding": 0,
            "frames": [], "first": None, "last": None, "missing": [], "frame": None, "count": 1,
        }
    prefix, ext, padding = parts["prefix"], parts["ext"], parts["padding"]
    frames = []
    for entry in os.scandir(directory):
        if not entry.is_file() or not entry.name.startswith(prefix) or not entry.name.endswith(ext):
            continue
        digits = entry.name[len(prefix):len(entry.name) - len(ext)]
        if not digits.isdigit() or not digits.isascii():
            continue
        number = int(digits)
        if format_frame(number, padding) == digits:
            frames.append(number)
    frames.sort()
    if not frames:
        raise FileNotFoundError(f"no frames of {path.name} in {directory}")
    token = f"%0{padding}d" if padding else "%d"
    present = set(frames)
    return {
        "pattern": str(directory / f"{prefix}{token}{ext}"),
        "directory": str(directory),
        "prefix": prefix,
        "ext": ext,
        "padding": padding,
        "frames": frames,
        "first": frames[0],
        "last": frames[-1],
        "missing": [f for f in range(frames[0], frames[-1] + 1) if f not in present],
        "frame": parts["frame"],
        "count": len(frames),
    }


def apart_from_neighbors(listing, path, describe):
    """The listing of `path` alone when it names a frame file that differs from both its nearest listed frames, else `listing` unchanged.

    The frames of a sequence share their size and channels: `describe(path)` returns what is compared, such as the size and the channel names.
    A neighbor it cannot describe matches nothing, and a `path` it cannot describe keeps the listing.
    The listing alone has `pattern` the path itself, `frames` the one frame number, and `count` 1.
    """
    frame = listing.get("frame")
    frames = listing.get("frames") or []
    if frame is None or len(frames) < 2 or frame not in frames:
        return listing
    at = frames.index(frame)
    neighbors = [frames[k] for k in (at - 1, at + 1) if 0 <= k < len(frames)]

    def described(p):
        try:
            return describe(p)
        except Exception:  # noqa: BLE001 - a frame that cannot be read matches nothing
            return None

    own = described(path)
    if own is None or any(described(frame_path(listing["pattern"], n)) == own for n in neighbors):
        return listing
    return {
        **listing, "pattern": str(path), "frames": [frame], "first": frame, "last": frame, "missing": [], "count": 1,
    }
