"""Generates small synthetic EXR plate sequences for testing source extraction and tracking.

Writes luminance mode plates (bare R, G, B, no position pass) with the sidecar's own EXR writer
(lensed_host.exr.write), so files are byte for byte what the sidecar can read back.

Two scenes:

- "edge_light": one light moving at constant angular speed across the frame and out past the right edge, for
  exercising sources.track carrying a source that has left the frame (docs/TRACKING.md).
- "twenty_lights": twenty lights of varied brightness, two of them on paths that cross near the middle of the
  sequence, for exercising tracking identity through a crossing (docs/TRACKING.md rule 7, merging) with more
  emitters than a single light.

Run from host/py so the lensed_host package and OpenImageIO are importable:

    uv run python ../../tests/fixtures/sequences/make_synthetic.py --out ../../out/synthetic --width 320 --height 180 --frames 30
    uv run python ../../tests/fixtures/sequences/make_synthetic.py --out . --width 16 --height 12 --frames 4 --tiny

`--tiny` also shortens the file prefix to mark the fixtures as regression sized, not full renders.
"""

import argparse
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "host" / "py"))
from lensed_host import exr  # noqa: E402

FIRST_FRAME = 1001


def disk(width, height, cx, cy, radius, intensity, color):
    """Adds one soft disk light (a 1 px feather past `radius`) to RGB planes in place, clipped to the frame."""
    x0 = max(0, int(cx - radius - 2))
    x1 = min(width, int(cx + radius + 2) + 1)
    y0 = max(0, int(cy - radius - 2))
    y1 = min(height, int(cy + radius + 2) + 1)
    if x1 <= x0 or y1 <= y0:
        return None
    xs = np.arange(x0, x1)
    ys = np.arange(y0, y1)
    gx, gy = np.meshgrid(xs, ys)
    d = np.hypot(gx - cx, gy - cy)
    falloff = np.clip(radius + 1.0 - d, 0.0, 1.0)
    return (x0, x1, y0, y1, falloff * intensity, color)


def render(width, height, background, lights):
    """lights: list of (cx, cy, radius, intensity, (r, g, b)). Returns R, G, B float32 (height, width)."""
    r = np.full((height, width), background, dtype=np.float32)
    g = np.full((height, width), background, dtype=np.float32)
    b = np.full((height, width), background, dtype=np.float32)
    for cx, cy, radius, intensity, color in lights:
        hit = disk(width, height, cx, cy, radius, intensity, color)
        if hit is None:
            continue
        x0, x1, y0, y1, mask, (cr, cg, cb) = hit
        r[y0:y1, x0:x1] += mask * cr
        g[y0:y1, x0:x1] += mask * cg
        b[y0:y1, x0:x1] += mask * cb
    return r, g, b


def write_sequence(out_dir, name, width, height, frame_count, scene):
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    paths = []
    for i in range(frame_count):
        t = i / max(1, frame_count - 1)
        lights = scene(t, width, height)
        r, g, b = render(width, height, 0.02, lights)
        frame = FIRST_FRAME + i
        path = out_dir / f"{name}.{frame:04d}.exr"
        exr.write(str(path), {"R": r, "G": g, "B": b}, {
            "lensed:scene": name,
            "lensed:frame": frame,
            "lensed:generator": "tests/fixtures/sequences/make_synthetic.py",
        })
        paths.append(path)
    return paths


def scene_edge_light(width, height):
    """One light crossing the right edge at constant speed, y held at mid frame."""
    def at(t, w, h):
        cx = (0.30 + 1.35 * t) * w
        cy = 0.50 * h
        radius = max(1.5, 0.018 * w)
        intensity = 60.0
        return [(cx, cy, radius, intensity, (1.0, 0.95, 0.85))]
    return at


def scene_twenty_lights(width, height, seed=20260109):
    """Twenty lights of varied brightness; two move on paths that cross near the middle of the sequence."""
    rng = np.random.default_rng(seed)
    n_static = 18
    sx = rng.uniform(0.08, 0.92, n_static)
    sy = rng.uniform(0.08, 0.92, n_static)
    intensity = rng.uniform(3.0, 150.0, n_static + 2)
    radius_frac = rng.uniform(0.008, 0.02, n_static + 2)
    hue = rng.uniform(0.85, 1.0, (n_static + 2, 3))

    def at(t, w, h):
        lights = []
        for i in range(n_static):
            cx, cy = sx[i] * w, sy[i] * h
            r = max(1.2, radius_frac[i] * w)
            lights.append((cx, cy, r, intensity[i], tuple(hue[i])))
        # Two crossing paths: one left to right, one top to bottom, meeting at frame center at t = 0.5.
        cx_a, cy_a = (0.15 + 0.70 * t) * w, 0.50 * h
        cx_b, cy_b = 0.50 * w, (0.15 + 0.70 * t) * h
        ra = max(1.2, radius_frac[n_static] * w)
        rb = max(1.2, radius_frac[n_static + 1] * w)
        lights.append((cx_a, cy_a, ra, intensity[n_static], tuple(hue[n_static])))
        lights.append((cx_b, cy_b, rb, intensity[n_static + 1], tuple(hue[n_static + 1])))
        return lights
    return at


SCENES = {"edge_light": scene_edge_light, "twenty_lights": lambda w, h: scene_twenty_lights(w, h)}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", default=".", help="output directory; one subfolder per scene is created inside it")
    ap.add_argument("--width", type=int, default=320)
    ap.add_argument("--height", type=int, default=180)
    ap.add_argument("--frames", type=int, default=30)
    ap.add_argument("--scenes", nargs="*", default=list(SCENES), choices=list(SCENES))
    ap.add_argument("--tiny", action="store_true", help="name output folders '<scene>_tiny' instead of '<scene>'")
    args = ap.parse_args()

    for name in args.scenes:
        scene = SCENES[name](args.width, args.height)
        folder = f"{name}_tiny" if args.tiny else name
        paths = write_sequence(Path(args.out) / folder, name, args.width, args.height, args.frames, scene)
        print(f"{folder}: {len(paths)} frames, {args.width}x{args.height}, {paths[0]} .. {paths[-1]}")


if __name__ == "__main__":
    main()
