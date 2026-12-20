"""What the panel's controls and presets write on the Lensed effect, as plain data and functions.

Plain Python with no Autograph or Qt import, so it is tested outside Autograph (tests/test_rig.py).

- QUICK: the quick controls, each one of the effect's parameters.
- The barrel and contamination presets are the effect's own choice parameters (barrelPreset, contaminationPreset), set by
  label as in the Inspector.
- The sensor noise and film grain presets (core/sensorpresets.json, as the standalone app and the Nuke node have them) and
  the lens's build quality and wear level (core/conditionpresets.js, through its Python port plugins/nuke/lensed_condition.py)
  have no parameter on the effect: the panel writes them into the effect's rig overrides (a JSON merge patch over the rig
  file), as the Nuke node does, in one write.
"""
import copy
import json

CUSTOM = "custom"

# The quick controls: id, the effect's parameter, the kind of control, the label, and when it shows.
# number: minimum, maximum, decimals. A control with `when` shows only while that control holds one of the values.
QUICK = [
    {"id": "dof", "param": "rig_depthOfField_enabled", "kind": "bool", "label": "Depth of field"},
    {"id": "quality", "param": "rig_depthOfField_quality", "kind": "choice", "label": "Quality"},
    {"id": "blurResolution", "param": "blurResolution", "kind": "choice", "label": "Blur resolution"},
    {"id": "focusFrom", "param": "focusFrom", "kind": "choice", "label": "Focus from"},
    {"id": "focusDistance", "param": "focusDistance", "kind": "number", "label": "Focus (mm)", "min": 1.0, "max": 1e9, "decimals": 0,
     "when": ("focusFrom", ("Distance",))},
    {"id": "focusDepth", "param": "focusDepth", "kind": "number", "label": "Focus depth (mm)", "min": 1.0, "max": 1e9, "decimals": 0,
     "when": ("focusFrom", ("Depth",))},
    {"id": "focusDepthValue", "param": "focusDepthValue", "kind": "number", "label": "Focus depth value", "min": -1e9, "max": 1e9, "decimals": 3,
     "when": ("focusFrom", ("Depth value",))},
    {"id": "fNumber", "param": "rig_iris_fNumber", "kind": "number", "label": "f-number", "min": 0.7, "max": 64.0, "decimals": 2},
    {"id": "camera", "param": "camera", "kind": "choice", "label": "Camera"},
    {"id": "followFNumber", "param": "cameraFollowFNumber", "kind": "bool", "label": "Follow f-number",
     "when": ("camera", ("Follow composition camera",))},
    {"id": "followFov", "param": "cameraFollowFov", "kind": "bool", "label": "Follow field of view",
     "when": ("camera", ("Follow composition camera",))},
    {"id": "alpha", "param": "alpha", "kind": "choice", "label": "Alpha"},
    # Shown in the Depth section: how the Depth input is read.
    {"id": "depthUnit", "param": "depthUnit", "kind": "choice", "label": "Depth unit", "section": "depth"},
    {"id": "depthKind", "param": "depthKind", "kind": "choice", "label": "Distance", "section": "depth"},
]
QUICK_BY_ID = {q["id"]: q for q in QUICK}

# What the focus modes without a number of their own take the focus from, for the line under Focus from.
FOCUS_NOTES = {
    "Rig": "The lens's own focus distance (Inspector: the rig's Focus distance).",
    "Point": "The depth under Focus point: drag its handle in the viewer.",
    "Camera": "The composition camera's focus distance, in 3D units of Scene scale.",
}

# The effect's preset choices.
EFFECT_PRESETS = [
    {"id": "barrel", "param": "barrelPreset", "label": "Barrel"},
    {"id": "contamination", "param": "contaminationPreset", "label": "Contamination"},
]

# The parameters the depth routes set, with the values they take (the 3D render's).
DEPTH_3D_SETTINGS = [("depthUnit", "Autograph 3D units"), ("depthKind", "From the camera")]
CAMERA_FOLLOW_SETTINGS = [("camera", "Follow composition camera"), ("cameraFollowFov", True)]


def param_of_path(path):
    """The effect's parameter of a rig field: rig_ and the dotted path with underscores (sensor.grain.radiusUm -> rig_sensor_grain_radiusUm)."""
    return "rig_" + path.replace(".", "_")


def visible(control, values):
    """Whether a quick control shows with these values of the others."""
    when = control.get("when")
    if not when:
        return True
    return values.get(when[0]) in when[1]


def coerce(control, value):
    """A value from the panel as the parameter takes it; ValueError for text that is not a number."""
    kind = control["kind"]
    if kind == "bool":
        if isinstance(value, str):
            return value.strip().lower() in ("1", "true", "on", "yes")
        return bool(value)
    if kind == "number":
        x = float(str(value).strip()) if isinstance(value, str) else float(value)
        if x != x:
            raise ValueError("not a number")
        return min(max(x, control["min"]), control["max"])
    return str(value)


# ---------------------------------------------------------------------- JSON merge patch (RFC 7386)
def merge_patch(target, patch):
    """A copy of target with a merge patch applied, as a render merges the overrides into the rig file."""
    if not isinstance(patch, dict):
        return copy.deepcopy(patch)
    out = copy.deepcopy(target) if isinstance(target, dict) else {}
    for key, v in patch.items():
        if v is None:
            out.pop(key, None)
        else:
            out[key] = merge_patch(out.get(key), v)
    return out


def parse_overrides(text):
    """The effect's Rig overrides text as a dict; empty text is no overrides. ValueError for text that is not a JSON object."""
    if not text or not str(text).strip():
        return {}
    doc = json.loads(text)
    if not isinstance(doc, dict):
        raise ValueError("the rig overrides are not a JSON object")
    return doc


def dump_overrides(ov):
    return json.dumps(ov, separators=(",", ":"), sort_keys=False) if ov else ""


def get_path(doc, path):
    o = doc
    for k in path.split("."):
        if not isinstance(o, dict) or k not in o:
            return None
        o = o[k]
    return o


def set_path(doc, path, value):
    keys = path.split(".")
    o = doc
    for k in keys[:-1]:
        if not isinstance(o.get(k), dict):
            o[k] = {}
        o = o[k]
    o[keys[-1]] = list(value) if isinstance(value, (list, tuple)) else value


# ---------------------------------------------------------------------- sensor noise and film grain
PRESET_TOLERANCE = 1e-6


def sensor_entries(data, kind):
    """The menu entries of one kind ('grain' or 'noise') of core/sensorpresets.json: key, label, note, fields (presetEntries of core/sensorpresets.js)."""
    section = (data or {}).get(kind)
    if not section:
        return []
    out = []
    if kind == "grain":
        for p in section.get("presets", []):
            g = (p.get("published") or {}).get("granularity") or []
            value = str(g[0]) if g and all(v == g[0] for v in g) else ", ".join(str(v) for v in g) + " (RGB)"
            src = (p.get("sources") or [{}])[0]
            note = "%s %s, %s, %s: RMS granularity %s, %s." % (p.get("maker", ""), p.get("label", ""), p.get("kind", ""), ", ".join(p.get("formats") or []),
                                                               value, src.get("publication") or src.get("title") or "")
            out.append({"key": p["id"], "label": p["label"], "note": note, "fields": p["fields"]})
        return out
    for p in section.get("presets", []):
        settings = p.get("settings") or []
        for s in settings:
            pub = s.get("published") or {}
            note = "%s in the %s %s, %s micrometer pixels: read noise %s e-, saturation %s e- (EMVA 1288)." % (
                p.get("sensor", ""), p.get("camera", ""), p.get("model", ""), p.get("pixelPitchUm", ""),
                pub.get("temporalDarkNoiseElectrons"), pub.get("saturationElectrons"))
            several = len(settings) > 1
            out.append({"key": "%s/%s" % (p["id"], s["id"]) if several else p["id"],
                        "label": "%s, %s" % (p["label"], s["label"]) if several else p["label"],
                        "note": note, "fields": s["fields"]})
    return out


def _same(a, b):
    if isinstance(b, (list, tuple)):
        return isinstance(a, (list, tuple)) and len(a) == len(b) and all(_same(x, y) for x, y in zip(a, b))
    if isinstance(b, bool) or isinstance(a, bool):
        return isinstance(a, bool) and isinstance(b, bool) and a == b
    if isinstance(b, (int, float)):
        return isinstance(a, (int, float)) and abs(a - b) <= PRESET_TOLERANCE * max(1.0, abs(b))
    return a == b


def sensor_preset_of(entries, read_field):
    """The key of the first entry whose every field reads the same (read_field(path) -> value), else custom."""
    for e in entries:
        if all(_same(read_field(path), want) for path, want in e["fields"].items()):
            return e["key"]
    return CUSTOM


def sensor_preset_overrides(ov, entries, kind, key):
    """The overrides with a sensor preset written in: its fields, and its section switched on (applyPreset). None for an unknown key."""
    entry = next((e for e in entries if e["key"] == key), None)
    if entry is None:
        return None
    out = copy.deepcopy(ov)
    for path, value in entry["fields"].items():
        set_path(out, path, value)
    set_path(out, "sensor.%s.enabled" % kind, True)
    return out


def sensor_preset_paths(entries, kind, key):
    """The rig paths a sensor preset writes, to read back."""
    entry = next((e for e in entries if e["key"] == key), None)
    if entry is None:
        return []
    return list(entry["fields"]) + ["sensor.%s.enabled" % kind]


# ---------------------------------------------------------------------- build quality and wear level
def condition_seed(cond, doc, fallback=1):
    seed = None
    try:
        seed = cond.condition_seed(doc) if doc.get("lens") else None
    except (TypeError, KeyError, AttributeError):
        seed = None
    return int(seed if seed is not None else fallback)


def condition_of(cond, doc, seed):
    """(build, wear) the rig matches, custom for none (sync_condition of plugins/nuke/lensed_nuke_condition.py)."""
    def matched(fn):
        try:
            return fn(doc, seed)
        except (TypeError, KeyError, AttributeError):
            return CUSTOM
    if not isinstance(doc, dict) or not doc.get("lens"):
        return CUSTOM, CUSTOM
    return matched(cond.build_of), matched(cond.wear_of)


def condition_overrides(cond, base, ov, build=None, wear=None, seed=None):
    """The overrides with a build quality or a wear level written against the rig file `base` (_write of lensed_nuke_condition.py):
    the surface list and rim finish and the edge scatter switch, or the contamination. Returns (overrides, paths written)."""
    if not isinstance(base, dict) or not base.get("lens"):
        raise ValueError("the rig has no lens")
    if seed is None:
        seed = condition_seed(cond, merge_patch(base, ov))
    if build is not None and isinstance(ov.get("lens"), dict):
        # A build is made from the rig file's own surfaces: a surface list or rim finish in the overrides (a build of this or
        # another lens) is replaced, never built on.
        ov = copy.deepcopy(ov)
        ov["lens"].pop("surfaces", None)
        ov["lens"].pop("edgeFinish", None)
        if not ov["lens"]:
            ov.pop("lens")
    doc = merge_patch(base, ov)
    if not isinstance(doc, dict) or not doc.get("lens"):
        raise ValueError("the rig has no lens")
    after = copy.deepcopy(doc)
    data = copy.deepcopy(ov)
    paths = []
    if build is not None:
        cond.apply_build(after, build, seed)
        if not isinstance(data.get("lens"), dict):
            data["lens"] = {}
        lens = data["lens"]
        if after["lens"]["surfaces"] != (base.get("lens") or {}).get("surfaces"):
            lens["surfaces"] = after["lens"]["surfaces"]
        else:
            lens.pop("surfaces", None)
        if "edgeFinish" in after["lens"]:
            lens["edgeFinish"] = after["lens"]["edgeFinish"]
        elif "edgeFinish" in (base.get("lens") or {}):
            lens["edgeFinish"] = None
        else:
            lens.pop("edgeFinish", None)
        if not lens:
            data.pop("lens", None)
        if (after.get("edgeScatter") or {}).get("enabled"):
            data.setdefault("edgeScatter", {})["enabled"] = True
            paths.append("edgeScatter.enabled")
        paths += ["lens.surfaces", "lens.edgeFinish"]
    if wear is not None:
        cond.apply_wear(after, wear, seed)
        if after.get("contamination") is not None:
            data["contamination"] = after["contamination"]
            paths.append("contamination")
    return data, paths


def overrides_hold(read_ov, want_ov, paths):
    """Whether the overrides read back hold what was written at each path (a path the patch removes reads as absent)."""
    for path in paths:
        if not _same_json(get_path(read_ov, path), get_path(want_ov, path)):
            return False
    return True


def _same_json(a, b):
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(_same_json(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(_same_json(x, y) for x, y in zip(a, b))
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b or a == b and type(a) is type(b)
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= 1e-9 * max(1.0, abs(b))
    return a == b
