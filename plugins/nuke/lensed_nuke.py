"""Nuke panel around the Lensed OpenFX plugin (plugins/ofx).

create() builds a Group named Lensed that wraps one OFXorg.lensed.lens_v0 node.
The Group's panel holds the controls of the app's quick panel (host/web/panes/quickbar.js), in its order:
Lens, a dropdown of the bundle's lens library, the lens's facts, and the Open in Lensed button; a lens edited in the app shows as Edited in Lensed until a library lens is chosen;
Look, a switch between the result and the input alone, Exposure, and the Flare tint, with the Output and Ghost resolution a comp also needs;
Sources, one of Plate (sources extracted from the plate at the Threshold), 3D (the lights of the 3D scene on the Scene input), Manual (one source dragged in the Viewer), or Plate + 3D (both, a plate source a scene light stands for dropped), with the scene's lights listed with a switch and a gain each, and the Colorspace and Track a comp also needs;
Layers, a row per layer of the composite, each a switch of its effect's rig section and a gain, with the Sensor response and Hood rows and the Depth of field switch under the lens;
Contamination, a preset menu and a closed group of the front and rear element fields, edited as rig overrides (lensed_rig.py).
A row's switch is its effect's rig section switch: the plugin folds it into the rig through Switch sections (lensed_scene_set_view_rows), and switching a row on writes what core/switches.js switchRow writes (switch_row).
A new node takes the first look of core/switches.js FIRST_LOOK (lensed_nuke_build.first_look).

Every plugin parameter except the rig path is driven by an expression on the inner node, so the Group renders without this module.
The focus distance, the f-number, and the zoom render at each frame while their knobs animate (link_frame_fields); every other rig field knob holds one value, the rig override, and every knob outside ANIMATED_KNOBS takes no keys.
The manual source is the plugin's first light slot.
With Sources on 3D, the plugin's Scene lights holds a TCL python call (scene_lights_text) that Nuke evaluates at each render frame: it reads the stage of the node on the Scene input (getStage) with the app's USD reader (usd.py, copied into the bundle), and the engine maps the lights as the app maps a USD import.
The rig is stored as a path relative to the lens library, or as a pack or user reference (docs/PACKS.md), in the rig knob and resolved again against the bundle and the lens folders of the machine that loads the script, from the Group's onCreate; the inner node's lensRef holds the same reference for a render without this module.
The Lens dropdown lists the bundle's lenses, then the lenses of the installed lens packs and the user lens folder through the lens library module (lenslib.py, copied into the bundle).
The bundle is found on Nuke's plugin path (nuke.pluginPath()).
The panel build is in lensed_nuke_build.py, the scene lights in lensed_nuke_lights.py, and the rig tabs in lensed_nuke_tabs.py; this module imports every name of theirs.
"""

import glob
import json
import os
import re
import subprocess
import sys

import nuke

PLUGIN_CLASS = "OFXorg.lensed.lens_v0"
# The Group's input of the Source plate's depth, input 2.
DEPTH_INPUT = "Depth"
# The channel of the Source input that gives the depth while nothing is on the Depth input.
SOURCE_DEPTH_CHANNEL = "depth.Z"
# The Source channels read as its depth, first found first: Nuke's depth.Z, then an EXR's depth.z, which Nuke reads as depth_extra.z (Karma writes it).
SOURCE_DEPTH_CHANNELS = (SOURCE_DEPTH_CHANNEL, "depth_extra.z", "depth_extra.Z")


def source_depth_channel(node):
    """The channel of node read as the Source's depth (SOURCE_DEPTH_CHANNELS), or None."""
    if node is None:
        return None
    channels = node.channels()
    for name in SOURCE_DEPTH_CHANNELS:
        if name in channels:
            return name
    return None
# The most depth layers the plugin takes (plugins/ofx kDepthLayerCount).
MAX_DEPTH_LAYERS = 3
# The depth layer inputs of an earlier version; FG_depth's node goes to the Depth input and the others are removed.
OLD_DEPTH_INPUTS = ("FG", "FG_depth", "MG", "MG_depth", "BG", "BG_depth")
# The nodes inside the Group that copy each layer's depth channel into red over the layer's image, by layer number.
DEPTH_FIT = "depth_fit%d"


def layer_inputs(count):
    """The names of the inputs of count depth layers, nearest first, each layer's RGBA then its depth: Layer1, Layer1_depth, and on."""
    return tuple(name for i in range(1, count + 1) for name in ("Layer%d" % i, "Layer%d_depth" % i))
# Choices of the depth unit knob, the plugin's Depth unit.
DEPTH_UNITS = ("mm", "cm", "m", "in", "ft")
# Millimeters per depth unit, as kDepthUnitMm of the plugin (plugins/ofx/src/lensed_ofx.h).
DEPTH_UNIT_MM = {"mm": 1.0, "cm": 10.0, "m": 1000.0, "in": 25.4, "ft": 304.8}
# Choices of the DoF tab's View knob: the render, the focal plane setup (red in front of the sharp zone, green inside it, blue behind), and the layer setup (the depth bands of the depth of field stage).
FOCUS_VIEWS = ("Result", "Focal plane setup", "Layer setup")
# The rig fields the Nuke node shows on its DoF tab in place of the tab and section of RIG_FIELDS, {rig path or section prefix: section}.
DOF_TAB = "DoF"
DOF_PLACES = {"sensor.focusDistanceMm": "Focus", "depthOfField.": "Depth of field"}
INNER_NAME = "lensed"
# The lens of a node whose rig knob is empty, and of a new node when the library lacks the first look's lens (start_rig).
DEFAULT_RIG = "dgauss.50mm.json"
CUSTOM_LABEL = "Custom rig file..."

_RIG_DATA = [None]


def _rig_data():
    """lensed_rig_data.json beside this module (tools/nuke_panel_data.mjs writes it from core/): section defaults, the barrel and contamination presets, and the rig fields of the tabs."""
    if _RIG_DATA[0] is None:
        with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "lensed_rig_data.json"), encoding="utf-8") as fh:
            _RIG_DATA[0] = json.load(fh)
    return _RIG_DATA[0]

# The plugin's Output choice: Composite, Beauty, then the engine's registry layers (lensed_registry_layer_name) in their order.
# The order here must match the plugin's, since the Group's Output index drives the plugin's by expression.
OUTPUTS = ("Composite", "Beauty", "primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "dust", "plate", "response", "noise", "grain")
COLORSPACES = ("Linear Rec. 709", "ACEScg", "ACES2065-1")

# The Layers rows, in the order of the app's quick panel (host/web/gpu/artifacts/registry.js panelRows): key, label, and whether the row has a gain (False for a row that only switches its section).
# Each key is a view row of the engine (lensed_view_row_name) or the plate; the plugin's parameters are <key>Enable and <key>Gain.
LAYER_ROWS = (
    ("plate", "Plate", True),
    ("lensBlur", "Lens blur", False),
    ("primary", "Primary", True),
    ("ghosts", "Ghosts", True),
    ("barrel", "Barrel", True),
    ("starburst", "Starburst", True),
    ("glare", "Glare", True),
    ("contamination", "Contamination", True),
    ("edgeScatter", "Edge scatter", True),
    ("bloom", "Bloom", True),
    ("halation", "Halation", True),
    ("dust", "Sensor dust", True),
    ("noise", "Noise", True),
    ("grain", "Grain", True),
)
LAYERS = tuple(key for key, _, has_gain in LAYER_ROWS if has_gain)
LAYER_KEYS = tuple(key for key, _, _ in LAYER_ROWS)
SWITCHES = tuple(key for key, _, has_gain in LAYER_ROWS if not has_gain)

# Slider range of every layer gain, a linear multiplier; a typed value may go beyond it.
GAIN_RANGE = (0.0, 100.0)

# The effect switches of core/switches.js, from lensed_rig_data.json (tools/nuke_panel_data.mjs): each row's rig switches, what switching a row on writes, and the first look of a new node.
SWITCHES = _rig_data()["switches"]
ROW_SWITCHES = dict((key, tuple(paths)) for key, paths in SWITCHES["rows"].items())
# The rig fields a row writes when it is switched on, beyond its switches, {row: {rig path: value}}.
ROW_ON = SWITCHES["rowOn"]
# The rim finish the Edge scatter row writes while no rim, surface, or wall of the lens has a finish.
EDGE_SCATTER_FINISH = SWITCHES["edgeScatterFinish"]
# The wear level the Contamination row writes while no contamination component is on.
CONTAMINATION_WEAR = SWITCHES["contaminationWear"]
# The first look of a new node: rowsFromLens, rowsOn, sources, fitToPlate, manualFrame (a fraction of the frame from its bottom left), manualSizePx.
FIRST_LOOK = SWITCHES["firstLook"]
# The scene schema's default manual source, whose intensity is a new node's Brightness.
MANUAL_SOURCE = SWITCHES["manual"]
# The rows the plugin's view rows only switch off (VIEW_ROWS of engine/lensed-session/src/session.rs), so switching one on writes its switches as rig overrides; the other rows' knobs are their switches.
OFF_ONLY_ROWS = ("contamination", "edgeScatter", "noise", "grain", "sensorResponse")


def row_tip(key, label):
    """The tooltip of a row's switch."""
    return "Shows the plate under the lens light." if key == "plate" else "Switches the %s on or off in the rig." % label.lower()


def gain_tip(label):
    """The tooltip of a row's gain."""
    return "Multiplies the %s layer in the composite." % label.lower()


# The Sections rows under the lens: rig sections that are not layers, each a switch of the plugin's view rows (engine/lensed-session/src/session.rs VIEW_ROWS), knob <key>_on: key, label, tooltip.
SECTION_ROWS = tuple((key, label, row_tip(key, label)) for key, label in (("hood", "Hood"), ("sensorResponse", "Sensor response")))
SECTION_KEYS = tuple(key for key, _, _ in SECTION_ROWS)
# The tooltip of the Lensed tab's Depth of field row.
DOF_ROW_TIP = row_tip("depthOfField", "Depth of field")

# The Sources choice, in the order of the plugin's sources parameter.
HYBRID = "Plate + 3D"
SOURCES = ("Plate", "3D", "Manual", HYBRID)


def reads_plate(choice):
    """Whether a Sources choice takes sources from the plate."""
    return choice in ("Plate", HYBRID)


def reads_scene(choice):
    """Whether a Sources choice takes the lights of the 3D scene."""
    return choice in ("3D", HYBRID)


# The Lens choice of a Group whose rig file came from the app (rig_file set); choosing a library lens replaces it.
EDITED_LABEL = "Edited in Lensed"
# The group of the Lens choice entry of a lens the library does not hold, such as a lens of a pack that is not installed.
MISSING_GROUP = "Not in library"

# Rows of the scene's lights under the Camera: each a switch and a gain (sources.usd.lights), for the first lights of the scene in traversal order.
SCENE_LIGHT_SLOTS = 32
SCENE_LIGHT_GAIN_RANGE = (0.0, 1000.0)

# The Contamination section, from lensed_rig_data.json (tools/nuke_panel_data.mjs): rig path, label, kind (b boolean, d double, i integer), slider range; each knob is cont_<path under contamination, dots as underscores>.
CONTAMINATION_FIELDS = tuple(
    (path, label, kind, None if slider is None else tuple(int(x) if kind == "i" else float(x) for x in slider))
    for path, label, kind, slider in _rig_data()["panel"]["contaminationFields"]
)
CUSTOM_PRESET = "custom"

# The tooltip of each Contamination field, by its path under contamination or under an element; %s is the element, front or rear.
CONTAMINATION_TIPS = dict(_rig_data()["panel"]["contaminationTips"])


def contamination_tip(path):
    """The tooltip of a contamination rig field: what it does, then its rig path."""
    parts = path.split(".")
    side = parts[1] if parts[1] in ("front", "rear") else None
    tip = CONTAMINATION_TIPS[".".join(parts[2:] if side else parts[1:])]
    return "%s (%s)." % (tip % side if "%s" in tip else tip, path)


def contamination_knob(path):
    """The Group knob of a contamination rig field."""
    return "cont_" + path[len("contamination."):].replace(".", "_")

# The Plate choice, in the order of the plugin's plateSqueeze parameter (sources.plateSqueeze).
PLATE_SQUEEZE = ("Auto", "Spherical or desqueezed", "Squeezed anamorphic")

# The Camera choice that takes the first camera of the 3D scene.
FIRST_CAMERA = "First camera"

# The Lens fit choice: how the camera sets the sensor width (camera.fit): the lens is mapped to the camera's field, or the sensor is the physical one.
LENS_FITS = (("Fit to camera", "camera"), ("Physical", "physical"))

# The Scene unit choice: millimeters per unit of a 3D scene whose stage does not author metersPerUnit (camera.sceneUnitToMm); the first is the USD fallback of 0.01 m, and a new node takes Meters.
SCENE_UNITS = (("Centimeters", 10.0), ("Meters", 1000.0), ("Millimeters", 1.0), ("Inches", 25.4), ("Feet", 304.8))

# The knobs a Group of an earlier version may hold, removed when its panel is rebuilt (on_create); the values of knobs that keep their name are carried over.
OLD_KNOBS = ("designer", "preset_physical", "preset_visible", "preset_strong", "div_light", "light", "light_pos", "light_brightness", "light_size", "lens", "lens_prev", "lens_next",
             "plate_sources", "manual_on", "lights_tab", "add_light", "lights_info", "view", "rig_panel", "fit_plate", "tab_lens")

# Light slots of the plugin: slot 0 (the manual source) has the unnumbered parameter names, slot s the number s + 1; slots after the first take no part in a render.
MAX_LIGHTS = 16

# The Flicker section and the tracking settings under Track sources (docs/TRACKING.md), from lensed_rig_data.json (tools/nuke_panel_data.mjs), as the OpenFX and After Effects plugins have them.
# Each knob: Group knob, plugin parameter, rig field under flicker or sources.track, kind (b boolean, d double, i integer, l line frequency), default (Hz for the line frequency), slider range.
def _plugin_knobs(key):
    return tuple((p["knob"], p["param"], p["field"], p["kind"], p["default"], tuple(p["display"]) if p["display"] else None) for p in _rig_data()["panel"][key])


def _plugin_labels(key):
    return {p["knob"]: (p["label"], p["tip"] + ".") for p in _rig_data()["panel"][key]}


def _plugin_limits(key):
    return {p["knob"]: (p["min"], p["max"]) for p in _rig_data()["panel"][key] if p["min"] is not None}


FLICKER_KNOBS = _plugin_knobs("flickerParams")
FLICKER_LABELS = _plugin_labels("flickerParams")
TRACK_KNOBS = _plugin_knobs("trackParams")
TRACK_LABELS = _plugin_labels("trackParams")
# The valid range of each number knob of the two, {knob: (min, max)}, the range the plugin's parameter takes.
PLUGIN_LIMITS = dict(_plugin_limits("flickerParams"), **_plugin_limits("trackParams"))
# The options of the Line frequency knob, in Hz.
LINE_HZ = tuple(_rig_data()["panel"]["lineHz"])


def plugin_value(name, value):
    """A number knob's value of the Flicker section or the tracking settings kept to its valid range (PLUGIN_LIMITS), as the plugin's parameter keeps it."""
    lim = PLUGIN_LIMITS.get(name)
    if lim is None or isinstance(value, bool):
        return value
    return type(value)(min(max(value, lim[0]), lim[1]))

# The rig settings on the node's tabs that are not knobs of the plugin, from lensed_rig_data.json (tools/nuke_panel_data.mjs): each becomes a rig override (lensed_rig.set_value) when changed on the node, and follows the rig file and its overrides otherwise.
# Each entry: tab, section, rig path, label, kind (f float, i integer, b boolean, c choice, rgb a color of three numbers, a a number or automatic, i2 two integers), slider range or choices (a list, or a key of lensed_rig_data.json), tooltip without its final period (the rig path follows it), and the factor from the rig's unit to the knob's.
RIG_TABS = tuple(_rig_data()["panel"]["rigTabs"])


def _rig_field(tab, section, path, label, kind, spec, tip, factor):
    if kind in ("i", "i2"):
        spec = (int(spec[0]), int(spec[1]))
    elif kind in ("f", "a"):
        spec = (float(spec[0]), float(spec[1]))
    return (tab, section, path, label, kind, spec, tip, float(factor))


RIG_FIELDS = tuple(_rig_field(*entry) for entry in _rig_data()["panel"]["rigFields"])

# The rig fields of kind a, a number or automatic: {rig path: (the value that stands for automatic, "auto" or None, the tooltip of its auto knob)}; each has a number knob and an auto knob, rig_<path>_auto.
AUTO_FIELDS = dict((path, (entry["auto"], entry["tip"] + ".")) for path, entry in _rig_data()["panel"]["autoFields"].items())

# The rig path of the Zoom knob, a field only a lens with lens.zoom has; the render ignores it for any other lens.
ZOOM_PATH = "lens.zoom.position"

# The rig field knobs a render reads at each frame while they animate (keys or an expression): the focus distance through the plugin's Focus from (Distance) and Focus (mm), and these through a hidden plugin parameter each, {knob: (parameter, value that keeps the rig's)}.
FOCUS_KNOB = "rig_sensor_focusDistanceMm"
FRAME_KNOBS = {"rig_iris_fNumber": ("frameFNumber", 0.0), "rig_lens_zoom_position": ("frameZoom", -1.0)}
FRAME_RIG_KNOBS = (FOCUS_KNOB,) + tuple(FRAME_KNOBS)
# The Focus from choices of the plugin the Group uses: the rig's focus, or Focus (mm) at each frame.
FOCUS_FROM_RIG = 0
FOCUS_FROM_DISTANCE = 1
# The links on the Lensed and DoF tabs that show a knob of FRAME_RIG_KNOBS.
FRAME_LINKS = ("dof_focus", "dof_fnumber")


def panel_place(tab, section, path):
    """The tab and section a rig field sits under on the Nuke node: the DoF tab for the focus and depth of field fields (DOF_PLACES), else its own."""
    for key, dof_section in DOF_PLACES.items():
        if path == key or (key.endswith(".") and path.startswith(key)):
            return DOF_TAB, dof_section
    return tab, section


def rig_knob(path):
    """The node's knob name of a rig field."""
    return "rig_" + re.sub(r"\W", "_", path)


_RIG_KNOBS = {rig_knob(path): (path, kind, spec, factor) for _, _, path, _, kind, spec, _, factor in RIG_FIELDS}
# The auto knob of each field of kind a: {knob name: rig path}.
_AUTO_KNOBS = {rig_knob(path) + "_auto": path for path in AUTO_FIELDS}
_FIELD_TEXT = {path: (label, tip) for _, _, path, label, _, _, tip, _ in RIG_FIELDS}


def field_label(path):
    """The label of a rig field's knob."""
    return _FIELD_TEXT[path][0]


def field_tip(path):
    """The tooltip of a rig field's knob, as its own knob shows it."""
    return "%s (%s)." % (_FIELD_TEXT[path][1], path)


# Knobs a Group of this version has; a Group missing any of them is rebuilt on load (on_create).
CURRENT_KNOBS = ("look_on", "sources_on", "layers_on", "contamination_gain", "barrel_gain", "edgeScatter_gain", "sources", "plate_squeeze", "scene_unit", "flicker_on", "track_carry", "track_backward", "track_overlay", "source_gain", "manual_add", "lens_choice", "flare_tint_on", "scene_light1", "scene_light_sel", "contamination_preset", "scene_focal", "lens_fit", "occlusion", "tab_sources", "rig_iris_fNumber", "rig_lens_zoom_position", "lens_squeeze", "reset_lens", "walls_info", "rig_lens_barrel_throat_enabled", "mirror_scene_camera", "focus_point", "focus_view", "grain_preset", "noise_preset", "dof_on", "depth_layers_on", "focus_depth_mm", "rig_render_flareOutput", "rig_depthOfField_maxConvRadiusPx", "rig_depthOfField_exactBlurPx", "dof_quality", "dof_vignetting", "rig_depthOfField_compensateVignetting", "dof_distortion", "rig_depthOfField_compensateDistortion", "dof_focus", "flare_output", "plate_effects_output", "plate_info", "plate_fit", "max_sources", "tab_barrel", "condition_build", "rig_sensor_width", "rig_sensor_z_auto", "rig_lensBlur_fieldSamples", "rig_iris_mechanism_enabled", "rig_edgeScatter_gain", "rig_render_primarySource", "rig_sources_usd_includeDome", "cont_front_smudge_index", "cont_minValue", "rows_switch_sections", "memory_share")

# The section switches in the section headers: knob, label, tooltip.
SECTION_SWITCHES = {
    "look_on": ("Look", "Shows the lens's result; off shows the input alone."),
    "sources_on": ("Sources", "Switches every source. Off, the sensor sections still apply to the plate."),
    "layers_on": ("Layers", "Switches every row of the Layers section at once; on again switches on the rows that were on."),
}

# Knobs shown for each Sources choice; the others of these are hidden.
SOURCE_KNOBS = {"Plate": ("threshold", "source_gain", "max_sources", "manual_add", "track", "track_overlay", "retrack") + tuple(k[0] for k in TRACK_KNOBS), "3D": ("scene_camera", "scene_unit", "lens_fit", "occlusion", "occlusion_ignore", "reread_scene", "scene_info"), "Manual": ("manual_pos", "manual_brightness", "manual_size")}
SOURCE_KNOBS[HYBRID] = SOURCE_KNOBS["Plate"] + SOURCE_KNOBS["3D"]

# The 3D scene knobs the Lensed tab mirrors under Sources, as links to the Sources tab's own knobs (this.<knob>), so both show one setting; the light rows are mirrored too.
MIRROR_PREFIX = "mirror_"
MIRROR_KNOBS = ("scene_camera", "scene_unit", "lens_fit", "occlusion", "occlusion_ignore", "reread_scene", "scene_info")

# The knobs that animate: each drives by expression a plugin parameter that animates and that a render reads at its frame, or a node inside the Group.
# Every other knob of the panel holds one value (NO_ANIMATION, _apply_animation).
ANIMATED_KNOBS = (("look_on", "exposure", "ghost_scale", "threshold", "source_gain", "manual_add", "manual_pos", "manual_brightness", "manual_size", "scene_unit",
                   "flare_tint_on", "flare_tint", "focus_view", "focus_tolerance") + FRAME_RIG_KNOBS
                  + tuple(key + "_on" for key, _, _ in LAYER_ROWS) + tuple(key + "_gain" for key, _, has_gain in LAYER_ROWS if has_gain)
                  + tuple(key + "_on" for key, _, _ in SECTION_ROWS) + tuple(k[0] for k in FLICKER_KNOBS))
# The knob classes that take keys in Nuke.
ANIMATABLE_CLASSES = ("Double_Knob", "Int_Knob", "Boolean_Knob", "Enumeration_Knob", "XY_Knob", "Color_Knob", "Array_Knob")

_LIBRARY = None
# The lens library module (host/py/lensed_host/lenslib.py), loaded once by _lenslib.
_LENSLIB = [None]

# Folders of the lens library that hold a local collection.
COLLECTION_FOLDERS = ("p2p/", "anamorphic-patents/")

# How long work inside a Group waits in Nuke's window after the call that asked for it (_inside_later), so a script being opened has finished loading.
LOAD_SETTLE_MS = 1500
_DEFERRED = [0]
# Above 0 while _sync_layers sets switches, so the knobChanged those sets raise do nothing.
_SYNCING = [0]


# ---- Lens library ----

def bundle_dir():
    """The lensed.ofx.bundle on Nuke's plugin path, or None."""
    for path in nuke.pluginPath():
        candidate = os.path.join(path, "lensed.ofx.bundle")
        if os.path.isdir(candidate):
            return candidate.replace("\\", "/")
    return None


def lenses_dir():
    bundle = bundle_dir()
    return bundle + "/Contents/Resources/lenses" if bundle else None


def _category(data):
    name = data.get("name", "")
    if "anamorphic" in name.lower():
        return "Anamorphic"
    if "fisheye" in name.lower():
        return "Fisheye"
    tags = (data.get("meta") or {}).get("tags") or {}
    if tags.get("kind") == "zoom" or "zoom" in name.lower():
        return "Zoom"
    return "Spherical"


def _focal(data, rel):
    tags = (data.get("meta") or {}).get("tags") or {}
    focal = tags.get("focalMm") or (data.get("meta") or {}).get("nominalEflMm")
    if not focal:
        m = re.search(r"\.(\d+(?:\.\d+)?)mm\.json$", rel)
        focal = float(m.group(1)) if m else 0.0
    return float(focal)


def _facts(data, focal):
    """One line of lens facts for the panel."""
    meta = data.get("meta") or {}
    tags = meta.get("tags") or {}
    parts = []
    if meta.get("maker"):
        parts.append(meta["maker"])
    if meta.get("type"):
        parts.append(meta["type"])
    if focal:
        parts.append("%gmm" % round(focal, 1))
    f_number = (tags.get("aperture") or {}).get("fNumber") or meta.get("nominalFNumber")
    if f_number:
        parts.append("f/%g" % f_number)
    structure = tags.get("structure") or {}
    if structure.get("elements"):
        text = "%d elements" % structure["elements"]
        if structure.get("groups"):
            text += " / %d groups" % structure["groups"]
        parts.append(text)
    return ", ".join(str(p) for p in parts)


def _lenslib():
    """The lens library module (host/py/lensed_host/lenslib.py, docs/PACKS.md): from the bundle's Resources/python, else from the repository this folder is in; None when neither has it."""
    if _LENSLIB[0] is None:
        import importlib.util
        bundle = bundle_dir()
        here = os.path.dirname(os.path.abspath(__file__))
        candidates = [os.path.join(bundle, "Contents", "Resources", "python", "lenslib.py")] if bundle else []
        candidates.append(os.path.join(here, "..", "..", "host", "py", "lensed_host", "lenslib.py"))
        for path in candidates:
            if os.path.isfile(path):
                spec = importlib.util.spec_from_file_location("lensed_lenslib", path)
                module = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(module)
                _LENSLIB[0] = module
                break
    return _LENSLIB[0]


def _packs():
    """The lens library of this Nuke: the bundle's lenses, the studio folders of LENSED_LENS_PATH, and the user folder; None without the lens library module."""
    lib = _lenslib()
    return lib.Library.from_env(lenses_dir()) if lib is not None else None


def is_reference(rel):
    """Whether a rig knob value is a pack or user reference (docs/PACKS.md, References)."""
    return isinstance(rel, str) and (rel.startswith("pack:") or rel.startswith("user:"))


def resolve_rig(rel):
    """The file a rig knob value names and the message when there is none: (path, None) or ("", message); a pack that is not installed is never replaced by another lens."""
    if not is_reference(rel):
        root = lenses_dir()
        return ((root + "/" + rel) if root else ""), None
    packs = _packs()
    if packs is None:
        return "", "Lensed: the lens library module is missing from the Lensed bundle."
    try:
        return packs.resolve_path(rel).as_posix(), None
    except Exception as error:
        return "", "Lensed: " + str(error)


def _added_entries():
    """The lenses of the installed packs and the user lens folder as library entries, in the order and with the labels of lensed_lens_menu."""
    packs = _packs()
    if packs is None:
        return []
    try:
        menu = packs.menu()
    except Exception:
        return []
    out = []
    for m in menu:
        try:
            with open(m["path"], encoding="utf-8") as fh:
                data = json.load(fh)
        except Exception:
            continue
        focal = _focal(data, m["ref"])
        group = m["label"].split("  |  ", 1)[0]
        out.append({"rel": m["ref"], "name": data.get("name") or m["ref"], "category": group, "focal": focal, "facts": _facts(data, focal), "label": m["label"], "path": m["path"]})
    return out


def refresh_library():
    """Lists the lens library again and points the Lens dropdown of every Lensed Group of the script at it."""
    library(refresh=True)
    for node in nuke.allNodes(recurseGroups=True) if _recurses() else nuke.allNodes():
        if node.knob("lens_choice") is not None and node.knob("rig") is not None:
            _sync_lens_choice(node, bool(node["rig_file"].value()))


def _recurses():
    try:
        nuke.allNodes(recurseGroups=True)
        return True
    except TypeError:
        return False


def packs_folder():
    """The packs folder of the user lens folder (docs/PACKS.md, Folders), made when it is missing; None without a user folder."""
    packs = _packs()
    user = packs.roots.user if packs is not None else None
    if user is None:
        return None
    folder = os.path.join(str(user), "packs")
    os.makedirs(folder, exist_ok=True)
    return folder.replace("\\", "/")


def show_packs_folder():
    """Opens the packs folder of the user lens folder in the file browser of the system."""
    folder = packs_folder()
    if folder is None:
        nuke.message("Lensed: this machine has no user lens folder (APPDATA or HOME is not set).")
        return
    if sys.platform == "win32":
        os.startfile(folder)
    else:
        subprocess.Popen(["open" if sys.platform == "darwin" else "xdg-open", folder])


def library(refresh=False):
    """Rigs of the lens library: a list of dicts (rel, label, name, facts), sorted for the dropdown, then the lenses of the installed packs and the user lens folder, whose rel is their reference."""
    global _LIBRARY
    if _LIBRARY is not None and not refresh:
        return _LIBRARY
    root = lenses_dir()
    entries = []
    if root:
        order = ("Spherical", "Zoom", "Fisheye", "Anamorphic")
        for path in glob.glob(root + "/**/*.json", recursive=True):
            rel = os.path.relpath(path, root).replace("\\", "/")
            try:
                with open(path, encoding="utf-8") as fh:
                    data = json.load(fh)
            except Exception:
                continue
            if "lens" not in data:
                continue
            focal = _focal(data, rel)
            category = _category(data)
            name = data.get("name") or rel
            source = (data.get("meta") or {}).get("source")
            entries.append({
                "rel": rel,
                "name": name,
                "category": category,
                "focal": focal,
                "facts": _facts(data, focal),
                "sort": (order.index(category) if category in order else 99, focal, name),
                "key": (source, data.get("name")) if isinstance(source, str) and source and isinstance(data.get("name"), str) and data.get("name") else None,
            })
        # A rig of a collection folder is left out when a file of the same name is in a public patent folder (patents/anamorphic/, patents/photo/).
        # A rig of a collection folder is also left out when a rig elsewhere has the same meta.source and name.
        public = {e["rel"].rsplit("/", 1)[1] for e in entries if e["rel"].rsplit("/", 1)[0] in ("patents/anamorphic", "patents/photo")}
        stored = {e["key"] for e in entries if e["key"] and not e["rel"].startswith(COLLECTION_FOLDERS)}
        entries = [e for e in entries if not (e["rel"].startswith(COLLECTION_FOLDERS) and (e["rel"].rsplit("/", 1)[-1] in public or e["key"] in stored))]
        entries.sort(key=lambda e: e["sort"])
        for e in entries:
            # Enumeration labels: no brackets or braces, which Nuke would read as TCL.
            label = "%s  |  %s" % (e["category"], e["name"])
            e["label"] = re.sub(r"[\[\]{}\\]", "", label)
    entries.extend(_added_entries())
    _LIBRARY = entries
    return entries


def _entry_for_rel(rel):
    for e in library():
        if e["rel"] == rel:
            return e
    return None


def _entry_for_label(label):
    for e in library():
        if e["label"] == label:
            return e
    return None


# ---- Behavior ----

def start_rig():
    """The library rig a new node opens: the first look's lens (core/switches.js FIRST_LOOK lens) when this Nuke's lens library holds it, else DEFAULT_RIG."""
    root = lenses_dir()
    rel = FIRST_LOOK.get("lens")
    if root and rel and os.path.isfile(root + "/" + rel):
        return rel
    return DEFAULT_RIG


def set_rig(group, rel):
    """Point the Group at a library rig (path relative to the lens library, or a pack or user reference)."""
    group["rig"].setValue(rel)
    group["rig_file"].setValue("")
    _apply_rig(group)


def set_rig_file(group, path):
    """Point the Group at a rig file, such as one the app sent; the rows keep their switches.
    Everything the rig file decides (the inner node's rig, the lens line, the rows) is set before the rig file itself, so when Undo and Redo replay these changes the knobChanged of the rig file finds nothing left to set: a set there would start a new undo step and drop the rest of the Redo."""
    path = path.replace("\\", "/")
    _apply_rig(group, path=path, custom=True)
    group["rig_file"].setValue(path)


def rig_path(group):
    """The rig JSON the Group renders with: its rig file when set, else its library rig in this Nuke's library."""
    path = group["rig_file"].value().replace("\\", "/") if group.knob("rig_file") is not None else ""
    if path:
        return path
    return resolve_rig(group["rig"].value() or DEFAULT_RIG)[0]


def _apply_rig(group, path=None, custom=None):
    """Resolve the stored rig (or the rig file path about to be stored) into the inner node, and refresh the lens line and layer rows."""
    inner = _inner(group)
    if path is None:
        path = rig_path(group)
        custom = bool(group["rig_file"].value())
    data = None
    if path and os.path.isfile(path):
        try:
            with open(path, encoding="utf-8") as fh:
                data = json.load(fh)
        except Exception:
            data = None
    if custom:
        name = (data or {}).get("name") or os.path.splitext(os.path.basename(path))[0]
        facts = _facts(data, _focal(data, path)) if data else "Rig file not found: " + path
    else:
        rel = group["rig"].value() or DEFAULT_RIG
        entry = _entry_for_rel(rel)
        # A lens this library does not list keeps the name the script was saved with.
        name = entry["name"] if entry else (data or {}).get("name") or _saved_name(group, rel)
        facts = entry["facts"] if entry else missing_message(rel)
    if inner is not None and path and inner["rigFile"].value() != path:
        inner["rigFile"].setValue(path)
    # The inner node's lens reference, which a render resolves when its rig file is not on the machine (OpenFX lensRef).
    if inner is not None and inner.knob("lensRef") is not None:
        ref = "" if custom else (group["rig"].value() or DEFAULT_RIG)
        if inner["lensRef"].value() != ref:
            inner["lensRef"].setValue(ref)
    _sync_lens_choice(group, custom)
    _rows_follow_rig(group, path)
    condition_follow_lens(group)
    clean = re.sub(r"[\[\]{}\\$<>]", "", name)
    _set_if_changed(group["lens_name"], clean)
    _set_if_changed(group["lens_info"], "<b>%s</b><br><font color=#9ab>%s</font>" % (clean, re.sub(r"[<>]", "", facts)))
    sync_rig_knobs(group)


def missing_message(rel):
    """The line under Lens for a library lens or reference this Nuke's library does not hold, in the words of the lens library (docs/PACKS.md)."""
    message = resolve_rig(rel)[1]
    if message:
        return message
    return "Lensed: lens %s is not in the lens library" % rel


def _saved_name(group, rel):
    """The lens name the Group was saved with (lens_name), else the file name of rel."""
    knob = group.knob("lens_name")
    saved = knob.value() if knob is not None else ""
    return saved or os.path.splitext(os.path.basename(rel))[0]


def missing_label(name):
    """The Lens dropdown entry of a lens this Nuke's library does not hold, named as the Group was saved with it."""
    return re.sub(r"[\[\]{}\\]", "", "%s  |  %s" % (MISSING_GROUP, name))


def _sync_lens_choice(group, custom):
    """Points the Lens dropdown at the Group's library lens, at Edited in Lensed while a rig file from the app is in use, or at an entry naming a lens the library does not hold.
    The dropdown's entries follow this Nuke's library; the dropdown never shows a lens other than the rig's."""
    knob = group.knob("lens_choice")
    if knob is None:
        return
    values = [e["label"] for e in library()] + [EDITED_LABEL]
    if custom:
        want = EDITED_LABEL
    else:
        rel = group["rig"].value() or DEFAULT_RIG
        entry = _entry_for_rel(rel)
        if entry is not None:
            want = entry["label"]
        else:
            want = missing_label(_saved_name(group, rel))
            values.append(want)
    if list(knob.values()) != values:
        knob.setValues(values)
    if knob.value() != want:
        knob.setValue(want)


def _lens_chosen(group):
    """A library lens chosen in the Lens dropdown becomes the Group's rig, replacing a rig file from the app; Edited in Lensed without such a file goes back to the library lens."""
    label = group["lens_choice"].value()
    custom = bool(group["rig_file"].value())
    if label == EDITED_LABEL:
        if not custom:
            _sync_lens_choice(group, False)
        return
    entry = _entry_for_label(label)
    if entry is None:
        return
    if custom or group["rig"].value() != entry["rel"]:
        set_rig(group, entry["rel"])


def _set_if_changed(knob, value):
    """Sets a knob only when its value differs: a set fires the Group's knobChanged, and in Nuke's window that callback, fired while a script loads, makes Nuke raise "A PythonObject is not attached to a node"."""
    if knob.value() != value:
        knob.setValue(value)


def _rig_value(data, path):
    for part in path.split("."):
        if not isinstance(data, dict) or part not in data:
            return None
        data = data[part]
    return data


def _rows_follow_rig(group, path):
    """Records the rig the rows were last set for; the rows keep their switches when the lens changes, so choosing a lens switches no section on."""
    if group.knob("rows_rig") is None or not path or group["rows_rig"].value() == path:
        return
    group["rows_rig"].setValue(path)


# The contamination components the Contamination row is the master over: the enabled field of each component of the Contamination section.
CONTAMINATION_COMPONENTS = tuple(path for path, _, kind, _ in CONTAMINATION_FIELDS if kind == "b")
# The knobs a row is the master over, disabled while the row is off: the Sensor tab's OLPF, Mosaic, and Highlight rolloff, and the contamination components.
ROW_MASTERED_KNOBS = {"sensorResponse": tuple(rig_knob(path) for path in ROW_SWITCHES["sensorResponse"]),
                      "contamination": tuple(contamination_knob(path) for path in CONTAMINATION_COMPONENTS)}


def _switch_value(data, path):
    """A rig switch of a rig document, the schema default (lensed_rig_data.json) for one the document leaves out."""
    import lensed_rig
    v = _rig_value(data, path)
    return v if isinstance(v, bool) else bool(lensed_rig._default(path))


def _finish_on(f):
    return isinstance(f, str) and f != "none"


def has_finish(data):
    """Whether any rim, surface, or wall of a rig document's lens has an edge finish (hasFinish of core/switches.js)."""
    lens = (data or {}).get("lens") or {}
    finishes = [lens.get("edgeFinish"), (lens.get("barrel") or {}).get("finish")]
    finishes += [s.get("edgeFinish") for s in lens.get("surfaces") or [] if isinstance(s, dict)]
    finishes += [w.get("finish") for w in lens.get("walls") or [] if isinstance(w, dict)]
    return any(_finish_on(f) for f in finishes)


def _scatters(data):
    """Whether a rig document's lens scatters at a rim or a wall (edgeScatterActive of core/edgescatter.js without the switch): a glass rim with a finish, its own or the lens's, or a wall with a finish, the barrel's walls while an enabled barrel stands for them."""
    lens = (data or {}).get("lens") or {}
    own = lens.get("edgeFinish")
    if any(_finish_on(s.get("edgeFinish") or own) for s in lens.get("surfaces") or [] if isinstance(s, dict) and s.get("type") != "stop"):
        return True
    walls = lens.get("walls")
    if isinstance(walls, list) and walls:
        return any(isinstance(w, dict) and _finish_on(w.get("finish")) for w in walls)
    barrel = lens.get("barrel") or {}
    return barrel.get("enabled") is True and _finish_on(barrel.get("finish"))


def row_on(data, key):
    """Whether a rig document has a row's effect on (rowOn of core/switches.js), each switch the document leaves out at its schema default.
    The Barrel row is on while the rig draws walls: an enabled barrel, or a wall list of its own with the barrel not switched off.
    Edge scatter is on while a rim or a wall scatters, and Contamination while a component is on under the master."""
    if key == "barrel":
        if _rig_value(data, "lens.barrel.enabled") is not False:
            walls = ((data or {}).get("lens") or {}).get("walls")
            if isinstance(walls, list) and walls:
                return True
        return _switch_value(data, "lens.barrel.enabled")
    if key == "edgeScatter":
        return _switch_value(data, "edgeScatter.enabled") and _scatters(data)
    if key == "contamination":
        return _switch_value(data, "contamination.enabled") and any(_rig_value(data, path) is True for path in CONTAMINATION_COMPONENTS)
    return any(_switch_value(data, path) for path in ROW_SWITCHES.get(key, ()))


def _set_path(data, path, v):
    node = data
    parts = path.split(".")
    for part in parts[:-1]:
        if not isinstance(node.get(part), dict):
            node[part] = {}
        node = node[part]
    node[parts[-1]] = v


def switch_row(group, key, on):
    """Writes what switching a row's effect on writes (switchRow of core/switches.js), after the row's knob has been set.
    A row the plugin's view rows switch on is its own switch, so it writes only its ROW_ON fields; a row they only switch off writes its switches and ROW_ON fields as rig overrides, the edge finish while the lens has none, and the wear level while no contamination component is on.
    Depth of field writes its switch and ROW_ON fields through its rig knobs.
    Switching off writes nothing beyond the row's knob, which the plugin folds into the rig."""
    import lensed_rig
    if not on or key not in ROW_SWITCHES:
        return
    if key == "depthOfField":
        for path, v in [(ROW_SWITCHES[key][0], True)] + sorted(ROW_ON.get(key, {}).items()):
            if lensed_rig.value(group, path) != v:
                lensed_rig.set_value(group, path, v)
        return
    try:
        doc = lensed_rig.merged_rig(group)
    except Exception:
        return
    sets = dict(ROW_ON.get(key, {}))
    if key in OFF_ONLY_ROWS:
        for path in ROW_SWITCHES[key]:
            sets[path] = True
    if key == "edgeScatter" and not has_finish(doc):
        sets["lens.edgeFinish"] = EDGE_SCATTER_FINISH
    wear = key == "contamination" and not any(_rig_value(doc, path) is True for path in CONTAMINATION_COMPONENTS)
    if sets:
        # Written as overrides directly: lensed_rig.set_value takes a row's own switch, such as edgeScatter.enabled, as the row knob.
        data = lensed_rig.overrides(group)
        for path, v in sets.items():
            _set_path(data, path, v)
        _SYNCING[0] += 1
        try:
            lensed_rig.write_overrides(group, data)
        finally:
            _SYNCING[0] -= 1
    if wear and group.knob("condition_wear") is not None:
        _SYNCING[0] += 1
        try:
            group["condition_wear"].setValue(CONTAMINATION_WEAR)
        finally:
            _SYNCING[0] -= 1
        wear_chosen(group)
    sync_rig_knobs(group)


def enable_row_knobs(group):
    """Enables the knobs a row is the master over (ROW_MASTERED_KNOBS) while the row is on, and disables them while it is off."""
    for key, names in ROW_MASTERED_KNOBS.items():
        row = group.knob(key + "_on")
        if row is None:
            continue
        on = bool(row.value())
        for name in names:
            knob = group.knob(name)
            if knob is not None and bool(knob.enabled()) != on:
                knob.setEnabled(on)


def knob_changed(group, knob):
    name = knob.name()
    # A key or an expression set on the focus distance, the f-number, or the zoom routes it to the plugin parameter a render reads at each frame.
    if name in FRAME_RIG_KNOBS or name in FRAME_LINKS or name == "showPanel":
        link_frame_fields(group, _inner(group))
    if name in ("rig", "rig_file"):
        _apply_rig(group)
        follow_plate(group)
    elif name == "showPanel":
        _apply_rig(group)
        _show_sources(group)
        refresh_scene(group)
        follow_plate(group)
    elif name == "plate_fit":
        # A value carried over by a rebuild or set by the panel's own work leaves the fit's overrides as they are.
        if not _SYNCING[0]:
            plate_fit_changed(group)
    elif name == "sources":
        _show_sources(group)
        refresh_scene(group)
    elif name == "manual_add":
        _show_sources(group)
    elif name == "lens_choice":
        _lens_chosen(group)
        follow_plate(group)
    elif re.match(r"scene_light\d+(_gain)?$", name):
        _light_row_changed(group, name)
    elif name in ("condition_build", "condition_wear", "condition_seed"):
        if not _SYNCING[0]:
            {"condition_build": build_chosen, "condition_wear": wear_chosen, "condition_seed": seed_changed}[name](group)
    elif name == "contamination_preset":
        _contamination_preset_chosen(group)
    elif name in _CONTAMINATION_KNOBS:
        _contamination_field_changed(group, name)
    elif name in _AUTO_KNOBS:
        _auto_changed(group, name)
    elif name in _RIG_KNOBS:
        path = _RIG_KNOBS[name][0]
        # A sensor width or plate focal length set by hand switches Fit to plate off, so the hand value stays.
        if path in FIT_PATHS and not _SYNCING[0] and group.knob("plate_fit") is not None and group["plate_fit"].value():
            group["plate_fit"].setValue(False)
        _rig_field_changed(group, name)
        # Depth of field switched on also writes its ROW_ON fields, Fill and Compensate vignetting.
        if path == ROW_SWITCHES["depthOfField"][0] and not _SYNCING[0] and knob.value():
            switch_row(group, "depthOfField", True)
        if path in (ZOOM_PATH, "sensor.focusDistanceMm", "depthOfField.plateOverscan"):
            follow_plate(group)
    elif name == "rig_barrel_preset":
        _barrel_preset_chosen(group)
    elif name in ("grain_preset", "noise_preset"):
        _sensor_preset_chosen(group, name[: -len("_preset")])
    elif name == "focus_point":
        pick_focus(group)
        follow_plate(group)
    elif name in ("focus_view", "depth_unit", "depth_inverse"):
        _update_focus_preview(group)
    elif name in ("depth_layers_on", "depth_layers"):
        _depth_layers_changed(group)
    elif name == "layers_on" or (name.endswith("_on") and name[:-3] in LAYER_KEYS):
        if name != "layers_on" and not _SYNCING[0]:
            switch_row(group, name[:-3], bool(knob.value()))
        _sync_layers(group, name)
        enable_row_knobs(group)
    elif name.endswith("_on") and name[:-3] in SECTION_KEYS:
        if not _SYNCING[0]:
            switch_row(group, name[:-3], bool(knob.value()))
        enable_row_knobs(group)
    elif name == "inputChange":
        _update_plate_fallback(group)
        _wire_depth(group)
        _scene_picks_3d(group)
        refresh_scene(group)
        follow_plate(group)
    elif name in ("scene_camera", "lens_fit", "occlusion", "occlusion_ignore"):
        refresh_scene(group)


def _sync_layers(group, name):
    """The Layers switch sets every layer row, and writes what switching each row it turns on writes (switch_row); a row's switch sets the Layers switch to whether any row is on."""
    if _SYNCING[0]:
        return
    switched = []
    _SYNCING[0] += 1
    try:
        rows = [group[key + "_on"] for key in LAYER_KEYS if group.knob(key + "_on") is not None]
        if name == "layers_on":
            on = bool(group["layers_on"].value())
            # Off keeps the rows that were on in a hidden knob, saved with the script; on shows them again, or every row when none was kept.
            saved = group.knob("layers_saved")
            if saved is None:
                saved = nuke.String_Knob("layers_saved", "layers_saved")
                saved.setVisible(False)
                group.addKnob(saved)
            # A second off, with every row already off, keeps what the first one saved.
            if not on and any(knob.value() for knob in rows):
                saved.setValue(" ".join(knob.name() for knob in rows if knob.value()))
            keep = set(saved.value().split()) if on else set()
            # On with nothing kept leaves rows that are already on as they are, and switches every row on when none is.
            if on and not keep and any(knob.value() for knob in rows):
                return
            for knob in rows:
                want = on and (not keep or knob.name() in keep)
                if bool(knob.value()) != want:
                    knob.setValue(want)
                    if want:
                        switched.append(knob.name()[:-3])
            if on:
                saved.setValue("")
        elif group.knob("layers_on") is not None:
            any_on = any(bool(knob.value()) for knob in rows)
            if bool(group["layers_on"].value()) != any_on:
                group["layers_on"].setValue(any_on)
            # A row switched on by hand starts a new choice of rows.
            if any_on and group.knob("layers_saved") is not None:
                group["layers_saved"].setValue("")
    finally:
        _SYNCING[0] -= 1
    for key in switched:
        switch_row(group, key, True)


def _scene_picks_3d(group):
    """Sets Sources to 3D when a node is newly connected to the Scene input while Sources is Plate.

    The node last seen on the Scene input is kept in the hidden knob scene_seen.
    Reconnecting the plate, or choosing Plate again later, leaves Sources alone.
    """
    node = group.input(1)
    name = node.fullName() if node is not None else ""
    knob = group.knob("scene_seen")
    if knob is None:
        knob = nuke.String_Knob("scene_seen", "scene_seen")
        knob.setVisible(False)
        group.addKnob(knob)
    if name == knob.value():
        return
    knob.setValue(name)
    if name and group["sources"].value() == "Plate":
        group["sources"].setValue("3D")


def on_create(group):
    """Re-resolve the rig against this Nuke's lens library (script load, copy and paste, other trees), and rebuild the panel of a Group from an earlier version."""
    if group.knob("rig") is None:
        return
    if any(group.knob(name) is None for name in CURRENT_KNOBS) or any(group.knob(name) is not None for name in OLD_KNOBS):
        # Rebuilding the panel removes and adds knobs, which in Nuke's window waits until the script has loaded (_inside_later).
        _inside_later(group, _upgrade)
        return
    _settle(group)


def _upgrade(group):
    _rebuild_panel(group)
    _settle(group)


def _settle(group):
    _apply_ranges(group)
    _apply_switch_labels(group)
    _ensure_scene_input(group)
    _ensure_depth_inputs(group)
    inner = _inner(group)
    _unsaved_inner_lens(inner)
    _link_sources(group, inner)
    link_frame_fields(group, inner)
    _apply_animation(group)
    _show_sources(group)
    if inner is not None and group.node("view_switch") is None:
        _ensure_view_switch(group, inner)
    if group.node("plate_fallback") is None:
        _inside_later(group, _make_plate_fallback)
    else:
        _update_plate_fallback(group)
    _ensure_focus_preview(group)
    _apply_rig(group)


# ---- The other modules of the panel ----

# Imported last: each reads names of this module when it is imported, and this module holds every name of theirs.
from lensed_nuke_build import (  # noqa: E402,F401
    retrack, _inner, _open_app_knob, _section, _switch_section, _add_knobs, _mirrors, _label_mirrors, _show_mirrors, _inside_later, _ensure_scene_input, _ensure_depth_inputs,
    _make_scene_input, _link_inner, _ensure_view_switch, _make_view_switch, _make_plate_fallback, _update_plate_fallback, working_colorspace_index,
    create, _set_callbacks, _create, _slot_param, _link_sources, _rebuild_panel, _apply_ranges, _switch_label, _apply_switch_labels,
    _switch_default, first_look_sources, first_look, LAZY_KNOBS, _unsaved_inner_lens,
    per_frame, link_frame_fields, _apply_animation, _clear_static_animation,
)
from lensed_nuke_lights import (  # noqa: E402,F401
    SCENE_LIGHTS_CALL, _REREAD, reread_scene, _show_sources, _light_paths, light_selection, _show_light_rows, _write_light_selection, _rig_lights,
    _choice, _fill_light_rows, _redraw_panel, set_light_selection, _light_row_changed, _USD, _usd, scene_stage, scene_cameras, INJECT_SUFFIX, _nuke_camera_lens,
    scene_lights, scene_lights_text, FOCAL_TOLERANCE, _lens_match, refresh_scene,
)
from lensed_nuke_tabs import (  # noqa: E402,F401
    log_slider, _add_rig_fields, _CONTAMINATION_KNOBS, _contamination_value, contamination_preset, _preset_label, _sync_contamination, _contamination_field_changed,
    _contamination_preset_chosen, _rig_field_value, _sync_rig_fields, sync_rig_knobs, reset_to_lens, _rig_field_changed, _barrel_preset_chosen,
    sensor_preset, _sensor_preset_label, _sync_sensor_presets, _sensor_preset_chosen, auto_field_value, auto_number, _auto_changed,
)
from lensed_nuke_condition import (  # noqa: E402,F401
    add_condition_knobs, build_chosen, wear_chosen, seed_changed, condition_follow_lens, sync_condition,
)
from lensed_nuke_focus import (  # noqa: E402,F401
    PREVIEW_KNOBS, depth_to_mm, depth_slot, _wire_depth, _depth_layers_changed, focus_from_depth, _engine, pick_focus, focus_constants, _ensure_focus_preview, _make_focus_preview, _update_focus_preview,
    plate_camera, lens_fov, update_plate_info, frame_focal, frame_sensor_height, recommended_focal, lens_format, coverage, apply_plate_fit, plate_fit_changed, follow_plate, FIT_PATHS,
)
