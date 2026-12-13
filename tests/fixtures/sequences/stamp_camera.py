"""Adds camera header metadata to one Blender shot's rendered EXR frames.

blender_shots.py writes `<shot>.cameras.json` next to the frames, one entry per frame number with
`cameraToWorld` (16 numbers, row major, translation in elements 3, 7, 11, as docs/ARCHITECTURE.md's rig
convention), `focalLengthMm`, and `sensorWidthMm`. This script reads that file and stamps each frame's EXR
header with the attribute names `host/py/lensed_host/exr.py` looks for (`cameraToWorld`, `focalLength`,
`cameraAperture`), using OpenImageIO's ImageBuf to add attributes without re-encoding the pixel data.

Run inside host/py, so OpenImageIO is importable:

    uv run python ../../tests/fixtures/sequences/stamp_camera.py ../../out/blender/dolly_lights/dolly_lights
"""

import glob
import json
import os
import re
import sys

import OpenImageIO as oiio


def main():
    prefix = sys.argv[1]
    cameras_path = f"{prefix}.cameras.json"
    with open(cameras_path, encoding="utf-8") as fh:
        cameras = json.load(fh)
    name = os.path.basename(prefix)
    pattern = re.compile(re.escape(name) + r"\.(\d+)\.exr$")
    count = 0
    for path in sorted(glob.glob(f"{prefix}.*.exr")):
        match = pattern.search(os.path.basename(path))
        if not match:
            continue
        frame_key = str(int(match.group(1)))
        cam = cameras.get(frame_key)
        if cam is None:
            print(f"no camera entry for frame {frame_key}, skipping {path}")
            continue
        buf = oiio.ImageBuf(path)
        if buf.has_error:
            raise RuntimeError(f"cannot open {path}: {buf.geterror()}")
        spec = buf.specmod()
        spec.attribute("cameraToWorld", oiio.TypeDesc("matrix"), tuple(float(v) for v in cam["cameraToWorld"]))
        spec.attribute("focalLength", float(cam["focalLengthMm"]))
        spec.attribute("cameraAperture", float(cam["sensorWidthMm"]))
        if not buf.write(path):
            raise RuntimeError(f"cannot write {path}: {buf.geterror()}")
        count += 1
    print(f"stamped {count} frames from {cameras_path}")


if __name__ == "__main__":
    main()
