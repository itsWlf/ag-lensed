"""A stand in for Nuke's nuke module, enough to build the Lensed Group's panel (plugins/nuke/lensed_nuke_build.py) and run its callbacks without Nuke.

Knobs hold values, labels, tooltips, flags, and the enabled and visible states; a node holds its knobs in order, its inputs, and the nodes inside it.
A plugin node (the inner OpenFX node and the other nodes a Group makes inside itself) makes any knob it is asked for, since the tests do not model their parameters.
load() puts the stand in under the name nuke, imports the panel's modules from plugins/nuke, and returns them.
"""

import importlib
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
NUKE_DIR = REPO_ROOT / "plugins" / "nuke"
PANEL_MODULES = ("lensed_nuke", "lensed_nuke_build", "lensed_nuke_lights", "lensed_nuke_tabs", "lensed_nuke_condition", "lensed_nuke_focus", "lensed_rig", "lensed_link", "lensed_condition")

STARTLINE = 0x1000
NO_ANIMATION = 0x100
LOG = 0x4
DO_NOT_WRITE = 0x200
TABBEGINGROUP = -1
TABENDGROUP = -2


class Format:
    def __init__(self, width=2048, height=1152, aspect=1.0):
        self._w, self._h, self._a = width, height, aspect

    def width(self):
        return self._w

    def height(self):
        return self._h

    def pixelAspect(self):
        return self._a


class Knob:
    """A knob: kind is the class name Nuke gives it."""

    def __init__(self, kind, name, label=None, value=None, values=None):
        self._kind = kind
        self._name = name
        self._label = name if label is None else label
        self._value = value
        self._values = list(values) if values is not None else None
        self._flags = 0
        self._tip = ""
        self._enabled = True
        self._visible = True
        self._expr = {}
        # Keys by frame, as setValueAt or a set on an animated knob makes them; the value between keys is linear.
        self._keys = {}
        self.link = None
        self.changes = 0

    def Class(self):
        return self._kind

    def name(self):
        return self._name

    def label(self):
        return self._label

    def setLabel(self, label):
        self._label = label

    def value(self):
        if self._keys:
            return self.valueAt(FRAME[0])
        if self._values is not None:
            return self._values[self._value] if 0 <= self._value < len(self._values) else ""
        return self._value

    def getValue(self):
        if self._values is not None:
            return self._value
        return self._value

    def setValue(self, v, *_):
        if self._values is not None:
            if isinstance(v, str):
                if v not in self._values:
                    raise ValueError("%s has no choice %r" % (self._name, v))
                v = self._values.index(v)
            v = int(v)
        elif self._kind == "Boolean_Knob":
            v = bool(v)
        elif self._kind in ("Double_Knob",):
            v = float(v)
        elif self._kind == "Int_Knob":
            v = int(v)
        elif isinstance(v, (list, tuple)):
            v = list(v)
        if v != self._value:
            self.changes += 1
        # As in Nuke, a set on a knob with keys sets a key at the current frame.
        if self._keys:
            self._keys[FRAME[0]] = v
            return True
        self._value = v
        return True

    def setValueAt(self, v, frame, *_):
        self.changes += 1
        self._keys[float(frame)] = float(v)
        return True

    def setAnimated(self, *_):
        if not self._keys:
            self._keys[float(FRAME[0])] = self._value
        return True

    def valueAt(self, frame, *_):
        if not self._keys:
            return self._value
        times = sorted(self._keys)
        if frame <= times[0]:
            return self._keys[times[0]]
        if frame >= times[-1]:
            return self._keys[times[-1]]
        for a, b in zip(times, times[1:]):
            if a <= frame <= b:
                t = (frame - a) / (b - a)
                return self._keys[a] + t * (self._keys[b] - self._keys[a])
        return self._value

    def isAnimated(self):
        return bool(self._keys) or bool(self._expr)

    def animations(self):
        return [_Curve(self._keys)] if self._keys else []

    def values(self):
        return list(self._values or [])

    def setValues(self, values):
        # As Nuke does, the new entries keep the index, not the label.
        self._values = list(values)
        self._value = min(self._value, max(len(self._values) - 1, 0))

    def toScript(self):
        v = self.value()
        if isinstance(v, bool):
            return "true" if v else "false"
        if isinstance(v, list):
            return "{%s}" % " ".join(repr(x) for x in v)
        return str(v)

    def fromScript(self, text):
        if self._kind == "Boolean_Knob":
            self.setValue(text.strip() == "true")
        elif self._values is not None:
            # Nuke reports a value its entries lack as an error of the script's load and leaves the knob as it was.
            if text not in self._values:
                ERRORS.append("Bad value for %s : %s" % (self._name, text))
                return False
            self.setValue(text)
        elif self._kind == "Double_Knob":
            self.setValue(float(text))
        elif self._kind == "Int_Knob":
            self.setValue(int(text))
        elif text.startswith("{"):
            self.setValue([float(x) for x in text.strip("{}").split()])
        else:
            self.setValue(text)

    def setFlag(self, flag):
        self._flags |= flag

    def clearFlag(self, flag):
        self._flags &= ~flag

    def getFlag(self, flag):
        return bool(self._flags & flag)

    def setTooltip(self, tip):
        self._tip = tip

    def tooltip(self):
        return self._tip

    def setEnabled(self, on):
        self._enabled = bool(on)

    def enabled(self):
        return self._enabled

    def setVisible(self, on):
        self._visible = bool(on)

    def visible(self):
        return self._visible

    def setRange(self, *_):
        pass

    def setExpression(self, text, channel=0):
        self._expr[channel] = text

    def hasExpression(self):
        return bool(self._expr)

    def clearAnimated(self):
        # As in Nuke, the knob keeps its value at the current frame.
        if self._keys:
            self._value = self.valueAt(FRAME[0])
        self._expr = {}
        self._keys = {}

    def expression(self, channel=0):
        return self._expr.get(channel)

    def setSingleValue(self, *_):
        pass

    def makeLink(self, node, knob):
        self.link = (node, knob)

    def execute(self):
        pass


class _Curve:
    """The animation curve of a knob: its keys."""

    def __init__(self, keys):
        self._keys = dict(keys)

    def keys(self):
        return sorted(self._keys)


def _knob(kind, default):
    def make(name, label=None, *rest):
        return Knob(kind, name, label, default() if callable(default) else default)
    return make


Boolean_Knob = _knob("Boolean_Knob", False)
Double_Knob = _knob("Double_Knob", 0.0)
Int_Knob = _knob("Int_Knob", 0)
String_Knob = _knob("String_Knob", "")
Link_Knob = _knob("Link_Knob", None)
XY_Knob = _knob("XY_Knob", lambda: [0.0, 0.0])
Color_Knob = _knob("Color_Knob", lambda: [0.0, 0.0, 0.0])


def Enumeration_Knob(name, label, values):
    return Knob("Enumeration_Knob", name, label, 0, values)


def Text_Knob(name, label=None, text=""):
    return Knob("Text_Knob", name, label, text)


def Tab_Knob(name, label=None, flag=0):
    return Knob("Tab_Knob", name, label, flag)


def PyScript_Knob(name, label=None, command=""):
    return Knob("PyScript_Knob", name, label, command)


def Array_Knob(name, label=None, count=1):
    return Knob("Array_Knob", name, label, [0.0] * count)


_CONTEXT = []


class Node:
    """A node; a plugin node (strict False) makes any knob it is asked for."""

    def __init__(self, kind, name=None, strict=False, fmt=None, metadata=None):
        self._kind = kind
        self._name = name or kind
        self._knobs = {}
        self._inputs = {}
        self._children = []
        self._strict = strict
        self._format = fmt
        self._metadata = dict(metadata or {})
        self._pos = (0, 0)

    def Class(self):
        return self._kind

    def name(self):
        return self._name

    def fullName(self):
        return self._name

    def setName(self, name, uncollide=False):
        self._name = name

    def addKnob(self, knob):
        if knob.name() in self._knobs:
            raise ValueError("knob %s already on %s" % (knob.name(), self._name))
        self._knobs[knob.name()] = knob

    def removeKnob(self, knob):
        self._knobs.pop(knob.name(), None)

    def allKnobs(self):
        return list(self._knobs.values())

    def knobs(self):
        return dict(self._knobs)

    def knob(self, name):
        knob = self._knobs.get(name)
        if knob is None:
            if self._strict:
                return None
            knob = self._knobs[name] = Knob("Knob", name, value=0)
        if knob.Class() == "Link_Knob" and knob.link is not None:
            node_name, target = knob.link
            node = self if node_name == "this" else self.node(node_name)
            found = node.knob(target) if node is not None else None
            return found if found is not None else knob
        return knob

    def __getitem__(self, name):
        knob = self.knob(name)
        if knob is None:
            raise NameError("knob %s not on %s" % (name, self._name))
        return knob

    def input(self, i):
        return self._inputs.get(i)

    def setInput(self, i, node):
        if node is None:
            self._inputs.pop(i, None)
        else:
            self._inputs[i] = node
        return True

    def inputs(self):
        return len(self._inputs)

    def node(self, name):
        return next((n for n in self._children if n.name() == name), None)

    def nodes(self):
        return list(self._children)

    def __enter__(self):
        _CONTEXT.append(self)
        return self

    def __exit__(self, *_):
        _CONTEXT.pop()

    def xpos(self):
        return self._pos[0]

    def ypos(self):
        return self._pos[1]

    def setXYpos(self, x, y):
        self._pos = (x, y)

    def setSelected(self, *_):
        pass

    def showControlPanel(self):
        pass

    def format(self):
        return self._format or ROOT.format()

    def metadata(self):
        return dict(self._metadata)

    def channels(self):
        return []

    def sample(self, *_, **__):
        return 0.0


class Root(Node):
    def __init__(self):
        Node.__init__(self, "Root", "Root", strict=False, fmt=Format())
        self["fps"].setValue(24)
        self["workingSpaceLUT"].setValue("ACEScg")


ROOT = Root()


def root():
    return ROOT


def _current():
    return _CONTEXT[-1] if _CONTEXT else None


# The string parameters of the Lensed OpenFX plugin the panel reads; its other parameters start at 0.
PLUGIN_STRINGS = ("rigFile", "rigOverrides", "sceneLights", "trackFile", "rigPatch")


def _make(kind, **kwargs):
    node = Node(kind, kwargs.pop("name", None))
    if kind.startswith("OFX"):
        for name in PLUGIN_STRINGS:
            node.addKnob(Knob("String_Knob", name, value=""))
    parent = _current()
    if parent is not None:
        if kind == "Input":
            node["number"].setValue(sum(1 for n in parent.nodes() if n.Class() == "Input"))
        parent._children.append(node)
    for key, value in kwargs.items():
        node[key].setValue(value)
    return node


class _Nodes:
    def __getattr__(self, kind):
        if kind == "Group":
            def group(**kwargs):
                node = Node("Group", kwargs.pop("name", None), strict=True)
                for name in ("label", "tile_color", "onCreate", "knobChanged"):
                    node.addKnob(Knob("String_Knob", name, value=""))
                return node
            return group
        return lambda **kwargs: _make(kind, **kwargs)


nodes = _Nodes()


def createNode(kind, inpanel=True):
    return _make(kind)


def toNode(name):
    parent = _current()
    return parent.node(name) if parent is not None else None


def allNodes(kind=None, group=None):
    parent = group or _current()
    found = parent.nodes() if parent is not None else []
    return [n for n in found if kind is None or n.Class() == kind]


def selectedNodes():
    return []


def delete(node):
    parent = _current()
    if parent is not None and node in parent._children:
        parent._children.remove(node)


MESSAGES = []
# The errors Nuke would report while a script loads, such as a bad value for an enumeration knob.
ERRORS = []


def message(text):
    MESSAGES.append(text)


def tprint(*args):
    pass


def frame():
    return FRAME[0]


FRAME = [1]


def pluginPath():
    return []


class Undo:
    def begin(self, *_):
        pass

    def end(self):
        pass


GUI = False


def load():
    """Puts this module in sys.modules as nuke and imports the panel's modules from plugins/nuke afresh; returns {module name: module}."""
    sys.modules["nuke"] = sys.modules[__name__]
    for name in PANEL_MODULES:
        sys.modules.pop(name, None)
    if str(NUKE_DIR) not in sys.path:
        sys.path.insert(0, str(NUKE_DIR))
    return {name: importlib.import_module(name) for name in PANEL_MODULES}


def unload(saved):
    """Takes the stand in and the panel's modules out of sys.modules again, putting back what `saved` held."""
    for name in ("nuke",) + PANEL_MODULES:
        sys.modules.pop(name, None)
        if saved.get(name) is not None:
            sys.modules[name] = saved[name]
    if str(NUKE_DIR) in sys.path:
        sys.path.remove(str(NUKE_DIR))

