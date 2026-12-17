"""The depth channel rule (docs/SCENE.md, Depth channel): depth.find_depth_channel against the cases of tests/fixtures/depth_channels.json, which plate.rs and the page run as well."""

import json
from pathlib import Path

import numpy as np
import pytest

from lensed_host import depth, exr

CASES = json.loads((Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "depth_channels.json").read_text(encoding="utf-8"))["cases"]


@pytest.mark.parametrize("case", CASES, ids=[c["name"] for c in CASES])
def test_the_rule_finds_the_depth_channel(case):
    got = depth.find_depth_channel(case["parts"], case["prefix"], case["named"])
    want = tuple(case["expect"]) if case["expect"] is not None else None
    assert got == want


def test_a_blender_multilayer_file_reads_its_view_layer_depth(tmp_path):
    h, w = 3, 4
    planes = {
        "ViewLayer.Combined.R": np.full((h, w), 0.5, np.float32),
        "ViewLayer.Combined.G": np.full((h, w), 0.5, np.float32),
        "ViewLayer.Combined.B": np.full((h, w), 0.5, np.float32),
        "ViewLayer.Depth.Z": np.full((h, w), 3.0, np.float32),
        "ViewLayer.Mist.Z": np.full((h, w), 0.25, np.float32),
        "ViewLayer.Position.Z": np.full((h, w), 9.0, np.float32),
    }
    path = tmp_path / "blender.exr"
    exr.write(path, planes)
    _, depth_mm, _ = depth.read_layer(path)
    np.testing.assert_allclose(depth_mm, 3000.0)
    del planes["ViewLayer.Depth.Z"]
    flat = tmp_path / "flat.exr"
    exr.write(flat, planes)
    with pytest.raises(ValueError, match=r"no depth channel \(looked for ViewLayer\.Combined\.Z, Z, depth\.Z, depth, or a depth layer such as Depth\.Z\)"):
        depth.read_layer(flat)
