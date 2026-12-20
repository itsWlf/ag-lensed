"""What the panel's controls and presets write: the quick controls against the effect's parameters, the merge patch, the
sensor noise and film grain presets, and the build and wear presets as rig overrides.

Run: uv run --no-project --with pytest python -I -m pytest plugins/ag/panel/tests
"""
import copy
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("LENSED_PANEL_DIR") or os.path.dirname(HERE))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "plugins", "nuke"))

import lensed_ag_rig as rig  # noqa: E402
import lensed_condition as cond  # noqa: E402

AG_H = os.path.join(REPO, "plugins", "ag", "ofx", "src", "lensed_ag.h")
FIELDS = os.path.join(REPO, "plugins", "ofx", "src", "lensed_fields.inc")


def _text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def _sensor():
    with open(os.path.join(REPO, "core", "sensorpresets.json"), encoding="utf-8") as f:
        return json.load(f)


def _rig(rel="dgauss.50mm.json"):
    with open(os.path.join(REPO, "lenses", rel), encoding="utf-8") as f:
        return json.load(f)


def test_quick_params_are_the_effects():
    """Each quick control names a parameter the effect defines, and each choice value the panel writes is one of its labels."""
    h = _text(AG_H)
    names = set(re.findall(r'const char \*const kParam\w+ = "([^"]+)"', h))
    names |= set(re.findall(r'\{\d+, "(rig_[A-Za-z0-9_]+)"', _text(FIELDS)))
    for q in rig.QUICK:
        assert q["param"] in names, q["param"]
    for p in rig.EFFECT_PRESETS:
        assert p["param"] in names
    labels = set(re.findall(r'"([^"]+)"', " ".join(re.findall(r"Labels\[[^\]]*\] = \{([^}]*)\}", h))))
    for _, value in rig.DEPTH_3D_SETTINGS + rig.CAMERA_FOLLOW_SETTINGS:
        if isinstance(value, str):
            assert value in labels, value
    for when in [q["when"] for q in rig.QUICK if q.get("when")]:
        for v in when[1]:
            assert v in labels, v
    for k in rig.FOCUS_NOTES:
        assert k in labels


def test_visible_and_coerce():
    q = rig.QUICK_BY_ID["focusDistance"]
    assert rig.visible(q, {"focusFrom": "Distance"})
    assert not rig.visible(q, {"focusFrom": "Rig"})
    assert rig.visible(rig.QUICK_BY_ID["fNumber"], {})
    assert rig.coerce(q, " 2500 ") == 2500.0
    assert rig.coerce(rig.QUICK_BY_ID["fNumber"], "200") == 64.0
    assert rig.coerce(rig.QUICK_BY_ID["fNumber"], 0.1) == 0.7
    assert rig.coerce(rig.QUICK_BY_ID["dof"], "true") is True
    assert rig.coerce(rig.QUICK_BY_ID["dof"], 0) is False
    for bad in ("abc", "nan"):
        try:
            rig.coerce(q, bad)
        except ValueError:
            continue
        raise AssertionError("coerce took %r" % bad)


def test_merge_patch():
    """RFC 7386: objects merge, null removes, anything else replaces; the target is not changed."""
    target = {"a": "b", "c": {"d": "e", "f": "g"}, "l": [1, 2]}
    keep = copy.deepcopy(target)
    out = rig.merge_patch(target, {"a": "z", "c": {"f": None}, "l": [3]})
    assert out == {"a": "z", "c": {"d": "e"}, "l": [3]}
    assert target == keep
    assert rig.merge_patch({"a": 1}, {"b": {"c": None}}) == {"a": 1, "b": {}}
    assert rig.merge_patch({"a": 1}, ["x"]) == ["x"]
    assert rig.parse_overrides("") == {} and rig.parse_overrides("  ") == {}
    assert rig.parse_overrides('{"a":1}') == {"a": 1}
    try:
        rig.parse_overrides("[1]")
    except ValueError:
        pass
    else:
        raise AssertionError("a list was taken as overrides")


def test_sensor_entries_match_the_nuke_node():
    """The panel's menus are the Nuke node's (lensed_rig_data.json, generated from core): same keys, labels, and fields."""
    with open(os.path.join(REPO, "plugins", "nuke", "lensed_rig_data.json"), encoding="utf-8") as f:
        nuke = json.load(f)["sensorPresets"]
    data = _sensor()
    for kind in ("grain", "noise"):
        mine = rig.sensor_entries(data, kind)
        theirs = nuke[kind]
        assert [(e["key"], e["label"], e["fields"]) for e in mine] == [(e["key"], e["label"], e["fields"]) for e in theirs]
        assert all(e["note"] for e in mine)
    assert len(rig.sensor_entries(data, "grain")) == 12 and len(rig.sensor_entries(data, "noise")) == 11


def test_sensor_preset_as_overrides():
    data = _sensor()
    entries = rig.sensor_entries(data, "grain")
    ov = {"lens": {"edgeFinish": "inked"}, "sensor": {"grain": {"gain": 2}}}
    out = rig.sensor_preset_overrides(ov, entries, "grain", "kodak-vision3-500t")
    assert out["sensor"]["grain"]["radiusUm"] == [0.1698, 0.1884, 0.5115]
    assert out["sensor"]["grain"]["enabled"] is True
    assert out["sensor"]["grain"]["gain"] == 2 and out["lens"] == {"edgeFinish": "inked"}
    assert "radiusUm" not in ov["sensor"]["grain"]
    assert rig.sensor_preset_overrides(ov, entries, "grain", "no-such-film") is None
    paths = rig.sensor_preset_paths(entries, "grain", "kodak-vision3-500t")
    assert paths == ["sensor.grain.radiusUm", "sensor.grain.enabled"]
    assert rig.overrides_hold(out, out, paths)
    assert not rig.overrides_hold(ov, out, paths)
    # Reading the fields back finds the preset; a field off by more than the tolerance is custom.
    assert rig.sensor_preset_of(entries, lambda p: rig.get_path(out, p)) == "kodak-vision3-500t"
    near = copy.deepcopy(out)
    near["sensor"]["grain"]["radiusUm"][2] += 1e-3
    assert rig.sensor_preset_of(entries, lambda p: rig.get_path(near, p)) == rig.CUSTOM
    noise = rig.sensor_entries(data, "noise")
    out = rig.sensor_preset_overrides({}, noise, "noise", noise[0]["key"])
    assert out["sensor"]["noise"]["enabled"] is True and out["sensor"]["photosite"]["fullWellElectrons"] == noise[0]["fields"]["sensor.photosite.fullWellElectrons"]
    assert rig.param_of_path("sensor.grain.radiusUm") == "rig_sensor_grain_radiusUm"


def test_build_and_wear_as_overrides():
    """A build quality and a wear level written as overrides make the merged rig read as that preset, keep other overrides,
    and leave the rig file alone."""
    base = _rig()
    keep = copy.deepcopy(base)
    ov = {"iris": {"fNumber": 4}}
    seed = rig.condition_seed(cond, rig.merge_patch(base, ov))
    assert rig.condition_of(cond, rig.merge_patch(base, ov), seed)[0] == "perfect"
    out, paths = rig.condition_overrides(cond, base, ov, build="standard")
    merged = rig.merge_patch(base, out)
    assert rig.condition_of(cond, merged, seed)[0] == "standard"
    assert out["iris"] == {"fNumber": 4}
    assert out["lens"]["edgeFinish"] == "inked" and out["edgeScatter"]["enabled"] is True
    assert "lens.surfaces" in paths and "edgeScatter.enabled" in paths
    assert base == keep
    out2, paths2 = rig.condition_overrides(cond, base, out, wear="worn")
    merged2 = rig.merge_patch(base, out2)
    assert rig.condition_of(cond, merged2, seed) == ("standard", "worn")
    assert merged2["contamination"]["enabled"] is True and paths2 == ["contamination"]
    # back to perfect: the surface override goes, so the rig file's surfaces show again
    out3, _ = rig.condition_overrides(cond, base, out2, build="perfect")
    assert "surfaces" not in out3.get("lens", {})
    assert rig.condition_of(cond, rig.merge_patch(base, out3), seed) == ("perfect", "worn")
    try:
        rig.condition_overrides(cond, {"name": "no lens"}, {}, build="standard")
    except ValueError:
        pass
    else:
        raise AssertionError("a rig without a lens took a build")


def test_build_on_another_lens_never_keeps_the_old_surfaces():
    """A build written while the overrides still hold another lens's surface list (the effect has not dropped it yet) is made
    from the new rig file's own surfaces."""
    a, b = _rig("dgauss.50mm.json"), _rig("biogon-1951.21mm.json")
    ov_a, _ = rig.condition_overrides(cond, a, {}, build="standard")
    out, _ = rig.condition_overrides(cond, b, ov_a, build="standard")
    got = out["lens"]["surfaces"]
    assert len(got) == len(b["lens"]["surfaces"]) != len(a["lens"]["surfaces"])
    assert [s.get("radius") for s in got] == [s.get("radius") for s in b["lens"]["surfaces"]]
    seed = rig.condition_seed(cond, rig.merge_patch(a, ov_a))
    assert rig.condition_of(cond, rig.merge_patch(b, out), seed)[0] == "standard"
