"""Rig tabs of the Lensed Group (lensed_nuke.py): the rig field knobs of the tabs, the Contamination section, and their presets, edited as rig overrides.

Import lensed_nuke, which holds every name of this module, not this module.
"""

import math
import re

import nuke

import lensed_nuke as lnuke


def _choice_label(choice):
    """The label a choice of a rig field shows: its label when it is {value, label}, else its value as text."""
    return choice["label"] if isinstance(choice, dict) else str(choice)


def _choice_value(choice):
    """The rig value of a choice of a rig field."""
    return choice["value"] if isinstance(choice, dict) else choice


def _choice_label_of(spec, value):
    """The label of the choice of a rig field that holds `value`, or the value as text when none does."""
    choices = lnuke._rig_data()[spec] if isinstance(spec, str) else spec
    for c in choices:
        if _choice_value(c) == value:
            return _choice_label(c)
    return str(value)


def log_slider(spec):
    """Whether a float rig field's slider is logarithmic: a range above 0 of more than two decades."""
    return spec[0] > 0 and spec[1] / spec[0] > 1e2


def _add_rig_fields(group, tab, headers=True, sections=None):
    """The rig fields of a tab (RIG_FIELDS, placed by panel_place) under their section headers, or without headers for the Lensed tab, whose fields sit in its Lens section.
    With sections given, only the fields of those sections are added."""
    log_flag = getattr(nuke, "LOG", None)
    section = None
    for field_tab, field_section, path, label, kind, spec, tip, factor in lnuke.RIG_FIELDS:
        field_tab, field_section = lnuke.panel_place(field_tab, field_section, path)
        if field_tab != tab or (sections is not None and field_section not in sections):
            continue
        if field_section != section:
            section = field_section
            if headers:
                lnuke._section(group, "div_rig_" + re.sub(r"\W", "_", tab + "_" + section).lower(), section)
        name = lnuke.rig_knob(path)
        if kind == "b":
            knob = nuke.Boolean_Knob(name, label)
            knob.setFlag(nuke.STARTLINE)
        elif kind == "c":
            choices = lnuke._rig_data()[spec] if isinstance(spec, str) else spec
            knob = nuke.Enumeration_Knob(name, label, [_choice_label(c) for c in choices])
        elif kind == "rgb":
            knob = nuke.Color_Knob(name, label)
        elif kind == "i":
            knob = nuke.Int_Knob(name, label)
            knob.setRange(*spec)
        elif kind == "i2":
            knob = nuke.Array_Knob(name, label, 2)
            knob.setRange(*spec)
        else:
            knob = nuke.Double_Knob(name, label)
            knob.setRange(*spec)
            if log_flag and log_slider(spec):
                knob.setFlag(log_flag)
        knob.setTooltip("%s (%s)." % (tip, path))
        group.addKnob(knob)
        if kind == "a":
            # A number or automatic: the auto switch sits beside the number.
            auto = nuke.Boolean_Knob(name + "_auto", "auto")
            auto.clearFlag(nuke.STARTLINE)
            auto.setTooltip(lnuke.AUTO_FIELDS[path][1])
            group.addKnob(auto)


# ---- Fields that are a number or automatic ----

def auto_field_value(group, path, doc=None, ov=None):
    """The value a field of kind a renders with: an override of null leaves the rig file's number out, so the field is automatic; else as lensed_rig.value gives it."""
    import lensed_rig
    ov = lensed_rig.overrides(group) if ov is None else ov
    node = ov
    parts = path.split(".")
    for part in parts[:-1]:
        node = node.get(part) if isinstance(node, dict) else None
    if isinstance(node, dict) and parts[-1] in node and node[parts[-1]] is None:
        return None
    return lensed_rig.value(group, path, doc, ov)


def _is_auto(v):
    return v is None or v == "auto"


def auto_number(group, path, doc=None, ov=None):
    """The number a field of kind a shows while it is automatic, or None when the node cannot work it out.
    The barrel radius is the stop's semi diameter; an active area size is the sensor's, its height at the frame's aspect; the hood opening clears the frame corner by the margin at the focal length of the lens's tags."""
    import lensed_rig
    doc = lensed_rig.rig_document(group) if doc is None else doc
    ov = lensed_rig.overrides(group) if ov is None else ov
    merged = lensed_rig._merge_patch(doc, ov)
    surfaces = ((merged.get("lens") or {}).get("surfaces")) or []
    if path == "iris.barrelRadius":
        stop = next((s for s in surfaces if isinstance(s, dict) and s.get("type") == "stop"), None)
        return float(stop["semiDiameter"]) if stop and isinstance(stop.get("semiDiameter"), (int, float)) else None
    width = float(lensed_rig.value(group, "sensor.width", doc, ov) or 36.0)
    height = _frame_height(group, width)
    if path in ("sensor.activeArea.widthMm", "sensor.activeArea.heightMm"):
        return width if path.endswith("widthMm") else height
    if path == "lens.hood.openingRadiusMm" and surfaces and isinstance(surfaces[0].get("semiDiameter"), (int, float)):
        efl = lnuke.focus_constants(group, doc)[0]
        length = float(lensed_rig.value(group, "lens.hood.lengthMm", doc, ov) or 0.0)
        margin = math.radians(float(lensed_rig.value(group, "lens.hood.marginDeg", doc, ov) or 0.0))
        theta = math.atan(math.hypot(width / 2.0, height / 2.0) / efl)
        return float(surfaces[0]["semiDiameter"]) + length * math.tan(min(theta + margin, math.radians(89.0)))
    return None


def _frame_height(group, width):
    """The sensor height the plugin renders with for a sensor width on the Source's format (frame_sensor_height of engine/lensed-core/src/sensor.rs): the lens's nominal squeeze for a desqueezed plate, square pixels for a squeezed one.
    Without the plugin's export it is the width at the format's aspect."""
    source = group.input(0)
    fmt = source.format() if source is not None else nuke.root().format()
    cols, rows = max(1, fmt.width()), max(1, fmt.height())
    # The node's Plate choice, or on Auto a plate of pixel aspect above 1.01 is a squeezed anamorphic plate, as the plugin reads its input.
    choice = group["plate_squeeze"].value() if group.knob("plate_squeeze") is not None else "Auto"
    squeezed = choice == "Squeezed anamorphic" or (choice == "Auto" and fmt.pixelAspect() > 1.01)
    height = lnuke.frame_sensor_height(group, width, cols, rows, squeezed)
    return height if height is not None else width * rows / float(cols)


def _last_vertex(group):
    """The z of the last surface vertex of the rig the Group renders with, in mm."""
    import lensed_rig
    surfaces = (lensed_rig.merged_rig(group).get("lens") or {}).get("surfaces") or []
    return sum(float(s.get("thickness") or 0.0) for s in surfaces[:-1] if isinstance(s, dict))


def _auto_changed(group, name):
    """An auto knob switched on makes its field automatic; switched off, the field takes the number its knob shows.
    A sensor z knob that holds no number behind the last surface gives the last vertex plus the focal length of the lens's tags."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    path = lnuke._AUTO_KNOBS[name]
    knob = group[lnuke.rig_knob(path)]
    try:
        if group[name].value():
            lensed_rig.set_value(group, path, lnuke.AUTO_FIELDS[path][0])
        else:
            v = _auto_number_for(group, path, float(knob.value()))
            if v is None:
                v = _last_vertex(group) + lnuke.focus_constants(group)[0]
            lensed_rig.set_value(group, path, v)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
    _sync_rig_fields(group)


def _auto_number_for(group, path, v):
    """The number a field of kind a takes from its knob's value `v`, or None for a sensor z that is not behind the last surface."""
    if path == "iris.barrelRadius":
        stop = auto_number(group, path)
        return max(v, stop) if stop is not None else v
    if path == "sensor.z":
        return v if v > _last_vertex(group) else None
    return v


# ---- Contamination ----

_CONTAMINATION_KNOBS = {lnuke.contamination_knob(path): (path, kind) for path, _, kind, _ in lnuke.CONTAMINATION_FIELDS}


def _contamination_value(group, path, doc, ov):
    import lensed_rig
    v = lensed_rig.value(group, path, doc, ov)
    if v is None:
        parts = path.split(".")
        v = lnuke._rig_value(lnuke._rig_data()["defaults"]["contamination"], ".".join(parts[1:]))
    return v


def contamination_preset(group, doc=None, ov=None):
    """The contamination preset the Group's rig matches, clean when every component is off, or custom (contaminationPresetOf in core/contaminationpresets.js)."""
    import lensed_rig
    doc = lensed_rig.rig_document(group) if doc is None else doc
    ov = lensed_rig.overrides(group) if ov is None else ov
    data = lnuke._rig_data()
    fields = data["contaminationPresetFields"]
    sides = ("front", "rear")
    value = lambda side, kind, field: _contamination_value(group, "contamination.%s.%s.%s" % (side, kind, field), doc, ov)
    if not any(value(side, kind, "enabled") for side in sides for kind in fields):
        return "clean"
    for name, preset in data["contaminationPresets"].items():
        if name == "clean":
            continue
        same = True
        for side in sides:
            for kind, names in fields.items():
                want = preset["values"][side][kind]
                if not want["enabled"]:
                    same = same and not value(side, kind, "enabled")
                else:
                    same = same and all(value(side, kind, f) == want[f] for f in names)
        if same:
            return name
    return lnuke.CUSTOM_PRESET


def _preset_label(name):
    preset = lnuke._rig_data()["contaminationPresets"].get(name)
    return preset["label"] if preset else lnuke.CUSTOM_PRESET


def _sync_contamination(group):
    """Sets the Contamination knobs to the rig the Group renders with, its rig file under its overrides."""
    if group.knob("contamination_preset") is None or lnuke._inner(group) is None:
        return
    try:
        import lensed_rig
        doc = lensed_rig.rig_document(group)
        ov = lensed_rig.overrides(group)
    except Exception:
        return
    lnuke._SYNCING[0] += 1
    try:
        for name, (path, kind) in _CONTAMINATION_KNOBS.items():
            v = _contamination_value(group, path, doc, ov)
            if v is None or group.knob(name) is None:
                continue
            lnuke._set_if_changed(group[name], bool(v) if kind == "b" else int(v) if kind == "i" else float(v))
        lnuke._set_if_changed(group["contamination_preset"], _preset_label(contamination_preset(group, doc, ov)))
    finally:
        lnuke._SYNCING[0] -= 1


def _contamination_field_changed(group, name):
    """A Contamination field set on the panel becomes a rig override; switching a component on also shows the Contamination layer row."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    path, kind = _CONTAMINATION_KNOBS[name]
    v = group[name].value()
    v = bool(v) if kind == "b" else int(v) if kind == "i" else float(v)
    try:
        lensed_rig.set_value(group, path, v)
        if kind == "b" and v:
            lensed_rig.set_value(group, "contamination.enabled", True)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
        return
    if kind == "b" and v and group.knob("contamination_on") is not None:
        group["contamination_on"].setValue(True)
    _sync_contamination(group)


def _contamination_preset_chosen(group):
    """Sets both elements' preset fields as rig overrides (withContaminationPreset in core/contaminationpresets.js) and the Contamination layer row to whether the preset draws anything; custom changes nothing."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    data = lnuke._rig_data()
    label = group["contamination_preset"].value()
    name = next((n for n, p in data["contaminationPresets"].items() if p["label"] == label), None)
    if name is None:
        _sync_contamination(group)
        return
    preset = data["contaminationPresets"][name]["values"]
    ov = lensed_rig.overrides(group)
    section = ov.setdefault("contamination", {})
    section["enabled"] = True
    for side in ("front", "rear"):
        for kind, fields in data["contaminationPresetFields"].items():
            part = section.setdefault(side, {}).setdefault(kind, {})
            for field in fields:
                part[field] = preset[side][kind][field]
    try:
        lensed_rig.write_overrides(group, ov)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
        return
    if group.knob("contamination_on") is not None:
        group["contamination_on"].setValue(name != "clean")
    _sync_contamination(group)


# ---- Sensor presets ----

# Relative tolerance within which a rig's value matches a preset's (PRESET_MATCH_TOLERANCE of core/sensorpresets.js).
SENSOR_PRESET_TOLERANCE = 1e-6


def _same_preset_value(a, b):
    """Whether a rig value equals a preset value: numbers within SENSOR_PRESET_TOLERANCE, lists element by element, others exactly (sameValue of core/sensorpresets.js)."""
    if isinstance(b, (list, tuple)):
        return isinstance(a, (list, tuple)) and len(a) == len(b) and all(_same_preset_value(x, y) for x, y in zip(a, b))
    if isinstance(b, bool) or isinstance(a, bool):
        return isinstance(a, bool) and isinstance(b, bool) and a == b
    if isinstance(b, (int, float)):
        return isinstance(a, (int, float)) and abs(a - b) <= SENSOR_PRESET_TOLERANCE * max(1.0, abs(b))
    return a == b


def sensor_preset(group, kind, doc=None, ov=None):
    """The key of the first grain or noise preset whose fields the Group's rig matches, or custom (presetOf of core/sensorpresets.js)."""
    for entry in lnuke._rig_data()["sensorPresets"][kind]:
        if all(_same_preset_value(_rig_field_value(group, path, doc, ov), want) for path, want in entry["fields"].items()):
            return entry["key"]
    return lnuke.CUSTOM_PRESET


def _sensor_preset_label(kind, key):
    entry = next((e for e in lnuke._rig_data()["sensorPresets"][kind] if e["key"] == key), None)
    return entry["label"] if entry else lnuke.CUSTOM_PRESET


def _sync_sensor_presets(group, doc=None, ov=None):
    """Sets the Grain preset and Noise preset knobs to the presets the rig matches."""
    for kind in ("grain", "noise"):
        knob = group.knob(kind + "_preset")
        if knob is not None:
            lnuke._set_if_changed(knob, _sensor_preset_label(kind, sensor_preset(group, kind, doc, ov)))


def _sensor_preset_chosen(group, kind):
    """Sets the fields of the chosen grain or noise preset as rig overrides and switches its layer row on (applyPreset of core/sensorpresets.js); custom changes nothing."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    label = group[kind + "_preset"].value()
    entry = next((e for e in lnuke._rig_data()["sensorPresets"][kind] if e["label"] == label), None)
    if entry is None:
        _sync_rig_fields(group)
        return
    ov = lensed_rig.overrides(group)
    for path, v in entry["fields"].items():
        node = ov
        parts = path.split(".")
        for part in parts[:-1]:
            if not isinstance(node.get(part), dict):
                node[part] = {}
            node = node[part]
        node[parts[-1]] = list(v) if isinstance(v, list) else v
    try:
        lensed_rig.write_overrides(group, ov)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
        return
    if group.knob(kind + "_on") is not None:
        group[kind + "_on"].setValue(True)
    _sync_rig_fields(group)


def _has_zoom(doc):
    """True when the rig file has lens.zoom, whatever the overrides say."""
    return isinstance(doc, dict) and isinstance(doc.get("lens"), dict) and doc["lens"].get("zoom") is not None


def _rig_field_value(group, path, doc, ov):
    """A rig field as the Group renders it: its override, else the rig file's, else the schema default (lensed_rig_data.json)."""
    import lensed_rig
    return lensed_rig.value(group, path, doc, ov)


def _sync_rig_fields(group):
    """Sets the knobs of the rig fields and the barrel preset to the rig the Group renders with, its rig file under its overrides."""
    if group.knob("rig_iris_fNumber") is None or lnuke._inner(group) is None:
        return
    try:
        import lensed_rig
        doc = lensed_rig.rig_document(group)
        ov = lensed_rig.overrides(group)
    except Exception:
        return
    lnuke._SYNCING[0] += 1
    try:
        for name, (path, kind, spec, factor) in lnuke._RIG_KNOBS.items():
            knob = group.knob(name)
            v = _rig_field_value(group, path, doc, ov)
            # The Zoom knob is enabled only for a lens with lens.zoom; the render ignores it for any other.
            if knob is not None and path == lnuke.ZOOM_PATH:
                knob.setEnabled(_has_zoom(doc))
            if kind == "a":
                if knob is not None:
                    _sync_auto_field(group, name, path, knob, doc, ov)
                continue
            if knob is None or v is None:
                continue
            # A knob that animates keeps its keys or expression: a set would key it at the current frame.
            if lnuke.per_frame(knob):
                continue
            if kind == "b":
                lnuke._set_if_changed(knob, bool(v))
            elif kind == "c":
                # A value that is none of the choices, written by hand in the rig file, leaves the knob as it is.
                label = _choice_label_of(spec, v)
                if label in knob.values():
                    lnuke._set_if_changed(knob, label)
            elif kind == "i2":
                if isinstance(v, (list, tuple)) and len(v) == 2 and [int(round(x)) for x in knob.value()] != [int(x) for x in v]:
                    knob.setValue([float(x) for x in v])
            elif kind == "rgb":
                if isinstance(v, (list, tuple)) and len(v) == 3 and [round(x, 9) for x in knob.value()] != [round(float(x), 9) for x in v]:
                    knob.setValue([float(x) for x in v])
            elif kind == "i":
                lnuke._set_if_changed(knob, int(v))
            else:
                lnuke._set_if_changed(knob, float(v) * factor)
        # The read only Squeeze shows the rig file's nominal squeeze (LensedLensSqueeze of the plugin).
        squeeze_knob = group.knob("lens_squeeze")
        if squeeze_knob is not None:
            import lensed_nuke_focus
            squeeze = lensed_nuke_focus.lens_squeeze(doc)
            if squeeze is not None:
                lnuke._set_if_changed(squeeze_knob, squeeze)
        # With the iris mechanism on, normalization sets the rotation and the roundness from the blades (docs/schema/iris.md), so their knobs do not edit, as in the app's rig panel.
        mechanism = bool(_rig_field_value(group, "iris.mechanism.enabled", doc, ov))
        for path in ("iris.rotation", "iris.roundness"):
            knob = group.knob(lnuke.rig_knob(path))
            if knob is not None:
                knob.setEnabled(not mechanism)
        if group.knob("walls_info") is not None:
            own = lensed_rig.own_walls(group, doc)
            if own is None:
                text = "<font color=#9ab>The walls are the barrel's, from the fields below.</font>"
            elif lensed_rig.walls_set_aside(group, ov):
                text = "<font color=#9ab>The walls are the barrel's: the lens's own list of %d walls is set aside. Reset to lens on the Lensed tab brings it back.</font>" % len(own)
            else:
                text = "<font color=#e0a13a>The lens lists %d walls of its own, which the barrel fields below do not change. Editing a barrel field switches to the barrel's walls.</font>" % len(own)
            lnuke._set_if_changed(group["walls_info"], text)
        if group.knob("rig_barrel_preset") is not None:
            name = lensed_rig.barrel_preset(group, doc, ov)
            label = lnuke._rig_data()["barrelPresets"][name]["label"] if name else lnuke.CUSTOM_PRESET
            lnuke._set_if_changed(group["rig_barrel_preset"], label)
        _sync_sensor_presets(group, doc, ov)
        lnuke._update_focus_preview(group)
        lnuke._wire_depth(group)
    finally:
        lnuke._SYNCING[0] -= 1


def _sync_auto_field(group, name, path, knob, doc, ov):
    """Sets the number knob and the auto knob of a field of kind a: the number knob holds the rig's number, or while automatic the number auto_number works out and is disabled."""
    v = auto_field_value(group, path, doc, ov)
    auto = _is_auto(v)
    shown = auto_number(group, path, doc, ov) if auto else v
    if isinstance(shown, (int, float)) and not isinstance(shown, bool):
        lnuke._set_if_changed(knob, float(shown))
    knob.setEnabled(not auto)
    switch = group.knob(name + "_auto")
    if switch is not None:
        lnuke._set_if_changed(switch, auto)


def sync_rig_knobs(group):
    """Brings every knob that shows a rig field (the tabs' fields, the barrel preset, and contamination) in line with the rig file and its overrides."""
    # An override out of its field's valid range fails every render, so it is clamped here.
    if not lnuke._SYNCING[0] and lnuke._inner(group) is not None:
        try:
            import lensed_rig
            lensed_rig.sanitize(group)
        except Exception:
            pass
    _sync_rig_fields(group)
    _sync_contamination(group)
    lnuke.sync_condition(group)
    lnuke.enable_row_knobs(group)


def reset_to_lens(group):
    """Removes every rig override of the node, so the tabs show and render the lens's own settings again."""
    import lensed_rig
    try:
        lensed_rig.clear_all(group)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
    sync_rig_knobs(group)


def _rig_field_changed(group, name):
    """A rig field set on the node becomes a rig override."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    path, kind, spec, factor = lnuke._RIG_KNOBS[name]
    knob = group[name]
    # A lens without lens.zoom has no zoom position to override.
    if path == lnuke.ZOOM_PATH and not _has_zoom(lensed_rig.rig_document(group)):
        _sync_rig_fields(group)
        return
    if kind == "b":
        v = bool(knob.value())
    elif kind == "c":
        choices = lnuke._rig_data()[spec] if isinstance(spec, str) else spec
        v = next((_choice_value(c) for c in choices if _choice_label(c) == knob.value()), knob.value())
    elif kind == "rgb":
        v = [float(x) for x in knob.value()]
    elif kind == "i2":
        v = [int(round(x)) for x in knob.value()]
    elif kind == "i":
        v = int(knob.value())
    elif kind == "a":
        v = _auto_number_for(group, path, float(knob.value()))
        if v is None:
            nuke.message("Lensed: %s takes a z behind the last surface." % lnuke.field_label(path))
            _sync_rig_fields(group)
            return
    else:
        v = float(knob.value()) / factor
    try:
        lensed_rig.set_value(group, path, v)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
    _sync_rig_fields(group)


def _barrel_preset_chosen(group):
    """Sets the barrel's fields to the chosen preset as rig overrides, and the Barrel row to its switch."""
    if lnuke._SYNCING[0]:
        return
    import lensed_rig
    label = group["rig_barrel_preset"].value()
    name = next((n for n, p in lnuke._rig_data()["barrelPresets"].items() if p["label"] == label), None)
    if name is not None:
        try:
            lensed_rig.apply_barrel_preset(group, name)
        except RuntimeError as exc:
            nuke.message("Lensed: %s" % exc)
    _sync_rig_fields(group)
