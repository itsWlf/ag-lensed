"""Everything the Lensed panel asks of Autograph: the selection, the Lensed effects of a layer, their parameters, and the
Depth input's wiring. Each write is a lensed_ag_writer Step, so the panel's writer spaces them one per turn.

Rules this module keeps (Autograph 2027):
- Every Autograph object it holds is referenced from the panel (no object only Autograph keeps alive).
- An object is checked to be alive before each use; a removed effect raises nothing but reads as gone.
- On a keyed parameter a value is written and read back at the time the user edited at (a key, as the Inspector sets it);
  otherwise as the constant.
- A Depth wiring is one connect: the Layer Image is configured before it is connected (Autograph keeps a generator's values
  when it is connected, seen in Autograph 2027.1), so a failure before the connect leaves the old wiring in place, and a
  failure after it puts the old generator back (a replaced generator can be connected again).

Tests run this module against a fake Autograph (tests/fake_autograph.py).
"""
import os

import Autograph

import lensed_ag_rig as rig
import lensed_ag_writer as writer

FXID = "org.lensed.autograph"
LAYER_IMAGE = "Autograph.GetLayerImageGenerator"
INV = Autograph.KeyFrame.InvalidTime
DEPTH = "Depth"
RESOURCES = "resourcesDir"
HIDDEN_NOTE = "depthLayerHidden"
BUNDLE = "lensed_autograph.ofx.bundle"
# Tests only: the next wiring's connect reads back as not configured, so a scripted run can see the previous wiring put back.
TEST_FAIL_NEXT_CONNECT = False


def alive(obj):
    try:
        return obj is not None and obj.getUniqueName() != ""
    except Exception:
        return False


def class_id(effect):
    try:
        return effect.getClassID()
    except Exception:
        return ""


def name_of(obj):
    try:
        return obj.getDisplayName()
    except Exception:
        return ""


def unique(obj):
    try:
        return obj.getUniqueName()
    except Exception:
        return ""


def _children(p):
    """The child Params of a form or group (a form lists some only through getParamList)."""
    out = []
    seen = set()
    for getter in ("getParamList", "getParams"):
        fn = getattr(p, getter, None)
        if fn is None:
            continue
        try:
            for c in fn():
                n = c.getUniqueName()
                if n not in seen:
                    seen.add(n)
                    out.append(c)
        except Exception:
            pass
    return out


def owning_effect(param):
    p = param
    for _ in range(32):
        if p is None:
            return None
        try:
            eff = p.getParentEffect()
            if eff is not None:
                return eff
            p = p.getParentParam()
        except Exception:
            return None
    return None


def modifiers_of(layer):
    """The ModifierList of a layer's picture (its source), or None for a layer without one."""
    try:
        src = layer.param("source")
        return src.getModifiersList(0) if src is not None else None
    except Exception:
        return None


def lensed_on(layer):
    mods = modifiers_of(layer)
    if mods is None:
        return []
    try:
        return [m for m in mods.getModifiers() if class_id(m) == FXID]
    except Exception:
        return []


def current_seconds(tl):
    try:
        return tl.timecodeToSeconds(tl.currentTime)
    except Exception:
        return 0.0


def _first(vals):
    if not vals:
        return None
    return vals[0] if len(vals) == 1 else list(vals)


class Instance:
    """One Lensed effect on a layer, with its Params found once by unique name."""

    def __init__(self, effect, layer, tl=None):
        self.effect = effect
        self.layer = layer
        self.tl = tl
        self.params = {}
        self.menus = {}
        self._held = []
        self._index()

    def _index(self):
        params = {}

        def walk(p, depth):
            try:
                params.setdefault(p.getUniqueName(), p)
            except Exception:
                return
            if depth < 8:
                for c in _children(p):
                    walk(c, depth + 1)
        try:
            for form in self.effect.getForms():
                walk(form, 0)
        except Exception:
            pass
        self.params = params

    def alive(self):
        return alive(self.effect) and alive(self.layer)

    @property
    def key(self):
        return unique(self.effect)

    def param(self, name):
        p = self.params.get(name)
        if p is None:
            try:
                p = self.effect.param(name)
            except Exception:
                p = None
            if p is not None:
                self.params[name] = p
        return p

    def edit_time(self, name, dim=0):
        """The time an edit made now acts at: the current time in the Param's own time when it is keyed, else none (INV)."""
        p = self.param(name)
        try:
            if p is not None and p.hasKeyFrames(dim) and self.tl is not None:
                return self.tl.mapTimelineToParamTime(p, current_seconds(self.tl))
        except Exception:
            pass
        return INV

    def keyed(self, name):
        p = self.param(name)
        try:
            return bool(p is not None and p.hasKeyFrames(0))
        except Exception:
            return False

    def read(self, name, t=None):
        """The value at time t (default: now): a number, bool, text, a list for several dimensions; None for a missing Param."""
        p = self.param(name)
        if p is None:
            return None
        if t is None:
            t = self.edit_time(name)
        try:
            return _first(list(p.getValues(t)))
        except Exception:
            try:
                return p.getValue(t)
            except Exception:
                return None

    def entries(self, name):
        """A choice's entries, read once per instance (the menus do not change while the effect lives)."""
        if name in self.menus:
            return self.menus[name]
        p = self.param(name)
        out = []
        if p is not None:
            try:
                menu = p.getMenu()
                self._held.append(menu)      # held while its entries are read
                out = [e.entryID for e in menu.getEntries()]
            except Exception:
                out = []
        self.menus[name] = out
        return out

    def write(self, name, value, t=None):
        p = self.param(name)
        if p is None:
            raise RuntimeError("the effect has no parameter %s" % name)
        if isinstance(value, (list, tuple)):
            for d, v in enumerate(value):
                p.setValue(v, self.edit_time(name, d) if t is None else t, d, True)
        else:
            p.setValue(value, self.edit_time(name) if t is None else t, 0, True)

    def trigger(self, name):
        p = self.param(name)
        if p is None:
            raise RuntimeError("the effect has no parameter %s" % name)
        p.trigger()

    def set_step(self, label, name, value, t=INV):
        """A Step that writes one Param at time t (the edit's time on a keyed Param, else INV) and confirms it there,
        telling Autograph's put back from someone else's edit."""
        t = INV if t is None else t
        return writer.value_step(label, lambda: self.read(name, t), lambda v: self.write(name, v, t), value)

    def resources(self):
        v = self.read(RESOURCES)
        return v if isinstance(v, str) else ""


# ---------------------------------------------------------------------- selection
def timeline(project):
    try:
        tl = project.getLastFocusedTimelinePanel()
        if tl is not None:
            return tl
        for p in project.getPanels():
            if isinstance(p, Autograph.TimelinePanel):
                return p
    except Exception:
        pass
    return None


def layers_of(comp):
    """The layers of a composition, bottom first (Composition.getLayers; the Timeline lists them top first)."""
    try:
        return list(comp.getLayers()) if comp is not None else []
    except Exception:
        return []


def layer_of_effect(comp, effect):
    want = unique(effect)
    for layer in layers_of(comp):
        for m in lensed_on(layer):
            if unique(m) == want:
                return layer
    return None


class Selection:
    """The Timeline's selection, worked out again only when it changes: the rows are read each tick (one call), but the
    search of every layer for a selected Lensed effect runs only for a new selection."""

    def __init__(self):
        self.sig = None
        self.layer = None
        self.picked = None
        self.scans = 0

    def clear(self):
        self.sig = None
        self.layer = None
        self.picked = None

    def read(self, tl):
        """(layer, the Lensed effects on it, the one picked in the Timeline or None)."""
        if tl is None:
            self.clear()
            return None, [], None
        try:
            rows = tl.getSelectedRows()
            comp = tl.activeComposition
        except Exception:
            self.clear()
            return None, [], None
        picks = []
        for row in rows:
            try:
                eff, par = row.model
            except Exception:
                continue
            if eff is None and par is not None:
                eff = owning_effect(par)
            if eff is not None:
                picks.append(eff)
        sig = (unique(comp), tuple(unique(e) for e in picks))
        if sig != self.sig or (self.layer is not None and not alive(self.layer)) or (self.picked is not None and not alive(self.picked)):
            self.sig = sig
            self.scans += 1
            self.layer = self.picked = None
            names = None
            for eff in picks:
                if not alive(eff):
                    continue
                if class_id(eff) == FXID:
                    lay = layer_of_effect(comp, eff)
                    if lay is not None:
                        self.layer, self.picked = lay, eff
                        break
                    continue
                if self.layer is None and modifiers_of(eff) is not None:
                    if names is None:
                        names = {unique(l) for l in layers_of(comp)}
                    if unique(eff) in names:
                        self.layer = eff
        if self.layer is None:
            return None, [], None
        return self.layer, lensed_on(self.layer), self.picked


def add_lensed_step(layer):
    """A Step that adds a Lensed effect at the top of the layer's modifiers and confirms it is there."""
    def apply(ctx):
        mods = modifiers_of(layer)
        if mods is None:
            raise RuntimeError("this layer takes no image effects")
        ctx["before"] = {unique(m) for m in lensed_on(layer)}
        fx = Autograph.Effect(FXID)
        ctx["created"] = fx
        mods.addModifier(fx, True)

    def check(ctx):
        new = [m for m in lensed_on(layer) if unique(m) not in ctx.get("before", set())]
        if new:
            ctx["fx"] = new[0]
            return True, "added"
        return False, "no new Lensed effect on the layer"
    return writer.Step("Add Lensed", apply, check, attempts=1, settle=1, stable=1)


# ---------------------------------------------------------------------- project items and layers for the Depth input
def footage_items(project):
    """The project's footage (pictures and image sequences)."""
    out = []
    try:
        items = project.getAllProjectItems()
    except Exception:
        return out
    for it in items:
        try:
            if isinstance(it, Autograph.AVProjectItem) and it.hasVideo() and it.getFilePath():
                out.append(it)
        except Exception:
            continue
    return out


def item_by_name(project, name):
    for it in footage_items(project):
        if unique(it) == name:
            return it
    return None


def is_3d_layer(layer):
    return type(layer).__name__ in ("MeshLayer", "Layer3D", "LightLayer", "CameraLayer", "GeometryLayer") or hasattr(layer, "mesh")


def _read_choice(effect, name):
    try:
        p = effect.param(name)
        vals = list(p.getValues(INV))
        return str(vals[0]) if vals else ""
    except Exception:
        return ""


def _read_bool(effect, name):
    try:
        v = list(effect.param(name).getValues(INV))
        return bool(v[0]) if v else None
    except Exception:
        return None


def _entries_of(effect, name, held):
    try:
        menu = effect.param(name).getMenu()
        held.append(menu)
        return [e.entryID for e in menu.getEntries()]
    except Exception:
        return []


class DepthReader:
    """What the Depth input is connected to, read each tick; the EXR part menu is read again only when the generator changes."""

    def __init__(self):
        self.gen_key = None
        self.parts = []
        self.held = []

    def read(self, inst):
        p = inst.param(DEPTH)
        if p is None:
            return {"kind": "missing", "text": "This effect has no Depth input.", "parts": [], "part": ""}
        try:
            g = p.getGeneratorEffect(0)
        except Exception:
            g = None
        if g is None:
            self.gen_key = None
            return {"kind": "none", "text": "Not connected: the frame is focused at one distance.", "parts": [], "part": ""}
        cid = class_id(g)
        if cid == LAYER_IMAGE:
            which = _read_choice(g, "which")
            if which == "Render3D":
                aov = _read_choice(g, "aov")
                return {"kind": "render3d", "text": "The 3D render's %s" % ("depth from the camera (Depth)" if aov == "Depth" else
                                                                          "planar depth (%s)" % aov if aov else "depth"),
                        "parts": [], "part": ""}
            try:
                linked = g.param("layer").getLinkedLayer()
            except Exception:
                linked = None
            if linked is not None:
                return {"kind": "layer", "text": "Layer \u201c%s\u201d (%s)" % (name_of(linked), which or "Source"), "parts": [], "part": "",
                        "layer": unique(linked)}
            return {"kind": "layer", "text": "A Layer Image (%s, %s)" % (_read_choice(g, "layerSource") or "?", which or "?"), "parts": [], "part": ""}
        key = (unique(g), name_of(g))
        if key != self.gen_key:
            self.gen_key = key
            self.held = [g]
            self.parts = _entries_of(g, "outputPart", self.held)
        part = _read_choice(g, "outputPart") if self.parts else ""
        text = "Footage \u201c%s\u201d" % name_of(g)
        if part:
            text += ", part \u201c%s\u201d" % part
        return {"kind": "footage", "text": text, "parts": list(self.parts), "part": part, "item": name_of(g)}


def depth_part_guess(parts):
    """The part of a multi-part EXR that holds the depth: one named depth or Z, else none."""
    for want in ("depth", "z", "zdepth", "depth.z"):
        for p in parts:
            if p.lower() == want:
                return p
    for p in parts:
        low = p.lower()
        if "depth" in low or low.endswith(".z"):
            return p
    return ""


def depth_part_step(inst, part):
    def apply(ctx):
        g = inst.param(DEPTH).getGeneratorEffect(0)
        if g is None:
            raise RuntimeError("the Depth input is not connected")
        g.param("outputPart").setValue(part, INV, 0, True)

    def check(ctx):
        g = inst.param(DEPTH).getGeneratorEffect(0)
        got = _read_choice(g, "outputPart") if g is not None else ""
        return got == part, repr(got)
    return writer.Step("Part %s" % part, apply, check)


def auto_part_step():
    """Picks the depth part of a multi-part EXR once footage is connected (when it has parts and one is named for depth)."""
    def apply(ctx):
        inst = ctx["inst"]
        g = inst.param(DEPTH).getGeneratorEffect(0)
        parts = _entries_of(g, "outputPart", ctx.setdefault("held", [])) if g is not None else []
        want = depth_part_guess(parts)
        ctx["part"] = want
        if want and want != _read_choice(g, "outputPart"):
            g.param("outputPart").setValue(want, INV, 0, True)

    def check(ctx):
        if not ctx.get("part"):
            return True, "no part to pick"
        g = ctx["inst"].param(DEPTH).getGeneratorEffect(0)
        got = _read_choice(g, "outputPart") if g is not None else ""
        return got == ctx["part"], repr(got)
    return writer.Step("Depth part", apply, check)


# ---------------------------------------------------------------------- wiring
def _connected(inst):
    try:
        return inst.param(DEPTH).getGeneratorEffect(0)
    except Exception:
        return None


def _remember_previous(inst, ctx):
    """What the Depth input holds before the new wiring, so a failed wiring can put it back."""
    if "previous" not in ctx:
        ctx["inst"] = inst
        ctx["previous"] = _connected(inst)


def _connect_step(inst, label, make, verify):
    """The one write that replaces the Depth input's generator. make(ctx) returns what to connect (configured first);
    verify(ctx, generator) -> (ok, detail) checks the connected generator."""
    def apply(ctx):
        _remember_previous(inst, ctx)
        if "new" not in ctx:
            ctx["new"] = make(ctx)
        inst.param(DEPTH).setGeneratorEffect(ctx["new"], 0, True)
        ctx["connected"] = True

    def check(ctx):
        global TEST_FAIL_NEXT_CONNECT
        g = _connected(inst)
        if g is None:
            return False, "nothing connected"
        if TEST_FAIL_NEXT_CONNECT:
            ctx["testFail"] = True
            TEST_FAIL_NEXT_CONNECT = False
        if ctx.get("testFail"):
            return False, "a forced failure (test)"
        return verify(ctx, g)
    return writer.Step(label, apply, check)


def rollback_job(inst, label):
    """The job a failed wiring runs next: the Depth input gets its previous generator back (or none)."""
    def make(ctx):
        if not ctx.get("connected"):
            return None
        prev = ctx.get("previous")

        def apply(c):
            inst.param(DEPTH).setGeneratorEffect(prev, 0, True)

        def check(c):
            g = _connected(inst)
            if prev is None:
                return g is None, name_of(g) if g is not None else "nothing"
            return g is not None and class_id(g) == class_id(prev) and name_of(g) == name_of(prev), name_of(g) if g is not None else "nothing"
        return writer.Job("Put the previous Depth wiring back", [writer.Step("Previous wiring", apply, check)], alive=inst.alive)
    return make


def connect_footage_steps(inst, item):
    def make(ctx):
        return item

    def verify(ctx, g):
        return class_id(g) != LAYER_IMAGE and name_of(g) == name_of(item), name_of(g)
    return [_connect_step(inst, "Connect footage", make, verify), writer.Wait(1), auto_part_step()]


def _layer_image():
    return Autograph.Effect(LAYER_IMAGE)


def _verify_values(g, want):
    got = {k: _read_choice(g, k) for k in want if k != "layer"}
    bad = [k for k in got if got[k] != want[k]]
    if "layer" in want:
        try:
            linked = g.param("layer").getLinkedLayer()
        except Exception:
            linked = None
        if linked is None or unique(linked) != want["layer"]:
            bad.append("layer")
    return not bad, ", ".join("%s %s" % (k, got.get(k, "?")) for k in bad) or "as configured"


def connect_layer_steps(inst, layer):
    """A Layer Image of `layer`'s source, configured, then connected in one write."""
    want = {"layerSource": "LinkedLayer", "which": "Source", "layer": unique(layer)}

    def make(ctx):
        g = _layer_image()
        ctx.setdefault("held", []).append(g)
        g.param("layerSource").setValue("LinkedLayer", INV, 0, True)
        g.param("layer").setGeneratorEffect(layer, 0, True)
        g.param("which").setValue("Source", INV, 0, True)
        return g

    def verify(ctx, g):
        if class_id(g) != LAYER_IMAGE:
            return False, name_of(g)
        return _verify_values(g, want)
    return [_connect_step(inst, "Connect \u201c%s\u201d" % name_of(layer), make, verify)]


def mesh_layer_for_3d(inst, comp):
    """A 3D layer to read the 3D render through when the layer under this one does not give it: the nearest mesh layer under
    this one, else any mesh layer, else any other 3D layer. None when the composition has none."""
    layers = layers_of(comp)          # bottom first, as Composition.getLayers lists them
    own = unique(inst.layer)
    idx = next((i for i, l in enumerate(layers) if unique(l) == own), -1)
    below = list(reversed(layers[:idx])) if idx >= 0 else layers      # nearest first
    others = [l for l in layers if unique(l) != own]
    for pool, test in ((below, lambda l: type(l).__name__ == "MeshLayer"), (others, lambda l: type(l).__name__ == "MeshLayer"), (others, is_3d_layer)):
        hit = next((l for l in pool if test(l)), None)
        if hit is not None:
            return hit
    return None


def connect_3d_steps(inst, comp, follow):
    """The 3D render's depth from the camera: (the wiring steps, the settings steps).
    The wiring connects a Layer Image of the layers under this one (PreviousLayer) with the Depth pass of a new render, in one
    write. Autograph offers Render3D only once the Layer Image is connected and knows what it reads (seen in 2027.1): `which`
    is set after the connect, and when the layers under this one give no 3D render the Layer Image is pointed at a mesh layer.
    A failure there puts the previous wiring back (the job's rollback).
    The settings (Depth unit, Distance, and with follow Camera follow with Follow field of view) are a job the caller queues
    once the wiring is done, so a wiring that fails changes no setting."""
    if not any(is_3d_layer(l) for l in layers_of(comp) if unique(l) != unique(inst.layer)):
        raise RuntimeError("the composition has no 3D layer, so there is no 3D render to take the depth from")

    def make(ctx):
        g = _layer_image()
        ctx.setdefault("held", []).append(g)
        g.param("layerSource").setValue("PreviousLayer", INV, 0, True)
        g.param("useExisting3DRender").setValue(False, INV, 0, True)
        g.param("aov").setValue("Depth", INV, 0, True)
        return g

    def verify(ctx, g):
        if class_id(g) != LAYER_IMAGE:
            return False, name_of(g)
        return _verify_values(g, {"layerSource": "PreviousLayer", "aov": "Depth"})
    steps = [_connect_step(inst, "Connect the 3D render", make, verify), writer.Wait(1)]

    def offered(ctx):
        return "Render3D" in _entries_of(_connected(inst), "which", ctx.setdefault("held", []))

    def which(ctx):
        # First the render of the layers under this one, when Autograph offers it; if it is offered but does not hold (seen in
        # 2027.1 with a 2D layer directly under this one: put back to PostBlend), then a mesh layer, linked.
        if not ctx.get("toLink") and offered(ctx):
            ctx["link"] = None
            _connected(inst).param("which").setValue("Render3D", INV, 0, True)
            return
        ctx["link"] = mesh_layer_for_3d(inst, comp)
        if ctx["link"] is None:
            raise RuntimeError("Autograph offers no 3D render here and the composition has no mesh layer to take it from")
        _connected(inst).param("layerSource").setValue("LinkedLayer", INV, 0, True)

    def which_ok(ctx):
        g = _connected(inst)
        if ctx.get("link") is None:
            got = _read_choice(g, "which")
            if got != "Render3D":
                ctx["toLink"] = True          # the next write takes the linked mesh layer instead
            return got == "Render3D", repr(got)
        got = _read_choice(g, "layerSource")
        return got == "LinkedLayer", repr(got)
    steps.append(writer.Step("Render3D", which, which_ok, attempts=4))

    def link(ctx):
        if ctx.get("link") is not None:
            _connected(inst).param("layer").setGeneratorEffect(ctx["link"], 0, True)

    def linked(ctx):
        if ctx.get("link") is None:
            return True, "not needed"
        try:
            got = _connected(inst).param("layer").getLinkedLayer()
        except Exception:
            got = None
        return got is not None and unique(got) == unique(ctx["link"]), name_of(got) if got is not None else "no layer"
    steps.append(writer.Step("Link a 3D layer", link, linked))

    def which2(ctx):
        if ctx.get("link") is None:
            return
        if not offered(ctx):
            raise RuntimeError("Autograph offers no 3D render for %s" % name_of(ctx["link"]))
        _connected(inst).param("which").setValue("Render3D", INV, 0, True)

    def which2_ok(ctx):
        got = _read_choice(_connected(inst), "which")
        return got == "Render3D", repr(got)
    steps.append(writer.Step("Render3D of the 3D layer", which2, which2_ok))
    settings = [inst.set_step(name_label(name), name, value) for name, value in rig.DEPTH_3D_SETTINGS]
    if follow:
        settings += [inst.set_step(name_label(name), name, value) for name, value in rig.CAMERA_FOLLOW_SETTINGS]
    return steps, settings


def disconnect_step(inst):
    def apply(ctx):
        _remember_previous(inst, ctx)
        inst.param(DEPTH).setGeneratorEffect(None, 0, True)
        ctx["connected"] = True

    def check(ctx):
        g = _connected(inst)
        return g is None, name_of(g) if g is not None else "nothing"
    return writer.Step("Disconnect", apply, check)


# ---------------------------------------------------------------------- the layer the panel hid
def layer_visible(layer):
    try:
        v = list(layer.param("visible").getValues(INV))
        return bool(v[0]) if v else None
    except Exception:
        return None


def layer_visibility_keyed(layer):
    try:
        return bool(layer.param("visible").hasKeyFrames(0))
    except Exception:
        return False


def hide_steps(inst, layer):
    """Hide the layer the Depth input now reads, and note it on the effect, only if it is shown and its visibility is not keyed
    (a layer the user hid, or animates, is left as it is and not noted, so a disconnect never shows it)."""
    def apply(ctx):
        ctx["hid"] = False
        if layer_visible(layer) is True and not layer_visibility_keyed(layer):
            layer.param("visible").setValue(False, INV, 0, True)
            ctx["hid"] = True

    def check(ctx):
        if not ctx.get("hid"):
            return True, "left as it was"
        v = layer_visible(layer)
        return v is False, repr(v)

    def note(ctx):
        if ctx.get("hid"):
            inst.write(HIDDEN_NOTE, note_text(inst, layer))

    def noted(ctx):
        if not ctx.get("hid"):
            return True, "nothing to note"
        got = inst.read(HIDDEN_NOTE, INV)
        return got == note_text(inst, layer), repr(got)
    return [writer.Step("Hide \u201c%s\u201d" % name_of(layer), apply, check), writer.Step("Note the hidden layer", note, noted)]


def note_text(inst, layer):
    """The note of a hidden layer: the effect's and the layer's unique names, so a copy of the effect (which copies the note)
    never shows a layer the original hid."""
    return "%s\t%s" % (inst.key, unique(layer))


def noted_layer(inst):
    """The layer the note names for this effect, or "" (no note, or a note copied from another effect)."""
    text = inst.read(HIDDEN_NOTE, INV) or ""
    effect, _, layer = str(text).partition("\t")
    return layer if effect == inst.key and layer else ""


def unhide_steps(inst, comp, keep=None):
    """Show again the layer the panel hid for this effect (the note names it), unless the new wiring reads that same layer
    (`keep`), then clear the note. A layer shown since is left alone; a missing layer only clears the note.
    They run before the new wiring's hide steps, so a second hidden layer never takes the first one's note."""
    def find(ctx):
        name = noted_layer(inst)
        ctx["noted"] = name
        return next((l for l in layers_of(comp) if unique(l) == name), None) if name else None

    def show(ctx):
        lay = find(ctx)
        ctx["shown"] = None
        if lay is not None and ctx["noted"] != keep and layer_visible(lay) is False and not layer_visibility_keyed(lay):
            lay.param("visible").setValue(True, INV, 0, True)
            ctx["shown"] = lay

    def shown_ok(ctx):
        lay = ctx.get("shown")
        if lay is None:
            return True, "nothing to show"
        v = layer_visible(lay)
        return v is True, repr(v)

    def clear(ctx):
        if ctx.get("noted") and ctx["noted"] != keep:
            inst.write(HIDDEN_NOTE, "")

    def cleared(ctx):
        if not ctx.get("noted") or ctx["noted"] == keep:
            return True, "nothing to clear"
        got = inst.read(HIDDEN_NOTE, INV)
        return not got, repr(got)
    return [writer.Step("Show the layer the panel hid", show, shown_ok), writer.Step("Clear the note", clear, cleared)]


_LABELS = {"depthUnit": "Depth unit", "depthKind": "Distance", "camera": "Camera", "cameraFollowFov": "Follow field of view",
           "cameraFollowFNumber": "Follow f-number", "lens": "Lens", "rigFile": "Rig file", "rigOverrides": "Rig overrides"}


def name_label(name):
    return _LABELS.get(name, name)


# ---------------------------------------------------------------------- the bundle
def resources_candidates():
    """Where the installed effect's Resources folder may be when no Lensed effect is in the project to ask."""
    out = []
    for d in (os.environ.get("OFX_PLUGIN_PATH") or "").split(os.pathsep):
        if d.strip():
            out.append(os.path.join(d.strip(), BUNDLE, "Contents", "Resources"))
    common = os.environ.get("CommonProgramFiles") or r"C:\Program Files\Common Files"
    out.append(os.path.join(common, "OFX", "Plugins", BUNDLE, "Contents", "Resources"))
    return out
