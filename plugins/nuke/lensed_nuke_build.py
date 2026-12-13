"""Panel build of the Lensed Group (lensed_nuke.py): the Group's knobs, its inner nodes and their links, and the rebuild of a panel from an earlier version.

Import lensed_nuke, which holds every name of this module, not this module.
"""

import nuke

import lensed_nuke as lnuke


# ---- Building the Group ----

def retrack(group):
    """Presses the plugin's Retrack: it forgets the tracked frames, and the next render tracks again from the first frame of the input."""
    inner = _inner(group)
    if inner is not None and inner.knob("retrack") is not None:
        inner["retrack"].execute()


def _inner(group):
    node = group.node(lnuke.INNER_NAME)
    if node is None:
        for n in group.nodes():
            if n.Class() == lnuke.PLUGIN_CLASS:
                return n
    return node


def _open_app_knob():
    """The Open in Lensed button (lensed_link.py), or None when that module is not installed."""
    try:
        import lensed_link
    except ImportError:
        return None
    return lensed_link.open_knob()


def _section(group, name, label):
    group.addKnob(nuke.Text_Knob(name, label))


def _switch_section(group, name, switch):
    """A section header with its switch: a divider line, then the switch's checkbox with the section's name in bold (SECTION_SWITCHES, or a Flicker knob)."""
    group.addKnob(nuke.Text_Knob(name, ""))
    label, tip = lnuke.SECTION_SWITCHES.get(switch) or lnuke.FLICKER_LABELS[switch]
    knob = nuke.Boolean_Knob(switch, _switch_label(label))
    knob.setFlag(nuke.STARTLINE)
    knob.setValue(_switch_default(switch))
    knob.setTooltip(tip)
    group.addKnob(knob)


# The GPU memory share of the engines and its tooltip, as the OpenFX and After Effects plugins define them.
MEMORY_SHARE = 0.7
MEMORY_SHARE_TIP = "Sets the share of GPU memory the Lensed engines may use; a higher value keeps more cached between edits and leaves less for the host."


def _switch_default(switch):
    """A new node's section switch: Sources as the first look has it (FIRST_LOOK sources), Flicker at its parameter's default, Look and Layers on."""
    if switch == "sources_on":
        return bool(lnuke.FIRST_LOOK["sources"]["enabled"])
    if switch == "flicker_on":
        return bool(next(default for name, _, _, _, default, _ in lnuke.FLICKER_KNOBS if name == "flicker_on"))
    return True


def first_look_sources():
    """The Sources choice and the Add manual source switch of the first look (FIRST_LOOK sources): Manual for the manual source alone, else Plate, with the manual source added when it is on too."""
    sources = lnuke.FIRST_LOOK["sources"]
    if sources["plate"]:
        return "Plate", bool(sources["manual"])
    return "Manual", False


def _add_knobs(group):
    k = group.addKnob
    log_flag = getattr(nuke, "LOG", None)
    # The Lensed tab holds what is changed most: the lens, the look, the sources, and every layer's switch and gain; the other tabs hold the settings.
    k(nuke.Tab_Knob("lensed_tab", "Lensed"))

    _section(group, "div_lens", "Lens")
    lens = nuke.Enumeration_Knob("lens_choice", "Lens", [e["label"] for e in lnuke.library()] + [lnuke.EDITED_LABEL])
    lens.setTooltip("Sets the lens from the lens library; %s is a lens edited in the app." % lnuke.EDITED_LABEL)
    k(lens)
    k(nuke.Text_Knob("lens_info", " ", ""))
    open_app = _open_app_knob()
    if open_app is not None:
        open_app.setFlag(nuke.STARTLINE)
        k(open_app)
    reset = nuke.PyScript_Knob("reset_lens", "Reset to lens", "import lensed_nuke; lensed_nuke.reset_to_lens(nuke.thisNode())")
    reset.setTooltip("Sets every setting of the Sources, Barrel and hood, Flare, DoF, Contamination, and Sensor tabs back to the lens's own.")
    if open_app is None:
        reset.setFlag(nuke.STARTLINE)
    k(reset)
    # The lens's condition: build quality, wear level, and their seed.
    lnuke.add_condition_knobs(group)
    # The rig sections that are not layers, under the lens.
    for key, label, tip in lnuke.SECTION_ROWS:
        knob = nuke.Boolean_Knob(key + "_on", label)
        knob.setFlag(nuke.STARTLINE)
        # A new node takes these rows from its lens with the first look's rows on (first_look).
        knob.setValue(False)
        knob.setTooltip(tip)
        k(knob)
    # The DoF tab's depth of field switch, shown on this tab too.
    dof = nuke.Link_Knob("dof_on", "Depth of field")
    dof.makeLink("this", lnuke.rig_knob("depthOfField.enabled"))
    dof.setFlag(nuke.STARTLINE)
    dof.setTooltip(lnuke.DOF_ROW_TIP)
    k(dof)
    # The DoF tab's quality, vignetting and distortion compensation, and focus distance, shown on this tab too.
    for name, path in (("dof_quality", "depthOfField.quality"), ("dof_vignetting", "depthOfField.compensateVignetting"), ("dof_distortion", "depthOfField.compensateDistortion"), ("dof_focus", "sensor.focusDistanceMm")):
        link = nuke.Link_Knob(name, lnuke.field_label(path))
        link.makeLink("this", lnuke.rig_knob(path))
        link.setFlag(nuke.STARTLINE)
        link.setTooltip(lnuke.field_tip(path))
        k(link)
    # The rig fields of the Lensed tab, the f-number and the zoom, under the section rows.
    lnuke._add_rig_fields(group, "Lensed", headers=False)
    # The lens's nominal squeeze, read only: a property of the lens file, not a rig override (lensed_nuke_focus.lens_squeeze).
    squeeze_text = lnuke._rig_data()["panel"]["lensSqueeze"]
    squeeze = nuke.Double_Knob("lens_squeeze", squeeze_text["label"])
    squeeze.setRange(1.0, 2.0)
    squeeze.setValue(1.0)
    squeeze.setTooltip("%s (%s)." % (squeeze_text["tip"], squeeze_text["path"]))
    squeeze.setFlag(nuke.STARTLINE)
    squeeze.setFlag(nuke.NO_ANIMATION)
    squeeze.setEnabled(False)
    k(squeeze)
    # The plate camera's field of view from the Source's metadata against the frame's at the lens's focus, and the switch that keeps the rig fitted to it.
    k(nuke.Text_Knob("plate_info", " ", ""))
    fit = nuke.Boolean_Knob("plate_fit", "Fit to plate")
    fit.setFlag(nuke.STARTLINE)
    fit.setTooltip("Keeps the sensor width and plate focal length matched to the Source's camera metadata at the lens's focus; off returns the lens's own.")
    # A new node has Fit to plate as the first look has it; it acts only while the Source carries camera metadata (update_plate_info).
    fit.setValue(bool(lnuke.FIRST_LOOK["fitToPlate"]))
    k(fit)
    # The lens: a rig of the bundle's library by its path in the library (rig), or a rig file the app sent (rig_file), which wins when set.
    for hidden in ("rig", "rig_file", "lens_name", "rows_rig"):
        knob = nuke.String_Knob(hidden, hidden)
        knob.setVisible(False)
        k(knob)
    # Marks a panel whose rows write what switching them on writes (switch_row); a Group without it is rebuilt once (CURRENT_KNOBS).
    marker = nuke.Boolean_Knob("rows_switch_sections", "rows_switch_sections")
    marker.setValue(True)
    marker.setVisible(False)
    k(marker)

    _switch_section(group, "div_look", "look_on")
    exp = nuke.Double_Knob("exposure", "Exposure")
    exp.setRange(-10.0, 10.0)
    exp.setTooltip("Sets the exposure of the lens light in stops; the plate keeps its level.")
    k(exp)
    out = nuke.Enumeration_Knob("output", "Output", list(lnuke.OUTPUTS))
    out.setTooltip("Sets the output. Composite: layers over the plate. Beauty: lens light without the plate. A layer: that layer alone at its gain and exposure.")
    k(out)
    ghost_scale = nuke.Double_Knob("ghost_scale", "Ghost resolution")
    ghost_scale.setRange(0.0, 1.0)
    ghost_scale.setTooltip("Sets the resolution of the ghost layers relative to the frame; 0 keeps the lens's value.")
    k(ghost_scale)
    share = nuke.Double_Knob("memory_share", "GPU memory share")
    share.setRange(0.2, 0.9)
    share.setValue(MEMORY_SHARE)
    share.setFlag(nuke.NO_ANIMATION)
    share.setTooltip(MEMORY_SHARE_TIP)
    k(share)
    # The Flare tab's output resolutions, shown on this tab too.
    for name, path in (("flare_output", "render.flareOutput"), ("plate_effects_output", "render.plateEffectsOutput")):
        link = nuke.Link_Knob(name, lnuke.field_label(path))
        link.makeLink("this", lnuke.rig_knob(path))
        link.setFlag(nuke.STARTLINE)
        link.setTooltip(lnuke.field_tip(path))
        k(link)

    _switch_section(group, "div_sources", "sources_on")
    sources = nuke.Enumeration_Knob("sources", "Sources", list(lnuke.SOURCES))
    sources.setTooltip("Sets where sources come from. Plate: pixels at or above the threshold. 3D: the Scene input's lights. Manual: one Viewer source. Plate + 3D: both.")
    choice, manual_added = first_look_sources()
    sources.setValue(choice)
    k(sources)
    thr = nuke.Double_Knob("threshold", "Threshold")
    thr.setRange(0.01, 10000.0)
    thr.setValue(1.0)
    if log_flag:
        thr.setFlag(log_flag)
    thr.setTooltip("Sets the luminance a pixel of the plate must reach to become a source. Every pixel above it counts toward its source's size.")
    k(thr)
    gain = nuke.Double_Knob("source_gain", "Gain")
    gain.setRange(0.0, 100.0)
    gain.setValue(1.0)
    gain.clearFlag(nuke.STARTLINE)
    gain.setTooltip("Multiplies the brightness of every source taken from the plate; the threshold reads the plate's own values.")
    k(gain)
    # The Sources tab's Max sources, shown beside the threshold.
    most = nuke.Link_Knob("max_sources", lnuke.field_label("sources.maxEmitters"))
    most.makeLink("this", lnuke.rig_knob("sources.maxEmitters"))
    most.clearFlag(nuke.STARTLINE)
    most.setTooltip(lnuke.field_tip("sources.maxEmitters"))
    k(most)
    add = nuke.Boolean_Knob("manual_add", "Add manual source")
    add.setFlag(nuke.STARTLINE)
    add.setTooltip("Adds the manual source to the plate's sources.")
    add.setValue(manual_added)
    k(add)
    track = nuke.Boolean_Knob("track", "Track sources")
    track.setTooltip("Matches the plate's sources from frame to frame and carries a source that leaves the frame along its motion.")
    k(track)
    # Show tracks is a link to the plugin's own knob, not a copy driven by an expression: Nuke draws the overlay of a node inside a Group only while that node's panel is open, or while the Group's panel holds a link to one of its knobs.
    show = nuke.Link_Knob("track_overlay", "Show tracks")
    show.makeLink(lnuke.INNER_NAME, "showTracks")
    show.clearFlag(nuke.STARTLINE)
    show.setTooltip("Draws the tracked sources in the Viewer: amber on the frame, blue past its edge, violet when carried.")
    k(show)
    pos = nuke.XY_Knob("manual_pos", "Position")
    pos.setTooltip("Sets the center of the manual source in pixels.")
    # A new node places the manual source on its frame (first_look).
    k(pos)
    brightness = nuke.Double_Knob("manual_brightness", "Brightness")
    brightness.setRange(1.0, 1e7)
    brightness.setValue(float(lnuke.MANUAL_SOURCE["intensity"]))
    if log_flag:
        brightness.setFlag(log_flag)
    brightness.setTooltip("Sets the linear pixel value of the manual source; white is 1.")
    k(brightness)
    size = nuke.Double_Knob("manual_size", "Size")
    size.setRange(0.5, 50.0)
    size.setValue(float(lnuke.FIRST_LOOK["manualSizePx"]))
    size.setTooltip("Sets the radius of the manual source in pixels.")
    k(size)
    k(nuke.Text_Knob("div_mirror_scene", "3D scene"))
    for name in lnuke.MIRROR_KNOBS + tuple(n for slot in range(1, lnuke.SCENE_LIGHT_SLOTS + 1) for n in ("scene_light%d" % slot, "scene_light%d_gain" % slot)):
        link = nuke.Link_Knob(lnuke.MIRROR_PREFIX + name, "")
        link.makeLink("this", name)
        k(link)
    _switch_section(group, "div_layers", "layers_on")
    for key, label, has_gain in lnuke.LAYER_ROWS:
        en = nuke.Boolean_Knob(key + "_on", label)
        # The plate row starts on; a new node takes the other rows from its lens (first_look).
        en.setValue(key == "plate")
        en.setFlag(nuke.STARTLINE)
        en.setTooltip(lnuke.row_tip(key, label))
        k(en)
        if not has_gain:
            continue
        gain = nuke.Double_Knob(key + "_gain", "")
        gain.setRange(*lnuke.GAIN_RANGE)
        gain.setValue(1.0)
        gain.clearFlag(nuke.STARTLINE)
        gain.setTooltip(lnuke.gain_tip(label))
        k(gain)

    k(nuke.Tab_Knob("tab_sources", "Sources"))
    _section(group, "div_input", "Input")
    squeeze = nuke.Enumeration_Knob("plate_squeeze", "Plate", list(lnuke.PLATE_SQUEEZE))
    squeeze.setTooltip("Sets how an anamorphic lens reads the input. Auto: squeezed above pixel aspect 1.01. Spherical or desqueezed: a desqueezed picture. Squeezed anamorphic: the camera original.")
    squeeze.setFlag(nuke.STARTLINE)
    k(squeeze)
    cs = nuke.Enumeration_Knob("colorspace", "Colorspace", list(lnuke.COLORSPACES))
    cs.setTooltip("Sets the linear color space of the input and the output.")
    cs.setValue(1)
    k(cs)
    _section(group, "div_scene", "3D scene")
    camera = nuke.Enumeration_Knob("scene_camera", "Camera", [lnuke.FIRST_CAMERA])
    camera.setTooltip("Sets the camera of the 3D scene the lights are seen through.")
    k(camera)
    unit = nuke.Enumeration_Knob("scene_unit", "Scene unit", [name for name, _ in lnuke.SCENE_UNITS])
    unit.setTooltip("Sets the length of one unit of a 3D scene whose stage does not author metersPerUnit.")
    # A new node takes Meters.
    unit.setValue("Meters")
    k(unit)
    fit = nuke.Enumeration_Knob("lens_fit", "Lens fit", [name for name, _ in lnuke.LENS_FITS])
    fit.setTooltip("Sizes the sensor. Fit to camera: maps the lens to the 3D camera's field. Physical: uses the camera's aperture over the lens's squeeze.")
    k(fit)
    aperture = nuke.Double_Knob("scene_aperture", "camera aperture")
    aperture.setVisible(False)
    k(aperture)
    focal = nuke.Double_Knob("scene_focal", "camera focal length")
    focal.setVisible(False)
    k(focal)
    occlusion = nuke.Boolean_Knob("occlusion", "Occlusion")
    occlusion.setFlag(nuke.STARTLINE)
    occlusion.setValue(True)
    occlusion.setTooltip("Hides the part of each light the scene's geometry covers from the camera.")
    k(occlusion)
    ignore = nuke.String_Knob("occlusion_ignore", "Ignore")
    ignore.clearFlag(nuke.STARTLINE)
    ignore.setTooltip("Lists the meshes that do not block the lights, as prim path patterns separated by spaces or commas, such as *glass* */bulb_cover.")
    k(ignore)
    reread = nuke.PyScript_Knob("reread_scene", "Reread scene", "import lensed_nuke; lensed_nuke.reread_scene(nuke.thisNode())")
    reread.setFlag(nuke.STARTLINE)
    reread.setTooltip("Reads the cameras, lights, meshes, and transforms of the 3D scene again.")
    k(reread)
    k(nuke.Text_Knob("scene_info", " ", ""))
    # The scene's lights: slot i shows the light named in scene_light_paths at i, and scene_light_sel holds every light's choice by path, saved with the script.
    for hidden in ("scene_light_sel", "scene_light_paths"):
        knob = nuke.String_Knob(hidden, hidden)
        knob.setVisible(False)
        k(knob)
    for slot in range(1, lnuke.SCENE_LIGHT_SLOTS + 1):
        on = nuke.Boolean_Knob("scene_light%d" % slot, "light %d" % slot)
        on.setFlag(nuke.STARTLINE)
        on.setValue(True)
        on.setTooltip("Switches this light of the 3D scene (sources.usd.lights).")
        on.setVisible(False)
        k(on)
        gain = nuke.Double_Knob("scene_light%d_gain" % slot, "")
        gain.setRange(*lnuke.SCENE_LIGHT_GAIN_RANGE)
        gain.setValue(1.0)
        if log_flag:
            gain.setFlag(log_flag)
        gain.clearFlag(nuke.STARTLINE)
        gain.setTooltip("Multiplies this light's brightness.")
        gain.setVisible(False)
        k(gain)
    _section(group, "div_tracking", "Tracking")
    retrack = nuke.PyScript_Knob("retrack", "Retrack", "import lensed_nuke; lensed_nuke.retrack(nuke.thisNode())")
    retrack.setFlag(nuke.STARTLINE)
    retrack.setTooltip("Forgets the tracked frames and tracks again from the first frame of the input.")
    k(retrack)
    for name, _, _, kind, default, slider in lnuke.TRACK_KNOBS:
        label, tip = lnuke.TRACK_LABELS[name]
        if kind == "b":
            knob = nuke.Boolean_Knob(name, label)
            knob.setFlag(nuke.STARTLINE)
        elif kind == "i":
            knob = nuke.Int_Knob(name, label)
        else:
            knob = nuke.Double_Knob(name, label)
            knob.setRange(*slider)
        knob.setValue(default)
        knob.setTooltip(tip)
        k(knob)

    lnuke._add_rig_fields(group, "Sources")
    k(nuke.Tab_Knob("tab_barrel", "Barrel and hood"))
    k(nuke.Text_Knob("walls_info", " ", ""))
    preset = nuke.Enumeration_Knob("rig_barrel_preset", "Barrel preset", [p["label"] for p in lnuke._rig_data()["barrelPresets"].values()] + [lnuke.CUSTOM_PRESET])
    preset.setTooltip("Sets the barrel's fields below and the Barrel row to a preset; custom is a barrel that matches none.")
    k(preset)
    lnuke._add_rig_fields(group, "Barrel and hood")
    k(nuke.Tab_Knob("tab_flare", "Flare"))
    _section(group, "div_flare_tint", "Tint")
    tint_on = nuke.Boolean_Knob("flare_tint_on", "Flare tint")
    tint_on.setFlag(nuke.STARTLINE)
    tint_on.setTooltip("Multiplies the ghosts, barrel, starburst, glare, contamination, and edge scatter by the color (render.flareTint).")
    k(tint_on)
    tint = nuke.Color_Knob("flare_tint", "")
    tint.setValue([1.0, 1.0, 1.0])
    tint.clearFlag(nuke.STARTLINE)
    tint.setTooltip("Sets the color the flare is multiplied by while Flare tint is on.")
    k(tint)
    lnuke._add_rig_fields(group, "Flare")
    _add_dof_tab(group)
    k(nuke.Tab_Knob("tab_contamination", "Contamination"))
    _section(group, "div_contamination", "Contamination")
    preset = nuke.Enumeration_Knob("contamination_preset", "Preset", [p["label"] for p in lnuke._rig_data()["contaminationPresets"].values()] + [lnuke.CUSTOM_PRESET])
    preset.setTooltip("Sets the dust, scratches, smudge, and haze of the front and rear elements to a preset; custom matches none.")
    k(preset)
    k(nuke.Tab_Knob("contamination_group", "Contamination settings", nuke.TABBEGINGROUP))
    for path, label, kind, slider in lnuke.CONTAMINATION_FIELDS:
        name = lnuke.contamination_knob(path)
        if kind == "b":
            knob = nuke.Boolean_Knob(name, "<b>%s</b>" % label)
            knob.setFlag(nuke.STARTLINE)
        elif kind == "i":
            knob = nuke.Int_Knob(name, label)
            knob.setRange(*slider)
        else:
            knob = nuke.Double_Knob(name, label)
            knob.setRange(*slider)
        knob.setTooltip(lnuke.contamination_tip(path))
        k(knob)
    k(nuke.Tab_Knob("contamination_group_end", None, nuke.TABENDGROUP))

    k(nuke.Tab_Knob("tab_sensor", "Sensor"))
    _section(group, "div_sensor_presets", "Presets")
    for kind, label, tip in (("grain", "Grain preset", "Sets the film grain to a film stock's published granularity and switches the Grain row on; custom matches none."),
                             ("noise", "Noise preset", "Sets the sensor noise and photosite to a sensor's EMVA 1288 measurement and switches the Noise row on; custom matches none.")):
        entries = lnuke._rig_data()["sensorPresets"][kind]
        preset = nuke.Enumeration_Knob(kind + "_preset", label, [e["label"] for e in entries] + [lnuke.CUSTOM_PRESET])
        preset.setTooltip(tip)
        preset.setValue(lnuke.CUSTOM_PRESET)
        k(preset)
    lnuke._add_rig_fields(group, "Sensor")
    k(nuke.Tab_Knob("tab_flicker", "Flicker"))
    _switch_section(group, "div_flicker", "flicker_on")
    for name, _, _, kind, default, slider in lnuke.FLICKER_KNOBS:
        label, tip = lnuke.FLICKER_LABELS[name]
        if name == "flicker_on":
            continue
        if kind == "b":
            knob = nuke.Boolean_Knob(name, label)
            knob.setFlag(nuke.STARTLINE)
            knob.setValue(default)
        elif kind == "l":
            knob = nuke.Enumeration_Knob(name, label, ["%d Hz" % hz for hz in lnuke.LINE_HZ])
            knob.setValue("%d Hz" % default)
        elif kind == "i":
            knob = nuke.Int_Knob(name, label)
            knob.setValue(default)
        else:
            knob = nuke.Double_Knob(name, label)
            knob.setRange(*slider)
            knob.setValue(default)
        knob.setTooltip(tip)
        k(knob)
    _label_mirrors(group)
    for knob in _static_knobs(group):
        knob.setFlag(nuke.NO_ANIMATION)
    # Nuke opens the panel on the tab added last; setting a flag on the Lensed tab makes it the current one.
    group["lensed_tab"].setFlag(0)


def _add_dof_tab(group):
    """The DoF tab: the focus and its pick from the depth, the setup views, the depth inputs' unit, and the depth of field stage's fields."""
    k = group.addKnob
    k(nuke.Tab_Knob("tab_dof", lnuke.DOF_TAB))
    _section(group, "div_rig_dof_focus", "Focus")
    # The f-number is the Lensed tab's knob, shown here too.
    fnumber = nuke.Link_Knob("dof_fnumber", "f-number")
    fnumber.makeLink("this", "rig_iris_fNumber")
    fnumber.setFlag(nuke.STARTLINE)
    k(fnumber)
    lnuke._add_rig_fields(group, lnuke.DOF_TAB, headers=False, sections=("Focus",))
    # The point is centered on the frame when the Group settles (_ensure_focus_preview).
    point = nuke.XY_Knob("focus_point", "Focus point")
    point.setTooltip("Sets Focus distance (mm) to the depth under the point; drag it in the Viewer.")
    k(point)
    k(nuke.Text_Knob("focus_info", " ", ""))
    _section(group, "div_dof_view", "Setup")
    view = nuke.Enumeration_Knob("focus_view", "View", list(lnuke.FOCUS_VIEWS))
    view.setTooltip("Sets the output. Result: the render. Focal plane setup: red before focus, green in focus, blue behind. Layer setup: one color per depth band.")
    k(view)
    tolerance = nuke.Double_Knob("focus_tolerance", "Focus tolerance (px)")
    tolerance.setRange(0.0, 10.0)
    tolerance.setValue(1.0)
    tolerance.setTooltip("Sets the largest blur radius in pixels the focal plane setup shows as in focus.")
    k(tolerance)
    for name in lnuke.PREVIEW_KNOBS:
        hidden = nuke.Double_Knob(name, name)
        hidden.setVisible(False)
        k(hidden)
    _section(group, "div_depth", "Depth")
    depth_unit = nuke.Enumeration_Knob("depth_unit", "Depth unit", list(lnuke.DEPTH_UNITS))
    depth_unit.setTooltip("Sets the unit of the depth inputs.")
    depth_unit.setValue("m")
    k(depth_unit)
    depth_inverse = nuke.Boolean_Knob("depth_inverse", "Inverse depth")
    depth_inverse.setTooltip("Reads the depth inputs as 1 / depth.")
    depth_inverse.clearFlag(nuke.STARTLINE)
    k(depth_inverse)
    layers_on = nuke.Boolean_Knob("depth_layers_on", "Separate layers")
    layers_on.setFlag(nuke.STARTLINE)
    layers_on.setTooltip("Adds an input and a depth input per layer, Layer1 nearest, in place of the Source and Depth inputs.")
    k(layers_on)
    layers = nuke.Int_Knob("depth_layers", "Layers")
    layers.setRange(1, lnuke.MAX_DEPTH_LAYERS)
    layers.setValue(2)
    layers.clearFlag(nuke.STARTLINE)
    layers.setTooltip("Sets the number of depth layers, 1 to %d." % lnuke.MAX_DEPTH_LAYERS)
    k(layers)
    k(nuke.Text_Knob("depth_info", " ", ""))
    lnuke._add_rig_fields(group, lnuke.DOF_TAB, sections=("Depth of field",))


def _mirrors(group):
    """The Lensed tab's links to the 3D scene knobs, {knob name: Link_Knob}; group.knob(name) gives the knob a link points at, so they are found through allKnobs."""
    return {k.name()[len(lnuke.MIRROR_PREFIX):]: k for k in group.allKnobs() if k.Class() == "Link_Knob" and k.name().startswith(lnuke.MIRROR_PREFIX)}


def _label_mirrors(group, names=None):
    """Gives each mirror link the label, tooltip, and line start of the knob it points at, since a link draws its own."""
    for name, link in _mirrors(group).items():
        target = group.knob(name)
        if target is None or (names is not None and name not in names):
            continue
        if link.label() != target.label():
            link.setLabel(target.label())
        link.setTooltip(target.tooltip())
        if target.getFlag(nuke.STARTLINE):
            link.setFlag(nuke.STARTLINE)
        else:
            link.clearFlag(nuke.STARTLINE)


def _show_mirrors(group):
    """Shows each mirror link while the knob it points at shows and the Sources choice takes the 3D scene."""
    if group.knob("sources") is None:
        return
    scene = lnuke.reads_scene(group["sources"].value())
    for name, link in _mirrors(group).items():
        target = group.knob(name)
        link.setVisible(scene and target is not None and target.visible())
    if group.knob("div_mirror_scene") is not None:
        group["div_mirror_scene"].setVisible(scene)

def _inside_later(group, fn):
    """Runs fn(group) for work inside the Group: at once without a GUI, and in Nuke's window once the main loop is free again.
    Entering a Group's context while a script loads, beside Nuke's USD based 3D nodes, makes Nuke's scriptOpen raise "A PythonObject is not attached to a node" once the script has loaded, so in the window it waits until the load is done."""
    if not nuke.GUI or lnuke._DEFERRED[0]:
        fn(group)
        return
    name = group.fullName()

    def run():
        node = nuke.toNode(name)
        if node is None:
            return
        # Work this run asks for runs now, since the load is over.
        lnuke._DEFERRED[0] += 1
        try:
            fn(node)
        finally:
            lnuke._DEFERRED[0] -= 1

    # Nuke turns its event loop while it opens a script, so work queued for the main thread can still run inside the load; a short timer runs it after scriptOpen has returned.
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    QtCore.QTimer.singleShot(lnuke.LOAD_SETTLE_MS, run)


def _ensure_scene_input(group):
    """The Scene input (input 1) whose 3D scene gives the lights when Sources is 3D; an input named Camera from an earlier version is renamed.
    The Group's context is entered only to make it (_inside_later)."""
    if group.node("Scene") is not None:
        return
    _inside_later(group, _make_scene_input)


def _make_scene_input(group):
    if group.node("Scene") is not None:
        return
    with group:
        old = nuke.toNode("Camera")
        if old is not None and old.Class() == "Input":
            old.setName("Scene")
            return
        source = nuke.toNode("Source")
        scene = nuke.nodes.Input(name="Scene")
        if source is not None:
            scene.setXYpos(source.xpos() + 150, source.ypos())


def _wanted_inputs(group):
    """The Group's inputs in order: Source, Scene, then Depth, or with Separate layers on the inputs of Layers depth layers."""
    if group.knob("depth_layers_on") is not None and group["depth_layers_on"].value():
        return ["Source", "Scene"] + list(lnuke.layer_inputs(min(max(int(group["depth_layers"].value()), 1), lnuke.MAX_DEPTH_LAYERS)))
    return ["Source", "Scene", lnuke.DEPTH_INPUT]


def _ensure_depth_inputs(group):
    """The Depth input or the depth layer inputs Separate layers asks for, and the depth fit nodes; the inputs of an earlier version are replaced.
    The Group's context is entered only to make or remove them (_inside_later)."""
    names = [n.name() for n in group.nodes() if n.Class() == "Input"]
    current = [name for name in names if name not in ("Source", "Scene")]
    wanted = _wanted_inputs(group)[2:]
    fits = all(group.node(lnuke.DEPTH_FIT % i) is not None for i in range(1, lnuke.MAX_DEPTH_LAYERS + 1))
    if fits and sorted(current) == sorted(wanted) and group.node("source_depth") is None:
        lnuke._wire_depth(group)
        return
    _inside_later(group, _make_depth_inputs)


def _make_depth_inputs(group):
    # The nodes on the Group's inputs by input name, so the inputs keep them however their numbers change.
    wired = {}
    for node in group.nodes():
        if node.Class() == "Input":
            wired[node.name()] = group.input(int(node["number"].value()))
    # An earlier version's FG_depth node goes to the Depth input; its FG, MG, and BG inputs are removed.
    if wired.get("Depth") is None and wired.get("FG_depth") is not None:
        wired["Depth"] = wired["FG_depth"]
    # Turning Separate layers on or off carries the depth between the Depth input and Layer1_depth, and Layer1 starts from the Source's node.
    wanted = _wanted_inputs(group)
    if "Layer1_depth" in wanted:
        if wired.get("Layer1_depth") is None and wired.get("Depth") is not None:
            wired["Layer1_depth"] = wired["Depth"]
        if wired.get("Layer1") is None and wired.get("Layer1_depth") is not None:
            wired["Layer1"] = wired.get("Source")
    elif wired.get("Depth") is None and wired.get("Layer1_depth") is not None:
        wired["Depth"] = wired["Layer1_depth"]
    # The Scene input comes before the depth inputs.
    _make_scene_input(group)
    with group:
        source = nuke.toNode("Source")
        old = nuke.toNode("source_depth")
        if old is not None:
            nuke.delete(old)
        # Nuke numbers a Group's inputs in the order their Input nodes were made, so the inputs after Scene are made again in order when that order is not the wanted one.
        order = [n.name() for n in sorted(nuke.allNodes("Input"), key=lambda n: int(n["number"].value()))]
        if order != wanted:
            for node in [n for n in nuke.allNodes("Input") if n.name() not in ("Source", "Scene")]:
                nuke.delete(node)
            for k, name in enumerate(wanted[2:]):
                node = nuke.nodes.Input(name=name)
                if source is not None:
                    node.setXYpos(source.xpos() + 300 + 110 * k, source.ypos())
        for i in range(1, lnuke.MAX_DEPTH_LAYERS + 1):
            if nuke.toNode(lnuke.DEPTH_FIT % i) is None:
                # B is the layer's image, A its depth; the output keeps B's bounding box, so the plugin's two clips of the layer match.
                fit = nuke.nodes.Copy(name=lnuke.DEPTH_FIT % i, bbox="B")
                fit["from0"].setValue(lnuke.SOURCE_DEPTH_CHANNEL)
                fit["to0"].setValue("rgba.red")
                if source is not None:
                    fit.setXYpos(source.xpos() + 300 + 110 * (i - 1), source.ypos() + 90)
    for name in wanted:
        inp = group.node(name)
        if inp is None:
            continue
        k = int(inp["number"].value())
        target = wired.get(name)
        current = group.input(k)
        if (current is None) != (target is None) or (current is not None and current.name() != target.name()):
            group.setInput(k, target)
    lnuke._wire_depth(group)


def _unsaved_inner_lens(inner):
    """Keeps the inner node's Lens choice out of the saved script: the Group sets the lens through rigFile and lensRef, and a saved choice naming a lens a later library lacks fails the script's load."""
    flag = getattr(nuke, "DO_NOT_WRITE", None)
    knob = inner.knob("lens") if inner is not None else None
    if flag and knob is not None and not knob.getFlag(flag):
        knob.setFlag(flag)


def _link_inner(group, inner):
    """Expressions from the inner plugin node to the Group's knobs."""
    _unsaved_inner_lens(inner)
    inner["colorspace"].setExpression("parent.colorspace")
    if inner.knob("depthUnit") is not None and group.knob("depth_unit") is not None:
        inner["depthUnit"].setExpression("parent.depth_unit")
        inner["depthInverse"].setExpression("parent.depth_inverse")
    inner["threshold"].setExpression("parent.threshold")
    if inner.knob("sourceGain") is not None and group.knob("source_gain") is not None:
        inner["sourceGain"].setExpression("parent.source_gain")
    inner["track"].setExpression("parent.track")
    _link_sources(group, inner)
    inner["exposure"].setExpression("parent.exposure")
    inner["ghostScale"].setExpression("parent.ghost_scale")
    if inner.knob("memoryShare") is not None and group.knob("memory_share") is not None:
        inner["memoryShare"].setExpression("parent.memory_share")
    inner["output"].setExpression("parent.output")
    if inner.knob("flareTint") is not None and group.knob("flare_tint_on") is not None:
        inner["flareTint"].setExpression("parent.flare_tint_on")
        # A color knob holds one value for every channel until it is split, and an expression on one channel would then set all three.
        inner["flareTintColor"].setSingleValue(False)
        for c, channel in enumerate("rgb"):
            inner["flareTintColor"].setExpression("parent.flare_tint.%s" % channel, c)
    for key, _, has_gain in lnuke.LAYER_ROWS:
        if inner.knob(key + "Enable") is not None:
            inner[key + "Enable"].setExpression("parent.%s_on" % key)
        if has_gain and inner.knob(key + "Gain") is not None:
            inner[key + "Gain"].setExpression("parent.%s_gain" % key)
    for key, _, _ in lnuke.SECTION_ROWS:
        if inner.knob(key + "Enable") is not None and group.knob(key + "_on") is not None:
            inner[key + "Enable"].setExpression("parent.%s_on" % key)
    # A row's switch also switches its rig section, as in the app.
    if inner.knob("viewRows") is not None:
        inner["viewRows"].setValue(True)
    link_frame_fields(group, inner)
    _ensure_view_switch(group, inner)


def per_frame(knob):
    """Whether a knob's value can differ from frame to frame: it holds keys or an expression."""
    return knob is not None and (bool(knob.isAnimated()) or bool(knob.hasExpression()))


def link_frame_fields(group, inner):
    """Routes each knob of FRAME_RIG_KNOBS that animates to a plugin parameter a render reads at each frame, and each that holds one value back to the rig overrides.
    The focus distance drives the plugin's Focus (mm) by expression, and Focus from is Distance while it animates and Rig otherwise; the f-number and the zoom drive their hidden parameters (FRAME_KNOBS) while they animate, which otherwise hold the value that keeps the rig's.
    The choice is stored on the inner node, so a render without this module reads it."""
    if inner is None:
        return
    focus = group.knob(lnuke.FOCUS_KNOB)
    source, distance = inner.knob("focusFrom"), inner.knob("focusDistance")
    if focus is not None and source is not None and distance is not None:
        if not distance.hasExpression():
            distance.setExpression("parent.%s" % lnuke.FOCUS_KNOB)
        current = int(source.getValue())
        if per_frame(focus):
            if current != lnuke.FOCUS_FROM_DISTANCE:
                source.setValue(lnuke.FOCUS_FROM_DISTANCE)
        elif current == lnuke.FOCUS_FROM_DISTANCE:
            source.setValue(lnuke.FOCUS_FROM_RIG)
    for name, (param, keep) in lnuke.FRAME_KNOBS.items():
        knob, target = group.knob(name), inner.knob(param)
        if knob is None or target is None:
            continue
        if per_frame(knob):
            if not target.hasExpression():
                target.setExpression("parent.%s" % name)
        elif target.hasExpression() or float(target.getValue()) != keep:
            target.clearAnimated()
            target.setValue(keep)


def _panel_knobs(group):
    """The knobs of the panel this module builds, from the Lensed tab on, as allKnobs gives them."""
    out, started = [], False
    for knob in group.allKnobs():
        if knob.name() == "lensed_tab":
            started = True
        if started:
            out.append(knob)
    return out


def _static_knobs(group):
    """The knobs of the panel that hold one value: every knob of a class that takes keys (ANIMATABLE_CLASSES) outside ANIMATED_KNOBS."""
    return [k for k in _panel_knobs(group) if k.Class() in lnuke.ANIMATABLE_CLASSES and k.name() not in lnuke.ANIMATED_KNOBS]


def _apply_animation(group):
    """Sets NO_ANIMATION on every knob that holds one value (_static_knobs), and takes the keys and expressions such a knob holds in a saved script off it (_clear_static_animation)."""
    animated = False
    for knob in _static_knobs(group):
        if not knob.getFlag(nuke.NO_ANIMATION):
            knob.setFlag(nuke.NO_ANIMATION)
        animated = animated or per_frame(knob)
    if animated:
        _inside_later(group, _clear_static_animation)


def _clear_static_animation(group):
    """Takes the keys and expressions off the knobs that hold one value, then sets the rig field knobs to the rig the Group renders with."""
    lnuke._SYNCING[0] += 1
    try:
        for knob in _static_knobs(group):
            if per_frame(knob):
                knob.clearAnimated()
    finally:
        lnuke._SYNCING[0] -= 1
    lnuke.sync_rig_knobs(group)


def _ensure_view_switch(group, inner):
    """The View switch inside the Group: the plugin's output (Result) or the Source input (Input), into the Output node.
    As in _ensure_scene_input, the Group's context is entered only to make the switch."""
    switch = group.node("view_switch")
    if switch is None:
        _inside_later(group, _make_view_switch)
        return
    source = group.node("Source")
    output = [n for n in group.nodes() if n.Class() == "Output"]
    def wired(node, i, target):
        current = node.input(i)
        return (current is None and target is None) or (current is not None and target is not None and current.name() == target.name())

    if not wired(switch, 0, inner):
        switch.setInput(0, inner)
    if not wired(switch, 1, source):
        switch.setInput(1, source)
    if switch["which"].toScript() != "{\"!parent.look_on\"}":
        switch["which"].setExpression("!parent.look_on")
    # With the setup views in place their switch feeds the Output node (lensed_nuke_focus.py).
    if output and group.node("focus_switch") is None and not wired(output[0], 0, switch):
        output[0].setInput(0, switch)


def _make_view_switch(group):
    if group.node("view_switch") is not None:
        return
    inner = _inner(group)
    with group:
        switch = nuke.nodes.Switch(name="view_switch")
        if inner is not None:
            switch.setXYpos(inner.xpos(), inner.ypos() + 60)
    if inner is not None:
        _ensure_view_switch(group, inner)


def _make_plate_fallback(group):
    """Puts a black RGBA frame of the script's format under the Source input, so the Group renders with nothing on Source or with an input without RGB, such as a ScanlineRender2 with no bg: the 3D lights then draw on black.
    A Merge plus of black adds nothing to a plate and keeps its bounding box (B); with nothing on Source the switch takes the black frame alone, since the Input then has no bounding box or format to keep (_update_plate_fallback)."""
    if group.node("plate_fallback") is not None:
        return
    inner = _inner(group)
    with group:
        source = nuke.toNode("Source")
        black = nuke.nodes.Constant(name="plate_black", channels="rgba", color=0)
        merge = nuke.nodes.Merge2(name="plate_merge", operation="plus", bbox="B")
        merge.setInput(0, source)
        merge.setInput(1, black)
        switch = nuke.nodes.Switch(name="plate_fallback")
        switch.setInput(0, merge)
        switch.setInput(1, black)
        if source is not None:
            black.setXYpos(source.xpos() - 150, source.ypos() + 30)
            merge.setXYpos(source.xpos(), source.ypos() + 30)
            switch.setXYpos(source.xpos(), source.ypos() + 60)
        if inner is not None:
            inner.setInput(0, switch)
    _update_plate_fallback(group)


def _update_plate_fallback(group):
    """Points the plate switch at the black frame alone when nothing is on the Source input, and at the plate otherwise."""
    switch = group.node("plate_fallback")
    if switch is None:
        return
    which = 1 if group.input(0) is None else 0
    if int(switch["which"].value()) != which:
        switch["which"].setValue(which)


def working_colorspace_index():
    """Index in COLORSPACES of the script's working space: ACES2065-1 or linear Rec.709 when its name says so, else ACEScg, the default."""
    try:
        name = nuke.root()["workingSpaceLUT"].value().lower().replace(" ", "")
    except Exception:
        return 1
    if "aces2065" in name or "ap0" in name:
        return 2
    if "acescg" in name or "ap1" in name:
        return 1
    # nuke-default's linear, and the Rec.709 or sRGB linear spaces of other configs.
    if name == "linear" or "709" in name or "srgb" in name:
        return 0
    return 1


def create():
    """Create a Lensed Group after the selected node."""
    if lnuke.bundle_dir() is None:
        nuke.message("Lensed: the Lensed plugin is not on the plugin path of this Nuke.")
        return None
    selected = nuke.selectedNodes()
    group = nuke.nodes.Group()
    # Lensed1, or the next free number: two Groups must never share a name, since the link files and the app window are named after it.
    group.setName("Lensed1", uncollide=True)
    for n in nuke.allNodes():
        n.setSelected(False)
    group.setSelected(True)
    if len(selected) == 1:
        src = selected[0]
        group.setInput(0, src)
        group.setXYpos(src.xpos(), src.ypos() + 60)

    # A new Group is not part of a script being loaded, so work inside it runs at once (_inside_later).
    lnuke._DEFERRED[0] += 1
    try:
        return _create(group, selected)
    finally:
        lnuke._DEFERRED[0] -= 1


def _set_callbacks(group):
    group["onCreate"].setValue("try:\n    import lensed_nuke; lensed_nuke.on_create(nuke.thisNode())\nexcept Exception:\n    pass\n")
    group["knobChanged"].setValue("try:\n    import lensed_nuke; lensed_nuke.knob_changed(nuke.thisNode(), nuke.thisKnob())\nexcept Exception:\n    pass\n")


def _create(group, selected):
    _add_knobs(group)
    group["label"].setValue("[value lens_name]")
    group["tile_color"].setValue(0x6FA8DCFF)
    _set_callbacks(group)

    with group:
        inp = nuke.nodes.Input(name="Source")
        inner = nuke.createNode(lnuke.PLUGIN_CLASS, inpanel=False)
        inner.setName(lnuke.INNER_NAME)
        inner.setInput(0, inp)
        out = nuke.nodes.Output()
        out.setInput(0, inner)
    _make_plate_fallback(group)
    _link_inner(group, inner)
    group["colorspace"].setValue(working_colorspace_index())
    group["flicker_fps"].setValue(nuke.root()["fps"].value())
    _ensure_scene_input(group)
    _ensure_depth_inputs(group)
    lnuke._ensure_focus_preview(group)
    lnuke._show_sources(group)

    lnuke.set_rig(group, lnuke.start_rig())
    first_look(group)
    if nuke.GUI:
        group.showControlPanel()
    return group


def first_look(group):
    """Gives a new node the first look of core/switches.js (FIRST_LOOK): every row as the lens has its section, the rows of rowsOn switched on through switch_row, the manual source at manualFrame of the input's format, and Fit to plate fitted where the Source carries camera metadata.
    The Sources switch and choice, Brightness, Size, and Fit to plate are the knobs' own values (_add_knobs)."""
    import lensed_rig
    look = lnuke.FIRST_LOOK
    rig = lensed_rig.merged_rig(group)
    rows = [key for key in lnuke.LAYER_KEYS if key != "plate"] + list(lnuke.SECTION_KEYS)
    source = group.input(0)
    fmt = source.format() if source is not None else nuke.root().format()
    lnuke._SYNCING[0] += 1
    try:
        for key in rows:
            knob = group.knob(key + "_on")
            if knob is not None and look["rowsFromLens"]:
                knob.setValue(lnuke.row_on(rig, key))
        for key in look["rowsOn"]:
            if group.knob(key + "_on") is not None:
                group[key + "_on"].setValue(True)
        group["manual_pos"].setValue([look["manualFrame"][0] * fmt.width(), look["manualFrame"][1] * fmt.height()])
    finally:
        lnuke._SYNCING[0] -= 1
    for key in look["rowsOn"]:
        lnuke.switch_row(group, key, True)
    # The Layers switch shows whether any row is on.
    lnuke._sync_layers(group, "plate_on")
    lnuke.enable_row_knobs(group)
    lnuke.follow_plate(group)


def _slot_param(base, slot):
    return base if slot == 0 else "%s%d" % (base, slot + 1)


def _link_sources(group, inner):
    """The plugin's Sources and the manual source (its first light slot) from the Group; its Scene lights evaluate scene_lights_text at each render frame.
    Light slots after the first are cleared."""
    if inner is None:
        return
    # With the Sources switch off the plugin takes the manual source, switched off: no source.
    if inner.knob("sources") is not None:
        inner["sources"].setExpression("parent.sources_on ? parent.sources : %d" % lnuke.SOURCES.index("Manual"))
    if inner.knob("plateSqueeze") is not None and group.knob("plate_squeeze") is not None:
        inner["plateSqueeze"].setExpression("parent.plate_squeeze")
    if inner.knob("sceneLights") is not None:
        if inner["sceneLights"].value().rstrip() != lnuke.SCENE_LIGHTS_CALL:
            inner["sceneLights"].setValue(lnuke.SCENE_LIGHTS_CALL)
    three_d = "(parent.sources == %d || parent.sources == %d)" % (lnuke.SOURCES.index("3D"), lnuke.SOURCES.index(lnuke.HYBRID))
    # The plugin reads the camera's aperture and focal length from the scene lights at each frame, so these stand-ins stay 0; scene_aperture and scene_focal only feed the info line.
    for name in ("cameraAperture", "cameraFocal"):
        if inner.knob(name) is not None:
            inner[name].setExpression("0")
    if inner.knob("cameraFit") is not None and group.knob("lens_fit") is not None:
        inner["cameraFit"].setExpression("parent.lens_fit")
    if inner.knob("sceneUnit") is not None:
        lookup = "0"
        for i, (_, mm) in reversed(list(enumerate(lnuke.SCENE_UNITS))):
            lookup = "parent.scene_unit == %d ? %r : %s" % (i, mm, lookup)
        inner["sceneUnit"].setExpression("%s ? (%s) : 0" % (three_d, lookup))
    if inner.knob("light") is not None:
        inner["light"].setExpression("parent.sources_on && (parent.sources == %d || ((parent.sources == %d || parent.sources == %d) && parent.manual_add))"
                                     % (lnuke.SOURCES.index("Manual"), lnuke.SOURCES.index("Plate"), lnuke.SOURCES.index(lnuke.HYBRID)))
        inner["lightPosition"].setExpression("parent.manual_pos.x", 0)
        inner["lightPosition"].setExpression("parent.manual_pos.y", 1)
        inner["lightBrightness"].setExpression("parent.manual_brightness")
        inner["lightSize"].setExpression("parent.manual_size")
    lnuke._write_light_selection(group)
    for name, param, _, _, _, _ in lnuke.FLICKER_KNOBS:
        if inner.knob(param) is not None and group.knob(name) is not None:
            inner[param].setExpression("parent.%s" % name)
    for name, param, _, _, _, _ in lnuke.TRACK_KNOBS:
        if inner.knob(param) is not None and group.knob(name) is not None:
            inner[param].setExpression("parent.%s" % name)
    if inner.knob("showTracks") is not None:
        # An expression on the plugin's Show tracks comes from a checkbox a rebuild removes; it is cleared and the knob set on.
        if inner["showTracks"].hasExpression():
            inner["showTracks"].clearAnimated()
            inner["showTracks"].setValue(True)
        if group.knob("track_overlay") is not None and inner.name() != lnuke.INNER_NAME:
            group["track_overlay"].makeLink(inner.name(), "showTracks")
    for slot in range(1, lnuke.MAX_LIGHTS):
        on = inner.knob(_slot_param("light", slot))
        if on is None:
            break
        if on.hasExpression() or on.value():
            for base in ("light", "lightPosition", "lightBrightness", "lightSize"):
                inner[_slot_param(base, slot)].clearAnimated()
            on.setValue(False)


# The hidden knobs the panel adds when first needed (lensed_nuke._sync_layers, _scene_picks_3d), carried over by a rebuild.
LAZY_KNOBS = ("layers_saved", "scene_seen")


def _rebuild_panel(group):
    """Rebuilds the panel of a Group from an earlier version: every knob of this module is removed and made again, and the values of the knobs that keep their name are carried over.
    The plate switch and manual source switch of an earlier version become the Sources choice; placed light rows are dropped."""
    manual_only = (group.knob("manual_on") is not None and bool(group["manual_on"].value())
                   and group.knob("plate_sources") is not None and not group["plate_sources"].value())
    keep = {}
    names = []
    # The knobs as allKnobs gives them: for a link knob that is the Link_Knob itself, while group.knob(name) gives the knob it links to on the plugin node.
    owned = []
    started = False
    for knob in group.allKnobs():
        name = knob.name()
        if name == "lensed_tab":
            started = True
        if started:
            names.append(name)
            owned.append(knob)
            # A link knob's value lives on the plugin node, which a rebuild keeps.
            if knob.Class() not in ("Tab_Knob", "Text_Knob", "PyScript_Knob", "Link_Knob"):
                keep[name] = knob.toScript()
    # A Group with the lens dropdown used its rig file only when the dropdown said so.
    stale_rig_file = group.knob("lens") is not None and group["lens"].value() != lnuke.CUSTOM_LABEL
    for knob in reversed(owned):
        try:
            group.removeKnob(knob)
        except ValueError:
            # Removing a group's closing tab knob takes Nuke's own pair of it, which is then not found; the knob is gone either way.
            pass
    # A knob that survived would be added again under a new name, so the rebuild stops rather than leave a half built panel.
    remaining = set(k.name() for k in group.allKnobs())
    left = [name for name in names if name in remaining and name != "lensed_tab"]
    if left:
        raise RuntimeError("Lensed: the panel of %s was not rebuilt; these knobs could not be removed: %s" % (group.name(), ", ".join(left)))
    _add_knobs(group)
    # The hidden knobs the panel adds when first needed, not by _add_knobs, are made again so their values carry over.
    for name in LAZY_KNOBS:
        if name in keep and group.knob(name) is None:
            knob = nuke.String_Knob(name, name)
            knob.setVisible(False)
            group.addKnob(knob)
    # Values are carried over without the knobChanged work a change by hand does, so the rows and the rig overrides stay as they were.
    lnuke._SYNCING[0] += 1
    try:
        for name, text in keep.items():
            knob = group.knob(name)
            # The Lens choice is not carried: it follows the rig (_sync_lens_choice), and a saved entry the library no longer lists is a bad value for the new dropdown.
            if knob is not None and name not in ("rows_rig", "rows_switch_sections", "lens_choice"):
                try:
                    knob.fromScript(text)
                except Exception:
                    pass
    finally:
        lnuke._SYNCING[0] -= 1
    if stale_rig_file:
        group["rig_file"].setValue("")
    if manual_only:
        group["sources"].setValue("Manual")
    # The View choice of an earlier version is the Look switch.
    if "view" in keep and "Input" in keep["view"]:
        group["look_on"].setValue(False)
    inner = _inner(group)
    if inner is not None:
        _link_inner(group, inner)


def _apply_ranges(group):
    """Gain slider ranges of the layer rows and slider ranges of the rig field knobs as this version sets them; a saved Group keeps the ranges it was made with otherwise."""
    log_flag = getattr(nuke, "LOG", None)
    for key, _, has_gain in lnuke.LAYER_ROWS:
        if has_gain and group.knob(key + "_gain") is not None:
            group[key + "_gain"].setRange(*lnuke.GAIN_RANGE)
            if log_flag:
                group[key + "_gain"].clearFlag(log_flag)
    for name, (_, kind, spec, _) in lnuke._RIG_KNOBS.items():
        knob = group.knob(name)
        if knob is None or kind not in ("f", "i", "a"):
            continue
        knob.setRange(*spec)
        if log_flag and kind in ("f", "a") and lnuke.log_slider(spec):
            knob.setFlag(log_flag)


def _switch_label(label):
    """The label of a section header's switch: the section's name in bold, set apart from the checkbox by non breaking spaces, which Nuke otherwise draws against it."""
    return "&nbsp;&nbsp;<b>%s</b>" % label


def _apply_switch_labels(group):
    """Section switch labels as this version draws them; a saved Group keeps the labels it was made with otherwise."""
    for switch in tuple(lnuke.SECTION_SWITCHES) + ("flicker_on",):
        knob = group.knob(switch)
        if knob is None:
            continue
        label = _switch_label((lnuke.SECTION_SWITCHES.get(switch) or lnuke.FLICKER_LABELS[switch])[0])
        if knob.label() != label:
            knob.setLabel(label)
    # A saved Group keeps the tooltip its Depth of field row was made with; group.knob gives the knob a link points at, so the link is found through allKnobs.
    for knob in group.allKnobs():
        if knob.name() == "dof_on" and knob.Class() == "Link_Knob" and knob.tooltip() != lnuke.DOF_ROW_TIP:
            knob.setTooltip(lnuke.DOF_ROW_TIP)
