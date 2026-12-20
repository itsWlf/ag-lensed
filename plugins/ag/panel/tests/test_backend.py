"""The panel's controller and its Autograph code (lensed_ag_controller.py, lensed_ag_host.py) against a fake Autograph
(fake_autograph.py): the Depth wiring and what it hides, a failed wiring, selection changes and a deleted effect mid-job,
an Inspector edit while the panel confirms its own, keyed writes while the playhead moves, the poller's start and stop,
a Build preset that follows a lens change, the add button pressed twice, and the work per tick.

Run: uv run --no-project --with pytest python -I -m pytest plugins/ag/panel/tests
"""
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.environ.get("LENSED_PANEL_DIR") or os.path.dirname(HERE))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "plugins", "nuke"))

import fake_autograph as F  # noqa: E402

F.install()
import lensed_condition  # noqa: E402

sys.modules["lensed_ag_condition"] = lensed_condition
import lensed_ag_controller as C  # noqa: E402
import lensed_ag_host as H  # noqa: E402

_DIR = {}


def plugin_dir():
    if not _DIR:
        d = tempfile.mkdtemp(prefix="lensed_panel_")
        os.makedirs(os.path.join(d, "data"))
        shutil.copyfile(os.path.join(REPO, "core", "sensorpresets.json"), os.path.join(d, "data", "sensorpresets.json"))
        _DIR["d"] = d
    return _DIR["d"]


def setup(layers=0, effect=True):
    w = F.World(layers)
    fx = w.add_lensed() if effect else None
    c = C.Controller(F.module, plugin_dir(), threaded_files=False)
    c.set_view_shown("view", True)
    w.tl.select(w.plate)
    return w, c, fx


def turns(w, c, n=1):
    for _ in range(n):
        w.begin()
        c.tick()
        w.end()


def idle(w, c, limit=200):
    for _ in range(limit):
        turns(w, c)
        if not c.writer.busy:
            turns(w, c, C.READ_EVERY_IDLE + 2)
            return
    raise AssertionError("the writer is still busy: %s" % c.writer.status)


def p(fx, name):
    return fx.param(name)


# ---------------------------------------------------------------------- wiring
def test_footage_route_and_auto_part():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_footage(w.items[1].getUniqueName())
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == "" and g.getDisplayName() == "multi.exr"
    assert g.param("outputPart").value == "depth"
    assert c.state["depth"]["kind"] == "footage" and c.state["depth"]["part"] == "depth"
    assert max(w.writes_per_turn) <= 1


def test_layer_route_hides_and_disconnect_shows_again():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == ""
    assert g.class_id == H.LAYER_IMAGE and g.param("layer").linked is w.depth_layer and g.param("which").value == "Source"
    assert w.depth_layer.param("visible").value is False
    assert p(fx, "depthLayerHidden").value == fx.getUniqueName() + "\t" + w.depth_layer.getUniqueName()
    assert w.connects == 1          # configured first, then connected in one write
    c.disconnect_depth()
    idle(w, c)
    assert p(fx, "Depth").gen is None
    assert w.depth_layer.param("visible").value is True and p(fx, "depthLayerHidden").value == ""


def test_reconnect_elsewhere_shows_the_hidden_layer_but_not_one_the_user_hid():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    c.connect_footage(w.items[0].getUniqueName())
    idle(w, c)
    assert w.depth_layer.param("visible").value is True
    # a layer the user hid is never noted, so a disconnect leaves it hidden
    w.user_set(w.depth_layer.param("visible"), False)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    assert p(fx, "depthLayerHidden").value == ""
    c.disconnect_depth()
    idle(w, c)
    assert w.depth_layer.param("visible").value is False


def test_a_second_hidden_layer_does_not_strand_the_first():
    w, c, fx = setup()
    other = F.Layer2D("OtherDepth")
    w.comp.layers.insert(0, other)
    turns(w, c, 2)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    c.connect_layer(other.getUniqueName(), True)
    idle(w, c)
    assert w.depth_layer.param("visible").value is True and other.param("visible").value is False
    c.disconnect_depth()
    idle(w, c)
    assert w.depth_layer.param("visible").value is True and other.param("visible").value is True and p(fx, "depthLayerHidden").value == ""


def test_a_note_copied_from_another_effect_shows_nothing():
    """A copy of the effect carries the original's note; the copy never shows the layer the original hid."""
    w, c, fx = setup()
    w.depth_layer.param("visible").value = False
    p(fx, "depthLayerHidden").value = "Lensed_original\t" + w.depth_layer.getUniqueName()
    turns(w, c, 2)
    c.connect_footage(w.items[0].getUniqueName())
    idle(w, c)
    assert w.depth_layer.param("visible").value is False and p(fx, "depthLayerHidden").value.startswith("Lensed_original")


def test_reconnecting_the_same_layer_keeps_it_hidden():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    assert w.depth_layer.param("visible").value is False and p(fx, "depthLayerHidden").value == fx.getUniqueName() + "\t" + w.depth_layer.getUniqueName()


def test_failed_wiring_puts_the_previous_one_back():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_footage(w.items[0].getUniqueName())
    idle(w, c)
    before = p(fx, "Depth").gen
    w.fail_link = True          # the Layer Image's link does not take
    c.connect_layer(w.depth_layer.getUniqueName(), True)
    idle(w, c)
    assert "did not stick" in c.writer.error
    assert p(fx, "Depth").gen is before
    assert w.depth_layer.param("visible").value is True       # nothing hidden by a failed wiring


def test_3d_route_and_its_settings():
    w, c, fx = setup()
    w.add_3d()
    turns(w, c, 2)
    c.connect_3d(True)
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == ""
    assert g.param("which").value == "Render3D" and g.param("aov").value == "Depth" and g.param("useExisting3DRender").value is False
    assert p(fx, "depthUnit").value == "Autograph 3D units" and p(fx, "depthKind").value == "From the camera"
    assert p(fx, "camera").value == "Follow composition camera" and p(fx, "cameraFollowFov").value is True


def test_3d_route_through_the_layers_under_it():
    w, c, fx = setup()
    w.add_3d()
    w.previous_offers_3d = True
    turns(w, c, 2)
    c.connect_3d(False)
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == "" and g.param("layerSource").value == "PreviousLayer" and g.param("which").value == "Render3D"
    assert p(fx, "depthUnit").value == "Autograph 3D units" and p(fx, "camera").value == "Off"


def test_failed_3d_wiring_changes_no_setting():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_footage(w.items[0].getUniqueName())
    idle(w, c)
    before = p(fx, "Depth").gen
    w.add_3d()
    w.fail_link = True
    c.connect_3d(True)
    idle(w, c)
    assert c.writer.error and p(fx, "Depth").gen is before
    assert p(fx, "depthUnit").value == "m" and p(fx, "camera").value == "Off" and p(fx, "depthKind").value == "Along the view axis"


def test_3d_route_without_a_3d_layer_is_refused_and_changes_nothing():
    w, c, fx = setup()
    turns(w, c, 2)
    c.connect_3d(True)
    idle(w, c)
    assert "no 3D layer" in c.writer.error and p(fx, "Depth").gen is None and w.connects == 0


# ---------------------------------------------------------------------- jobs, selection, deletion, concurrent edits
def test_selection_change_mid_job_writes_to_the_first_effect():
    w, c, fx = setup()
    other_layer = w.depth_layer
    fx2 = w.add_lensed(other_layer)
    turns(w, c, 2)
    c.set_quick("fNumber", 8.0)
    turns(w, c, 1)
    w.tl.select(other_layer)
    idle(w, c)
    assert p(fx, "rig_iris_fNumber").value == 8.0 and p(fx2, "rig_iris_fNumber").value == 2.0
    assert c.state["target"] == "one" and c.state["values"]["fNumber"] == 2.0


def test_deleted_effect_mid_job_ends_the_job():
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("focusFrom", "Distance")
    c.set_quick("focusDistance", 1234)
    turns(w, c, 1)
    fx.removed = True
    idle(w, c)
    assert "no longer in the project" in c.writer.error
    assert c.state["target"] == "noEffect"


def test_inspector_edit_while_confirming_wins():
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("focusDistance", 5000)
    turns(w, c, 1)                      # written
    w.user_set(p(fx, "focusDistance"), 6000.0)
    idle(w, c)
    assert p(fx, "focusDistance").value == 6000.0
    assert c.writer.error == "" and "changed elsewhere" in c.writer.notice
    assert c.state["values"]["focusDistance"] == 6000.0


def test_put_back_is_written_again():
    """Autograph's put back (the value from before) is still written again: the job does not mistake it for the user."""
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("focusDistance", 5000)
    turns(w, c, 1)
    w.user_set(p(fx, "focusDistance"), 3000.0)   # the old value, as a put back reads
    idle(w, c)
    assert p(fx, "focusDistance").value == 5000.0 and c.writer.error == ""


def test_keyed_edit_stays_at_its_time_while_the_playhead_moves():
    w, c, fx = setup()
    fd = p(fx, "focusDistance")
    fd.keys = {0.0: 2000.0, 2.0: 6000.0}
    w.tl.currentTime = 1.0
    turns(w, c, 2)
    c.set_quick("focusDistance", 2222)
    for t in (1.2, 1.4, 1.6, 1.8, 0.4, 0.2):       # playing
        w.tl.currentTime = t
        turns(w, c, 1)
    idle(w, c)
    assert fd.keys == {0.0: 2000.0, 1.0: 2222.0, 2.0: 6000.0}
    assert c.writer.error == ""


def test_add_twice_adds_one():
    w, c, _ = setup(effect=False)
    turns(w, c, 2)
    assert c.state["target"] == "noEffect" and c.state["canAdd"]
    c.add_effect()
    c.add_effect()
    turns(w, c, 1)
    c.add_effect()
    idle(w, c)
    assert w.added == 1 and len(H.lensed_on(w.plate)) == 1


# ---------------------------------------------------------------------- the poller
def test_poller_follows_views_and_project():
    w, c, _ = setup()
    calls = []
    c.on_active = calls.append
    assert c.active
    c.set_view_shown("view", False)
    assert not c.active and calls == [False]
    c.set_view_shown("view", True)
    c.set_view_shown("view2", True)
    assert c.active and calls == [False, True]
    c.set_view_shown("view", None)
    assert c.active
    c.set_view_shown("view2", None)
    assert not c.active
    c.set_view_shown("view3", True)
    c.project_closing()
    assert not c.active and c._layer is None and c._inst is None and c._effects == []
    c.project_opened()
    assert c.active
    c.shutdown()
    assert not c.active and calls[-1] is False


def test_closed_project_drops_its_objects():
    w, c, fx = setup()
    turns(w, c, 3)
    assert c._inst is not None
    c.set_quick("fNumber", 9.0)
    c.project_closing()
    assert c._inst is None and c._layer is None and c._insts == {} and c._choice == {} and not c.writer.busy
    assert c.selection.layer is None


# ---------------------------------------------------------------------- a Build preset follows the lens
def surfaces_of(fx):
    ov = json.loads(p(fx, "rigOverrides").value or "{}")
    return (ov.get("lens") or {}).get("surfaces")


def lens_doc(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def test_a_lens_changed_in_the_inspector_is_left_to_the_effect():
    """A lens changed outside the panel: the panel writes nothing (the effect drops the Build's surface list, which this fake
    does not model; plugins/ag/test.ps1 -Phase4 checks that on the real effect)."""
    w, c, fx = setup()
    turns(w, c, 3)
    c.set_preset("build", "standard")
    idle(w, c)
    writes = c.writer.writes
    w.user_set(p(fx, "lens"), F.LIBRARY[1][0])        # the Inspector's Lens menu
    assert p(fx, "rigFile").value == F.LENS_B
    idle(w, c)
    assert c.writer.writes == writes and not c._follow


def test_a_hidden_panel_does_not_act_later_on_what_it_saw():
    """Build, hide the panel, change the lens and Reset to lens in the Inspector, show the panel: nothing is written back."""
    w, c, fx = setup()
    turns(w, c, 3)
    c.set_preset("build", "standard")
    idle(w, c)
    writes = c.writer.writes
    c.set_view_shown("view", False)
    w.user_set(p(fx, "lens"), F.LIBRARY[1][0])
    w.user_press(p(fx, "resetToLens"))
    turns(w, c, 5)
    c.set_view_shown("view", True)
    idle(w, c)
    assert c.writer.writes == writes and p(fx, "rigOverrides").value == ""


def test_build_follows_a_lens_picked_in_the_panel():
    w, c, fx = setup()
    turns(w, c, 3)
    c._index = [{"rel": "b", "label": F.LIBRARY[1][0], "path": F.LENS_B, "name": "Biogon", "focalText": "21 mm", "fText": "f/4.5"}]
    c.set_preset("build", "economy")
    idle(w, c)
    c.pick_lens("b")
    idle(w, c)
    b = surfaces_of(fx)
    assert p(fx, "rigFile").value == F.LENS_B
    assert b and [s.get("radius") for s in b] == [s.get("radius") for s in lens_doc(F.LENS_B)["lens"]["surfaces"]]


def test_no_build_nothing_follows():
    w, c, fx = setup()
    turns(w, c, 3)
    w.user_set(p(fx, "lens"), F.LIBRARY[1][0])
    idle(w, c)
    assert surfaces_of(fx) is None and c.writer.writes == 0


# ---------------------------------------------------------------------- work per tick
def test_selection_is_searched_only_when_it_changes():
    w, c, fx = setup(layers=300)
    w.tl.select(fx)                     # the effect row: its layer is searched for
    turns(w, c, 40)
    assert c.selection.scans == 1
    w.tl.select(w.depth_layer)
    turns(w, c, 5)
    assert c.selection.scans == 2


def test_reads_back_off_when_nothing_changes():
    w, c, fx = setup()
    turns(w, c, 120)
    busy_reads = c.stats["reads"]
    assert busy_reads < 120 / C.READ_EVERY
    before = c.stats["reads"]
    turns(w, c, 40)
    assert c.stats["reads"] - before <= 40 // C.READ_EVERY_IDLE + 1
    w.user_set(p(fx, "rig_iris_fNumber"), 4.0)
    turns(w, c, C.READ_EVERY_IDLE + 1)
    assert c.state["values"]["fNumber"] == 4.0


# ---------------------------------------------------------------------- the second look
def test_closing_a_project_is_no_error_and_leaves_nothing_after_reopening():
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("fNumber", 8.0)
    idle(w, c)
    assert c.state["notice"].startswith("Applied")
    c.set_quick("fNumber", 9.0)
    c.project_closing()
    assert c.writer.error == "" and c.state.get("target") == "noProject"
    c.project_opened()
    turns(w, c, 3)
    assert c.state.get("error") == "" and c.state.get("notice") == "" and c.state["target"] == "one"


def test_a_cancelled_close_starts_the_panel_again():
    w, c, fx = setup()
    waits = []
    c.on_waiting = waits.append
    c.project_closing()
    assert not c.active and waits == [True]
    w.project.closing = True
    c.recheck_project()
    assert not c.active
    w.project.closing = False            # the close was cancelled: no event comes
    c.recheck_project()
    assert c.active and waits == [True, False]


def test_a_job_finishes_with_the_panel_hidden():
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("focusDistance", 4321)
    c.set_view_shown("view", False)
    assert c.active                       # still applying
    idle(w, c)
    assert p(fx, "focusDistance").value == 4321.0 and not c.active


def test_a_burst_during_a_job_does_not_lose_the_edit():
    w, c, fx = setup()
    turns(w, c, 2)
    c.set_quick("fNumber", 7.0)
    w.begin()
    w.burst()
    c.tick()                              # the write lands in the burst's turn and is put back
    w.end()
    idle(w, c)
    assert p(fx, "rig_iris_fNumber").value == 7.0 and c.writer.error == ""


def test_an_edit_right_after_adding_lands():
    """Autograph undoes edits made in the turns right after an effect is created; the add job waits them out."""
    w, c, _ = setup(effect=False)
    turns(w, c, 2)
    c.add_effect()
    idle(w, c)
    fx = H.lensed_on(w.plate)[0]
    c.set_quick("fNumber", 3.5)
    idle(w, c)
    assert p(fx, "rig_iris_fNumber").value == 3.5 and c.writer.error == ""


def test_the_3d_layer_under_the_effect_is_linked_first():
    w, c, fx = setup()
    above = w.add_3d()
    below = w.add_3d(below_plate=True)
    turns(w, c, 2)
    c.connect_3d(False)
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == "" and g.param("layer").linked is below and g.param("which").value == "Render3D"


def test_a_custom_rig_file_edited_is_read_again():
    clock = [0.0]
    files = C.RigFiles(threaded=False, refresh=3.0, clock=lambda: clock[0])
    d = tempfile.mkdtemp()
    path = os.path.join(d, "rig.json")
    with open(path, "w") as f:
        json.dump({"lens": {"surfaces": [1]}}, f)
    assert files.get(path)["lens"]["surfaces"] == [1]
    with open(path, "w") as f:
        json.dump({"lens": {"surfaces": [1, 2, 3]}}, f)
    os.utime(path, (1, 1))
    assert files.get(path)["lens"]["surfaces"] == [1]       # not looked at again yet
    clock[0] = 5.0
    assert files.get(path)["lens"]["surfaces"] == [1, 2, 3]
    os.remove(path)
    clock[0] = 10.0
    assert files.get(path) is False
    with open(path, "w") as f:
        json.dump({"lens": {}}, f)
    clock[0] = 15.0
    assert files.get(path) == {"lens": {}}                    # a file that could not be read is tried again


def test_3d_render_offered_but_put_back_falls_back_to_a_mesh_layer():
    w, c, fx = setup()
    below = w.add_3d(below_plate=True)
    w.previous_offers_3d = True
    w.previous_3d_sticks = False
    turns(w, c, 2)
    c.connect_3d(False)
    idle(w, c)
    g = p(fx, "Depth").gen
    assert c.writer.error == "" and g.param("layerSource").value == "LinkedLayer" and g.param("layer").linked is below
    assert g.param("which").value == "Render3D"
