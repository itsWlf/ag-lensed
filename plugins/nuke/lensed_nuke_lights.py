"""Scene lights of the Lensed Group (lensed_nuke.py): the Sources choice, the light rows, and the read of the 3D scene on the Scene input.

Import lensed_nuke, which holds every name of this module, not this module.
"""

import json
import os
import re
import threading

import nuke

import lensed_nuke as lnuke


# Trailing spaces of the plugin's Scene lights expression: changing their number makes Nuke evaluate it, and so read the scene, again.
SCENE_LIGHTS_CALL = "[python {__import__('lensed_nuke').scene_lights_text()}]"
_REREAD = [0]


def reread_scene(group):
    """Reads the 3D scene again: the plugin's next render evaluates the scene lights afresh, and the Camera choices, light rows, and the line under them follow the stage as it is now."""
    inner = lnuke._inner(group)
    if inner is not None and inner.knob("sceneLights") is not None:
        _REREAD[0] = _REREAD[0] % 8 + 1
        inner["sceneLights"].setValue(SCENE_LIGHTS_CALL + " " * _REREAD[0])
    cached = getattr(_USD[0], "_static_triangles", None)
    if cached is not None:
        cached.clear()
    _SCENE_CACHE.clear()
    refresh_scene(group)


# ---- Sources ----

def _show_sources(group):
    """Shows the knobs of the current Sources choice and hides the others."""
    if group.knob("sources") is None:
        return
    current = group["sources"].value()
    shown = set(lnuke.SOURCE_KNOBS.get(current, ()))
    # The manual source's knobs also show on Plate and Plate + 3D while Add manual source is on.
    if lnuke.reads_plate(current) and group.knob("manual_add") is not None and group["manual_add"].value():
        shown.update(lnuke.SOURCE_KNOBS["Manual"])
    for names in lnuke.SOURCE_KNOBS.values():
        for name in names:
            if group.knob(name) is not None:
                group[name].setVisible(name in shown)
    _show_light_rows(group)


def _light_paths(group):
    """The light paths of the scene light rows, in slot order."""
    knob = group.knob("scene_light_paths")
    try:
        paths = json.loads(knob.value()) if knob is not None and knob.value() else []
    except ValueError:
        return []
    return [p for p in paths if isinstance(p, str)] if isinstance(paths, list) else []


def light_selection(group):
    """Every scene light's choice the Group holds, {lightPath: {enabled, gain}} as the rig's sources.usd.lights."""
    knob = group.knob("scene_light_sel")
    try:
        data = json.loads(knob.value()) if knob is not None and knob.value() else {}
    except ValueError:
        return {}
    return data if isinstance(data, dict) else {}


def _show_light_rows(group):
    """Shows a row per light of the scene while the Sources choice takes the scene's lights."""
    if group.knob("scene_light1") is None:
        return
    count = len(_light_paths(group)) if lnuke.reads_scene(group["sources"].value()) else 0
    for slot in range(1, lnuke.SCENE_LIGHT_SLOTS + 1):
        for name in ("scene_light%d" % slot, "scene_light%d_gain" % slot):
            group[name].setVisible(slot <= count)
    lnuke._show_mirrors(group)


def _write_light_selection(group):
    """Hands the Group's light choices to the plugin, which patches them into the rig's sources.usd.lights."""
    inner = lnuke._inner(group)
    if inner is None or inner.knob("sceneLightSelection") is None:
        return
    sel = light_selection(group)
    text = json.dumps(sel, sort_keys=True, separators=(",", ":")) if sel else ""
    if inner["sceneLightSelection"].value() != text:
        inner["sceneLightSelection"].setValue(text)


def _rig_lights(group):
    """The rig file's sources.usd.lights, the choices a rig from the app carries."""
    path = lnuke.rig_path(group)
    try:
        with open(path, encoding="utf-8") as fh:
            lights = ((json.load(fh).get("sources") or {}).get("usd") or {}).get("lights")
    except Exception:
        return {}
    return lights if isinstance(lights, dict) else {}


def _choice(value):
    """A light choice {enabled, gain} from a rig's or the Group's entry for it, on at gain 1 by default."""
    value = value if isinstance(value, dict) else {}
    gain = value.get("gain")
    return {"enabled": value.get("enabled") is not False, "gain": float(gain) if isinstance(gain, (int, float)) and gain >= 0 else 1.0}


def _fill_light_rows(group, lights):
    """Points the light rows at the scene's lights, the first SCENE_LIGHT_SLOTS of them; a light the Group has no choice for takes the rig's, else on at gain 1."""
    if group.knob("scene_light1") is None:
        return
    sel = light_selection(group)
    rig = None
    listed = [l for l in lights if isinstance(l, dict) and l.get("path")][:lnuke.SCENE_LIGHT_SLOTS]
    for light in listed:
        if light["path"] not in sel:
            rig = _rig_lights(group) if rig is None else rig
            sel[light["path"]] = _choice(rig.get(light["path"]))
    relabeled = False
    lnuke._SYNCING[0] += 1
    try:
        for slot, light in enumerate(listed, 1):
            on = group["scene_light%d" % slot]
            label = re.sub(r"[\[\]{}\\$<>]", "", "%s (%s)" % (light["path"], light.get("type", "light")))
            if on.label() != label:
                on.setLabel(label)
                relabeled = True
            choice = _choice(sel[light["path"]])
            lnuke._set_if_changed(on, choice["enabled"])
            lnuke._set_if_changed(group["scene_light%d_gain" % slot], choice["gain"])
        lnuke._set_if_changed(group["scene_light_paths"], json.dumps([l["path"] for l in listed]))
        lnuke._set_if_changed(group["scene_light_sel"], json.dumps(sel, sort_keys=True) if sel else "")
    finally:
        lnuke._SYNCING[0] -= 1
    _write_light_selection(group)
    if relabeled:
        lnuke._label_mirrors(group, ["scene_light%d" % slot for slot in range(1, len(listed) + 1)])
    _show_light_rows(group)
    if relabeled:
        _redraw_panel(group)


def _redraw_panel(group):
    """Opens the Group's panel again when it is showing: an open panel keeps drawing a knob's earlier label after setLabel.
    It runs once the main loop is free, outside the knobChanged that relabeled the rows."""
    if not nuke.GUI:
        return
    name = group.fullName()

    def run():
        node = nuke.toNode(name)
        if node is not None and node.shown():
            node.hideControlPanel()
            node.showControlPanel()

    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    QtCore.QTimer.singleShot(0, run)


def set_light_selection(group, lights):
    """Takes the light choices of a rig (sources.usd.lights, such as one the app sent back) into the Group's rows."""
    if group.knob("scene_light_sel") is None or not isinstance(lights, dict):
        return
    sel = light_selection(group)
    for path, value in lights.items():
        sel[path] = _choice(value)
    group["scene_light_sel"].setValue(json.dumps(sel, sort_keys=True) if sel else "")
    lnuke._SYNCING[0] += 1
    try:
        for slot, path in enumerate(_light_paths(group), 1):
            choice = _choice(sel.get(path))
            lnuke._set_if_changed(group["scene_light%d" % slot], choice["enabled"])
            lnuke._set_if_changed(group["scene_light%d_gain" % slot], choice["gain"])
    finally:
        lnuke._SYNCING[0] -= 1
    _write_light_selection(group)


def _light_row_changed(group, name):
    """A light row's switch or gain, set on the panel, becomes that light's choice."""
    if lnuke._SYNCING[0]:
        return
    slot = int(re.match(r"scene_light(\d+)", name).group(1))
    paths = _light_paths(group)
    if slot > len(paths):
        return
    sel = light_selection(group)
    sel[paths[slot - 1]] = {"enabled": bool(group["scene_light%d" % slot].value()), "gain": max(0.0, float(group["scene_light%d_gain" % slot].value()))}
    group["scene_light_sel"].setValue(json.dumps(sel, sort_keys=True))
    _write_light_selection(group)


_USD = [None]


def _usd():
    """The app's USD reader (host/py/lensed_host/usd.py), from the bundle's Resources/python, loaded once."""
    if _USD[0] is None:
        import importlib.util
        bundle = lnuke.bundle_dir()
        path = os.path.join(bundle, "Contents", "Resources", "python", "usd.py") if bundle else ""
        if not os.path.isfile(path):
            raise RuntimeError("the USD reader is missing from the Lensed bundle: " + path)
        spec = importlib.util.spec_from_file_location("lensed_usd", path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _USD[0] = module
    return _USD[0]


def scene_stage(group):
    """The USD stage of the node on the Scene input, or None."""
    node = group.input(1)
    if node is None or not hasattr(node, "getStage"):
        return None
    try:
        return node.getStage()
    except Exception:
        return None


def scene_cameras(stage):
    """Paths of the cameras in a stage, in traversal order."""
    from pxr import Usd, UsdGeom
    return [p.GetPath().pathString for p in stage.Traverse(Usd.TraverseInstanceProxies()) if p.IsA(UsdGeom.Camera)]


# The suffix of the prim a Nuke Camera node authors on the stage of its 3D system, /<node>_Inject.
INJECT_SUFFIX = "_Inject"


def _nuke_camera_lens(prim_path, frame):
    """The focal length and apertures in mm of the Nuke Camera node behind an injected camera prim (/<node>_Inject) at a frame, or None.
    With Live Read on, the node shows the file's lens values but its prim does not author focalLength, so the stage gives the USD fallback of 50 mm; the knobs hold the values the node shows, animated and live.
    Knobs in hundredths of a millimeter, as a camera read from USD keeps them, read as millimeters by the rule of usd.py: times 100 when that makes a plausible aperture, else as they are."""
    name = prim_path.rsplit("/", 1)[-1]
    if not name.endswith(INJECT_SUFFIX):
        return None
    node = nuke.toNode(name[: -len(INJECT_SUFFIX)])
    if node is None or any(node.knob(k) is None for k in ("focal", "haperture", "vaperture")):
        return None
    focal, h, v = (float(node[k].getValueAt(frame)) for k in ("focal", "haperture", "vaperture"))
    if not (focal > 0 and h > 0):
        return None
    scale = 100.0 if 1.0 <= h * 100.0 <= 100.0 else 1.0
    lens = {"focalLengthMm": focal * scale, "horizontalApertureMm": h * scale, "verticalApertureMm": v * scale, "lensFrom": node.name()}
    # The focus distance in scene units and the f-number, which the rig's camera input channels read (docs/schema/animation.md).
    for knob, key in (("focal_point", "focusDistance"), ("fstop", "fNumber")):
        if node.knob(knob) is not None:
            value = float(node[knob].getValueAt(frame))
            if value > 0:
                lens[key] = value
    return lens


def scene_lights(group, frame):
    """The camera and lights of the Scene input's stage at a frame (usd.py lights_and_camera), or None when there is no stage.
    A camera a Nuke Camera node injects takes its lens values from that node's knobs at the frame (_nuke_camera_lens)."""
    stage = scene_stage(group)
    if stage is None:
        return None
    camera = group["scene_camera"].value() if group.knob("scene_camera") is not None else ""
    if camera not in scene_cameras(stage):
        camera = ""
    unit_mm = lnuke.SCENE_UNITS[int(group["scene_unit"].getValue())][1] if group.knob("scene_unit") is not None else None
    occlusion = group.knob("occlusion") is not None and bool(group["occlusion"].value())
    ignore = tuple(p for p in re.split(r"[\s,]+", group["occlusion_ignore"].value()) if p) if group.knob("occlusion_ignore") is not None else ()
    # The rig file's choices (the app's per source settings, and the meshes and xforms it switched on) under the node's own switches and gains.
    selection = {path: dict(choice) for path, choice in _rig_lights(group).items() if isinstance(choice, dict)}
    for path, choice in light_selection(group).items():
        selection[path] = {**selection.get(path, {}), **choice}
    # A bundle's usd.py may be older: each call leaves out the keyword arguments it added since.
    base = {"camera_prim": camera or None, "time": frame}
    attempts = (
        {**base, "scene_unit_mm": unit_mm, "occlusion": occlusion, "occlusion_ignore": ignore, "selection": selection},
        {**base, "scene_unit_mm": unit_mm, "occlusion": occlusion, "occlusion_ignore": ignore},
        {**base, "scene_unit_mm": unit_mm},
        base,
    )
    for index, arguments in enumerate(attempts):
        try:
            data = _usd().lights_and_camera(stage, **arguments)
            break
        except TypeError:
            if index == len(attempts) - 1:
                raise
    cam = (data or {}).get("camera")
    if cam:
        try:
            lens = _nuke_camera_lens(cam.get("path", ""), frame)
        except Exception:
            lens = None
        if lens:
            cam.update(lens)
    return data


def _scene_lights_json(group, frame):
    """The scene lights of a Group at a frame as JSON, or empty; reads the stage, so only Nuke's main thread calls it."""
    try:
        data = scene_lights(group, frame)
    except Exception:
        return ""
    if not data or not data.get("camera"):
        return ""
    return json.dumps(data, separators=(",", ":"))


# The scene lights JSON by Group, frame, and the settings it depends on, filled on Nuke's main thread only; a render thread never reads the stage.
# The 3D system's stage reads wait on the main thread, so a render thread reading the stage while holding Python waits on a main thread that waits on Python, and Nuke's window stops.
_SCENE_CACHE = {}
_SCENE_PENDING = set()
# The most frames the cache keeps before it is emptied.
SCENE_CACHE_MAX = 2000


def _scene_key(group, frame):
    """What the scene lights of a Group at a frame depend on: its name, the frame, the Sources choice, the scene camera, unit, occlusion, light choices, rig, and the node on the Scene input."""
    def value(name):
        knob = group.knob(name)
        return knob.value() if knob is not None else None
    scene = group.input(1)
    return (group.fullName(), frame, value("sources"), value("scene_camera"), value("scene_unit"), value("occlusion"), value("occlusion_ignore"),
            value("scene_light_sel"), lnuke.rig_path(group), scene.fullName() if scene is not None else "")


def _store_scene(key, text):
    if len(_SCENE_CACHE) >= SCENE_CACHE_MAX:
        _SCENE_CACHE.clear()
    _SCENE_CACHE[key] = text


def _fill_scene(key):
    """Reads the scene lights a render thread asked for, on Nuke's main thread, and makes the plugin evaluate its Scene lights again so the render takes them."""
    _SCENE_PENDING.discard(key)
    group = nuke.toNode(key[0])
    if group is None or _scene_key(group, key[1]) != key:
        return
    _store_scene(key, _scene_lights_json(group, key[1]))
    inner = lnuke._inner(group)
    if inner is not None and inner.knob("sceneLights") is not None:
        _REREAD[0] = _REREAD[0] % 8 + 1
        inner["sceneLights"].setValue(SCENE_LIGHTS_CALL + " " * _REREAD[0])


def scene_lights_text():
    """The Scene lights of the plugin node evaluating this call: the scene at the frame being rendered as JSON, or empty when Sources takes no scene lights or there is no scene.
    On a render thread it gives the cached lights of the frame; without them it gives none for now and has the main thread read them (_fill_scene), which renders the frame again with them."""
    group = nuke.thisParent()
    if group is None or group.knob("sources") is None or not lnuke.reads_scene(group["sources"].value()):
        return ""
    frame = nuke.frame()
    key = _scene_key(group, frame)
    if key in _SCENE_CACHE:
        return _SCENE_CACHE[key]
    if threading.current_thread() is threading.main_thread():
        text = _scene_lights_json(group, frame)
        _store_scene(key, text)
        return text
    if key not in _SCENE_PENDING:
        _SCENE_PENDING.add(key)
        nuke.executeInMainThread(_fill_scene, (key,))
    return ""


# Relative difference of the scene camera's focal length from the lens's above which the flare does not line up with the lights, as the app's USD lens check (core/usdcamera.js).
FOCAL_TOLERANCE = 0.02


def _lens_match(group, camera_focal):
    """A note when the scene camera's focal length differs from the lens's and the lens fit is Physical, or empty.
    With Fit to camera the lens is mapped to the camera's field, so no difference shows."""
    if group.knob("lens_fit") is not None and group["lens_fit"].value() == lnuke.LENS_FITS[0][0]:
        return ""
    path = lnuke.rig_path(group)
    try:
        with open(path, encoding="utf-8") as fh:
            lens = lnuke._focal(json.load(fh), path)
    except Exception:
        return ""
    if not lens or not camera_focal or abs(camera_focal - lens) <= FOCAL_TOLERANCE * lens:
        return ""
    return "<br>The camera is %g mm and the lens is %g mm; with Physical, the flare does not line up with the lights." % (round(camera_focal, 1), round(lens, 1))


def refresh_scene(group):
    """The Camera choices and the line under them from the stage on the Scene input."""
    if group.knob("scene_camera") is None:
        return
    stage = scene_stage(group)
    cameras = scene_cameras(stage) if stage is not None else []
    knob = group["scene_camera"]
    current = knob.value()
    values = [lnuke.FIRST_CAMERA] + cameras
    if list(knob.values()) != values:
        knob.setValues(values)
        if current in values:
            knob.setValue(current)
    note = ""
    if stage is None:
        info = "Connect a 3D scene to the Scene input." if group.input(1) is None else "The Scene input has no 3D scene."
    elif not cameras:
        info = "The scene has no camera."
    else:
        try:
            data = scene_lights(group, nuke.frame())
            n = len(data["lights"]) if data else 0
            _fill_light_rows(group, (data or {}).get("lights") or [])
            camera = (data or {}).get("camera") or {}
            info = "%d light%s, seen through %s" % (n, "" if n == 1 else "s", camera.get("path", ""))
            if camera.get("focalLengthMm") and camera.get("horizontalApertureMm"):
                info += " (%g mm, aperture %g mm)" % (round(float(camera["focalLengthMm"]), 3), round(float(camera["horizontalApertureMm"]), 3))
            hidden = ["%s %d%%" % (l["path"].rsplit("/", 1)[-1], round(100 * l["visibleFraction"])) for l in (data or {}).get("lights", []) if l.get("visibleFraction", 1.0) < 0.995]
            if hidden:
                info += "; visible: " + ", ".join(hidden[:6]) + (", ..." if len(hidden) > 6 else "")
            if n > lnuke.SCENE_LIGHT_SLOTS:
                info += "; the first %d are listed, the others keep the rig's choice" % lnuke.SCENE_LIGHT_SLOTS
            if camera.get("horizontalApertureMm"):
                lnuke._set_if_changed(group["scene_aperture"], float(camera["horizontalApertureMm"]))
            if camera.get("focalLengthMm") and group.knob("scene_focal") is not None:
                lnuke._set_if_changed(group["scene_focal"], float(camera["focalLengthMm"]))
            if (data or {}).get("metersPerUnitAuthored"):
                info += "; the stage's unit is %g m" % data["metersPerUnit"]
            note = _lens_match(group, camera.get("focalLengthMm"))
            if group.knob("lens_fit") is not None and group["lens_fit"].value() == lnuke.LENS_FITS[0][0]:
                info += "; the lens is mapped to the camera's field"
        except Exception as exc:
            info = "Cannot read the scene: %s" % exc
    lnuke._set_if_changed(group["scene_info"], "<font color=#9ab>%s%s</font>" % (re.sub(r"[<>\[\]{}$]", "", info), note))
