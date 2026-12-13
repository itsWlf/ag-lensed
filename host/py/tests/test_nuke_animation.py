"""Checks of the Nuke node's animation without Nuke: which knobs take keys, and how an animated focus distance, f-number, or zoom reaches the plugin parameters a render reads at each frame.

The panel is built against a stand in nuke module (nuke_stub.py) by the node's own code (lensed_nuke_build._create), with the nodes inside the Group and the plugin binary left out.
"""

import shutil
import sys
from pathlib import Path

import pytest

import nuke_stub

REPO_ROOT = Path(__file__).resolve().parents[3]
LENS = "dgauss.50mm.json"


class Panel:
    def __init__(self, mods):
        self.lnuke = mods["lensed_nuke"]
        self.build = mods["lensed_nuke_build"]
        self.rig = mods["lensed_rig"]
        self.focus = mods["lensed_nuke_focus"]

    def group(self):
        group = nuke_stub.nodes.Group()
        group.setName("Lensed1")
        group.setInput(0, nuke_stub.Node("Read", "Read1", fmt=nuke_stub.Format()))
        self.lnuke._DEFERRED[0] += 1
        try:
            self.build._create(group, [])
        finally:
            self.lnuke._DEFERRED[0] -= 1
        return group

    def inner(self, group):
        return self.build._inner(group)

    def key(self, group, name, frames):
        """Keys a knob at each frame of {frame: value}, as the panel does, each followed by the Group's knobChanged at that frame."""
        knob = group[name]
        for frame, value in frames.items():
            nuke_stub.FRAME[0] = frame
            knob.setValueAt(value, frame)
            self.lnuke.knob_changed(group, knob)

    def change(self, group, name, value):
        knob = group[name]
        knob.setValue(value)
        self.lnuke.knob_changed(group, knob)


@pytest.fixture
def panel(tmp_path, monkeypatch):
    saved = {name: sys.modules.get(name) for name in ("nuke",) + nuke_stub.PANEL_MODULES}
    mods = nuke_stub.load()
    lenses = tmp_path / "lenses"
    lenses.mkdir()
    shutil.copy(REPO_ROOT / "lenses" / LENS, lenses / LENS)
    p = Panel(mods)
    p.focus._ENGINE[0] = False
    monkeypatch.setattr(p.lnuke, "lenses_dir", lambda: lenses.as_posix())
    p.lnuke.library(refresh=True)
    for module in (p.lnuke, p.build):
        for name in ("_make_plate_fallback", "_ensure_scene_input", "_ensure_depth_inputs"):
            monkeypatch.setattr(module, name, lambda group: None)
    monkeypatch.setattr(p.lnuke, "_ensure_focus_preview", lambda group: None)
    monkeypatch.setattr(p.lnuke, "_update_focus_preview", lambda group: None)
    monkeypatch.setattr(p.lnuke, "_wire_depth", lambda group: None)
    nuke_stub.MESSAGES.clear()
    nuke_stub.FRAME[0] = 1
    yield p
    nuke_stub.unload(saved)


def test_new_node_renders_the_rig_focus(panel):
    group = panel.group()
    inner = panel.inner(group)
    # Focus (mm) follows the Group's knob by expression, and Focus from stays on Rig while the knob holds one value.
    assert inner["focusDistance"].expression() == "parent.rig_sensor_focusDistanceMm"
    assert inner["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_RIG
    assert inner["frameFNumber"].getValue() == 0.0 and not inner["frameFNumber"].hasExpression()
    assert inner["frameZoom"].getValue() == -1.0 and not inner["frameZoom"].hasExpression()


def test_keyed_focus_renders_at_each_frame(panel):
    group = panel.group()
    inner = panel.inner(group)
    panel.key(group, "rig_sensor_focusDistanceMm", {1: 800.0, 10: 5000.0})
    # The plugin reads Focus (mm) at each frame through its expression, with Focus from on Distance.
    assert inner["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_DISTANCE
    assert inner["focusDistance"].expression() == "parent.rig_sensor_focusDistanceMm"
    knob = group["rig_sensor_focusDistanceMm"]
    assert knob.valueAt(1) == 800.0 and knob.valueAt(10) == 5000.0
    # The rig override holds the value of the frame edited last, with the sensor plane automatic.
    ov = panel.rig.overrides(group)
    assert ov["sensor"]["focusDistanceMm"] == 5000.0 and panel.rig.value(group, "sensor.z") == "auto"
    # Another rig field edited at frame 1 keeps the keys: the sync of the tabs does not key the focus.
    nuke_stub.FRAME[0] = 1
    panel.change(group, "rig_sensor_width", 30.0)
    assert knob.valueAt(1) == 800.0 and knob.valueAt(10) == 5000.0
    assert sorted(knob.animations()[0].keys()) == [1.0, 10.0]
    # The Lensed tab's link shows the same knob.
    assert group.knob("dof_focus") is knob


def test_focus_animation_removed_returns_to_the_rig(panel):
    group = panel.group()
    inner = panel.inner(group)
    panel.key(group, "rig_sensor_focusDistanceMm", {1: 800.0, 10: 5000.0})
    knob = group["rig_sensor_focusDistanceMm"]
    knob.clearAnimated()
    panel.lnuke.knob_changed(group, knob)
    assert inner["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_RIG


def test_focus_expression_renders_at_each_frame(panel):
    group = panel.group()
    inner = panel.inner(group)
    knob = group["rig_sensor_focusDistanceMm"]
    knob.setExpression("1000 + frame * 10")
    panel.lnuke.knob_changed(group, knob)
    assert inner["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_DISTANCE


def test_keyed_fnumber_drives_its_frame_parameter(panel):
    group = panel.group()
    inner = panel.inner(group)
    panel.key(group, "rig_iris_fNumber", {1: 2.0, 10: 8.0})
    assert inner["frameFNumber"].expression() == "parent.rig_iris_fNumber"
    knob = group["rig_iris_fNumber"]
    knob.clearAnimated()
    panel.lnuke.knob_changed(group, knob)
    assert not inner["frameFNumber"].hasExpression() and inner["frameFNumber"].getValue() == 0.0


def test_keyed_zoom_drives_its_frame_parameter(panel):
    group = panel.group()
    inner = panel.inner(group)
    panel.key(group, "rig_lens_zoom_position", {1: 0.0, 10: 1.0})
    assert inner["frameZoom"].expression() == "parent.rig_lens_zoom_position"
    knob = group["rig_lens_zoom_position"]
    knob.clearAnimated()
    panel.lnuke.knob_changed(group, knob)
    assert not inner["frameZoom"].hasExpression() and inner["frameZoom"].getValue() == -1.0


def test_static_knobs_take_no_keys(panel):
    group = panel.group()
    no_animation = nuke_stub.NO_ANIMATION
    for name in ("rig_sensor_width", "rig_ghosts_maxReflections", "lens_choice", "condition_build", "cont_front_dust_enabled", "focus_point", "output", "sources",
                 "sources_on", "layers_on", "track", "track_carry", "colorspace", "plate_fit", "memory_share", "rig_sensor_z_auto", "contamination_preset", "scene_light1_gain"):
        if group.knob(name) is not None:
            assert group[name].getFlag(no_animation), "%s takes keys" % name
    for name in ("rig_sensor_focusDistanceMm", "rig_iris_fNumber", "rig_lens_zoom_position", "exposure", "ghost_scale", "threshold", "source_gain", "manual_pos",
                 "manual_brightness", "manual_size", "ghosts_gain", "plate_gain", "ghosts_on", "hood_on", "look_on", "flare_tint", "flicker_on", "flicker_shutter"):
        assert not group[name].getFlag(no_animation), "%s takes no keys" % name
    # Every knob of the panel is in one list or the other.
    static = set(k.name() for k in panel.build._static_knobs(group))
    for knob in panel.build._panel_knobs(group):
        if knob.Class() in panel.lnuke.ANIMATABLE_CLASSES:
            assert (knob.name() in static) != (knob.name() in panel.lnuke.ANIMATED_KNOBS), knob.name()


def test_saved_keys_on_a_static_knob_are_cleared_on_load(panel):
    group = panel.group()
    width = group["rig_sensor_width"]
    rendered = width.value()
    # A script saved by an earlier version: keys on a rig field knob that rendered one value, and no flag.
    width.clearFlag(nuke_stub.NO_ANIMATION)
    width.setValueAt(20.0, 1)
    width.setValueAt(40.0, 10)
    focus = group["rig_sensor_focusDistanceMm"]
    focus.setValueAt(700.0, 1)
    focus.setValueAt(9000.0, 10)
    panel.lnuke._settle(group)
    assert width.getFlag(nuke_stub.NO_ANIMATION)
    assert not width.isAnimated()
    assert width.value() == rendered
    # The focus distance keeps its keys and renders them.
    assert sorted(focus.animations()[0].keys()) == [1.0, 10.0]
    assert panel.inner(group)["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_DISTANCE


def test_inner_node_of_an_earlier_version_gets_the_focus_expression(panel):
    group = panel.group()
    inner = panel.inner(group)
    inner["focusDistance"].clearAnimated()
    panel.lnuke._settle(group)
    assert inner["focusDistance"].expression() == "parent.rig_sensor_focusDistanceMm"
    assert inner["focusFrom"].getValue() == panel.lnuke.FOCUS_FROM_RIG


def test_setup_view_reads_the_focus_at_each_frame(panel):
    # The focal plane setup's blur radius takes the depth in focus from Focus distance (mm) at the frame plus the hidden offset.
    assert "parent.rig_sensor_focusDistanceMm + parent.focus_depth_mm" in panel.focus._R[0]
