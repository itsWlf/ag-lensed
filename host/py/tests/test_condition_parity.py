"""Parity of plugins/nuke/lensed_condition.py with core/conditionpresets.js on real lens files.

Skipped when Node or core/conditionpresets.js is not available.
"""

import copy
import importlib.util
import json
import os
import random
import shutil
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]
SCRIPT = Path(__file__).with_name("condition_parity.mjs")
MODULE_PATH = REPO_ROOT / "plugins" / "nuke" / "lensed_condition.py"

_spec = importlib.util.spec_from_file_location("lensed_condition", MODULE_PATH)
cond = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(cond)


def _node():
    """The Node executable: LENSED_NODE, else the path in a .lensed-node file at the repository root, else node on PATH."""
    local = REPO_ROOT / ".lensed-node"
    stored = local.read_text(encoding="utf-8").strip() if local.is_file() else None
    for candidate in (os.environ.get("LENSED_NODE"), stored, shutil.which("node")):
        if candidate and Path(candidate).is_file():
            return candidate
    return None


NODE = _node()
pytestmark = pytest.mark.skipif(
    NODE is None or not (REPO_ROOT / "core" / "conditionpresets.js").is_file(),
    reason="Node or core/conditionpresets.js not available",
)

LENSES = {
    "dgauss": "lenses/dgauss.50mm.json",
    "planar": "lenses/planar-1973.85mm.json",
    "patent-asphere": "lenses/patents/photo/CN108535851_Example01P.json",
    "thalia": "lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json",
    "signature": "lenses/lookalike/arri-signature/arri-signature.47mm.json",
}
SEEDS = [0, 1, 7, 123456, cond.CONDITION_SEED_MAX]
BUILDS = list(cond.BUILD_PRESETS)
WEARS = list(cond.WEAR_PRESETS)

# A small document with a missing glass, a missing semi diameter, a stop, an asphere, and an edge scatter block.
SYNTHETIC = {
    "lensed": 0,
    "name": "synthetic",
    "lens": {
        "surfaces": [
            {"type": "asphere", "radius": 30.0, "thickness": 3.0, "glass": {"n": 1.6, "v": 50.0}, "semiDiameter": 0.7},
            {"type": "sphere", "radius": -90.0, "thickness": 2.0, "glass": "air"},
            {"type": "stop", "radius": 0.0, "thickness": 5.0, "glass": "air", "semiDiameter": 5.0},
            {"type": "sphere", "radius": 0.0, "thickness": 4.0, "semiDiameter": 9.0},
            {"type": "asphere", "radius": 25.0, "thickness": 2.0, "glass": "N-BK7", "semiDiameter": 9.0},
            {"type": "sphere", "radius": -25.0, "thickness": 30.0, "glass": "air", "semiDiameter": 9.0, "edgeFinish": "inked"},
        ],
        "edgeFinish": None,
    },
    "edgeScatter": {"enabled": False, "strength": 0.3},
    "contamination": {"enabled": True, "front": {"dust": {"enabled": True, "level": 300, "seed": 40}}},
}


def _docs():
    """The documents the cases start from, by key."""
    docs = {key: json.loads((REPO_ROOT / rel).read_text(encoding="utf-8")) for key, rel in LENSES.items()}
    docs["synthetic"] = SYNTHETIC
    return docs


def _cases():
    """Step lists run on both implementations, each starting from a copy of a named document."""
    cases = []

    def add(case_id, doc, *steps):
        cases.append({"id": case_id, "doc": doc, "steps": [list(s) for s in steps]})

    for key in list(LENSES) + ["synthetic"]:
        for s in SEEDS:
            add(f"{key}-original-{s}", key, ("conditionSeed",), ("buildOf", s), ("wearOf", s), ("reseedCondition", s), ("buildOf", s), ("wearOf", s), ("conditionSeed",))
        for i, s in enumerate(SEEDS):
            t = SEEDS[(i + 1) % len(SEEDS)]
            for b in BUILDS:
                add(f"{key}-build-{b}-{s}", key, ("applyBuild", b, s), ("buildOf", s), ("buildOf", t), ("conditionSeed",), ("wearOf", s),
                    ("reseedCondition", t), ("buildOf", t), ("conditionSeed",))
            for w in WEARS:
                add(f"{key}-wear-{w}-{s}", key, ("applyWear", w, s), ("wearOf", s), ("wearOf", t), ("conditionSeed",), ("buildOf", s),
                    ("reseedCondition", t), ("wearOf", t), ("conditionSeed",))
        for s, t in ((0, 123456), (123456, cond.CONDITION_SEED_MAX), (cond.CONDITION_SEED_MAX, 1)):
            for b in BUILDS:
                for w in WEARS:
                    add(f"{key}-both-{b}-{w}-{s}", key, ("applyBuild", b, s), ("applyWear", w, s), ("conditionSeed",), ("buildOf", s), ("wearOf", s),
                        ("reseedCondition", t), ("buildOf", t), ("wearOf", t), ("conditionSeed",))
        preset = [("applyBuild", "standard", 7), ("applyWear", "worn", 7)]
        tail = [("buildOf", 7), ("wearOf", 7), ("conditionSeed",), ("reseedCondition", 123), ("buildOf", 123), ("wearOf", 123), ("conditionSeed",)]
        first = ["lens", "surfaces", 0]
        add(f"{key}-edit-irregularity", key, *preset, ("set", first + ["figure", "irregularityNm"], 99.5), *tail)
        add(f"{key}-edit-surface-finish", key, *preset, ("set", first + ["edgeFinish"], "ground"), *tail)
        add(f"{key}-edit-scatter-off", key, *preset, ("set", ["edgeScatter", "enabled"], False), *tail)
        add(f"{key}-edit-lens-finish", key, *preset, ("delete", ["lens", "edgeFinish"]), *tail)
        add(f"{key}-edit-figure-removed", key, *preset, ("delete", first + ["figure"]), *tail)
        add(f"{key}-edit-figure-seed", key, *preset, ("set", first + ["figure", "seed"], 2.5), *tail)
        add(f"{key}-edit-figure-flag", key, *preset, ("set", first + ["figure"], True), ("buildOf", 7), ("conditionSeed",), ("reseedCondition", 5))
        add(f"{key}-edit-dust-level", key, *preset, ("set", ["contamination", "front", "dust", "level"], 700), *tail)
        add(f"{key}-edit-dust-enabled-number", key, *preset, ("set", ["contamination", "front", "dust", "enabled"], 1), *tail)
        add(f"{key}-edit-contamination-off", key, *preset, ("set", ["contamination", "enabled"], False), *tail)
        add(f"{key}-edit-haze-on", key, *preset, ("set", ["contamination", "front", "haze"], {"enabled": True, "rmsNm": 2}), *tail)
        add(f"{key}-edit-front-missing", key, ("applyWear", "worn", 7), ("delete", ["contamination", "front"]), ("wearOf", 7), ("reseedCondition", 9))
        add(f"{key}-edit-contamination-null", key, ("set", ["contamination"], None), ("wearOf", 0), ("conditionSeed",), ("applyWear", "used", 3), ("wearOf", 3))
        add(f"{key}-unknown-build", key, ("applyBuild", "mint", 1))
        add(f"{key}-unknown-wear", key, ("applyWear", "mint", 1))
    return cases


DOCS = _docs()
CASES = _cases()


def _edit(doc, keys, value, remove):
    """Sets or deletes the value at a key path of a document."""
    obj = doc
    for key in keys[:-1]:
        obj = obj[key]
    if remove:
        if isinstance(obj, dict):
            obj.pop(keys[-1], None)
    else:
        obj[keys[-1]] = value


def _run_python(case):
    """Runs the steps of a case with lensed_condition and returns each step's result and the final document."""
    doc = copy.deepcopy(DOCS[case["doc"]])
    results = []
    ops = {
        "applyBuild": cond.apply_build, "buildOf": cond.build_of, "applyWear": cond.apply_wear,
        "wearOf": cond.wear_of, "conditionSeed": cond.condition_seed, "reseedCondition": cond.reseed_condition,
    }
    for op, *args in case["steps"]:
        try:
            if op == "set":
                _edit(doc, args[0], args[1], False)
            elif op == "delete":
                _edit(doc, args[0], None, True)
            else:
                results.append(ops[op](doc, *args))
        except (TypeError, ValueError) as err:
            return {"error": "TypeError" if isinstance(err, TypeError) else "Error", "results": results, "doc": doc}
    return {"results": results, "doc": doc}


def _canon(v):
    """A form of a JSON value that compares numbers by value, keeps booleans apart from numbers, and keeps key order."""
    if isinstance(v, bool) or v is None or isinstance(v, str):
        return v
    if isinstance(v, (int, float)):
        return ("number", float(v))
    if isinstance(v, list):
        return [_canon(x) for x in v]
    if isinstance(v, dict):
        return [("key", k, _canon(x)) for k, x in v.items()]
    raise TypeError(type(v))


def _unit_pairs():
    seeds = [0, 1, 2, 7, 1000, 123456, 2 ** 31 - 1, 2 ** 31, 2 ** 32 - 1, cond.CONDITION_SEED_MAX, cond.CONDITION_SEED_MAX + 1024, -1, -5, 2 ** 32, 2 ** 40 + 3, 1.5, -1.5]
    salts = [0, 1, 2, 3, 61, -1, 2 ** 31, 0x9E3779B9]
    pairs = [[s, t] for s in seeds for t in salts]
    rng = random.Random(11)
    pairs += [[rng.randrange(0, cond.CONDITION_SEED_MAX + 1), rng.choice([1, 2])] for _ in range(500)]
    return pairs


def _round_pairs():
    tricky = [0.05, 0.15, 0.25, 0.35, 0.45, 1.005, 1.015, 1.045, 2.675, 1.45, 8.345, 0.125, 0.375, 10.25, 1e-7, 5e-2, 123.456789,
              -0.05, -0.15, -2.675, -0.04, -0.0, 0.0, 9.95, 99.95, 0.5, 1.5, 2.5, 1e20 + 0.5, 4.35, 4.45, 7.85, 31.65]
    rng = random.Random(3)
    values = tricky + [rng.uniform(0, 200) for _ in range(300)] + [round(rng.uniform(0, 100), 3) + 0.05 for _ in range(300)]
    return [[v, d] for v in values for d in (1, 2)]


@pytest.fixture(scope="module")
def js():
    job = {"docs": DOCS, "cases": CASES, "unit": _unit_pairs(), "round": _round_pairs()}
    result = subprocess.run(
        [NODE, str(SCRIPT), str(REPO_ROOT)], input=json.dumps(job), capture_output=True, text=True, encoding="utf-8", timeout=300, check=False,
    )
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def test_constants(js):
    for name, value in js["constants"].items():
        assert _canon(getattr(cond, name)) == _canon(value), name


def test_unit(js):
    for (seed, salt), want in zip(_unit_pairs(), js["unit"]):
        assert cond.unit(seed, salt) == want, (seed, salt)


def test_round(js):
    for (v, digits), want in zip(_round_pairs(), js["round"]):
        assert cond.round_digits(v, digits) == want, (v, digits)


def test_is_air():
    assert cond.is_air("air") and cond.is_air(None)
    assert not cond.is_air("N-BK7") and not cond.is_air({"n": 1.5, "v": 60}) and not cond.is_air("")


def test_cases_cover_errors(js):
    assert any("error" in c for c in js["cases"])
    assert sum(1 for c in js["cases"] if "error" not in c) > 0.9 * len(CASES)


@pytest.mark.parametrize("index", range(len(CASES)), ids=[c["id"] for c in CASES])
def test_case(js, index):
    ours = _run_python(CASES[index])
    theirs = js["cases"][index]
    assert ours.get("error") == theirs.get("error")
    assert _canon(ours["results"]) == _canon(theirs["results"])
    assert _canon(ours["doc"]) == _canon(theirs["doc"])
