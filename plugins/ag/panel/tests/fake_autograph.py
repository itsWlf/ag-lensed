"""A fake of the parts of Autograph's Python API the Lensed panel uses, good enough to run lensed_ag_host.py and
lensed_ag_controller.py outside Autograph.

What it models, as Autograph 2027.1 showed it to the scripted runs and the Phase 2 findings:
- a project with footage items and one composition of layers, listed bottom first as Composition.getLayers does (the
  Timeline lists them top first), a Timeline with a selection and a current time;
- Lensed effects on a layer's source, with their parameters (choices take only their entries, as Autograph raises
  ValueError for another), keyframes (linear between keys, a write at a time sets a key there), the Depth input and its
  generator;
- the effect's handlers run late: Autograph tells the effect of a script's edit after the script's turn, so a handler's
  writes (a Lens pick sets the rig file, new overrides set a rig field) land at the end of the turn, not during the edit;
  a parameter set to the value it holds runs no handler (the effect's held-value rule);
- the overwrite: at the end of a turn in which a handler wrote parameters, or an effect was created, every other script edit
  of that turn is put back; the edits of the next CREATE_UNDO_TURNS turns after a creation are put back too (Autograph undid
  writes made right after an effect was created, Phase 2 r19 and r20);
- burst(): the Inspector showing the effect, which reports every parameter; the effect may write in reply, so the script
  edits of that turn are put back;
- Layer Image generators: their values are kept when they are connected, Render3D is offered once a 3D layer is linked (or
  the layers under the effect give a 3D render), and a replaced generator can be connected again;
- the user's Inspector edits, made between turns; a cancelled project close.

What it does not model, so no test here proves it:
- the effect's own rules for its overrides: a lens change dropping a Build's surface list (lensed_ag_params.cpp,
  dropOtherLensSurfaces) is checked against the real effect in plugins/ag/test.ps1 (-Phase4), not here; this fake keeps
  the overrides as they are on a lens change;
- the Qt side: the backend's timer and init.py's view tracking (checked in Autograph, ag_phase4.py stage panelcycle);
- getValues(INV) on a keyed parameter (here the first key; the panel reads keyed values at a time);
- copied effects or duplicated layers beyond a note copied from another effect.
Use: install() puts it in sys.modules as Autograph before lensed_ag_host is imported; World() builds a scene.
"""
import json
import os
import sys
import types

INV = -1.0e30
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
LENS_A = os.path.join(REPO, "lenses", "dgauss.50mm.json").replace("\\", "/")
LENS_B = os.path.join(REPO, "lenses", "biogon-1951.21mm.json").replace("\\", "/")
LIBRARY = [("Spherical  |  Double Gauss 50mm", LENS_A), ("Spherical  |  Biogon 21mm f/4.5", LENS_B)]
CUSTOM = "Custom rig file..."

W = {"world": None}       # the current world
CREATE_UNDO_TURNS = 2


def world():
    return W["world"]


class _Named:
    _n = 0

    def __init__(self, name):
        _Named._n += 1
        self._unique = "%s_%d" % (name.replace(" ", ""), _Named._n)
        self._display = name
        self.removed = False

    def getUniqueName(self):
        return "" if self.removed else self._unique

    def getDisplayName(self):
        return self._display

    def setDisplayName(self, n):
        self._display = n


class Entry:
    def __init__(self, entry_id):
        self.entryID = entry_id


class Menu:
    def __init__(self, ids):
        self._ids = list(ids)

    def getEntries(self):
        return [Entry(i) for i in self._ids]


class Param(_Named):
    def __init__(self, owner, name, value=None, choices=None, kind="value"):
        super().__init__(name)
        self._unique = name
        self.owner = owner
        self.value = value
        self.choices = choices
        self.kind = kind
        self.keys = {}
        self.gen = None
        self.linked = None
        self.mods = None

    # values
    def hasKeyFrames(self, dim=0):
        return bool(self.keys)

    def getValues(self, t=INV):
        v = self._at(t)
        return list(v) if isinstance(v, (list, tuple)) else [v]

    def getValue(self, t=INV):
        return self._at(t)

    def _at(self, t):
        if not self.keys:
            return self.value
        ts = sorted(self.keys)
        if t == INV or t <= ts[0]:
            return self.keys[ts[0]] if t != INV else self.keys[ts[0]]
        if t >= ts[-1]:
            return self.keys[ts[-1]]
        for a, b in zip(ts, ts[1:]):
            if a <= t <= b:
                va, vb = self.keys[a], self.keys[b]
                return va + (vb - va) * (t - a) / (b - a)

    def getMenu(self):
        if self.choices is None:
            raise RuntimeError("not a choice")
        return Menu(self.choices() if callable(self.choices) else self.choices)

    def setValue(self, v, t=INV, dim=0, undo=False):
        w = world()
        if self.choices is not None:
            ids = self.choices() if callable(self.choices) else self.choices
            if v not in ids:
                raise ValueError("setValue: %r is not a selectable Choice option" % (v,))
        w.write(self, v, t)

    def trigger(self):
        world().press(self)

    # generators and links
    def getGeneratorEffect(self, dim=-1):
        return self.gen

    def setGeneratorEffect(self, x, dim=-1, undo=False):
        w = world()
        if self.kind == "link":
            if w.fail_link:
                return
            self.linked = x
            return
        if self.kind != "image":
            raise ValueError("this Param cannot have a generator")
        w.connects += 1
        if isinstance(x, ProjectItem):
            x = Reader(x)
        self.gen = x
        if x is not None:
            x.connected_to = self

    def getLinkedLayer(self):
        return self.linked

    def getModifiersList(self, dim=0):
        return self.mods

    def getParentEffect(self):
        return self.owner

    def getParentParam(self):
        return None

    def getParams(self):
        return []

    def isInProject(self):
        return True


class Form(Param):
    def __init__(self, owner, params):
        super().__init__(owner, "_mainForm", kind="form")
        self._params = params

    def getParamList(self):
        return list(self._params)


class Effect(_Named):
    def __init__(self, class_id, name=None):
        super().__init__(name or class_id.split(".")[-1])
        self.class_id = class_id
        self._params = {}
        self.connected_to = None

    def _add(self, p):
        self._params[p.getUniqueName()] = p
        return p

    def getClassID(self):
        return self.class_id

    def param(self, name):
        return self._params.get(name)

    def getForms(self):
        return [Form(self, list(self._params.values()))]

    def getParams(self):
        return list(self._params.values())

    def isInProject(self):
        return self.connected_to is not None


class ModifierList:
    def __init__(self, layer):
        self.layer = layer
        self.mods = []

    def getModifiers(self):
        return [m for m in self.mods if not m.removed]

    def addModifier(self, fx, undo=False):
        w = world()
        if not isinstance(fx, Lensed):
            fx = Lensed() if fx.class_id == "org.lensed.autograph" else fx
        self.mods.insert(0, fx)
        w.created = True
        w.added += 1

    def removeModifier(self, fx, undo=False):
        fx.removed = True


class Layer2D(Effect):
    def __init__(self, name):
        super().__init__("Autograph.Layer2D", name)
        src = self._add(Param(self, "source", kind="source"))
        src.mods = ModifierList(self)
        self._add(Param(self, "visible", True))


class MeshLayer(Layer2D):
    def __init__(self, name):
        super().__init__(name)
        self.mesh = object()


class TimelinePanel:
    pass


class CameraLayer(MeshLayer):
    pass


class LayerImage(Effect):
    def __init__(self):
        super().__init__("Autograph.GetLayerImageGenerator", "Layer Image")
        if world() is not None:
            world().layer_images.append(self)
        self._add(Param(self, "layerSource", "PreviousLayer", ["PreviousLayer", "NextLayer", "LinkedLayer", "ThisLayer"]))
        self._add(Param(self, "layer", kind="link"))
        self._add(Param(self, "which", "Source", self._which))
        self._add(Param(self, "aov", "Beauty", ["Beauty", "Depth", "CameraDepth"]))
        self._add(Param(self, "useExisting3DRender", True))

    def _which(self):
        base = ["Source", "SourceWithTransform", "SourceWithEffects", "PostBlend"]
        linked = self._params["layer"].linked
        source = self._params["layerSource"].value
        if source == "LinkedLayer" and isinstance(linked, MeshLayer):
            base.append("Render3D")
        elif source == "PreviousLayer" and self.connected_to is not None and world().previous_offers_3d:
            base.append("Render3D")
        return base


class ProjectItem(_Named):
    def __init__(self, name):
        super().__init__(name)

    def hasVideo(self):
        return True

    def getFilePath(self):
        return "C:/media/" + self._display


AVProjectItem = ProjectItem


class Reader(Effect):
    def __init__(self, item):
        super().__init__("Autograph.Reader", item.getDisplayName())
        parts = ["color", "depth"] if "multi" in item.getDisplayName() else []
        if parts:
            self._add(Param(self, "outputPart", "color", parts))


class Lensed(Effect):
    QUICK = {"rig_depthOfField_enabled": False, "rig_depthOfField_quality": ("medium", ["preview", "low", "medium", "high", "full", "custom"]),
             "blurResolution": ("Full", ["Full", "Half"]), "focusFrom": ("Rig", ["Rig", "Distance", "Depth", "Point", "Depth value", "Camera"]),
             "focusDistance": 3000.0, "focusDepth": 3000.0, "focusDepthValue": 3.0, "rig_iris_fNumber": 2.0,
             "camera": ("Off", ["Off", "Follow composition camera"]), "cameraFollowFNumber": True, "cameraFollowFov": True,
             "alpha": ("Source", ["Source", "Through the lens"]),
             "depthUnit": ("m", ["mm", "cm", "m", "in", "ft", "Autograph 3D units"]), "depthKind": ("Along the view axis", ["Along the view axis", "From the camera"]),
             "barrelPreset": ("off", ["off", "vintage, worn", "custom"]), "contaminationPreset": ("clean", ["clean", "dusty", "custom"])}

    def __init__(self):
        super().__init__("org.lensed.autograph", "Lensed")
        self._add(Param(self, "lens", LIBRARY[0][0], [l for l, _ in LIBRARY] + [CUSTOM]))
        self._add(Param(self, "rigFile", LENS_A))
        self._add(Param(self, "rigOverrides", ""))
        self._add(Param(self, "resourcesDir", ""))
        self._add(Param(self, "depthLayerHidden", ""))
        self._add(Param(self, "resetToLens", False, kind="button"))
        self._add(Param(self, "Depth", kind="image"))
        for name, v in self.QUICK.items():
            if isinstance(v, tuple):
                self._add(Param(self, name, v[0], v[1]))
            else:
                self._add(Param(self, name, v))

    # the effect's handlers, run on a change of the parameter (they write parameters, so Autograph puts back the turn's other script edits)
    def changed(self, p, w):
        if p.getUniqueName() == "lens" and p.value != CUSTOM:
            path = dict(LIBRARY)[p.value]
            if self._params["rigFile"].value != path:
                w.handler_write(self._params["rigFile"], path)
            return True
        if p.getUniqueName() == "rigFile":
            label = next((l for l, path in LIBRARY if path == p.value), CUSTOM)
            if self._params["lens"].value != label:
                w.handler_write(self._params["lens"], label)
            return True
        if p.getUniqueName() == "rigOverrides":
            try:
                ov = json.loads(p.value) if p.value else {}
            except ValueError:
                ov = {}
            f = (ov.get("iris") or {}).get("fNumber", 2.0)
            w.handler_write(self._params["rig_iris_fNumber"], f)
            return True
        return False

    def pressed(self, p, w):
        if p.getUniqueName() == "resetToLens":
            w.handler_write(self._params["rigOverrides"], "")
            return True
        return False


class Composition(_Named):
    def __init__(self):
        super().__init__("Composition")
        self.layers = []

    def getLayers(self):
        return [l for l in self.layers if not l.removed]


class Row:
    def __init__(self, model):
        self.model = model


class Timeline(TimelinePanel):
    def __init__(self, comp):
        self.activeComposition = comp
        self.selected = []
        self.currentTime = 0.0
        self.row_reads = 0

    def getSelectedRows(self):
        self.row_reads += 1
        return [Row(m) for m in self.selected]

    def select(self, *objs):
        self.selected = [(o, None) for o in objs]

    def timecodeToSeconds(self, tc):
        return float(tc)

    def mapTimelineToParamTime(self, param, secs):
        return float(secs)


class Project:
    def __init__(self, w):
        self.w = w
        self.closing = False
        self.loadingSerialization = False

    def isClosingProject(self):
        return self.closing

    def getLastFocusedTimelinePanel(self):
        return self.w.tl

    def getPanels(self):
        return [self.w.tl]

    def getAllProjectItems(self):
        return list(self.w.items)


class App:
    def __init__(self, w):
        self.w = w

    def getActiveProject(self):
        return self.w.project


class World:
    """A scene: footage, a composition with a Plate and a DepthPass layer, and the turn bookkeeping."""

    def __init__(self, layers=0):
        W["world"] = self
        self.comp = Composition()
        self.tl = Timeline(self.comp)
        self.project = Project(self)
        self.items = [ProjectItem("z.exr"), ProjectItem("multi.exr")]
        self.depth_layer = Layer2D("DepthPass")
        self.plate = Layer2D("Plate")
        # bottom first, as Composition.getLayers lists them: the depth pass under the plate, extra layers over it
        self.comp.layers = [self.depth_layer, self.plate] + [Layer2D("Extra %d" % i) for i in range(layers)]
        self.fail_link = False
        self.previous_offers_3d = False       # whether the layers under the Lensed layer give a 3D render (PreviousLayer)
        self.previous_3d_sticks = True        # False: Render3D is offered there but put back to PostBlend (seen in 2027.1)
        self.layer_images = []
        self.connects = 0
        self.added = 0
        self.turn = 0
        self._script = []
        self.writes_per_turn = []
        self.created = False
        self.handler_wrote = False
        self.undo_turns = 0
        self._late = []
        module.app = App(self)

    def add_lensed(self, layer=None):
        layer = layer or self.plate
        fx = Lensed()
        layer.param("source").mods.mods.insert(0, fx)
        return fx

    def add_3d(self, below_plate=False):
        sph = MeshLayer("Sphere")
        if below_plate:
            self.comp.layers.insert(self.comp.layers.index(self.plate), sph)
        else:
            self.comp.layers.append(sph)
        return sph

    # turns
    def begin(self):
        self.turn += 1
        self._script = []
        self._late = []
        self.created = False
        self.handler_wrote = False
        self._burst = False

    def write(self, p, v, t, user=False):
        old_value, old_keys = p.value, dict(p.keys)
        if t != INV:
            p.keys[t] = v
        else:
            p.value = v
        if not user:
            self._script.append((p, old_value, old_keys))
        changed = (p.value, p.keys) != (old_value, old_keys)
        if changed and isinstance(p.owner, Lensed):
            if user:
                # an Inspector edit outside a script's turn: the effect hears of it and writes at once
                p.owner.changed(p, self)
            else:
                self._late.append(p)

    def press(self, p):
        self._script.append((p, p.value, dict(p.keys)))
        self._late.append(p)

    def handler_write(self, p, v):
        p.value = v
        self.handler_wrote = True

    def burst(self):
        """The Inspector shows the effect: it reports every parameter, and the effect may write in reply."""
        self._burst = True

    def end(self):
        """The end of a turn: the effect hears of the script's edits and writes in reply; then Autograph puts back the turn's
        other script edits when a handler wrote, an effect was created, a burst came, or an effect was created just before."""
        self.writes_per_turn.append(len(self._script))
        trigger = None
        for p in self._late:
            before = self.handler_wrote
            self.handler_wrote = False
            hit = p.owner.pressed(p, self) if getattr(p, "kind", "") == "button" else p.owner.changed(p, self)
            if hit and self.handler_wrote and trigger is None:
                trigger = p
            self.handler_wrote = self.handler_wrote or before
        if self.created:
            self.undo_turns = CREATE_UNDO_TURNS
            trigger = None
        elif self.undo_turns > 0:
            self.undo_turns -= 1
            self.handler_wrote = True
            trigger = None
        if self.handler_wrote or self.created or self._burst:
            for p, old_value, old_keys in self._script:
                if p is not trigger:
                    p.value, p.keys = old_value, old_keys
        if not self.previous_3d_sticks:
            for g in self.layer_images:
                if g._params["layerSource"].value == "PreviousLayer" and g._params["which"].value == "Render3D":
                    g._params["which"].value = "PostBlend"

    def user_set(self, p, v, t=INV):
        """An edit in the Inspector, between turns."""
        self.write(p, v, t, user=True)

    def user_press(self, p):
        if isinstance(p.owner, Lensed):
            p.owner.pressed(p, self)


module = types.ModuleType("Autograph")


def install():
    """Puts the fake in sys.modules as Autograph (once)."""
    if sys.modules.get("Autograph") is module:
        return module
    module.KeyFrame = types.SimpleNamespace(InvalidTime=INV)
    for name, obj in (("Effect", _make_effect), ("AVProjectItem", AVProjectItem), ("TimelinePanel", TimelinePanel), ("MeshLayer", MeshLayer),
                      ("Layer2D", Layer2D), ("CameraLayer", CameraLayer), ("VERSION_STRING", "fake")):
        setattr(module, name, obj)
    module.app = None
    sys.modules["Autograph"] = module
    return module


def _make_effect(class_id):
    if class_id == "org.lensed.autograph":
        return Lensed()
    if class_id == "Autograph.GetLayerImageGenerator":
        return LayerImage()
    return Effect(class_id)
