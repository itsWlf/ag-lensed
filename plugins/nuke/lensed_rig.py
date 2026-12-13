"""The rig a Lensed node renders with: its rig file under the rig overrides the node's tabs write.

Each setting changed on the node's tabs is a rig override, a JSON merge patch of rig fields on the inner plugin's Rig overrides parameter, so the node renders it at once and the script saves it; the rig file stays as it is.
A section's switch is the Group's own row knob (barrel_on, hood_on, ...), which the plugin folds into the rig after the overrides.
Defaults and presets come from lensed_rig_data.json, which tools/nuke_panel_data.mjs writes from core/.
"""

import copy
import json
import os

import nuke

import lensed_nuke as lnuke

with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "lensed_rig_data.json"), encoding="utf-8") as _fh:
    DATA = json.load(_fh)

# The rig fields whose switch is a row of the Group: rig path to the Group's knob.
ROW_KNOBS = {
    "lens.barrel.enabled": "barrel_on",
    "lens.hood.enabled": "hood_on",
    "starburst.enabled": "starburst_on",
    "glare.enabled": "glare_on",
    "edgeScatter.enabled": "edgeScatter_on",
}


# The valid range of each numeric rig field, {path: [lo, hi, integer]}, probed from core's validateRig by tools/nuke_panel_data.mjs; an array's numbers are path.i.
LIMITS = DATA.get("limits", {})
# The integer fields whose valid values have one gap, {path: [below, above]}: a value between the two is taken as the value above.
GAPS = DATA["panel"].get("gapFields", {})


def clamp(path, v):
    """A rig field's value kept to its valid range (LIMITS): a number clamped to its bounds and rounded when the field is an integer, and moved out of its gap (GAPS), an array of numbers element by element; anything else as it is."""
    if isinstance(v, list):
        return [clamp("%s.%d" % (path, i), x) for i, x in enumerate(v)]
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return v
    lim = LIMITS.get(path)
    if not lim:
        return v
    lo, hi, integer = lim
    if integer:
        v = int(round(v))
    if lo is not None and v < lo:
        v = int(lo) if integer else lo
    if hi is not None and v > hi:
        v = int(hi) if integer else hi
    gap = GAPS.get(path)
    if gap and gap[0] < v < gap[1]:
        v = int(gap[1]) if integer else gap[1]
    return v


def sanitize(group):
    """Clamps every number of the Group's overrides to its valid range, rewriting them when one was out of it; returns whether it changed them."""
    data = overrides(group)

    def walk(node, prefix):
        changed = False
        for key, v in list(node.items()):
            path = prefix + key
            if isinstance(v, dict):
                changed = walk(v, path + ".") or changed
            elif v is not None:
                c = clamp(path, v)
                if c != v:
                    node[key] = c
                    changed = True
        return changed

    if walk(data, ""):
        write_overrides(group, data)
        return True
    return False


def is_lensed(node):
    return node is not None and node.Class() == "Group" and node.knob("rig_file") is not None and lnuke._inner(node) is not None


def overrides(group):
    """The Group's rig overrides as a dict."""
    inner = lnuke._inner(group)
    if inner is None or inner.knob("rigOverrides") is None:
        return {}
    text = inner["rigOverrides"].value()
    try:
        data = json.loads(text) if text else {}
    except ValueError:
        return {}
    return data if isinstance(data, dict) else {}


def write_overrides(group, data):
    inner = lnuke._inner(group)
    if inner is None or inner.knob("rigOverrides") is None:
        raise RuntimeError("the plugin of this node has no Rig overrides parameter; update the Lensed plugin.")
    text = json.dumps(data, sort_keys=True, separators=(",", ":")) if data else ""
    if inner["rigOverrides"].value() != text:
        inner["rigOverrides"].setValue(text)
        # The node's tabs show the same fields, so they follow an edit made here or by a preset.
        if hasattr(lnuke, "sync_rig_knobs"):
            lnuke.sync_rig_knobs(group)


def rig_document(group):
    """The rig file the Group renders with, as a dict, or {}."""
    path = lnuke.rig_path(group)
    if not path or not os.path.isfile(path):
        return {}
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def _get(data, parts):
    for part in parts:
        if not isinstance(data, dict) or part not in data:
            return None
        data = data[part]
    return data


def _default(path):
    """The default of a rig field from lensed_rig_data.json: the section default whose key is the longest prefix of the path."""
    best = None
    for key in DATA["defaults"]:
        if path.startswith(key + ".") and (best is None or len(key) > len(best)):
            best = key
    if best is None:
        return None
    return _get(DATA["defaults"][best], path[len(best) + 1:].split("."))


# The rungs of depthOfField.quality, {quality: {field: value}}, the fields they set, and the quality and values of a depthOfField section that names no quality, from lensed_rig_data.json (core/rig.js DEPTH_OF_FIELD_RUNGS and normalizeRig).
DOF_RUNGS = dict((r["quality"], dict((k, v) for k, v in r.items() if k != "quality")) for r in DATA["depthOfFieldRungs"])
DOF_RUNG_FIELDS = tuple(k for k in DATA["depthOfFieldRungs"][0] if k != "quality")
DOF_LEGACY = DATA["depthOfFieldLegacy"]
# The quality that names no rung, the last choice of the Quality knob.
CUSTOM_QUALITY = next(f for f in DATA["panel"]["rigFields"] if f[2] == "depthOfField.quality")[5][-1]


def _merge_patch(target, patch):
    """A copy of target with a JSON merge patch applied (RFC 7386), as a render merges the overrides into the rig file."""
    if not isinstance(patch, dict):
        return copy.deepcopy(patch)
    out = dict(target) if isinstance(target, dict) else {}
    for key, v in patch.items():
        if v is None:
            out.pop(key, None)
        else:
            out[key] = _merge_patch(out.get(key), v)
    return out


def _is_rung(quality):
    return isinstance(quality, str) and quality in DOF_RUNGS


def dof_value(doc, ov, field):
    """The value depthOfField.quality or a field its rungs set renders with, as normalization of the rig file `doc` under the overrides `ov` gives it (depth_of_field_value of engine/lensed-ffi/src/rigfields.rs).
    A merged rig without the section takes the default section; a section that names no quality is custom with DOF_LEGACY's values for the fields it leaves out; a quality that names a rung sets its values."""
    holder = {}
    if isinstance(doc, dict) and doc.get("depthOfField") is not None:
        holder["depthOfField"] = doc["depthOfField"]
    if isinstance(ov, dict) and "depthOfField" in ov:
        holder = _merge_patch(holder, {"depthOfField": ov["depthOfField"]})
    section = holder.get("depthOfField")
    section = section if isinstance(section, dict) else None
    if section is None:
        quality = _default("depthOfField.quality")
    else:
        quality = section.get("quality")
        if quality is None:
            quality = DOF_LEGACY["quality"]
    if field == "quality":
        return quality
    if _is_rung(quality):
        return DOF_RUNGS[quality].get(field)
    if section is None:
        return _default("depthOfField." + field)
    if section.get(field) is not None:
        return section[field]
    if section.get("quality") is None and field in DOF_LEGACY["fields"]:
        return DOF_LEGACY["fields"][field]
    return _default("depthOfField." + field)


def dof_overrides(doc, ov, path, v):
    """The overrides `ov` with the depthOfField field `path` set to `v`, by the rules of the app's rig panel (merge_overrides of engine/lensed-ffi/src/rigfields.rs):
    a quality that names a rung removes the overrides of the fields it sets, so its values show and render; custom sets them to the values they showed;
    a field a rung sets, edited while the quality names a rung, makes the quality custom and keeps the other fields at the values they showed;
    and on a rig file without the section the overrides name the quality shown, since a section that names none renders as custom."""
    shown = dict((f, dof_value(doc, ov, f)) for f in DOF_RUNG_FIELDS)
    shown_quality = dof_value(doc, ov, "quality")
    data = copy.deepcopy(ov) if isinstance(ov, dict) else {}
    section = data.get("depthOfField")
    if not isinstance(section, dict):
        section = data["depthOfField"] = {}
    field = path[len("depthOfField."):]
    section[field] = v
    if field == "quality":
        for f in DOF_RUNG_FIELDS:
            if _is_rung(v):
                section.pop(f, None)
            elif shown[f] is not None:
                section[f] = shown[f]
    elif field in DOF_RUNG_FIELDS and _is_rung(shown_quality):
        section["quality"] = CUSTOM_QUALITY
        for f in DOF_RUNG_FIELDS:
            if f != field and shown[f] is not None:
                section[f] = shown[f]
    if not (isinstance(doc, dict) and doc.get("depthOfField") is not None) and section.get("quality") is None and shown_quality is not None:
        section["quality"] = shown_quality
    return data


def value(group, path, doc=None, ov=None):
    """The value a rig field renders with: the override, else the rig file's, else the default; depthOfField.quality and the fields its rungs set as dof_value gives them."""
    if path in ROW_KNOBS and group.knob(ROW_KNOBS[path]) is not None:
        return bool(group[ROW_KNOBS[path]].value())
    field = path[len("depthOfField."):] if path.startswith("depthOfField.") else None
    if field == "quality" or field in DOF_RUNG_FIELDS:
        return dof_value(rig_document(group) if doc is None else doc, overrides(group) if ov is None else ov, field)
    parts = path.split(".")
    for source in (overrides(group) if ov is None else ov, rig_document(group) if doc is None else doc):
        v = _get(source, parts)
        if v is not None:
            return v
    return _default(path)


def is_overridden(group, path, ov=None):
    return _get(overrides(group) if ov is None else ov, path.split(".")) is not None


def own_walls(group, doc=None):
    """The rig file's own wall list (lens.walls), or None when the barrel stands for the walls."""
    walls = _get(rig_document(group) if doc is None else doc, ["lens", "walls"])
    return walls if isinstance(walls, list) else None


def walls_set_aside(group, ov=None):
    """Whether the overrides set the rig file's own wall list aside (lens.walls null), so the barrel's walls take effect."""
    lens = (overrides(group) if ov is None else ov).get("lens")
    return isinstance(lens, dict) and "walls" in lens and lens["walls"] is None


def _barrel_walls(data, group):
    """Sets the rig file's own wall list aside in the overrides `data` when it has one, since a barrel edit only shows through the barrel's walls."""
    if own_walls(group) is not None:
        data.setdefault("lens", {})["walls"] = None


def set_value(group, path, v):
    """Sets a rig field: a row switch on the Group, any other field as an override.
    A barrel field edited while the rig file lists walls of its own also sets that list aside, since such a list overrides the barrel.
    A focus distance set while sensor.z is a number also sets sensor.z to "auto".
    A depthOfField field follows the rules of the quality (dof_overrides)."""
    if path in ROW_KNOBS and group.knob(ROW_KNOBS[path]) is not None:
        group[ROW_KNOBS[path]].setValue(bool(v))
        return
    v = clamp(path, v)
    if path.startswith("depthOfField."):
        write_overrides(group, dof_overrides(rig_document(group), overrides(group), path, v))
        return
    data = overrides(group)
    if path.startswith("lens.barrel."):
        _barrel_walls(data, group)
    # A focus distance set while the sensor plane is fixed also sets sensor.z to "auto", since only an automatic sensor plane focuses at sensor.focusDistanceMm (docs/schema/sensor.md).
    if path == "sensor.focusDistanceMm" and value(group, "sensor.z", None, data) != "auto":
        data.setdefault("sensor", {})["z"] = "auto"
    node = data
    parts = path.split(".")
    for part in parts[:-1]:
        if not isinstance(node.get(part), dict):
            node[part] = {}
        node = node[part]
    node[parts[-1]] = v
    if path == "lens.barrel.throat.enabled" and v:
        _throat_from_barrel(group, data)
    write_overrides(group, data)


def _throat_from_barrel(group, data):
    """Gives each field of the mount throat that neither the overrides nor the rig file set the barrel's value, so turning the throat's own settings on changes nothing until a field is edited."""
    doc = rig_document(group)
    throat = data["lens"]["barrel"]["throat"]
    for field in DATA["throatFields"]:
        if field in throat or _get(doc, ["lens", "barrel", "throat", field]) is not None:
            continue
        throat[field] = value(group, "lens.barrel." + field, doc, data)


def clear_value(group, path):
    """Removes a field's override, so it renders with the rig file's value again."""
    data = overrides(group)
    parts = path.split(".")
    chain = [data]
    for part in parts[:-1]:
        nxt = chain[-1].get(part)
        if not isinstance(nxt, dict):
            return
        chain.append(nxt)
    chain[-1].pop(parts[-1], None)
    for k in range(len(parts) - 2, -1, -1):
        if not chain[k + 1]:
            chain[k].pop(parts[k], None)
    write_overrides(group, data)


def clear_all(group):
    write_overrides(group, {})


def barrel_preset(group, doc=None, ov=None):
    """The name of the barrel preset the barrel's fields match, or None for custom; the barrel's switch is its row's, so it is left out."""
    for name, preset in DATA["barrelPresets"].items():
        if all(field == "enabled" or value(group, "lens.barrel." + field, doc, ov) == preset["values"][field] for field in DATA["barrelPresetFields"]):
            return name
    return None


def apply_barrel_preset(group, name):
    """Sets the barrel's fields to a preset as overrides, and the Barrel row to the preset's switch."""
    preset = DATA["barrelPresets"][name]["values"]
    data = overrides(group)
    _barrel_walls(data, group)
    barrel = data.setdefault("lens", {}).setdefault("barrel", {})
    for field in DATA["barrelPresetFields"]:
        if field != "enabled":
            barrel[field] = preset[field]
    write_overrides(group, data)
    if group.knob("barrel_on") is not None:
        group["barrel_on"].setValue(bool(preset["enabled"]))


def merged_rig(group):
    """The rig file with the overrides merged in (RFC 7386, as the engine merges them)."""
    def merge(target, patch):
        for key, v in patch.items():
            if v is None:
                target.pop(key, None)
            elif isinstance(v, dict):
                if not isinstance(target.get(key), dict):
                    target[key] = {}
                merge(target[key], v)
            else:
                target[key] = copy.deepcopy(v)
        return target
    return merge(copy.deepcopy(rig_document(group)), overrides(group))


def lensed_nodes():
    return [n for n in nuke.allNodes("Group") if is_lensed(n)]
