"""Writes a short EXR sequence of the discs plate with its second disc moving right and off the frame.

Starts from plugins/ofx/build/discs/discs.raw, written by the lensed-ffi reference example's "discs" command (plugins/ofx/test.ps1 step 3).
Uses the same plate and the same step size (16 pixels per frame) the OpenFX test host (plugins/ofx/testhost/testhost.cpp) uses for its own tracking check.
Frame 1007 is the plate unchanged.
Frame 1027 is the first frame where the second disc has moved entirely past the right edge, matching test.ps1's own "gone at frame 20" (base frame 7 plus 20).
This is the fixture the Natron section of docs/PLUGINS.md tracks across.
It carries the second disc for up to sources.track.maxCarryFrames calls after frame 1026, the last one it is still visible in.

Run from host/py so OpenImageIO is importable:

    uv run python ../../plugins/ofx/natron/fixtures/make_discs_track.py
"""

import os
import struct

import numpy as np
import OpenImageIO as oiio

STEP = 16
FIRST_FRAME = 1007
LAST_K = 20


def repo_root():
    return os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "..", ".."))


def load_discs_raw(path):
    with open(path, "rb") as f:
        width = struct.unpack("<I", f.read(4))[0]
        height = struct.unpack("<I", f.read(4))[0]
        data = np.frombuffer(f.read(), dtype="<f4").reshape(height, width, 4).copy()
    return width, height, data


def shift_second_disc(base, width, k):
    """Moves the bright pixels of the right half right by k * STEP, zero filling what they leave behind.

    Mirrors plugins/ofx/testhost/testhost.cpp's own per-frame shift exactly.
    This lets the carried contribution of the second disc be compared against that test's own printed sums.
    """
    out = base.copy()
    right = out[:, width // 2:, :3]
    bright = (right > 1.0).any(axis=-1)
    right[bright] = 0.03
    orig_right = base[:, width // 2:, :3]
    was_bright = (orig_right > 1.0).any(axis=-1)
    ys, xs = np.nonzero(was_bright)
    for y, x in zip(ys, xs):
        new_x = (width // 2 + x) + k * STEP
        if new_x < width:
            out[y, new_x, :3] = base[y, width // 2 + x, :3]
    return out


def write_exr(path, rgb):
    spec = oiio.ImageSpec(rgb.shape[1], rgb.shape[0], 3, oiio.FLOAT)
    out = oiio.ImageOutput.create(path)
    out.open(path, spec)
    out.write_image(np.ascontiguousarray(rgb).astype(np.float32))
    out.close()


def main():
    repo = repo_root()
    raw_path = os.path.join(repo, "plugins", "ofx", "build", "discs", "discs.raw")
    width, height, data = load_discs_raw(raw_path)
    out_dir = os.path.join(repo, "plugins", "ofx", "natron", "fixtures", "discs_track")
    os.makedirs(out_dir, exist_ok=True)
    for k in range(0, LAST_K + 1):
        frame = shift_second_disc(data, width, k)
        path = os.path.join(out_dir, f"discs_track.{FIRST_FRAME + k:04d}.exr")
        write_exr(path, frame[:, :, :3])
    print(f"{out_dir}: frames {FIRST_FRAME} to {FIRST_FRAME + LAST_K}, {width}x{height}")


if __name__ == "__main__":
    main()
