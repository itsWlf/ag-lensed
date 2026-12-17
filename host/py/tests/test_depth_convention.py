"""Depth from (docs/SCENE.md, Depth from): depth.depth_reading, the conversion, the statistics, the old scene rule, and a convention's channels, against tests/fixtures/depth_conventions.json, which plate.rs and the page run as well."""

import json
import math
from pathlib import Path

import numpy as np
import pytest

from lensed_host import depth, exr

FIXTURE = json.loads((Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "depth_conventions.json").read_text(encoding="utf-8"))


def _number(v):
    return {"inf": math.inf, "-inf": -math.inf, "nan": math.nan}[v] if isinstance(v, str) else float(v)


def _options(s):
    return {
        "from": s.get("from", "auto"),
        "unit_mm": depth.DEPTH_UNITS[s.get("unit", "m")],
        "inverse": s.get("inverse", False),
        "normalized": s.get("normalized", False),
        "near": s.get("near"),
        "far": s.get("far"),
        "white_near": s.get("whiteNear", False),
    }


@pytest.mark.parametrize("case", FIXTURE["readings"], ids=[c["name"] for c in FIXTURE["readings"]])
def test_every_reading_case_resolves_as_the_fixture_says(case):
    stats = case["stats"] and {k: _number(v) if k != "finite" else v for k, v in case["stats"].items()}
    r = depth.depth_reading(_options(case["settings"]), list(case["attributes"].items()), case["channel"], stats)
    want = case["expect"]
    assert r["convention"] == want["convention"]
    assert r["encoding"] == want["encoding"]
    assert r["white_near"] == want["whiteNear"]
    assert r["unit_mm"] == depth.DEPTH_UNITS[want["unit"]]
    assert r["confident"] == want["confident"]
    assert depth.reading_ready(r) == want["ready"]
    assert r["readout"] == want["readout"]


@pytest.mark.parametrize("case", FIXTURE["conversions"], ids=[c["name"] for c in FIXTURE["conversions"]])
def test_every_conversion_case_gives_the_fixture_depths(case):
    g = case["reading"]
    r = {"encoding": g["encoding"], "white_near": g.get("whiteNear", False), "unit_mm": depth.DEPTH_UNITS[g["unit"]], "near": g.get("near"), "far": g.get("far")}
    got = depth.depth_mm_of(r, [_number(v) for v in case["values"]])
    want = np.array([math.inf if w is None else w for w in case["expect"]], dtype=np.float32)
    np.testing.assert_array_equal(got, want)


@pytest.mark.parametrize("case", FIXTURE["stats"], ids=[c["name"] for c in FIXTURE["stats"]])
def test_every_stats_case_summarizes_the_finite_values(case):
    got = depth.depth_stats(np.array([_number(v) for v in case["values"]], dtype=np.float32))
    want = case["expect"] and {"finite": case["expect"]["finite"], "min": float(case["expect"]["min"]), "max": float(case["expect"]["max"])}
    assert got == want


@pytest.mark.parametrize("case", FIXTURE["from"], ids=[c["name"] for c in FIXTURE["from"]])
def test_the_old_scene_rule_picks_custom_for_any_explicit_reading(case):
    assert depth.depth_from(case["depth"]) == case["expect"]


@pytest.mark.parametrize("case", FIXTURE["channels"], ids=[c["name"] for c in FIXTURE["channels"]])
def test_a_convention_looks_for_its_channels_first(case):
    got = depth.find_layer_channel(case["parts"], case["prefix"], case["named"], case["from"])
    assert got == (tuple(case["expect"]) if case["expect"] is not None else None)


def _write(path, depth_name, value, attributes=None):
    h, w = 3, 4
    planes = {c: np.full((h, w), 0.5, np.float32) for c in "RGB"}
    planes[depth_name] = np.full((h, w), value, np.float32)
    exr.write(path, planes, metadata=attributes or {})


def _depth_at(path, spec):
    body = {"kind": "layers", "depth": {"layers": [{"path": str(path)}], **spec}, "u": 0.5, "v": 0.5}
    return depth.sample(body, None, lambda text, f: text)["depthMm"]


def test_files_read_with_the_reading_auto_resolves(tmp_path):
    blender, unreal, vray = tmp_path / "blender.exr", tmp_path / "unreal.exr", tmp_path / "vray.exr"
    _write(blender, "Depth.Z", 4.0, {"Software": "Blender 5.2.3 LTS"})
    _write(unreal, "FinalImageMovieRenderQueue_WorldDepth.R", 250.0, {"unreal/camera/FinalImage/focalDistance": "1"})
    _write(vray, "VRayZDepth.R", 0.5)
    assert _depth_at(blender, {"depthFrom": "auto", "depthUnit": "ft"}) == 4000.0
    assert _depth_at(unreal, {}) == 2500.0
    assert _depth_at(unreal, {"depthUnit": "m", "depthInverse": False}) == 2500.0
    assert _depth_at(unreal, {"depthUnit": "mm"}) == 250.0
    with pytest.raises(ValueError, match=r"vray\.exr: Auto: V-Ray, normalized: enter near and far$"):
        _depth_at(vray, {})
    assert _depth_at(vray, {"depthNear": 1, "depthFar": 9}) == 5000.0
    assert _depth_at(vray, {"depthFrom": "custom", "depthNormalized": True, "depthWhiteNear": True, "depthNear": 1, "depthFar": 9, "depthUnit": "cm"}) == 50.0
    assert _depth_at(blender, {"depthFrom": "custom", "depthInverse": True}) == 250.0
    assert _depth_at(blender, {"depthFrom": "nuke", "depthUnit": "cm"}) == 2.5
    answer = depth.evidence({"depth": {"layers": [{"path": str(unreal)}, {"path": str(blender), "depth": 3}, {"path": str(tmp_path / "none.exr")}]}}, lambda text, f: text)
    first, second, third = answer["layers"]
    assert first["channel"] == "FinalImageMovieRenderQueue_WorldDepth.R"
    assert first["stats"] == {"finite": 12, "min": 250.0, "max": 250.0}
    assert "unreal/camera/FinalImage/focalDistance" in first["attributes"]
    assert (second["channel"], second["stats"]) == (None, None)
    assert "error" in third
