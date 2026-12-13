"""Focus tools of the Lensed Group (lensed_nuke.py): the depth inputs' wiring, the focus pick from the depth, and the focal plane and layer setup views of the DoF tab.

Import lensed_nuke, which holds every name of this module, not this module.
"""

import ctypes
import json
import math
import os
import sys

import nuke

import lensed_nuke as lnuke

# The nodes inside the Group that draw the setup views, and the switch between them and the render.
PREVIEW_NODE = "focus_preview"
PREVIEW_SWITCH = "focus_switch"

# The hidden knobs the setup views read: the lens's focal length and wide open f-number, the sensor width, all in the rig's units, the depth unit in mm, and the depth the lens is focused on from the plate camera center less Focus distance (mm), in mm.
PREVIEW_KNOBS = ("focus_efl", "focus_open_n", "focus_sensor_w", "focus_unit_mm", "focus_depth_mm")

# The largest focus distance the Focus knob holds, which stands for infinity.
FOCUS_INFINITY_MM = 1e9


def depth_to_mm(raw, unit, inverse):
    """The depth in mm of a raw depth value read as the plugin reads it, or None for a depth at infinity (not finite or not positive)."""
    unit_mm = lnuke.DEPTH_UNIT_MM.get(unit, 1000.0)
    try:
        raw = float(raw)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(raw) or raw <= 0.0:
        return None
    z = unit_mm / raw if inverse else raw * unit_mm
    return z if math.isfinite(z) and z > 0.0 else None


# The plugin binary's folder under a bundle's Contents for this platform (OpenFX 1.4, Packaging).
OFX_ARCH = "Win64" if sys.platform.startswith("win") else "MacOS" if sys.platform == "darwin" else "Linux-x86-64"

# The plugin binary, loaded with ctypes for LensedFocusForDepth, or False when none was found.
_ENGINE = [None]


def _engine():
    """The lensed.ofx the node renders with, loaded with ctypes, or None when no bundle exports LensedFocusForDepth."""
    if _ENGINE[0] is None:
        _ENGINE[0] = False
        folders = list(nuke.pluginPath()) + os.environ.get("OFX_PLUGIN_PATH", "").split(os.pathsep)
        if sys.platform.startswith("win"):
            folders.append(os.path.join(os.environ.get("CommonProgramFiles", "C:/Program Files/Common Files"), "OFX", "Plugins"))
        for folder in folders:
            path = os.path.join(folder, "lensed.ofx.bundle", "Contents", OFX_ARCH, "lensed.ofx") if folder else ""
            if not path or not os.path.isfile(path):
                continue
            try:
                lib = ctypes.CDLL(path)
                fn = lib.LensedFocusForDepth
            except (OSError, AttributeError):
                continue
            fn.argtypes = [ctypes.c_char_p, ctypes.c_double, ctypes.POINTER(ctypes.c_double)]
            fn.restype = ctypes.c_int
            # LensedFrameFocal is in bundles built with Fit to plate's focal lengths; an older bundle leaves it out.
            frame = getattr(lib, "LensedFrameFocal", None)
            if frame is not None:
                frame.argtypes = [ctypes.c_char_p] + [ctypes.POINTER(ctypes.c_double)] * 3
                frame.restype = ctypes.c_int
            # LensedFrameSensorHeight is in bundles built with the host frame's sensor height; an older bundle leaves it out.
            height = getattr(lib, "LensedFrameSensorHeight", None)
            if height is not None:
                height.argtypes = [ctypes.c_char_p, ctypes.c_uint, ctypes.c_uint, ctypes.POINTER(ctypes.c_double)]
                height.restype = ctypes.c_int
            # LensedLensSqueeze is in bundles built with lens.squeeze; an older bundle leaves it out.
            squeeze = getattr(lib, "LensedLensSqueeze", None)
            if squeeze is not None:
                squeeze.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_double)]
                squeeze.restype = ctypes.c_int
            _ENGINE[0] = lib
            break
    return _ENGINE[0] or None


def focus_from_depth(z_mm, group=None):
    """The Focus distance (mm) value that focuses on a depth in mm, None standing for infinity.
    The depth is measured from the plate camera center and Focus from the first surface vertex, so with a Group the rig converts it (LensedFocusForDepth of the plugin, with sensor.z "auto" as setting the focus makes it); without the plugin's export the depth is taken as it is."""
    import lensed_rig
    focus = FOCUS_INFINITY_MM if z_mm is None else z_mm
    lib = _engine() if group is not None and z_mm is not None else None
    if lib is not None:
        doc = lensed_rig.merged_rig(group)
        doc.setdefault("sensor", {})["z"] = "auto"
        out = ctypes.c_double()
        if lib.LensedFocusForDepth(json.dumps(doc).encode("utf-8"), float(z_mm), ctypes.byref(out)) == 0 and math.isfinite(out.value):
            focus = out.value
    return lensed_rig.clamp("sensor.focusDistanceMm", focus)


def _outer(group, name):
    """The node on the Group's input of this name, or None."""
    inp = group.node(name)
    if inp is None or inp.Class() != "Input":
        return None
    return group.input(int(inp["number"].value()))


def _layers_on(group):
    return group.knob("depth_layers_on") is not None and bool(group["depth_layers_on"].value())


def _layer_count(group):
    return min(max(int(group["depth_layers"].value()), 1), lnuke.MAX_DEPTH_LAYERS) if group.knob("depth_layers") is not None else 1


def _slots(group):
    """The depth layers, nearest first: {color, depth} the Input nodes of the layer's image and depth, {color_outer, outer} the nodes on them outside, channel the depth channel, and source a line naming where the depth comes from.
    Separate layers takes Layer1, Layer1_depth, and on; otherwise the one layer is the Source input with the Depth input, or with the Source itself while nothing is on Depth."""
    if _layers_on(group):
        slots = []
        for i in range(1, _layer_count(group) + 1):
            outer = _outer(group, "Layer%d_depth" % i)
            slots.append({"color": group.node("Layer%d" % i), "depth": group.node("Layer%d_depth" % i), "color_outer": _outer(group, "Layer%d" % i),
                          "outer": outer, "channel": _depth_channel(outer), "source": "Layer%d_depth" % i})
        return slots
    source = group.input(0)
    depth = _outer(group, lnuke.DEPTH_INPUT)
    if depth is not None:
        return [{"color": group.node("Source"), "depth": group.node(lnuke.DEPTH_INPUT), "color_outer": source, "outer": depth,
                 "channel": _depth_channel(depth), "source": "the Depth input"}]
    channel = lnuke.source_depth_channel(source)
    if channel is not None:
        return [{"color": group.node("Source"), "depth": group.node("Source"), "color_outer": source, "outer": source,
                 "channel": channel, "source": "the Source"}]
    return [{"color": group.node("Source"), "depth": None, "color_outer": source, "outer": None, "channel": None, "source": None}]


def depth_slot(group):
    """The nearest depth layer (_slots), with fit the node inside the Group that gives its depth in red."""
    slot = dict(_slots(group)[0])
    slot["fit"] = group.node(lnuke.DEPTH_FIT % 1) if slot["outer"] is not None and slot["color_outer"] is not None else None
    return slot


def _wire_depth(group):
    """The plugin's depth clips, the depth fit nodes, the setup views' inputs, the Layers knob, and the line under them, as Separate layers and the inputs ask.
    Each layer's depth reaches the plugin through its fit node: its depth channel copied into red over the layer's image, so the two clips have one bounding box.
    The plugin's depth clips take the layers only while depth of field is on, since the plugin reads every connected clip.
    With Use depth off and no depth, the plugin images the Source as one layer at the flat depth (depthOfField.useDepth)."""
    import lensed_rig
    inner = lnuke._inner(group)
    on = _layers_on(group)
    if group.knob("depth_layers") is not None:
        group["depth_layers"].setVisible(on)
    try:
        dof = bool(lensed_rig.value(group, "depthOfField.enabled"))
    except Exception:
        dof = False
    try:
        use_depth = bool(lensed_rig.value(group, "depthOfField.useDepth"))
    except Exception:
        use_depth = True
    clips = [None] * (2 * lnuke.MAX_DEPTH_LAYERS)
    missing = []
    for i, slot in enumerate(_slots(group)):
        fit = group.node(lnuke.DEPTH_FIT % (i + 1))
        if slot["outer"] is None or slot["color_outer"] is None or fit is None:
            if on:
                missing += [name % (i + 1) for name, node in (("Layer%d", slot["color_outer"]), ("Layer%d_depth", slot["outer"])) if node is None]
            continue
        for k, target in ((0, slot["color"]), (1, slot["depth"])):
            current = fit.input(k)
            if current is None or current.name() != target.name():
                fit.setInput(k, target)
        if fit["from0"].value() != slot["channel"]:
            fit["from0"].setValue(slot["channel"])
        clips[2 * i], clips[2 * i + 1] = slot["color"], fit
    if on:
        count = _layer_count(group)
        ready = sum(1 for slot in _slots(group) if slot["outer"] is not None and slot["color_outer"] is not None)
        text = "%d of %d layers have an image and a depth." % (ready, count)
        if missing:
            text += " <font color=#e0a13a>Connect %s.</font>" % ", ".join(missing)
    elif clips[1] is not None:
        slot = _slots(group)[0]
        text = "The depth is the %s channel of %s." % (slot["channel"], slot["source"])
    elif not use_depth:
        text = "Use depth is off: the Source lies at the flat depth."
    else:
        text = "<font color=#e0a13a>No depth: connect the Depth input, or a Source with a %s channel.</font>" % lnuke.SOURCE_DEPTH_CHANNEL
    if inner is not None:
        for k, node in enumerate(clips):
            node = node if dof else None
            current = inner.input(1 + k)
            if (current is None) != (node is None) or (current is not None and current.name() != node.name()):
                inner.setInput(1 + k, node)
    if group.knob("depth_info") is not None:
        lnuke._set_if_changed(group["depth_info"], text)
    _wire_focus_preview(group)


def _depth_layers_changed(group):
    """Adds or removes the layer inputs as Separate layers and Layers ask."""
    lnuke._ensure_depth_inputs(group)


def _depth_channel(node):
    """The channel of a depth input the plugin reads: the first of SOURCE_DEPTH_CHANNELS it has, else red, else alpha, else its first channel."""
    if node is None:
        return None
    channels = node.channels()
    for name in lnuke.SOURCE_DEPTH_CHANNELS + ("rgba.red", "rgba.alpha"):
        if name in channels:
            return name
    return channels[0] if channels else "rgba.red"


def _show_info(group, text):
    if group.knob("focus_info") is not None:
        lnuke._set_if_changed(group["focus_info"], text)


def _format_mm(mm):
    if mm is None or mm >= FOCUS_INFINITY_MM:
        return "infinity"
    return "%.3g m" % (mm / 1000.0) if mm >= 1000.0 else "%.4g mm" % mm


def pick_focus(group):
    """Sets Focus distance (mm) to the depth of the nearest depth layer (depth_slot) under Focus point at the current frame, read with Depth unit and Inverse depth as the plugin reads them."""
    if lnuke._SYNCING[0] or group.knob("focus_point") is None:
        return
    slot = depth_slot(group)
    node = slot["outer"]
    if node is None:
        if _layers_on(group):
            _show_info(group, "<font color=#e0a13a>Connect Layer1_depth to pick the focus.</font>")
        else:
            _show_info(group, "<font color=#e0a13a>Connect the Depth input, or a Source with a %s channel, to pick the focus.</font>" % lnuke.SOURCE_DEPTH_CHANNEL)
        return
    import lensed_rig
    x, y = group["focus_point"].value()
    frame_w, frame_h = float(group.width() or 1), float(group.height() or 1)
    overscan = float(lensed_rig.value(group, "depthOfField.plateOverscan") or 0.0)
    # The depth layers cover the bounding box of the layer's image, which the fit node gives its depth too.
    box = (slot["color_outer"] or node).bbox()
    bx, by, bw, bh = box.x(), box.y(), box.w(), box.h()
    # The depth layers cover the frame and the overscan on each side.
    # A frame point sees the direction of slope x / focus focal length, which the plate holds at x times the plate focal length over the focus one (frame_focal), the lens's breathing.
    f = frame_focal(group)
    ratio = f["plate"] / f["focus"] if f else 1.0
    span = 1.0 + 2.0 * overscan
    px = bx + ((x / frame_w - 0.5) * ratio / span + 0.5) * bw
    py = by + ((y / frame_h - 0.5) * ratio / span + 0.5) * bh
    if not (bx <= px < bx + bw and by <= py < by + bh):
        _show_info(group, "<font color=#e0a13a>Focus point is outside the depth image.</font>")
        return
    raw = node.sample(slot["channel"], math.floor(px) + 0.5, math.floor(py) + 0.5, 1, 1, nuke.frame())
    unit = group["depth_unit"].value()
    z = depth_to_mm(raw, unit, bool(group["depth_inverse"].value()))
    focus = focus_from_depth(z, group)
    knob = group.knob(lnuke.FOCUS_KNOB)
    # A focus distance driven by an expression is not set by the pick.
    if knob is not None and knob.hasExpression() and not _has_keys(knob):
        _show_info(group, "<font color=#e0a13a>Focus distance (mm) has an expression; the pick of %s is not set.</font>" % _format_mm(focus))
        return
    try:
        lensed_rig.set_value(group, "sensor.focusDistanceMm", focus)
    except RuntimeError as exc:
        nuke.message("Lensed: %s" % exc)
        return
    # A focus distance with keys takes the pick as a key at the current frame.
    if knob is not None and lnuke.per_frame(knob):
        lnuke._SYNCING[0] += 1
        try:
            knob.setValueAt(focus, nuke.frame())
        finally:
            lnuke._SYNCING[0] -= 1
    _show_info(group, "Depth %g %s at the point: focus %s." % (float(raw), unit, _format_mm(focus)))


def _has_keys(knob):
    """Whether a knob holds keys of its own, beside any expression."""
    try:
        return any(len(a.keys()) > 0 for a in knob.animations())
    except Exception:
        return bool(knob.isAnimated()) and not knob.hasExpression()


def _rig_focal(group, doc):
    """The lens's focal length in mm from its lens file's tags, between the ends of a zoom's range by its zoom position."""
    import lensed_rig
    tags = ((doc or {}).get("meta") or {}).get("tags") or {}
    focal = tags.get("focalMm")
    if isinstance(focal, (list, tuple)) and len(focal) == 2:
        t = lensed_rig.value(group, lnuke.ZOOM_PATH, doc) or 0.0
        return float(focal[0]) + (float(focal[1]) - float(focal[0])) * min(max(float(t), 0.0), 1.0)
    return lnuke._focal(doc or {}, lnuke.rig_path(group) or "")


def focus_constants(group, doc=None):
    """The values the setup views read from the rig: focal length (mm), wide open f-number, and sensor width (mm)."""
    import lensed_rig
    doc = lensed_rig.rig_document(group) if doc is None else doc
    meta = (doc or {}).get("meta") or {}
    aperture = (meta.get("tags") or {}).get("aperture") or {}
    n = float(lensed_rig.value(group, "iris.fNumber", doc) or 2.0)
    open_n = aperture.get("fNumber") or meta.get("nominalFNumber") or n
    if isinstance(open_n, (list, tuple)):
        open_n = open_n[0]
    width = lensed_rig.value(group, "sensor.width", doc) or 36.0
    return _rig_focal(group, doc) or 50.0, float(open_n), float(width)


def _update_focus_preview(group):
    """Sets the hidden knobs the setup views read to the rig and the depth unit."""
    if any(group.knob(name) is None for name in PREVIEW_KNOBS):
        return
    try:
        efl, open_n, width = focus_constants(group)
    except Exception:
        return
    unit_mm = lnuke.DEPTH_UNIT_MM.get(group["depth_unit"].value(), 1000.0)
    focus = float(group["rig_sensor_focusDistanceMm"].value()) if group.knob("rig_sensor_focusDistanceMm") is not None else FOCUS_INFINITY_MM
    # The focus is measured from the first surface vertex and the depth from the plate camera center; their difference at the focus distance converts one to the other, and the views add it to Focus distance (mm) at each frame.
    offset = 0.0 if focus >= FOCUS_INFINITY_MM else focus - focus_from_depth(focus, group)
    for name, v in zip(PREVIEW_KNOBS, (efl, open_n, width, unit_mm, offset)):
        if abs(group[name].value() - v) > 1e-9 * max(1.0, abs(v)):
            group[name].setValue(v)


def _ensure_focus_preview(group):
    """The setup view nodes inside the Group, between the View switch and the Output node; the Group's context is entered only to make them (_inside_later)."""
    if group.node(PREVIEW_NODE) is None or group.node(PREVIEW_SWITCH) is None:
        lnuke._inside_later(group, _make_focus_preview)
        return
    _wire_focus_preview(group)
    _update_focus_preview(group)
    _center_focus_point(group)


def _center_focus_point(group):
    """Puts a Focus point still at 0, 0 at the center of the Group's frame, without picking a focus."""
    knob = group.knob("focus_point")
    if knob is None or any(knob.value()):
        return
    try:
        w, h = group.width(), group.height()
    except Exception:
        return
    if not w or not h:
        return
    lnuke._SYNCING[0] += 1
    try:
        knob.setValue([w / 2.0, h / 2.0])
    finally:
        lnuke._SYNCING[0] -= 1


# The expressions of the setup views, per pixel of the MergeExpression node: B is the nearest layer's image, A its depth.
# w is the inverse depth in 1/mm, 0 at infinity, read as the plugin reads the depth (plugins/ofx/src/lensed_ofx_render.cpp).
_W = ("Ar > 0 ? (parent.depth_inverse ? Ar / parent.focus_unit_mm : 1 / (Ar * parent.focus_unit_mm)) : 0", "w")
# r is the thin lens blur radius in output pixels, negative in front of the focus: f^2 / (2 N (S - f)) (1 - S w) times the output pixels per mm of the sensor; the output frame is the image's width less the depth layers' overscan.
# S is the depth the lens is focused on at the frame: Focus distance (mm) plus the hidden offset focus_depth_mm.
_PX_PER_MM = "(width / (1 + 2 * parent.rig_depthOfField_plateOverscan) / parent.focus_sensor_w)"
_S = "(parent.rig_sensor_focusDistanceMm + parent.focus_depth_mm)"
_R = ("(w < 1e30 ? parent.focus_efl * parent.focus_efl / (2 * parent.rig_iris_fNumber * max(%s - parent.focus_efl, 1e-3)) * (1 - %s * w) : 0) * %s" % (_S, _S, _PX_PER_MM), "r")
# l is the shade the views draw the image with, from its luminance.
_L = ("0.25 + 0.75 * clamp(0.2126 * Br + 0.7152 * Bg + 0.0722 * Bb, 0, 1)", "l")
# h is the hue of the depth band of the depth of field stage: bands of depthOfField.bandPx in blur radius of the lens open and focused at infinity, f^2 / (2 N_open) w (docs/schema/depthoffield.md, Convolution).
_H = ("fmod(floor((w < 1e30 ? w : 0) * parent.focus_efl * parent.focus_efl / (2 * parent.focus_open_n) * %s / parent.rig_depthOfField_bandPx), 6) / 6" % _PX_PER_MM, "h")
# Focal plane setup: red in front of the sharp zone, green inside it, blue behind; Layer setup: one hue per depth band.
_EXPRS = (
    "parent.focus_view == 2 ? clamp(abs(h * 6 - 3) - 1, 0, 1) * l : (r < -parent.focus_tolerance) * l",
    "parent.focus_view == 2 ? clamp(2 - abs(h * 6 - 2), 0, 1) * l : (abs(r) <= parent.focus_tolerance) * l",
    "parent.focus_view == 2 ? clamp(2 - abs(h * 6 - 4), 0, 1) * l : (r > parent.focus_tolerance) * l",
    "1",
)


def _make_focus_preview(group):
    if group.node(PREVIEW_NODE) is not None and group.node(PREVIEW_SWITCH) is not None:
        return
    with group:
        view = nuke.toNode("view_switch")
        preview = nuke.toNode(PREVIEW_NODE) or nuke.nodes.MergeExpression(name=PREVIEW_NODE)
        for i, (expr, name) in enumerate((_W, _R, _L, _H)):
            preview["temp_name%d" % i].setValue(name)
            preview["temp_expr%d" % i].setValue(expr)
        for i, expr in enumerate(_EXPRS):
            preview["expr%d" % i].setValue(expr)
        switch = nuke.toNode(PREVIEW_SWITCH) or nuke.nodes.Switch(name=PREVIEW_SWITCH)
        if view is not None:
            preview.setXYpos(view.xpos() + 150, view.ypos())
            switch.setXYpos(view.xpos(), view.ypos() + 60)
    _wire_focus_preview(group)
    _update_focus_preview(group)
    _center_focus_point(group)


def _wire_focus_preview(group):
    """The nearest depth layer's image and depth (depth_slot) into the setup views, the View switch and the views into their switch, and the switch into the Output node."""
    preview, switch, view = group.node(PREVIEW_NODE), group.node(PREVIEW_SWITCH), group.node("view_switch")
    if preview is None or switch is None:
        return
    slot = depth_slot(group)
    output = [n for n in group.nodes() if n.Class() == "Output"]
    for node, i, target in ((preview, 0, slot["color"]), (preview, 1, slot["fit"]), (switch, 0, view), (switch, 1, preview)):
        current = node.input(i)
        if (current is None) != (target is None) or (current is not None and current.name() != target.name()):
            node.setInput(i, target)
    # A Group made by an earlier version keeps its views' expressions until they are set again here.
    for i, (expr, name) in enumerate((_W, _R, _L, _H)):
        if preview["temp_expr%d" % i].value() != expr:
            preview["temp_name%d" % i].setValue(name)
            preview["temp_expr%d" % i].setValue(expr)
    if switch["which"].toScript() != "{\"parent.focus_view > 0\"}":
        switch["which"].setExpression("parent.focus_view > 0")
    if output and output[0].input(0) is not switch:
        output[0].setInput(0, switch)


# ---- Plate camera ----

# The metadata keys of a plate's camera matrices, as Nuke's Read names the OpenEXR standard attributes worldToCamera and worldToNDC.
CAMERA_KEYS = ("exr/worldToCamera", "exr/worldToNDC")
# The largest relative difference between the lens's and the plate's field of view that the info line shows as matching.
FIT_TOLERANCE = 0.02


def _matrix(value):
    """A 4 by 4 matrix, rows first, from a metadata value: 16 numbers as a list or as text."""
    if isinstance(value, str):
        value = [float(v) for v in value.replace(",", " ").replace("(", " ").replace(")", " ").replace("[", " ").replace("]", " ").split()]
    values = [float(v) for v in value]
    if len(values) != 16:
        return None
    return [values[r * 4:r * 4 + 4] for r in range(4)]


def _inverse(m):
    """The inverse of a 4 by 4 matrix by Gauss-Jordan elimination with partial pivoting, or None when it is singular."""
    a = [list(row) + [1.0 if r == c else 0.0 for c in range(4)] for r, row in enumerate(m)]
    for c in range(4):
        p = max(range(c, 4), key=lambda r: abs(a[r][c]))
        if abs(a[p][c]) < 1e-12:
            return None
        a[c], a[p] = a[p], a[c]
        pivot = a[c][c]
        a[c] = [v / pivot for v in a[c]]
        for r in range(4):
            if r != c and a[r][c]:
                f = a[r][c]
                a[r] = [v - f * w for v, w in zip(a[r], a[c])]
    return [row[4:] for row in a]


def plate_camera(group):
    """The field of view of the camera that rendered the Source plate, from its worldToCamera and worldToNDC metadata: {"tanX", "tanY", "fovX", "fovY"} (degrees), or None.
    OpenEXR stores both matrices for row vectors, so the projection is the inverse of worldToCamera times worldToNDC, and NDC spans -1 to 1 across the frame."""
    source = group.input(0)
    if source is None:
        return None
    try:
        meta = source.metadata() or {}
    except Exception:
        return None
    if not all(k in meta for k in CAMERA_KEYS):
        return None
    cam, ndc = _matrix(meta[CAMERA_KEYS[0]]), _matrix(meta[CAMERA_KEYS[1]])
    inv = _inverse(cam) if cam and ndc else None
    if inv is None:
        return None
    proj = [[sum(inv[r][k] * ndc[k][c] for k in range(4)) for c in range(4)] for r in range(4)]
    sx, sy = abs(proj[0][0]), abs(proj[1][1])
    if sx < 1e-9 or sy < 1e-9:
        return None
    tan_x, tan_y = 1.0 / sx, 1.0 / sy
    return {"tanX": tan_x, "tanY": tan_y, "fovX": math.degrees(2.0 * math.atan(tan_x)), "fovY": math.degrees(2.0 * math.atan(tan_y))}


def frame_focal(group):
    """The focal lengths in mm that relate the Group's frame to directions from the plate camera center (LensedFrameFocal of the plugin): {"efl", "focus", "plate"}, or None without the plugin's export.
    efl is the lens's focused at infinity, focus the magnification at the focus distance times that distance, and plate the plate camera's (depthOfField.plateFocalMm, else efl)."""
    import lensed_rig
    lib = _engine()
    fn = getattr(lib, "LensedFrameFocal", None) if lib is not None else None
    if fn is None:
        return None
    out = [ctypes.c_double() for _ in range(3)]
    try:
        doc = lensed_rig.merged_rig(group)
    except Exception:
        return None
    if fn(json.dumps(doc).encode("utf-8"), *[ctypes.byref(v) for v in out]) != 0:
        return None
    efl, focus, plate = (v.value for v in out)
    if not all(math.isfinite(v) and v > 0.0 for v in (efl, focus, plate)):
        return None
    return {"efl": efl, "focus": focus, "plate": plate}


def lens_squeeze(doc):
    """The nominal squeeze of a rig document's lens (LensedLensSqueeze of the plugin): lens.squeeze, else the traced squeeze without focus travel; None without the plugin's export or when the rig does not read."""
    lib = _engine()
    fn = getattr(lib, "LensedLensSqueeze", None) if lib is not None else None
    if fn is None or not isinstance(doc, dict):
        return None
    out = ctypes.c_double()
    try:
        status = fn(json.dumps(doc).encode("utf-8"), ctypes.byref(out))
    except Exception:
        return None
    if status != 0 or not (math.isfinite(out.value) and out.value > 0.0):
        return None
    return out.value


def frame_sensor_height(group, width, cols, rows, squeezed):
    """The sensor height in mm the plugin renders the Group's rig with on a frame of cols by rows pixels and a sensor width in mm (LensedFrameSensorHeight of the plugin), or None without the plugin's export.
    squeezed says the input is a squeezed anamorphic plate; a desqueezed one takes the lens's nominal squeeze."""
    import lensed_rig
    lib = _engine()
    fn = getattr(lib, "LensedFrameSensorHeight", None) if lib is not None else None
    if fn is None:
        return None
    try:
        doc = lensed_rig.merged_rig(group)
    except Exception:
        return None
    doc.setdefault("sensor", {})["width"] = float(width)
    doc.setdefault("sources", {})["plateSqueeze"] = "squeezed" if squeezed else "desqueezed"
    out = ctypes.c_double()
    if fn(json.dumps(doc).encode("utf-8"), int(cols), int(rows), ctypes.byref(out)) != 0 or not (math.isfinite(out.value) and out.value > 0.0):
        return None
    return out.value


def lens_fov(group, doc=None):
    """The horizontal field of view in degrees the Group's frame sees at its focus (frame_focal), or from the lens's nominal focal length focused at infinity without the plugin's export."""
    efl, _, width = focus_constants(group, doc)
    f = frame_focal(group) if doc is None else None
    focal = f["focus"] if f else efl
    return math.degrees(2.0 * math.atan(width / (2.0 * focal))) if focal > 0 else 0.0


def update_plate_info(group):
    """Shows the plate camera's field of view against the frame's at the lens's focus on the Lensed tab, and enables Fit to plate only while the metadata gives one."""
    knob = group.knob("plate_info")
    if knob is None:
        return
    cam = plate_camera(group)
    fit = group.knob("plate_fit")
    if fit is not None:
        fit.setEnabled(cam is not None)
    try:
        lens = lens_fov(group)
    except Exception:
        lens = 0.0
    if cam is None:
        knob.setValue("Plate camera: no camera metadata on the Source input. Lens at focus: %.1f deg across." % lens)
        return
    text = "Plate camera: %.1f deg across. Lens at focus: %.1f deg across." % (cam["fovX"], lens)
    if lens and abs(lens - cam["fovX"]) > FIT_TOLERANCE * cam["fovX"]:
        text = "<font color=#e0a13a>%s</font>" % text
    rec = recommended_focal(group, cam)
    if rec is not None:
        text += "<br>Recommended focal length on the lens's %.4g mm format: %.0f mm at infinity" % (rec["width"], rec["infinity"])
        if rec.get("focus") is not None:
            text += ", %.0f mm at this focus" % rec["focus"]
        text += "."
    reach = coverage(group, cam)
    if reach is not None and reach["frame"] > reach["lens"] + COVERAGE_MARGIN_DEG:
        text += "<br><font color=#e0a13a>The frame's corners reach %.1f deg off axis; the lens's %.4g mm image circle covers %.1f deg.</font>" % (reach["frame"], reach["circle"], reach["lens"])
    knob.setValue(text)


# The width and image circle diagonal in mm of each lens format tag (meta.tags.format): the format's frame width, and the covered image circle of FORMAT_IMAGE_HEIGHT_TABLE in core/tags.js.
FORMAT_SIZES_MM = {
    "1inch": (13.2, 15.9),
    "mft": (17.3, 21.6),
    "apsc": (23.6, 27.3),
    "super35": (24.89, 31.1),
    "fullframe": (36.0, 43.2),
    "65mm": (52.48, 57.4),
    "mediumformat": (53.4, 75.0),
    "largeformat": (120.0, 160.0),
}
# How far past the image circle, in degrees, the frame's corner may reach before the plate line warns.
COVERAGE_MARGIN_DEG = 0.5


def lens_format(group, doc=None):
    """The lens's design format from its lens file's tags: {"tag", "width", "circle"} in mm, or None when the file names no known format."""
    import lensed_rig
    doc = lensed_rig.rig_document(group) if doc is None else doc
    tag = (((doc or {}).get("meta") or {}).get("tags") or {}).get("format")
    if tag not in FORMAT_SIZES_MM:
        return None
    width, circle = FORMAT_SIZES_MM[tag]
    return {"tag": tag, "width": width, "circle": circle}


def recommended_focal(group, cam=None):
    """The focal length that gives the plate camera's horizontal field of view on the lens's design format width (lens_format, else the lens file's sensor width): {"width", "infinity", "focus"}, or None without camera metadata.
    infinity is that width over 2 tan(half the field of view); focus divides it by the lens's breathing at its focus distance (frame_focal's focus focal length over its efl), and is None when the breathing is under 1 percent."""
    import lensed_rig
    cam = plate_camera(group) if cam is None else cam
    if cam is None or cam["tanX"] <= 0.0:
        return None
    fmt = lens_format(group)
    width = fmt["width"] if fmt else (lnuke._rig_value(lensed_rig.rig_document(group), "sensor.width") or 36.0)
    infinity = float(width) / (2.0 * cam["tanX"])
    out = {"width": float(width), "infinity": infinity, "focus": None}
    f = frame_focal(group)
    if f is not None:
        ratio = f["focus"] / f["efl"]
        if abs(ratio - 1.0) > 0.01:
            out["focus"] = infinity / ratio
    return out


def coverage(group, cam):
    """The frame corner's angle off axis at the lens's focus against the angle the lens's image circle covers focused at infinity, in degrees: {"frame", "lens", "circle"}, or None without a known format or the plugin's export.
    The frame's aspect comes from the plate camera (cam, plate_camera), since asking the Group for its own size from its knobChanged makes Nuke's window wait on itself."""
    import lensed_rig
    fmt = lens_format(group)
    f = frame_focal(group)
    if fmt is None or f is None or cam is None or cam["tanX"] <= 0.0:
        return None
    width = float(lensed_rig.value(group, "sensor.width") or 0.0)
    height = width * cam["tanY"] / cam["tanX"]
    frame = math.degrees(math.atan(math.hypot(width, height) / (2.0 * f["focus"])))
    lens = math.degrees(math.atan(fmt["circle"] / (2.0 * f["efl"])))
    return {"frame": frame, "lens": lens, "circle": fmt["circle"]}


# The rig fields Fit to plate sets; an edit of either by hand switches Fit to plate off.
FIT_PATHS = ("sensor.width", "depthOfField.plateFocalMm")


def apply_plate_fit(group):
    """While Fit to plate is on, sets the sensor width so the frame at the lens's focus sees the plate camera's horizontal field of view, and the plate camera's focal length so the plate keeps that camera's angles.
    Without camera metadata or the plugin's export, the rig is left as it is."""
    import lensed_rig
    if group.knob("plate_fit") is None or not group["plate_fit"].value() or lnuke._SYNCING[0]:
        return
    cam = plate_camera(group)
    f = frame_focal(group)
    if cam is None or f is None:
        return
    overscan = float(lensed_rig.value(group, "depthOfField.plateOverscan") or 0.0)
    width = round(2.0 * f["focus"] * cam["tanX"], 4)
    plate = round(width * (1.0 + 2.0 * overscan) / (2.0 * cam["tanX"]), 4)
    lnuke._SYNCING[0] += 1
    try:
        if lensed_rig.value(group, "sensor.width") != width:
            lensed_rig.set_value(group, "sensor.width", width)
        if lensed_rig.value(group, "depthOfField.plateFocalMm") != plate:
            lensed_rig.set_value(group, "depthOfField.plateFocalMm", plate)
    finally:
        lnuke._SYNCING[0] -= 1


def plate_fit_changed(group):
    """Fit to plate on fits the rig to the plate camera (apply_plate_fit); off removes the sensor width and plate focal length it set, so the lens's own apply."""
    import lensed_rig
    if group["plate_fit"].value():
        if plate_camera(group) is None:
            nuke.message("Lensed: the Source input has no camera metadata (exr/worldToCamera and exr/worldToNDC).")
            group["plate_fit"].setValue(False)
            return
        apply_plate_fit(group)
    else:
        lnuke._SYNCING[0] += 1
        try:
            for path in FIT_PATHS:
                if lensed_rig.is_overridden(group, path):
                    lensed_rig.clear_value(group, path)
        finally:
            lnuke._SYNCING[0] -= 1
    update_plate_info(group)


def follow_plate(group):
    """Fits again while Fit to plate is on, after the focus, the lens, the zoom, the plate overscan, or the Source input changed, and refreshes the plate line."""
    apply_plate_fit(group)
    update_plate_info(group)
