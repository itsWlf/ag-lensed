"""Best guess position and color channels per render engine preset.

Channel names may be qualified as `part/channel`, as returned by `exr.info`.
A channel name splits into a part, a layer (everything before the last dot), and a component (after the last dot).
Channels that share a part and a layer form a group.
A group is a candidate when its tail (the layer, or the part when there is no layer) matches a preset name.
Matching is case insensitive and ignores characters other than letters and digits.
A preset name matches a tail exactly, or as a suffix of the tail when the preset name has four or more characters.
When no preset name matches, color falls back to the first group with red, green, and blue components that is not the position, then to a lone luminance channel `Y` repeated three times.
"""

import re

POSITION_COMPONENTS = (("x", "y", "z"), ("r", "g", "b"), ("red", "green", "blue"))
COLOR_COMPONENTS = (("r", "g", "b"), ("red", "green", "blue"), ("x", "y", "z"))

# Preset names are listed in priority order.
# The empty string matches channels with no part and no layer, such as bare R, G, B.
PRESETS = {
    "vray": {
        "position": ("vraysamplerinfo", "samplerinfo", "pointworld", "pworld", "worldposition"),
        "color": ("", "rgba", "rgb", "rgbcolor", "beauty"),
    },
    "karma": {
        "position": ("p", "pworld", "worldposition"),
        "color": ("cd", "c", "beauty", "rgba", ""),
    },
    "arnold": {
        "position": ("p", "pworld", "position"),
        "color": ("rgba", "", "beauty", "rgb"),
    },
    "generic": {
        "position": ("p", "pworld", "pw", "worldposition", "position", "pointworld", "samplerinfo", "wp"),
        "color": ("", "rgba", "rgb", "beauty", "c", "cd", "color", "rgbcolor", "combined"),
    },
}


def _normalize(text):
    return re.sub(r"[^0-9a-z]", "", text.lower())


def _split(name):
    """Split a channel name into (part, layer, component)."""
    part, _, rest = name.rpartition("/")
    layer, _, component = rest.rpartition(".")
    return part, layer, component


def groups(names):
    """Group channel names by part and layer.

    Returns a list of dicts with `part`, `layer`, `tail`, and `components` (normalized component to channel name), in input order.
    """
    found = {}
    for name in names:
        part, layer, component = _split(name)
        key = (part, layer)
        if key not in found:
            tail = layer.rpartition(".")[2] if layer else part
            found[key] = {"part": part, "layer": layer, "tail": _normalize(tail), "components": {}}
        found[key]["components"].setdefault(_normalize(component), name)
    return list(found.values())


def _matches(tail, preset_name):
    if tail == preset_name:
        return True
    return len(preset_name) >= 4 and tail.endswith(preset_name)


def _pick(all_groups, preset_names, component_sets, exclude=()):
    for preset_name in preset_names:
        for group in all_groups:
            if not _matches(group["tail"], preset_name):
                continue
            for components in component_sets:
                if all(c in group["components"] for c in components):
                    picked = [group["components"][c] for c in components]
                    if not set(picked) & set(exclude):
                        return picked
    return None


def guess(names, preset="generic"):
    """Return best guess position and color channels for a list of channel names.

    The result is `{"preset", "position", "color"}` where position and color are lists of three channel names or None.
    """
    if preset not in PRESETS:
        raise ValueError(f"preset must be one of {sorted(PRESETS)}, got {preset!r}")
    table = PRESETS[preset]
    all_groups = groups(names)
    position = _pick(all_groups, table["position"], POSITION_COMPONENTS)
    color = _pick(all_groups, table["color"], COLOR_COMPONENTS, exclude=position or ())
    if color is None:
        color = _fallback_color(all_groups, position or ())
    return {"preset": preset, "position": position, "color": color}


def _fallback_color(all_groups, exclude):
    """First group with red, green, and blue components outside `exclude`, else a lone `Y` channel repeated three times, else None."""
    for group in all_groups:
        for components in COLOR_COMPONENTS[:2]:
            if all(c in group["components"] for c in components):
                picked = [group["components"][c] for c in components]
                if not set(picked) & set(exclude):
                    return picked
    for group in all_groups:
        if not group["layer"] and "y" in group["components"] and "x" not in group["components"]:
            name = group["components"]["y"]
            return [name, name, name]
    return None
