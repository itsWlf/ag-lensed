"""Checks of the Nuke node's depth of field quality (plugins/nuke/lensed_rig.py dof_value and dof_overrides) without Nuke.

lensed_rig imports nuke and lensed_nuke, which only Nuke provides, so both are stand in modules while it is imported.
The values the node shows are compared with the rig core/rig.js normalizeRig renders with, through Node; that check is skipped when Node is not available.
"""

import copy
import json
import os
import shutil
import subprocess
import sys
import types
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]
NUKE_DIR = REPO_ROOT / "plugins" / "nuke"


def _import_lensed_rig():
    saved = {name: sys.modules.get(name) for name in ("nuke", "lensed_nuke", "lensed_rig")}
    sys.modules["nuke"] = types.ModuleType("nuke")
    sys.modules["lensed_nuke"] = types.ModuleType("lensed_nuke")
    sys.modules.pop("lensed_rig", None)
    sys.path.insert(0, str(NUKE_DIR))
    try:
        import lensed_rig
        return lensed_rig
    finally:
        sys.path.remove(str(NUKE_DIR))
        for name, module in saved.items():
            if module is None:
                sys.modules.pop(name, None)
            else:
                sys.modules[name] = module


rig = _import_lensed_rig()
DEFAULT_QUALITY = rig.DATA["defaults"]["depthOfField"]["quality"]


def shown(doc, ov):
    """The quality and the rung fields the node shows, {field: value}."""
    return rig.dof_value(doc, ov, "quality"), {f: rig.dof_value(doc, ov, f) for f in rig.DOF_RUNG_FIELDS}


def with_field(values, field, v):
    out = dict(values)
    out[field] = v
    return out


def test_the_rungs_come_from_the_panel_data():
    qualities = [r["quality"] for r in rig.DATA["depthOfFieldRungs"]]
    assert qualities == ["preview", "low", "medium", "high", "full"]
    assert rig.CUSTOM_QUALITY == "custom"
    assert set(rig.DOF_RUNG_FIELDS) == {"mode", "bandPx", "nodePx", "pupilSamples", "maxConvRadiusPx", "exactThreshold", "exactBlurPx"}
    knobs = {f[2] for f in rig.DATA["panel"]["rigFields"]}
    assert {"depthOfField." + f for f in rig.DOF_RUNG_FIELDS} <= knobs
    assert rig.DOF_LEGACY["fields"] == rig.DOF_RUNGS["high"]


def test_a_quality_that_names_a_rung_shows_its_values():
    assert shown({}, {}) == (DEFAULT_QUALITY, rig.DOF_RUNGS[DEFAULT_QUALITY])
    assert shown({"depthOfField": {"quality": "medium", "bandPx": 3}}, {}) == ("medium", rig.DOF_RUNGS["medium"])
    assert shown({"depthOfField": {"quality": "custom", "bandPx": 3}}, {"depthOfField": {"quality": "full", "bandPx": 5}}) == ("full", rig.DOF_RUNGS["full"])
    assert shown({}, {"depthOfField": {"quality": "custom", "bandPx": 3}}) == ("custom", with_field(rig.DOF_RUNGS[DEFAULT_QUALITY], "bandPx", 3))
    assert shown({"depthOfField": {"enabled": True, "bandPx": 3}}, {}) == ("custom", with_field(rig.DOF_RUNGS["high"], "bandPx", 3))


def test_choosing_a_quality():
    ov = rig.dof_overrides({}, {"depthOfField": {"quality": "custom", "bandPx": 3}}, "depthOfField.quality", "medium")
    assert ov == {"depthOfField": {"quality": "medium"}}
    assert shown({}, ov) == ("medium", rig.DOF_RUNGS["medium"])
    ov = rig.dof_overrides({}, {"depthOfField": {"quality": "high"}}, "depthOfField.quality", "custom")
    assert shown({}, ov) == ("custom", rig.DOF_RUNGS["high"])
    doc = {"depthOfField": {"quality": "preview", "bandPx": 9}}
    ov = rig.dof_overrides(doc, {}, "depthOfField.quality", "custom")
    assert shown(doc, ov) == ("custom", rig.DOF_RUNGS["preview"])


def test_a_field_edited_by_hand_makes_the_quality_custom():
    ov = rig.dof_overrides({}, {}, "depthOfField.bandPx", 3)
    assert shown({}, ov) == ("custom", with_field(rig.DOF_RUNGS[DEFAULT_QUALITY], "bandPx", 3))
    doc = {"depthOfField": {"quality": "medium"}}
    ov = rig.dof_overrides(doc, {}, "depthOfField.mode", "full")
    assert shown(doc, ov) == ("custom", with_field(rig.DOF_RUNGS["medium"], "mode", "full"))
    ov = rig.dof_overrides({}, {"depthOfField": {"quality": "custom"}}, "depthOfField.exactBlurPx", 0)
    assert ov == {"depthOfField": {"quality": "custom", "exactBlurPx": 0}}
    # A field the rungs do not set keeps the quality shown.
    ov = rig.dof_overrides({}, {}, "depthOfField.enabled", True)
    assert ov == {"depthOfField": {"enabled": True, "quality": DEFAULT_QUALITY}}
    assert shown({}, ov) == (DEFAULT_QUALITY, rig.DOF_RUNGS[DEFAULT_QUALITY])
    legacy = {"depthOfField": {"bandPx": 3}}
    ov = rig.dof_overrides(legacy, {}, "depthOfField.enabled", True)
    assert ov == {"depthOfField": {"enabled": True}}
    assert shown(legacy, ov)[0] == "custom"


def test_the_fill_is_a_switch_on_the_dof_section_that_keeps_the_quality():
    row = next(f for f in rig.DATA["panel"]["rigFields"] if f[2] == "depthOfField.fill")
    assert row[:6] == ["Flare", "Depth of field", "depthOfField.fill", "Fill", "b", None]
    assert rig.DATA["defaults"]["depthOfField"]["fill"] is False
    ov = rig.dof_overrides({}, {}, "depthOfField.fill", True)
    assert ov == {"depthOfField": {"fill": True, "quality": DEFAULT_QUALITY}}
    assert shown({}, ov) == (DEFAULT_QUALITY, rig.DOF_RUNGS[DEFAULT_QUALITY])


def test_extend_edges_is_a_switch_on_the_dof_section_that_keeps_the_quality():
    row = next(f for f in rig.DATA["panel"]["rigFields"] if f[2] == "depthOfField.extendEdges")
    assert row[:6] == ["Flare", "Depth of field", "depthOfField.extendEdges", "Extend edges", "b", None]
    assert rig.DATA["defaults"]["depthOfField"]["extendEdges"] is True
    ov = rig.dof_overrides({}, {}, "depthOfField.extendEdges", False)
    assert ov == {"depthOfField": {"extendEdges": False, "quality": DEFAULT_QUALITY}}
    assert shown({}, ov) == (DEFAULT_QUALITY, rig.DOF_RUNGS[DEFAULT_QUALITY])


def test_use_depth_and_flat_depth_follow_enabled_and_keep_the_quality():
    rows = [f for f in rig.DATA["panel"]["rigFields"] if f[1] == "Depth of field"]
    assert [f[2] for f in rows[:3]] == ["depthOfField.enabled", "depthOfField.useDepth", "depthOfField.flatDepthMm"]
    assert rows[1][:6] == ["Flare", "Depth of field", "depthOfField.useDepth", "Use depth", "b", None]
    assert rows[2][:5] == ["Flare", "Depth of field", "depthOfField.flatDepthMm", "Flat depth (mm)", "f"]
    assert rig.DATA["defaults"]["depthOfField"]["useDepth"] is True
    assert rig.DATA["defaults"]["depthOfField"]["flatDepthMm"] == 3000
    ov = rig.dof_overrides({}, {}, "depthOfField.useDepth", False)
    assert ov == {"depthOfField": {"useDepth": False, "quality": DEFAULT_QUALITY}}
    ov = rig.dof_overrides({}, ov, "depthOfField.flatDepthMm", 1200.0)
    assert ov == {"depthOfField": {"useDepth": False, "flatDepthMm": 1200.0, "quality": DEFAULT_QUALITY}}
    assert shown({}, ov) == (DEFAULT_QUALITY, rig.DOF_RUNGS[DEFAULT_QUALITY])


def _node():
    """The Node executable: LENSED_NODE, else the path in a .lensed-node file at the repository root, else node on PATH."""
    local = REPO_ROOT / ".lensed-node"
    stored = local.read_text(encoding="utf-8").strip() if local.is_file() else None
    for candidate in (os.environ.get("LENSED_NODE"), stored, shutil.which("node")):
        if candidate and Path(candidate).is_file():
            return candidate
    return None


NODE = _node()

# The rig file's depthOfField section (None for none) and the overrides of each case.
CASES = [
    (None, {}),
    ({"quality": "high"}, {}),
    ({"enabled": True, "bandPx": 3, "nodePx": 64}, {}),
    ({"enabled": True, "bandPx": 3}, {"depthOfField": {"quality": "preview"}}),
    (None, {"depthOfField": {"quality": "custom", "exactBlurPx": 0}}),
    ({"quality": "custom", "maxConvRadiusPx": 128}, {"depthOfField": {"pupilSamples": 96}}),
    ({"quality": "medium", "bandPx": 3}, {"depthOfField": {"quality": None}}),
    (None, rig.dof_overrides({}, {}, "depthOfField.pupilSamples", 96)),
    (None, rig.dof_overrides({}, {}, "depthOfField.plateOverscan", 0.1)),
    (None, rig.dof_overrides({}, {}, "depthOfField.fill", True)),
    (None, rig.dof_overrides({}, {}, "depthOfField.extendEdges", False)),
    (None, rig.dof_overrides({}, {}, "depthOfField.useDepth", False)),
    (None, rig.dof_overrides({}, {}, "depthOfField.flatDepthMm", 1200.0)),
]

@pytest.mark.skipif(NODE is None, reason="Node not available")
def test_the_values_shown_are_those_the_rig_normalizes_to():
    lens = json.loads((REPO_ROOT / "lenses" / "dgauss.50mm.json").read_text(encoding="utf-8"))
    lens.pop("depthOfField", None)
    docs = []
    for section, ov in CASES:
        doc = copy.deepcopy(lens)
        if section is not None:
            doc["depthOfField"] = section
        docs.append((doc, ov))
    merged = [rig._merge_patch(doc, ov) for doc, ov in docs]
    script = (
        "import { readFileSync } from 'node:fs';"
        "const { normalizeRig } = await import(process.argv[1]);"
        "const docs = JSON.parse(readFileSync(0, 'utf8'));"
        "process.stdout.write(JSON.stringify(docs.map((d) => normalizeRig(d).depthOfField)));"
    )
    url = (REPO_ROOT / "core" / "rig.js").resolve().as_uri()
    env = dict(os.environ, LENSED_SKIP_GPU="1")
    out = subprocess.run([NODE, "--input-type=module", "-e", script, url], input=json.dumps(merged), capture_output=True, text=True, encoding="utf-8", env=env, check=True)
    for (doc, ov), want in zip(docs, json.loads(out.stdout)):
        quality, values = shown(doc, ov)
        assert quality == want["quality"], (doc.get("depthOfField"), ov)
        for field, v in values.items():
            assert v == want[field], (field, doc.get("depthOfField"), ov, v, want[field])
