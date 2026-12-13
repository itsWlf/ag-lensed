"""Reads one frame of footage, whatever holds it: an image file or one frame of a video file.

A source is the path of an image file (read by `exr.py` through OpenImageIO) or a `video.Frame` (decoded by `video.py` through PyAV).
`info`, `read_channels`, and `preview_png` take either and return what the `exr.py` function of the same name returns.
"""

from . import exr, video


def source(path, frame=None, input_space=None):
    """The source of a resolved path: a `video.Frame` for a video file, at `frame` (0 when None) and read from `input_space`, else the path itself."""
    if video.is_video(path):
        return video.Frame(path, frame or 0, input_space)
    return path


def info(src):
    """Describe a source (`exr.info`, `video.frame_info`)."""
    if isinstance(src, video.Frame):
        return video.frame_info(src)
    return exr.info(src)


def read_channels(src, names, step=1):
    """Read named channels of a source as float32 arrays (`exr.read_channels`, `video.frame_channels`)."""
    if isinstance(src, video.Frame):
        return video.frame_channels(src, names, step=step)
    return exr.read_channels(src, names, step=step)


def preview_png(src, names=None, exposure=0.0, max_size=None, colorspace=None):
    """Render channels of a source to an sRGB PNG for display (`exr.preview_png`)."""
    return exr.preview_png(src, names, exposure=exposure, max_size=max_size, colorspace=colorspace, describe=info, read=read_channels)
