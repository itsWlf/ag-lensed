"""Compares the cold render outputs of two run_many_ofx.ps1 steps: python compare_outputs.py <step dir A> <step dir B>.

Each outputs/<k>.raw holds width and height as uint32, then RGBA float32 rows.
Prints, per instance, the largest absolute difference of r, g, b over the larger peak, and the count of values that differ.
"""

import os
import sys

import numpy as np


def read(path):
    with open(path, "rb") as fh:
        w, h = np.frombuffer(fh.read(8), dtype=np.uint32)
        data = np.frombuffer(fh.read(), dtype=np.float32).reshape(int(h), int(w), 4)
    return data[..., :3].astype(np.float64)


def main(a, b):
    names = sorted(set(os.listdir(os.path.join(a, "outputs"))) & set(os.listdir(os.path.join(b, "outputs"))), key=lambda n: int(n.split(".")[0]))
    worst = 0.0
    for name in names:
        x, y = read(os.path.join(a, "outputs", name)), read(os.path.join(b, "outputs", name))
        d = np.abs(x - y)
        peak = max(np.abs(x).max(), np.abs(y).max(), 1e-30)
        rel = d.max() / peak
        worst = max(worst, rel)
        print("%s largest difference %.3e of the peak %.3e, %d values differ, sums %.9g %.9g" % (name, rel, peak, int((d > 0).sum()), x.sum(), y.sum()))
    print("SUMMARY %d instances, largest difference over the peak %.3e" % (len(names), worst))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
