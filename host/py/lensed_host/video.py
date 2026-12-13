"""Video decoding through PyAV, which bundles ffmpeg.

Probes a video file for its frame count, frame rate, size, pixel format, and color tags.
Decodes frames to float32 RGB in the file's encoded space: sources with more than 8 bits per component are decoded through a 16 bit intermediate, never rounded through 8 bit.
Reads one frame of a file by its index (`Frame`, `frame_info`, `frame_channels`, `frame_pixels`), converted from an input color space (`color.py`) to scene linear Rec. 709, and lists a file as a frame sequence (`sequence`), as a folder of frame files is listed.
Importing writes a linear EXR frame sequence under `<plates>/<name>/<name>.<frame>.exr` (docs/INPUTS.md), converting every frame from a chosen input color space (`color.py`) to scene linear Rec. 709 and writing the input space and the source file name into each frame's header.
Frame numbers are the video's own decode order, 0 based.
"""

import os
import threading
from collections import OrderedDict
from pathlib import Path

import av
import numpy as np

from . import color
from . import exr as exr_io
from .sequence import format_frame
from .sources import plate_values

VIDEO_EXTENSIONS = (".mp4", ".mov", ".mxf", ".mkv", ".webm")
# Frame numbers are padded to at least this many digits.
MIN_PADDING = 4
# The input space of a file whose color tags name none.
DEFAULT_SPACE = "rec709_bt1886"
# Files kept open for frame reads, most recently read last.
MAX_OPEN_FILES = 2
# Bytes of linear frames kept for the reads that follow one another on a frame: its info, its emitters, and its previews.
FRAME_CACHE_BYTES = 768 * 1024 * 1024
# A frame at most this many frames ahead of the last one read is reached by decoding forward, any other by seeking.
FORWARD_FRAMES = 48

# FFmpeg AVColorPrimaries and AVColorTransferCharacteristic codes (libavutil/pixfmt.h) that this module recognizes.
_PRIMARIES_BT709 = 1
_PRIMARIES_BT2020 = 9
_TRC_BT709 = 1
_TRC_SMPTE170M = 6
_TRC_LINEAR = 8
_TRC_SRGB = 13
_TRC_PQ = 16
_TRC_HLG = 18
# AVCOL_PRI_UNSPECIFIED, AVCOL_TRC_UNSPECIFIED, and AVCOL_SPC_UNSPECIFIED all equal 2.
_UNSPECIFIED = 2

# (primaries, transfer) -> an id from color.input_spaces(), the default guessed from a video's own color tags.
# Broadcast and camera video tagged BT.709 or SMPTE 170M is read as the BT.1886 display convention; anything tagged the sRGB or linear transfer with BT.709 primaries is read as that transfer directly.
_TAG_HINTS = {
    (_PRIMARIES_BT709, _TRC_BT709): "rec709_bt1886",
    (_PRIMARIES_BT709, _TRC_SMPTE170M): "rec709_bt1886",
    (_PRIMARIES_BT709, _TRC_SRGB): "srgb",
    (_PRIMARIES_BT709, _TRC_LINEAR): "linear_rec709",
    (_PRIMARIES_BT2020, _TRC_PQ): "rec2020_pq",
    (_PRIMARIES_BT2020, _TRC_HLG): "rec2020_hlg",
}


def _video_stream(container):
    streams = container.streams.video
    if not streams:
        raise ValueError("no video stream found")
    return streams[0]


def _bits_per_component(format_):
    components = format_.components
    return max((c.bits for c in components), default=8)


def _tag(value):
    """Return an FFmpeg color tag as a plain int, or None when it is unset or unspecified."""
    if value is None or int(value) == _UNSPECIFIED:
        return None
    return int(value)


def colorspace_hint(primaries, transfer):
    """Guess an input space id (`color.input_spaces()`) from AVColorPrimaries and AVColorTransferCharacteristic codes, or return None."""
    if primaries is None or transfer is None:
        return None
    return _TAG_HINTS.get((primaries, transfer))


def probe(path):
    """Return the file's frame count, frame rate, size, pixel format, and color tags.

    `frameCount` is the container's reported count when it has one, else the duration times the frame rate rounded, else None: some containers do not carry a frame count without decoding the whole file.
    `colorPrimaries`, `colorTransfer`, and `colorSpace` are the raw FFmpeg codes, or None when the file does not carry them.
    `colorspaceHint` is the input space id guessed from the primaries and transfer tags (`colorspace_hint`), or None.
    """
    path = Path(path)
    container = av.open(str(path))
    try:
        stream = _video_stream(container)
        cc = stream.codec_context
        rate = stream.average_rate or stream.guessed_rate or stream.base_rate
        fps = float(rate) if rate else None
        duration_sec = None
        if container.duration:
            duration_sec = container.duration / 1_000_000.0
        elif stream.duration and stream.time_base:
            duration_sec = float(stream.duration * stream.time_base)
        frame_count = stream.frames or None
        if not frame_count and duration_sec and fps:
            frame_count = max(1, round(duration_sec * fps))
        primaries = _tag(cc.color_primaries)
        transfer = _tag(cc.color_trc)
        colorspace = _tag(cc.colorspace)
        return {
            "path": str(path),
            "width": cc.width,
            "height": cc.height,
            "frameCount": frame_count,
            "fps": fps,
            "durationSec": duration_sec,
            "pixelFormat": cc.format.name if cc.format else None,
            "bitsPerComponent": _bits_per_component(cc.format),
            "colorPrimaries": primaries,
            "colorTransfer": transfer,
            "colorSpace": colorspace,
            "colorspaceHint": colorspace_hint(primaries, transfer),
        }
    finally:
        container.close()


def _to_float_rgb(frame):
    """Reformat a decoded frame to RGB float32 in [0, 1], through a 16 bit intermediate when the source holds more than 8 bits per component."""
    bits = _bits_per_component(frame.format)
    if bits > 8:
        return frame.to_ndarray(format="rgb48le").astype(np.float32) / 65535.0
    return frame.to_ndarray(format="rgb24").astype(np.float32) / 255.0


def decode_frames(path, first_frame=None, last_frame=None, max_size=None):
    """Yield `(frame_index, array)` for frames `first_frame` to `last_frame` inclusive (0 based, default the whole file), as float32 RGB in [0, 1].

    `array` is in the file's encoded space; no color conversion happens here.
    `max_size`, when given, scales the longer side down to it before the float conversion.
    """
    path = Path(path)
    container = av.open(str(path))
    try:
        stream = _video_stream(container)
        width, height = stream.codec_context.width, stream.codec_context.height
        scale = None
        if max_size and max(width, height) > max_size:
            factor = max_size / max(width, height)
            scale = (max(1, round(width * factor)), max(1, round(height * factor)))
        index = 0
        for frame in container.decode(stream):
            if first_frame is not None and index < first_frame:
                index += 1
                continue
            if last_frame is not None and index > last_frame:
                break
            target = frame.reformat(width=scale[0], height=scale[1]) if scale else frame
            yield index, _to_float_rgb(target)
            index += 1
    finally:
        container.close()


def _expected_last(info, first_frame, last_frame):
    if last_frame is not None:
        return last_frame
    if info["frameCount"]:
        return info["frameCount"] - 1
    return None


def check_import(path, space_id, first_frame=None, last_frame=None):
    """Raise ValueError when an import of `path` would fail on its arguments: `space_id` missing from the loaded OCIO config, or a frame range that is not whole frames from 0, runs backward, or starts past the file's last frame."""
    available = {s["id"] for s in color.input_spaces()[0]}
    if space_id not in available:
        raise ValueError(f"colorspace {space_id!r} is not available: {sorted(available)}")
    for label, value in (("firstFrame", first_frame), ("lastFrame", last_frame)):
        if value is not None and (isinstance(value, bool) or not isinstance(value, int) or value < 0):
            raise ValueError(f"{label} must be a whole number >= 0, got {value!r}")
    if first_frame is not None and last_frame is not None and last_frame < first_frame:
        raise ValueError(f"lastFrame {last_frame} is before firstFrame {first_frame}")
    count = probe(path)["frameCount"]
    if count and first_frame is not None and first_frame >= count:
        raise ValueError(f"{Path(path).name} has {count} frames, 0 to {count - 1}; firstFrame {first_frame} is past the last")


def import_to_exr(path, plates_dir, name, space_id, first_frame=None, last_frame=None, max_size=None, on_progress=None):
    """Convert a video to a linear EXR frame sequence under `<plates_dir>/<name>/<name>.<frame>.exr`.

    `space_id` names the color space the video is encoded in, one of `color.input_spaces()`; every frame is converted to scene linear Rec. 709 through `color.to_scene_linear`.
    `first_frame` and `last_frame` (0 based, inclusive, both optional) limit the frame range; `max_size` limits the longer side.
    Every frame's header carries the video's frame rate as `lensed:framesPerSecond` when the container reports one.
    `on_progress(done, total)`, when given, is called after every frame is written; `total` is None when the frame count could not be determined ahead of decoding.
    Returns `{name, pattern, directory, frames, first, last, width, height, fps, colorspace, colorspaceId, sourceFile}`.
    Raises ValueError when `space_id` is not available in the loaded OCIO config, or when the requested range decodes no frames.
    """
    path = Path(path)
    info = probe(path)
    available = {s["id"] for s in color.input_spaces()[0]}
    if space_id not in available:
        raise ValueError(f"colorspace {space_id!r} is not available: {sorted(available)}")
    expected_last = _expected_last(info, first_frame, last_frame)
    total = (expected_last - (first_frame or 0) + 1) if expected_last is not None else None
    padding = max(MIN_PADDING, len(str(expected_last))) if expected_last is not None else MIN_PADDING

    out_dir = Path(plates_dir) / name
    out_dir.mkdir(parents=True, exist_ok=True)
    label = color.label(space_id)
    width = height = None
    frames = []
    header = {
        "lensed:colorSpace": "linear Rec. 709",
        "lensed:inputColorspace": label,
        "lensed:inputColorspaceId": space_id,
        "lensed:sourceFile": path.name,
    }
    # The video's frame rate, read by the designer's playback transport as the sequence frame rate.
    if info["fps"]:
        header["lensed:framesPerSecond"] = float(info["fps"])
    for done, (index, frame_rgb) in enumerate(decode_frames(path, first_frame, last_frame, max_size), start=1):
        linear = color.to_scene_linear(frame_rgb, space_id)
        height, width = linear.shape[:2]
        out_path = out_dir / f"{name}.{format_frame(index, padding)}.exr"
        exr_io.write(
            out_path,
            {"R": linear[:, :, 0], "G": linear[:, :, 1], "B": linear[:, :, 2]},
            {**header, "lensed:sourceFrame": index},
        )
        frames.append(index)
        if on_progress:
            on_progress(done, total)
    if not frames:
        raise ValueError(f"no frames decoded in the requested range of {path.name}")
    return {
        "name": name,
        "pattern": str(out_dir / f"{name}.%0{padding}d.exr"),
        "directory": str(out_dir),
        "frames": len(frames),
        "first": frames[0],
        "last": frames[-1],
        "width": width,
        "height": height,
        "fps": info["fps"],
        "colorspace": label,
        "colorspaceId": space_id,
        "sourceFile": path.name,
    }


class Frame:
    """One frame of a video file: the file's path, the frame's index (0 based, in presentation order), and the input space id it is read from, or None for the file's default (`default_space`)."""

    def __init__(self, path, index, space_id=None):
        self.path = Path(path)
        self.index = int(index)
        self.space_id = space_id or None

    def __str__(self):
        return str(self.path)

    def __repr__(self):
        return f"Frame({str(self.path)!r}, {self.index}, {self.space_id!r})"


def is_video(path):
    """Whether a path names a video file by its extension."""
    return Path(str(path)).suffix.lower() in VIDEO_EXTENSIONS


def default_space(info):
    """The input space id a file is read from when none is given: the one its color tags name (`colorspace_hint`), else `DEFAULT_SPACE`, else the first space of the loaded config."""
    available = [s["id"] for s in color.input_spaces()[0]]
    for space_id in (info.get("colorspaceHint"), DEFAULT_SPACE):
        if space_id in available:
            return space_id
    if not available:
        raise ValueError("no input color space is available: " + "; ".join(color.input_spaces()[1]))
    return available[0]


class _Reader:
    """An open video file read one frame at a time by index.

    A frame's index is its presentation time from the stream's start times the frame rate, rounded, which is its position in decode order for a file of constant frame rate.
    A frame up to `FORWARD_FRAMES` ahead of the last one read is reached by decoding forward; any other by seeking to the key frame before it.
    A file whose frames carry no presentation time, or a seek that lands past the frame, is read from its first frame in decode order.
    """

    def __init__(self, path):
        self.path = Path(path)
        self.stamp = self.path.stat().st_mtime_ns
        self.info = probe(self.path)
        self.container = av.open(str(self.path))
        self.stream = _video_stream(self.container)
        rate = self.stream.average_rate or self.stream.guessed_rate or self.stream.base_rate
        self.rate = float(rate) if rate else None
        self.time_base = float(self.stream.time_base) if self.stream.time_base else None
        self.start = self.stream.start_time or 0
        self.timed = self.rate is not None and self.time_base is not None
        self.frames = None
        # The index of the frame the decoder yields next, or None before the first read and after a seek or a failed read.
        self.next_index = None

    def close(self):
        self.frames = None
        self.container.close()

    def _index_of(self, frame, fallback):
        if not self.timed or frame.pts is None:
            return fallback
        return int(round((frame.pts - self.start) * self.time_base * self.rate))

    def _restart(self):
        self.container.seek(0, stream=self.stream, backward=True, any_frame=False)
        self.frames = self.container.decode(self.stream)
        self.next_index = 0

    def _seek(self, index):
        target = self.start + int(round(index / self.rate / self.time_base))
        self.container.seek(target, stream=self.stream, backward=True, any_frame=False)
        self.frames = self.container.decode(self.stream)
        self.next_index = None

    def _decode_to(self, index, counted):
        """Decode forward to frame `index` and return it, or None when the stream ends or the decoder is already past it; `counted` numbers the frames by decode order from `next_index`."""
        for frame in self.frames:
            at = self.next_index if counted else self._index_of(frame, self.next_index)
            if at is None:
                return None
            self.next_index = at + 1
            if at == index:
                return frame
            if at > index:
                return None
        return None

    def read(self, index):
        """Frame `index` as float32 RGB in [0, 1], in the file's encoded space."""
        if index < 0:
            raise ValueError(f"frame must be >= 0, got {index}")
        frame = None
        try:
            ahead = self.next_index is not None and 0 <= index - self.next_index <= FORWARD_FRAMES
            if self.frames is not None and ahead:
                frame = self._decode_to(index, counted=False)
            elif self.timed and index > 0:
                self._seek(index)
                frame = self._decode_to(index, counted=False)
            if frame is None:
                self._restart()
                frame = self._decode_to(index, counted=True)
        except Exception:
            self.frames = None
            self.next_index = None
            raise
        if frame is None:
            self.frames = None
            self.next_index = None
            raise ValueError(f"{self.path.name} has no frame {index}")
        return _to_float_rgb(frame)


_LOCK = threading.Lock()
_READERS = OrderedDict()
_FRAMES = OrderedDict()


def _close(key):
    """Close the open reader of the file `key` names, if any, and drop its cached frames, called with `_LOCK` held."""
    reader = _READERS.pop(key, None)
    if reader is not None:
        reader.close()
    for cached in [k for k in _FRAMES if k[0] == key]:
        del _FRAMES[cached]


def _reader(path):
    """The open reader of a file, reopened when the file changed on disk; the least recently read file is closed past `MAX_OPEN_FILES`."""
    key = str(Path(path))
    reader = _READERS.get(key)
    if reader is not None and reader.stamp != Path(path).stat().st_mtime_ns:
        _close(key)
        reader = None
    if reader is None:
        reader = _Reader(path)
        _READERS[key] = reader
    _READERS.move_to_end(key)
    while len(_READERS) > MAX_OPEN_FILES:
        _, old = _READERS.popitem(last=False)
        old.close()
    return reader


def release(path):
    """Close the open reader of a file and drop its cached frames; the next read opens the file again."""
    with _LOCK:
        _close(str(Path(path)))


def replace_file(source, target):
    """Move `source` over `target` (`os.replace`) after closing the open reader of `target`, holding the reader lock so no read opens it in between.

    Windows refuses to replace a file that a reader holds open.
    """
    with _LOCK:
        _close(str(Path(target)))
        os.replace(source, target)


def close_all():
    """Close every open file and drop the cached frames."""
    with _LOCK:
        for reader in _READERS.values():
            reader.close()
        _READERS.clear()
        _FRAMES.clear()


def _space_of(reader, frame):
    space_id = frame.space_id or default_space(reader.info)
    available = {s["id"] for s in color.input_spaces()[0]}
    if space_id not in available:
        raise ValueError(f"colorspace {space_id!r} is not available: {sorted(available)}")
    return space_id


def _linear(frame):
    """`(reader, space_id, image)` of a frame, called with `_LOCK` held: the image is float32 scene linear Rec. 709 of shape (height, width, 3), kept for the reads that follow within `FRAME_CACHE_BYTES`."""
    reader = _reader(frame.path)
    space_id = _space_of(reader, frame)
    key = (str(frame.path), frame.index, space_id)
    image = _FRAMES.get(key)
    if image is None:
        image = np.ascontiguousarray(color.to_scene_linear(reader.read(frame.index), space_id), dtype=np.float32)
        _FRAMES[key] = image
        while len(_FRAMES) > 1 and sum(a.nbytes for a in _FRAMES.values()) > FRAME_CACHE_BYTES:
            _FRAMES.popitem(last=False)
    else:
        _FRAMES.move_to_end(key)
    return reader, space_id, image


def frame_count(info):
    """The frame count of a probed file, at least 1."""
    return max(1, int(info["frameCount"] or 1))


def frame_info(frame):
    """Describe a frame as `exr.info` describes an image file: one part of float channels R, G, B at the video's size, linear.

    `metadata` carries the frame rate as `lensed:framesPerSecond` when the container reports one, the input space as `lensed:inputColorspace` (its label) and `lensed:inputColorspaceId`, the file name as `lensed:sourceFile`, and the frame's index as `lensed:sourceFrame`.
    `video` is the probe of the file (`probe`) with `frames`, the frame count, and `inputSpace`, the input space id the frame is read from.
    """
    with _LOCK:
        reader = _reader(frame.path)
        space_id = _space_of(reader, frame)
        info = reader.info
    if frame.index < 0 or (info["frameCount"] and frame.index >= info["frameCount"]):
        raise ValueError(f"{frame.path.name} has no frame {frame.index}")
    width, height = info["width"], info["height"]
    names = ["R", "G", "B"]
    metadata = {
        "lensed:colorSpace": "linear Rec. 709",
        "lensed:inputColorspace": color.label(space_id),
        "lensed:inputColorspaceId": space_id,
        "lensed:sourceFile": frame.path.name,
        "lensed:sourceFrame": frame.index,
    }
    if info["fps"]:
        metadata["lensed:framesPerSecond"] = float(info["fps"])
    window = [0, 0, width, height]
    return {
        "path": str(frame.path),
        "width": width,
        "height": height,
        "fileFormat": "video",
        "encoding": "linear",
        "channels": names,
        "layers": exr_io.layers(names),
        "parts": [{"index": 0, "name": "", "channels": names, "dataWindow": window, "displayWindow": window, "format": "float", "deep": False, "tile": [0, 0]}],
        "metadata": metadata,
        "camera": None,
        "colorspace": None,
        "video": {**info, "frames": frame_count(info), "inputSpace": space_id},
    }


def frame_channels(frame, names, step=1):
    """Read channels R, G, or B of a frame as float32 arrays of shape (height, width), scene linear Rec. 709, as `exr.read_channels` reads an image file.

    With `step` above 1, each array holds box averages of `step` by `step` pixels, with shape (ceil(height / step), ceil(width / step)), and non finite values count as zero.
    """
    step = max(1, int(step))
    order = {"R": 0, "G": 1, "B": 2}
    for name in names:
        if name not in order:
            raise ValueError(f"channel {name!r} not found")
    with _LOCK:
        _, _, image = _linear(frame)
    if step == 1:
        return {name: image[:, :, order[name]].copy() for name in names}
    height, width = image.shape[:2]
    rows = np.arange(0, height, step)
    cols = np.arange(0, width, step)
    area = np.outer(np.minimum(step, height - rows), np.minimum(step, width - cols)).astype(np.float64)
    result = {}
    for name in names:
        plane = image[:, :, order[name]].astype(np.float64)
        plane = plate_values(plane)
        sums = np.add.reduceat(np.add.reduceat(plane, rows, axis=0), cols, axis=1)
        result[name] = (sums / area).astype(np.float32)
    return result


def frame_pixels(frame):
    """A frame as one float32 array of shape (height, width, 3), scene linear Rec. 709, rows top first."""
    with _LOCK:
        _, _, image = _linear(frame)
    return image


def sequence(path):
    """List a video file as a frame sequence, in the shape `sequence.list_sequence` returns for a folder of frames.

    `pattern` is the file's path, `frames` are 0 to the frame count less one, `padding` is 0, and `missing` is empty.
    `video` is true, `fps` is the frame rate or None, and `width` and `height` are the frame size.
    Raises FileNotFoundError when the file does not exist.
    """
    path = Path(path)
    if not path.is_file():
        raise FileNotFoundError(f"no such file: {path}")
    info = probe(path)
    count = frame_count(info)
    return {
        "pattern": str(path), "directory": str(path.parent), "prefix": path.stem, "ext": path.suffix, "padding": 0,
        "frames": list(range(count)), "first": 0, "last": count - 1, "missing": [], "frame": None, "count": count,
        "video": True, "fps": info["fps"], "width": info["width"], "height": info["height"],
    }
