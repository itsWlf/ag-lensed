"""Opens a Lensed Group in the Lensed app and takes the look back, the way Optical Flares opens its editor.

open_in_app(group) writes the current frame of the Group's input to an EXR and a link file, `<node>.lensedlink.json`, beside it.
The link file is a scene document (core/scene.js) with the Group's rig, threshold, exposure, ghost resolution, scene unit, plate switch, depth layers, and layer switches and gains, plus a link block naming the node.
With OCIO color management, the link names the Viewer's display transform, its OCIO config, display, and view (link.view, view_transform), and the app's sidecar builds it from the same config, so the app shows the frame as Nuke's Viewer does.
It starts the app on the link file (`--link <path>`), or opens a running server in a browser when no app is found.
The app shows Accept and Cancel; either writes `<node>.lensedreturn.json` beside the link file (serve.py /api/link/write) and closes the window.
A timer polls that file and applies an accepted scene to the Group (apply_return); it stops after an answer, when the app window closes without one, or when the node is deleted.

Files go in `<script dir>/<script name>_lensed/`, or in the temp folder for an unsaved script.
The app is found from the environment variable LENSED_APP (the executable), then the release build of this repository (app/src-tauri/target/release/lensed.exe).
LENSED_URL names a running server to open in a browser instead (default http://127.0.0.1:8190), used when no executable is found.
"""

import hashlib
import io
import json
import math
import os
import re
import subprocess
import tempfile
import time
import webbrowser

try:
    from urllib.parse import quote
    from urllib.request import urlopen
except ImportError:  # Python 2 Nuke
    from urllib import quote
    from urllib2 import urlopen

import nuke

import lensed_nuke as lnuke

LINK_SUFFIX = ".lensedlink.json"
# The version of this build of Lensed (core/version.js LENSED_VERSION), which a rig or scene this plugin writes records in meta.writtenBy.
LENSED_VERSION = "0.1.1"
RETURN_SUFFIX = ".lensedreturn.json"
POLL_MS = 500
DEFAULT_URL = "http://127.0.0.1:8190"

# Index of the Group's colorspace knob to the scene's colorspace ids (serve.py /api/exr/emitters).
COLORSPACE_IDS = ("rec709", "acescg", "aces2065-1")

# The view LUT the app's sidecar builds from the Viewer's transform: points per axis of the cube, and the log2 shaper its input passes through, a linear value v at code (log2(v) - VIEW_LUT_MIN_STOPS) / VIEW_LUT_RANGE_STOPS.
VIEW_LUT_SIZE = 64
VIEW_LUT_MIN_STOPS = -12.0
VIEW_LUT_RANGE_STOPS = 22.0


_WATCHERS = {}


def _slash(path):
    return path.replace("\\", "/")


def session_dir():
    """The folder for link files and frames: beside the script, or in the temp folder for an unsaved script."""
    script = nuke.root().name()
    if script and script != "Root":
        base = os.path.dirname(script)
        stem = os.path.splitext(os.path.basename(script))[0]
        folder = os.path.join(base, stem + "_lensed")
    else:
        folder = os.path.join(tempfile.gettempdir(), "lensed_nuke")
    if not os.path.isdir(folder):
        os.makedirs(folder)
    return _slash(folder)


def _paths(group):
    folder = session_dir()
    name = group.fullName().replace(".", "_")
    return {
        "link": "%s/%s%s" % (folder, name, LINK_SUFFIX),
        "return": "%s/%s%s" % (folder, name, RETURN_SUFFIX),
        "plate": "%s/%s.plate.exr" % (folder, name),
        "tracked": "%s/%s.tracked.json" % (folder, name),
        "folder": folder,
        "name": name,
    }


def rig_path(group):
    """The rig JSON the Group renders with, or None."""
    path = lnuke.rig_path(group)
    return path if path and os.path.isfile(path) else None


def _render_plate(group, path, frame):
    """Writes the Group's input at frame to a 32 bit float EXR, in the script's working space (no view transform), tagged with the Group's Colorspace.
    The header attribute lensedColorspace names the primaries (rec709, acescg, or aces2065-1), which the app reads when the link does not say (lensed_host.exr.colorspace_hint)."""
    source = group.input(0)
    if source is None:
        return False
    colorspace = COLORSPACE_IDS[int(group["colorspace"].getValue())]
    with nuke.root():
        tag = nuke.nodes.ModifyMetaData()
        write = nuke.nodes.Write(file=path, file_type="exr")
        try:
            tag.setInput(0, source)
            # Nuke writes metadata under exr/ as header attributes of that name.
            tag["metadata"].fromScript("{set exr/lensedColorspace %s}" % colorspace)
            write.setInput(0, tag)
            write["channels"].setValue("rgb")
            if "datatype" in write.knobs():
                write["datatype"].setValue("32 bit float")
            if "raw" in write.knobs():
                write["raw"].setValue(True)
            if "metadata" in write.knobs():
                try:
                    write["metadata"].setValue("default metadata and exr/*")
                except Exception:
                    pass
            nuke.execute(write, frame, frame)
        finally:
            nuke.delete(write)
            nuke.delete(tag)
    return os.path.isfile(path)


def _render_depth(group, paths, frame):
    """Writes each depth layer of the Group at frame to an EXR of its image's RGBA and its depth in depth.Z, as the plugin takes the layers (lensed_nuke_focus._slots).
    Returns the scene's inputs.depth (docs/SCENE.md) with the Group's Depth unit and Inverse depth, or None when no layer has an image and a depth."""
    import lensed_nuke_focus as focus
    layers = []
    for i, slot in enumerate(focus._slots(group)):
        if slot["outer"] is None or slot["color_outer"] is None:
            continue
        path = "%s/%s.depth%d.exr" % (paths["folder"], paths["name"], i + 1)
        with nuke.root():
            nodes = []
            try:
                copy = nuke.nodes.Copy(bbox="B")
                nodes.append(copy)
                copy.setInput(0, slot["color_outer"])
                copy.setInput(1, slot["outer"])
                copy["from0"].setValue(slot["channel"])
                copy["to0"].setValue(lnuke.SOURCE_DEPTH_CHANNEL)
                keep = nuke.nodes.Remove(operation="keep", channels="rgba", channels2="depth")
                nodes.append(keep)
                keep.setInput(0, copy)
                write = nuke.nodes.Write(file=path, file_type="exr")
                nodes.append(write)
                write.setInput(0, keep)
                write["channels"].setValue("all")
                if "datatype" in write.knobs():
                    write["datatype"].setValue("32 bit float")
                if "raw" in write.knobs():
                    write["raw"].setValue(True)
                nuke.execute(write, frame, frame)
            finally:
                for node in reversed(nodes):
                    nuke.delete(node)
        if os.path.isfile(path):
            layers.append({"path": path})
    if not layers:
        return None
    return {"layers": layers, "depthUnit": group["depth_unit"].value(), "depthInverse": bool(group["depth_inverse"].value()), "depthFrom": "custom"}


def viewer_process():
    """The display transform of Nuke's Viewer: the active Viewer's viewerProcess, else the script's monitor LUT."""
    try:
        viewer = nuke.activeViewer()
        if viewer is not None and viewer.node().knob("viewerProcess") is not None:
            return viewer.node()["viewerProcess"].value()
    except Exception:
        pass
    knob = nuke.root().knob("monitorLut")
    return knob.value() if knob is not None else ""


def view_transform(group):
    """The Viewer's display transform for the link's view block, which the app's sidecar builds from the same OCIO config (serve.py /api/link/view): {config, colorspace, display, view, name, size, shaperMinStops, shaperRangeStops, space}.
    colorspace is the working space, the space the plate is written in (_render_plate); space is the Group's Colorspace, the primaries the app converts its composite to first.
    None without OCIO color management or a config file."""
    root = nuke.root()
    if root.knob("colorManagement") is None or root["colorManagement"].value() != "OCIO":
        return None
    custom = root.knob("customOCIOConfigPath")
    config = custom.value() if custom is not None and root["OCIO_config"].value() == "custom" else ""
    if not config and root.knob("OCIOConfigPath") is not None:
        config = root["OCIOConfigPath"].value()
    name = viewer_process()
    if not config or not name:
        return None
    # A viewerProcess reads "<view> (<display>)" in Nuke's OCIO mode; without a display the config's default display is taken.
    m = re.match(r"^(.*) \(([^()]*)\)$", name)
    view, display = (m.group(1), m.group(2)) if m else (name, "")
    return {"config": _slash(config), "colorspace": root["workingSpaceLUT"].value(), "display": display, "view": view, "name": name,
            "size": VIEW_LUT_SIZE, "shaperMinStops": VIEW_LUT_MIN_STOPS, "shaperRangeStops": VIEW_LUT_RANGE_STOPS,
            "space": COLORSPACE_IDS[int(group["colorspace"].getValue())]}


def _stops(gain):
    return math.log(gain, 2) if gain > 0 else -20.0


def sent_stops(gain):
    """A row's gain in stops as the link sends it, rounded to six decimals; a gain of 0 is sent as -20 stops."""
    return round(_stops(gain), 6)


# The rows that only switch their sections off, never on, as VIEW_ROWS of engine/lensed-session/src/session.rs marks them.
OFF_ONLY_ROWS = lnuke.OFF_ONLY_ROWS


# The link's sources value for each of the Group's Sources choices, and the rig's sources.mode for it.
LINK_SOURCES = {"Plate": "plate", "3D": "3d", "Manual": "manual", lnuke.HYBRID: "plate3d"}
SOURCE_MODES = {"Plate": "luminance", "3D": "usd", "Manual": "luminance", lnuke.HYBRID: "luminance"}


def _manual_on(group, choice):
    """Whether the Group adds its manual source: on Manual, and with Add manual source on Plate and Plate + 3D."""
    return choice == "Manual" or (lnuke.reads_plate(choice) and group.knob("manual_add") is not None and bool(group["manual_add"].value()))


def build_scene(group, plate_path, depth=None, frame=None):
    """The scene document the app opens: the rig with the Group's knob values patched in, the plate, the depth layers (inputs.depth, _render_depth), the frame, and the layer switches and gains.
    Each row's switch is written into the rig as the rig switch it is, so the app's section switches and Mix checkboxes show the node's rows."""
    # The rig file with the settings changed on the node's tabs, as the node renders it.
    import lensed_rig
    rig = lensed_rig.merged_rig(group)
    choice = group["sources"].value()
    sources = rig.setdefault("sources", {})
    sources["mode"] = SOURCE_MODES[choice]
    # The scene unit and the lens fit are the node's in every Sources choice; on 3D the app sets the sensor width from the camera in link.sceneLights and the rig's camera.fit, as the plugin does.
    camera = rig.setdefault("camera", {})
    camera["sceneUnitToMm"] = lnuke.SCENE_UNITS[int(group["scene_unit"].getValue())][1]
    if group.knob("lens_fit") is not None:
        camera["fit"] = lnuke.LENS_FITS[int(group["lens_fit"].getValue())][1]
    # The node's Plate choice, or on Auto a plate of pixel aspect above 1.01 is a squeezed anamorphic plate, as the plugin reads its input.
    squeeze = group["plate_squeeze"].value()
    squeezed = squeeze == "Squeezed anamorphic" or (squeeze == "Auto" and _format(group).pixelAspect() > 1.01)
    sources["plateSqueeze"] = "squeezed" if squeezed else "desqueezed"
    sources["threshold"] = group["threshold"].value()
    if group.knob("source_gain") is not None:
        sources["gain"] = group["source_gain"].value()
    # The node's choice of the scene's lights over the rig's, as the plugin patches them.
    selection = lnuke.light_selection(group)
    if selection:
        usd = sources.setdefault("usd", {})
        usd["lights"] = dict(usd.get("lights") or {}, **selection)
    track = sources.setdefault("track", {})
    track["enabled"] = bool(group["track"].value())
    # The node's tracking settings are the rig's, as the plugin patches them.
    for name, _, field, kind, _, _ in lnuke.TRACK_KNOBS:
        if group.knob(name) is None:
            continue
        value = group[name].value()
        track[field] = bool(value) if kind == "b" else lnuke.plugin_value(name, int(value) if kind == "i" else float(value))
    # The node's flicker settings are the rig's, as the plugin patches them.
    flicker = rig.setdefault("flicker", {})
    for name, _, field, kind, _, _ in lnuke.FLICKER_KNOBS:
        value = group[name].value()
        if kind == "b":
            value = bool(value)
        elif kind == "l":
            value = int(str(value).split()[0])
        elif kind == "i":
            value = lnuke.plugin_value(name, int(value))
        else:
            value = lnuke.plugin_value(name, float(value))
        part, _, key = field.rpartition(".")
        (flicker.setdefault(part, {}) if part else flicker)[key] = value
    # Every row's switch and the Sections switches, as the plugin folds them into the rig (VIEW_ROWS of engine/lensed-session/src/session.rs), so the app's section switches show what the node renders.
    # A row that can switch its section on writes its switches; a row that cannot keeps the rig's switches while it is on, which switch_row wrote, and writes them off while it is off.
    for key, paths in lnuke.ROW_SWITCHES.items():
        if group.knob(key + "_on") is None:
            continue
        on = bool(group[key + "_on"].value())
        if key in OFF_ONLY_ROWS and on:
            continue
        for path in paths:
            parts = path.split(".")
            node = rig
            for part in parts[:-1]:
                node = node.setdefault(part, {})
            node[parts[-1]] = on
    render = rig.setdefault("render", {})
    render["exposure"] = group["exposure"].value()
    # The node's flare tint is the rig's, as the plugin patches it.
    if group.knob("flare_tint_on") is not None:
        render["flareTint"] = {"enabled": bool(group["flare_tint_on"].value()), "color": [max(0.0, float(v)) for v in group["flare_tint"].value()]}
    if group["ghost_scale"].value() > 0:
        render["ghostScale"] = min(1.0, max(1.0 / 16.0, group["ghost_scale"].value()))
    # Every row of the panel, as the app's layer rows: a switch row (lens blur) has no gain, and a row at gain 0 stays on.
    rows = {}
    for key, _, has_gain in lnuke.LAYER_ROWS:
        gain = group[key + "_gain"].value() if has_gain else 1.0
        rows[key] = {
            "visible": bool(group[key + "_on"].value()),
            "solo": False,
            "gain": sent_stops(gain),
        }
    colorspace = COLORSPACE_IDS[int(group["colorspace"].getValue())]
    # The scene schema's default manual source; the app places it from link.manualPx.
    manual = dict(lnuke.MANUAL_SOURCE, on=_manual_on(group, choice))
    inputs = {}
    if plate_path:
        inputs["plate"] = {"path": plate_path, "colorspace": colorspace}
    if depth:
        inputs["depth"] = dict(depth, colorspace=colorspace)
    # The scene carries no version of its own: the app fills in its current one, and migrates the inline rig from the rig's version (a library rig can be older).
    return {
        "kind": "scene",
        "name": group.name(),
        "rig": rig,
        "inputs": inputs or None,
        "emitters": {"mode": "manual", "manual": [manual], "track": None, "plate": lnuke.reads_plate(choice), "enabled": bool(group["sources_on"].value())},
        # The node's frame, which the app moves to on load (setFreeFrame), so flicker, noise, grain, and animated values match the node's render.
        "frame": frame,
        "view": {"exposure": render["exposure"], "layers": {"rows": rows}},
    }


def written_by(doc):
    """The rig or scene with this plugin recorded as its writer in meta.writtenBy, as core/rig.js withWrittenBy does; a scene's inline rig takes it too."""
    out = dict(doc)
    meta = doc.get("meta")
    out["meta"] = dict(meta if isinstance(meta, dict) else {}, writtenBy="lensed-nuke %s" % LENSED_VERSION)
    rig = out.get("rig")
    if out.get("kind") == "scene" and isinstance(rig, dict) and not isinstance(rig.get("path"), str):
        out["rig"] = written_by(rig)
    return out


def _format(group):
    source = group.input(0)
    return source.format() if source is not None else nuke.root().format()


def manual_px(group):
    """The Group's manual source in its input's pixels, x from the left and y from the bottom, with the input's size, as the link's manualPx."""
    fmt = _format(group)
    pos = group["manual_pos"].value()
    return {"on": _manual_on(group, group["sources"].value()), "x": pos[0], "y": pos[1], "sizePx": group["manual_size"].value(),
            "brightness": group["manual_brightness"].value(), "width": fmt.width(), "height": fmt.height()}


def _launch(link):
    """Starts the app on the link file, or opens a running server in a browser; returns the app's process, "browser", or None."""
    exe = os.environ.get("LENSED_APP")
    if not exe:
        here = os.path.dirname(os.path.abspath(__file__))
        exe = os.path.normpath(os.path.join(here, "..", "..", "app", "src-tauri", "target", "release", "lensed.exe"))
    if exe and os.path.isfile(exe):
        return subprocess.Popen([exe, "--link", link], close_fds=True)
    url = os.environ.get("LENSED_URL", DEFAULT_URL).rstrip("/")
    try:
        urlopen(url + "/api/health", timeout=2).read()
    except Exception:
        return None
    webbrowser.open("%s/?link=%s" % (url, quote(link, safe="")))
    return "browser"


def open_in_app(group):
    """Hands the Group's shot and look to the app, and watches for the answer."""
    current = _WATCHERS.get(group.fullName())
    if current is not None and current["proc"] is not None and current["proc"].poll() is None:
        nuke.message("Lensed: %s is already open in the app. Accept or Cancel there first." % group.fullName())
        return
    if rig_path(group) is None:
        nuke.message("Lensed: the rig file was not found. Choose a lens first.")
        return
    paths = _paths(group)
    frame = int(nuke.frame())
    plate = paths["plate"] if _render_plate(group, paths["plate"], frame) else None
    scene = build_scene(group, plate, _render_depth(group, paths, frame), frame)
    choice = group["sources"].value()
    scene["link"] = {"host": "nuke", "node": group.fullName(), "script": _slash(nuke.root().name()), "frame": frame, "version": 1, "manualPx": manual_px(group),
                     "sources": LINK_SOURCES[choice], "lookOn": bool(group["look_on"].value())}
    if lnuke.reads_scene(choice):
        try:
            lights = lnuke.scene_lights(group, frame)
        except Exception as exc:
            nuke.message("Lensed: cannot read the 3D scene on the Scene input: %s" % exc)
            return
        if not lights or not lights.get("camera"):
            nuke.message("Lensed: Sources is %s; connect a 3D scene with a camera to the Scene input." % choice)
            return
        scene["link"]["sceneLights"] = lights
    view = view_transform(group)
    if view:
        scene["link"]["view"] = view
    if lnuke.reads_plate(choice) and group["track"].value():
        carried = carried_sources(group, paths["tracked"], frame)
        if carried:
            scene["link"]["carried"] = carried
    if os.path.isfile(paths["return"]):
        os.remove(paths["return"])
    with io.open(paths["link"], "w", encoding="utf-8") as fh:
        fh.write(json.dumps(written_by(scene), indent=2))
    how = _launch(paths["link"])
    if how is None:
        nuke.message("Lensed: the app was not found. Set LENSED_APP to the app executable, or start the server and set LENSED_URL.\n\nLink file: " + paths["link"])
        return
    watch(group, paths["return"], how if how != "browser" else None)


def carried_sources(group, path, frame):
    """The sources the node's tracker carries off the plate at `frame`, as the plugin writes them to its Tracked sources file, or [].
    The inner plugin's trackFile is pointed at `path`, and one pixel of the Group is sampled at `frame`, so the plugin renders that frame and writes the file; the tracker holds the frame already when it was viewed, so that render is quick."""
    inner = lnuke._inner(group)
    if inner is None or inner.knob("trackFile") is None:
        return []
    if inner["trackFile"].value() != path:
        inner["trackFile"].setValue(path)
    if os.path.isfile(path):
        os.remove(path)
    try:
        group.sample("rgba.red", 1, 1, frame=frame)
    except Exception:
        return []
    try:
        with io.open(path, encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception:
        return []
    if data.get("frame") != frame:
        return []
    return [e for e in data.get("emitters") or [] if isinstance(e, dict) and e.get("carried")]


def write_rig_file(group, rig):
    """Writes a rig as a rig file named by its content beside the link files and points the Group at it; returns its path.
    A new rig is a new path, so Nuke renders again and the plugin reads the new rig."""
    text = json.dumps(written_by(rig), indent=2)
    paths = _paths(group)
    path = "%s/%s.%s.rig.json" % (paths["folder"], paths["name"], hashlib.sha1(text.encode("utf-8")).hexdigest()[:10])
    if not os.path.isfile(path):
        with io.open(path, "w", encoding="utf-8") as fh:
            fh.write(text)
    lnuke.set_rig_file(group, path)
    return path


def _close(a, b):
    """Whether two rig values are the same number to a millionth, or both absent."""
    if a is None or b is None:
        return a is None and b is None
    try:
        return abs(float(a) - float(b)) <= 1e-6 * max(1.0, abs(float(a)), abs(float(b)))
    except (TypeError, ValueError):
        return a == b


def lens_chosen(rig, sent):
    """Whether the app's rig has another lens than the rig the node sent: another name or another lens file (meta.file, which the app writes when a lens is chosen)."""
    return rig.get("name") != sent.get("name") or _meta(rig).get("file") != _meta(sent).get("file")


def _meta(doc):
    return doc["meta"] if isinstance(doc.get("meta"), dict) else {}


def _keep_lens_fit(group, rig):
    """While Fit to plate is on, puts the lens's own sensor width and plate focal length back in a rig the app sent, so the rig file keeps the lens's values and the fit stays an override.
    For a lens chosen in the app the fit is applied again: the plate focal length the node sent is taken out and the new lens keeps its own sensor width.
    Returns False, leaving the rig as sent, when either value was typed in the app for the same lens, so the app's value is kept and the fit is switched off."""
    import lensed_rig
    if group.knob("plate_fit") is None or not group["plate_fit"].value():
        return False
    base = lensed_rig.rig_document(group)
    sent = lensed_rig.merged_rig(group)
    if lens_chosen(rig, sent):
        plate = "depthOfField.plateFocalMm"
        section = rig.get("depthOfField")
        if isinstance(section, dict) and _close(lnuke._rig_value(rig, plate), lnuke._rig_value(sent, plate)):
            section.pop(plate.split(".")[-1], None)
        return True
    for path in lnuke.FIT_PATHS:
        if not _close(lnuke._rig_value(rig, path), lnuke._rig_value(sent, path)):
            return False
    for path in lnuke.FIT_PATHS:
        parts = path.split(".")
        own = lnuke._rig_value(base, path)
        node = rig
        for part in parts[:-1]:
            node = node.setdefault(part, {})
        if own is None:
            node.pop(parts[-1], None)
        else:
            node[parts[-1]] = own
    return True


def apply_return(group, scene):
    """Applies a scene the app sent back: exposure, threshold, the manual source, and layers, plus the rig as a rig file named by its content and the ghost resolution when they were edited in the app.
    The Sources choice is the node's: the app shows what the node plugs in and does not change it.

    The scene's link block says what was edited (host/web/app.js answerLink); without one, the rig and ghost resolution are taken as edited.
    """
    rig = scene.get("rig") if isinstance(scene.get("rig"), dict) else None
    render = rig.get("render", {}) if rig else {}
    view = scene.get("view") or {}
    link = scene.get("link") or {}
    undo = nuke.Undo()
    undo.begin("Lensed from the app")
    try:
        if rig and link.get("lensEdited", True):
            fitted = _keep_lens_fit(group, rig)
            write_rig_file(group, rig)
            # The app's rig was the rig file with the node's tab settings in it, so the new rig file holds them.
            inner = lnuke._inner(group)
            if inner is not None and inner.knob("rigOverrides") is not None:
                inner["rigOverrides"].setValue("")
            # The knobs were synced against the overrides while the rig file changed, so they follow the new rig file alone now.
            lnuke.sync_rig_knobs(group)
            if group.knob("plate_fit") is not None and group["plate_fit"].value():
                if fitted:
                    lnuke.apply_plate_fit(group)
                else:
                    group["plate_fit"].setValue(False)
                lnuke.update_plate_info(group)
        exposure = view.get("exposure", render.get("exposure"))
        if exposure is not None:
            group["exposure"].setValue(exposure)
        threshold = rig.get("sources", {}).get("threshold") if rig else None
        if threshold is not None:
            group["threshold"].setValue(threshold)
        gain = rig.get("sources", {}).get("gain") if rig else None
        if gain is not None and group.knob("source_gain") is not None:
            group["source_gain"].setValue(gain)
        if render.get("ghostScale") and link.get("ghostScaleEdited", True):
            group["ghost_scale"].setValue(render["ghostScale"])
        tint = render.get("flareTint")
        if isinstance(tint, dict) and group.knob("flare_tint_on") is not None:
            if isinstance(tint.get("enabled"), bool):
                group["flare_tint_on"].setValue(tint["enabled"])
            color = tint.get("color")
            if isinstance(color, list) and len(color) == 3:
                group["flare_tint"].setValue([float(c) for c in color])
        # The app's choice of the scene's lights becomes the node's.
        lights = ((rig or {}).get("sources") or {}).get("usd", {}).get("lights")
        if isinstance(lights, dict):
            lnuke.set_light_selection(group, lights)
        unit = ((rig or {}).get("camera") or {}).get("sceneUnitToMm")
        units = [mm for _, mm in lnuke.SCENE_UNITS]
        if isinstance(unit, (int, float)) and group.knob("scene_unit") is not None and float(unit) in units:
            group["scene_unit"].setValue(units.index(float(unit)))
        fit = ((rig or {}).get("camera") or {}).get("fit")
        if group.knob("lens_fit") is not None and fit in [value for _, value in lnuke.LENS_FITS]:
            group["lens_fit"].setValue([value for _, value in lnuke.LENS_FITS].index(fit))
        flicker = (rig or {}).get("flicker")
        if isinstance(flicker, dict):
            for name, _, field, kind, _, _ in lnuke.FLICKER_KNOBS:
                part, _, key = field.rpartition(".")
                value = (flicker.get(part) or {}).get(key) if part else flicker.get(key)
                if value is None:
                    continue
                if kind == "l":
                    group[name].setValue("%d Hz" % int(value))
                elif kind == "b":
                    group[name].setValue(bool(value))
                else:
                    group[name].setValue(value)
        track = ((rig or {}).get("sources") or {}).get("track") or {}
        if isinstance(track.get("enabled"), bool):
            group["track"].setValue(track["enabled"])
        for name, _, field, kind, _, _ in lnuke.TRACK_KNOBS:
            value = track.get(field)
            if value is None or group.knob(name) is None:
                continue
            group[name].setValue(bool(value) if kind == "b" else int(value) if kind == "i" else float(value))
        mp = link.get("manualPx")
        # On Plate and Plate + 3D, the app's manual source switch is the node's Add manual source.
        if isinstance(mp, dict) and isinstance(mp.get("on"), bool) and lnuke.reads_plate(group["sources"].value()) and group.knob("manual_add") is not None:
            group["manual_add"].setValue(mp["on"])
        if isinstance(mp, dict):
            if "x" in mp and "y" in mp:
                group["manual_pos"].setValue([float(mp["x"]), float(mp["y"])])
            if mp.get("brightness", 0) > 0:
                group["manual_brightness"].setValue(float(mp["brightness"]))
            if mp.get("sizePx", 0) > 0:
                group["manual_size"].setValue(float(mp["sizePx"]))
        # Every row with a rig section, the Sections rows too, takes its switch from the rig the app sent back (rowOn); the app's Mix checkboxes are those switches.
        # The rows are set without the work of a change by hand (switch_row), since the rig already holds what the app's switches wrote.
        if rig:
            lnuke._SYNCING[0] += 1
            try:
                for key in lnuke.ROW_SWITCHES:
                    knob = group.knob(key + "_on")
                    if knob is not None and bool(knob.value()) != lnuke.row_on(rig, key):
                        knob.setValue(lnuke.row_on(rig, key))
            finally:
                lnuke._SYNCING[0] -= 1
        # The Look and Sources switches of the section headers.
        if isinstance(link.get("lookOn"), bool):
            group["look_on"].setValue(link["lookOn"])
        enabled = (scene.get("emitters") or {}).get("enabled")
        if isinstance(enabled, bool):
            group["sources_on"].setValue(enabled)
        rows = (view.get("layers") or {}).get("rows") or {}
        keys = [key for key, _, _ in lnuke.LAYER_ROWS]
        soloed = [k for k in keys if (rows.get(k) or {}).get("solo")]
        for key, _, has_gain in lnuke.LAYER_ROWS:
            row = rows.get(key)
            if not row:
                continue
            # A row without a rig section (the plate), or any row when the app sent no rig, takes the app's row.
            if not rig or key not in lnuke.ROW_SWITCHES:
                group[key + "_on"].setValue(bool(row.get("visible", True)) and (not soloed or key in soloed))
            if has_gain:
                stops = float(row.get("gain", 0.0))
                # A gain the app sent back as the node sent it stays as it is, a gain of 0 too.
                if _close(stops, sent_stops(group[key + "_gain"].value())):
                    continue
                # The app's gain is in stops; six significant digits keep 2^log2(100) showing as 100.
                group[key + "_gain"].setValue(float("%.6g" % 2.0 ** stops))
        # The Layers switch shows whether any row is on.
        lnuke._sync_layers(group, "plate_on")
        lnuke.enable_row_knobs(group)
    finally:
        undo.end()


def watch(group, return_path, proc=None):
    """Polls the return file for the app's answer: an accepted scene is applied, a cancel is not, and either ends the watch.

    proc is the app's process when the button started one; the watch also ends when it exits without an answer, or when the node is deleted.
    """
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    name = group.fullName()
    old = _WATCHERS.pop(name, None)
    if old is not None:
        old["timer"].stop()
    state = {"mtime": None, "proc": proc}

    def stop():
        state["timer"].stop()
        if _WATCHERS.get(name) is state:
            _WATCHERS.pop(name, None)

    def poll():
        node = nuke.toNode(name)
        if node is None:
            stop()
            return
        # The window may close right after it writes its answer, so the file is read before the process is checked.
        exited = proc is not None and proc.poll() is not None
        try:
            mtime = os.path.getmtime(return_path)
        except OSError:
            mtime = None
        if mtime is not None and mtime != state["mtime"]:
            state["mtime"] = mtime
            try:
                with io.open(return_path, encoding="utf-8") as fh:
                    scene = json.load(fh)
            except ValueError:
                state["mtime"] = None
                return
            action = (scene.get("link") or {}).get("action", "accept")
            if action == "accept":
                apply_return(node, scene)
                nuke.tprint("Lensed: applied the look from the app to %s at %s." % (name, time.strftime("%H:%M:%S")))
            stop()
            return
        if exited:
            stop()

    timer = QtCore.QTimer()
    timer.setInterval(POLL_MS)
    timer.timeout.connect(poll)
    state["timer"] = timer
    _WATCHERS[name] = state
    timer.start()


def open_knob():
    """The Group's button that opens it in the app."""
    btn = nuke.PyScript_Knob("open_app", "  Open in Lensed...  ",
                             "import lensed_link; lensed_link.open_in_app(nuke.thisNode())")
    btn.setTooltip("Opens this shot in the Lensed app; Accept there applies the lens and look to this node.")
    return btn
