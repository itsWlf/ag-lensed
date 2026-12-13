"""Checks of the Nuke node's effect switches, its first look, the rebuild of an earlier panel, and the round trip to the app, without Nuke.

The panel is built against a stand in nuke module (nuke_stub.py) by the node's own code (lensed_nuke_build._create), with the nodes inside the Group and the plugin binary left out.
The app's side of the round trip is core/scene.js normalizeScene with the docFromRig steps of host/web/app.js (nuke_link_app.mjs), through Node; those checks are skipped when Node is not available.
Every expected default is read from lensed_rig_data.json (core/switches.js through tools/nuke_panel_data.mjs), and checked once against the values the contract names.
"""

import copy
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

import nuke_stub

REPO_ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
LENS = "dgauss.50mm.json"
OTHER_LENS = "summicron-1976.50mm.json"
ROWS_FROM_DGAUSS = {"primary": True, "ghosts": True, "starburst": True, "glare": True, "bloom": True, "lensBlur": False, "barrel": False, "contamination": False,
                    "edgeScatter": False, "halation": False, "dust": False, "noise": False, "grain": False, "hood": False}


def _node():
    """The Node executable: LENSED_NODE, else the path in a .lensed-node file at the repository root, else node on PATH."""
    local = REPO_ROOT / ".lensed-node"
    stored = local.read_text(encoding="utf-8").strip() if local.is_file() else None
    for candidate in (os.environ.get("LENSED_NODE"), stored, shutil.which("node")):
        if candidate and Path(candidate).is_file():
            return candidate
    return None


NODE = _node()
needs_node = pytest.mark.skipif(NODE is None, reason="Node not available")


class Panel:
    """The panel's modules imported against the stand in, a lens folder, and a link folder under tmp_path."""

    def __init__(self, mods, tmp_path):
        self.mods = mods
        self.lnuke = mods["lensed_nuke"]
        self.build = mods["lensed_nuke_build"]
        self.rig = mods["lensed_rig"]
        self.link = mods["lensed_link"]
        self.focus = mods["lensed_nuke_focus"]
        self.tmp = tmp_path

    def group(self, fmt=None, metadata=None, source=True):
        """A new Lensed Group as Filter > Lensed makes it, after a Read node of format fmt."""
        group = nuke_stub.nodes.Group()
        group.setName("Lensed1")
        if source:
            group.setInput(0, nuke_stub.Node("Read", "Read1", fmt=fmt or nuke_stub.Format(), metadata=metadata))
        self.lnuke._DEFERRED[0] += 1
        try:
            self.build._create(group, [])
        finally:
            self.lnuke._DEFERRED[0] -= 1
        return group

    def overrides(self, group):
        return self.rig.overrides(group)

    def change(self, group, name, value):
        """Sets a knob by hand: its value, then the Group's knobChanged."""
        knob = group[name]
        knob.setValue(value)
        self.lnuke.knob_changed(group, knob)


@pytest.fixture
def panel(tmp_path, monkeypatch):
    saved = {name: sys.modules.get(name) for name in ("nuke",) + nuke_stub.PANEL_MODULES}
    mods = nuke_stub.load()
    lenses = tmp_path / "lenses"
    lenses.mkdir()
    for name in (LENS, OTHER_LENS):
        shutil.copy(REPO_ROOT / "lenses" / name, lenses / name)
    links = tmp_path / "links"
    links.mkdir()
    p = Panel(mods, tmp_path)
    # No plugin binary: the node's ctypes calls into the plugin report nothing.
    p.focus._ENGINE[0] = False
    monkeypatch.setattr(p.lnuke, "lenses_dir", lambda: lenses.as_posix())
    p.lnuke.library(refresh=True)
    # The nodes inside the Group are not modeled: the plate fallback, the Scene and depth inputs, and the focus preview are left out.
    for module in (p.lnuke, p.build):
        for name in ("_make_plate_fallback", "_ensure_scene_input", "_ensure_depth_inputs"):
            monkeypatch.setattr(module, name, lambda group: None)
    monkeypatch.setattr(p.lnuke, "_ensure_focus_preview", lambda group: None)
    monkeypatch.setattr(p.lnuke, "_update_focus_preview", lambda group: None)
    monkeypatch.setattr(p.lnuke, "_wire_depth", lambda group: None)
    monkeypatch.setattr(p.link, "session_dir", lambda: links.as_posix())
    nuke_stub.MESSAGES.clear()
    nuke_stub.FRAME[0] = 1
    yield p
    nuke_stub.unload(saved)


def _get(data, path):
    for part in path.split("."):
        if not isinstance(data, dict) or part not in data:
            return None
        data = data[part]
    return data


def rows_of(p, group):
    keys = [key for key in p.lnuke.LAYER_KEYS if key != "plate"] + list(p.lnuke.SECTION_KEYS)
    return {key: bool(group[key + "_on"].value()) for key in keys}


# ---- First look ----

def test_the_first_look_table_is_the_contracts(panel):
    look = panel.lnuke.FIRST_LOOK
    assert look["rowsFromLens"] is True and look["rowsOn"] == ["sensorResponse"]
    assert look["sources"] == {"enabled": True, "plate": False, "manual": True}
    assert look["fitToPlate"] is True and look["manualFrame"] == [0.68, 0.62] and look["manualSizePx"] == 3
    assert panel.lnuke.MANUAL_SOURCE["intensity"] == 200000
    assert panel.rig.DATA["defaults"]["depthOfField"]["quality"] == "medium"
    assert panel.lnuke.ROW_ON == {"depthOfField": {"depthOfField.fill": True, "depthOfField.compensateVignetting": True}}


def test_a_fresh_node_takes_the_first_look(panel):
    lnuke, look = panel.lnuke, panel.lnuke.FIRST_LOOK
    fmt = nuke_stub.Format(2560, 1440)
    g = panel.group(fmt=fmt)
    assert g["sources_on"].value() is True
    assert g["sources"].value() == "Manual" and g["manual_add"].value() is False
    assert g["manual_pos"].value() == [look["manualFrame"][0] * 2560, look["manualFrame"][1] * 1440]
    assert g["manual_brightness"].value() == float(lnuke.MANUAL_SOURCE["intensity"])
    assert g["manual_size"].value() == float(look["manualSizePx"])
    assert g["threshold"].value() == 1.0
    assert "sources" not in panel.overrides(g) or "maxEmitters" not in panel.overrides(g)["sources"]
    # Fit to plate is on, and disabled and inert without camera metadata.
    assert g["plate_fit"].value() is True and g["plate_fit"].enabled() is False
    assert "width" not in (panel.overrides(g).get("sensor") or {})
    assert not nuke_stub.MESSAGES
    # Depth of field is off at the schema's medium quality.
    assert g.knob("dof_on").value() is False
    assert panel.rig.value(g, "depthOfField.quality") == "medium"
    # The rows are the lens's sections, with Sensor response switched on through its switch.
    want = dict(ROWS_FROM_DGAUSS, sensorResponse=True)
    assert rows_of(panel, g) == want
    assert g["plate_on"].value() is True and g["layers_on"].value() is True and g["look_on"].value() is True
    assert g["flicker_on"].value() is False
    for path in lnuke.ROW_SWITCHES["sensorResponse"]:
        assert _get(panel.overrides(g), path) is True
    assert set(panel.overrides(g)) == {"sensor"}
    # The Sensor tab's switches show the row's state, the contamination components are disabled while their row is off.
    for name in lnuke.ROW_MASTERED_KNOBS["sensorResponse"]:
        assert g[name].enabled() and g[name].value() is True
    for name in lnuke.ROW_MASTERED_KNOBS["contamination"]:
        assert not g[name].enabled()


def test_a_fresh_node_opens_the_first_look_lens_when_the_library_holds_it(panel):
    lnuke = panel.lnuke
    assert lnuke.FIRST_LOOK["lens"] == "patents/photo/US004364644_Example01P.json"
    # This library lacks the lens, so a new node opens DEFAULT_RIG.
    assert lnuke.start_rig() == lnuke.DEFAULT_RIG == LENS
    assert panel.group()["rig"].value() == LENS
    start = Path(lnuke.lenses_dir()) / lnuke.FIRST_LOOK["lens"]
    start.parent.mkdir(parents=True)
    shutil.copy(REPO_ROOT / "lenses" / lnuke.FIRST_LOOK["lens"], start)
    lnuke.library(refresh=True)
    assert lnuke.start_rig() == lnuke.FIRST_LOOK["lens"]
    g = panel.group()
    assert g["rig"].value() == lnuke.FIRST_LOOK["lens"] and g["rig_file"].value() == ""
    assert g["lens_name"].value() == "Canon FD50mm f/1.2L"
    # Its rows are its own sections, with Sensor response switched on through its switch.
    assert rows_of(panel, g) == dict(ROWS_FROM_DGAUSS, sensorResponse=True)
    assert set(panel.overrides(g)) == {"sensor"}


def test_a_fresh_node_without_an_input_places_the_manual_source_on_the_script_format(panel):
    g = panel.group(source=False)
    fmt, look = nuke_stub.ROOT.format(), panel.lnuke.FIRST_LOOK
    assert g["manual_pos"].value() == [look["manualFrame"][0] * fmt.width(), look["manualFrame"][1] * fmt.height()]


def test_row_labels_and_tooltips(panel):
    g = panel.group()
    labels = {key: label for key, label, _ in panel.lnuke.LAYER_ROWS}
    labels.update({key: label for key, label, _ in panel.lnuke.SECTION_ROWS})
    assert list(labels.values()) == ["Plate", "Lens blur", "Primary", "Ghosts", "Barrel", "Starburst", "Glare", "Contamination", "Edge scatter", "Bloom", "Halation",
                                     "Sensor dust", "Noise", "Grain", "Hood", "Sensor response"]
    assert g["plate_on"].tooltip() == "Shows the plate under the lens light."
    assert g["edgeScatter_on"].tooltip() == "Switches the edge scatter on or off in the rig."
    assert g["sensorResponse_on"].tooltip() == "Switches the sensor response on or off in the rig."
    assert g["dust_gain"].tooltip() == "Multiplies the sensor dust layer in the composite."
    dof = next(k for k in g.allKnobs() if k.name() == "dof_on")
    assert dof.label() == "Depth of field" and dof.tooltip() == "Switches the depth of field on or off in the rig."
    for knob in g.allKnobs():
        if knob.name().endswith("_on") or knob.name().endswith("_gain"):
            assert len(knob.tooltip().split()) <= 25 and not {chr(0x2013), chr(0x2014)} & set(knob.tooltip())


# ---- Switching rows ----

def test_switching_a_row_on_writes_what_the_table_says(panel):
    lnuke = panel.lnuke
    g = panel.group()
    panel.change(g, "noise_on", True)
    panel.change(g, "grain_on", True)
    assert _get(panel.overrides(g), "sensor.noise.enabled") is True and _get(panel.overrides(g), "sensor.grain.enabled") is True
    # Edge scatter writes its switch and, with no finish on the lens, the table's finish.
    panel.change(g, "edgeScatter_on", True)
    ov = panel.overrides(g)
    assert _get(ov, "edgeScatter.enabled") is True and _get(ov, "lens.edgeFinish") == lnuke.EDGE_SCATTER_FINISH == "inked"
    assert lnuke.row_on(panel.rig.merged_rig(g), "edgeScatter")
    # Contamination writes the master and, with no component on, the table's wear level.
    panel.change(g, "contamination_on", True)
    ov = panel.overrides(g)
    assert _get(ov, "contamination.enabled") is True
    assert g["condition_wear"].value() == lnuke.CONTAMINATION_WEAR == "used"
    assert lnuke.row_on(panel.rig.merged_rig(g), "contamination")
    for name in lnuke.ROW_MASTERED_KNOBS["contamination"]:
        assert g[name].enabled()
    # Sensor response off leaves the rig and disables its knobs; on again writes all three switches.
    panel.rig.write_overrides(g, dict(panel.overrides(g), sensor=dict(panel.overrides(g)["sensor"], olpf={"enabled": False}, mosaic={"enabled": False})))
    panel.change(g, "sensorResponse_on", False)
    for name in lnuke.ROW_MASTERED_KNOBS["sensorResponse"]:
        assert not g[name].enabled()
    panel.change(g, "sensorResponse_on", True)
    for path in lnuke.ROW_SWITCHES["sensorResponse"]:
        assert _get(panel.overrides(g), path) is True
    for name in lnuke.ROW_MASTERED_KNOBS["sensorResponse"]:
        assert g[name].enabled()
    # A row the plugin switches on itself writes nothing but its knob.
    before = panel.overrides(g)
    panel.change(g, "halation_on", True)
    panel.change(g, "hood_on", True)
    assert panel.overrides(g) == before
    # Every row the plugin only switches off has its table's switches on in the rig after it is switched on.
    for key in lnuke.OFF_ONLY_ROWS:
        assert lnuke.row_on(panel.rig.merged_rig(g), key), key


def test_switching_depth_of_field_on_writes_fill_and_compensate_vignetting(panel):
    g = panel.group()
    knob = g.knob("dof_on")
    assert knob.name() == panel.lnuke.rig_knob("depthOfField.enabled")
    knob.setValue(True)
    panel.lnuke.knob_changed(g, knob)
    dof = panel.overrides(g)["depthOfField"]
    assert dof["enabled"] is True and dof["fill"] is True and dof["compensateVignetting"] is True
    assert panel.rig.value(g, "depthOfField.quality") == "medium"


def test_the_layers_switch_is_a_master_over_the_rows(panel):
    g = panel.group()
    on = {k for k, v in rows_of(panel, g).items() if v and k in panel.lnuke.LAYER_KEYS}
    panel.change(g, "layers_on", False)
    assert not any(g[k + "_on"].value() for k in panel.lnuke.LAYER_KEYS)
    panel.change(g, "layers_on", True)
    assert {k for k in panel.lnuke.LAYER_KEYS if k != "plate" and g[k + "_on"].value()} == on


# ---- An earlier node ----

def _snapshot(group):
    """Every value the panel holds, as a rebuild carries them: the knobs from the Lensed tab on that are not tabs, text, buttons, or links."""
    out, started = {}, False
    for knob in group.allKnobs():
        started = started or knob.name() == "lensed_tab"
        if started and knob.Class() not in ("Tab_Knob", "Text_Knob", "PyScript_Knob", "Link_Knob"):
            out[knob.name()] = knob.toScript()
    return out


def test_an_earlier_node_is_rebuilt_with_its_values_and_rows(panel):
    lnuke = panel.lnuke
    g = panel.group()
    # An earlier node: no marker knob, its rows as it had them, the old defaults, and the old tooltips.
    g.removeKnob(g.knob("rows_switch_sections"))
    for key in rows_of(panel, g):
        g[key + "_on"].setValue(key in ("ghosts", "noise"))
    g["sources_on"].setValue(False)
    g["sources"].setValue("Plate")
    g["manual_brightness"].setValue(20000.0)
    g["manual_size"].setValue(4.0)
    g["manual_pos"].setValue([700.0, 400.0])
    g["plate_fit"].setValue(False)
    g["ghosts_gain"].setValue(0.37)
    g["glare_gain"].setValue(0.0)
    g["edgeScatter_on"].setTooltip("Shows the edge scatter in the composite and switches its section of the rig.")
    panel.rig.write_overrides(g, {"sensor": {"highlights": {"enabled": True}, "grain": {"enabled": True, "gain": 0.6}}, "iris": {"fNumber": 2.8}})
    for name, value in (("layers_saved", "ghosts_on noise_on"), ("scene_seen", "Read2")):
        knob = nuke_stub.String_Knob(name, name)
        knob.setVisible(False)
        knob.setValue(value)
        g.addKnob(knob)
    before, overrides = _snapshot(g), panel.overrides(g)
    lnuke.on_create(g)
    assert g.knob("rows_switch_sections") is not None
    after = _snapshot(g)
    after.pop("rows_switch_sections")
    assert after == before
    assert panel.overrides(g) == overrides
    assert g["edgeScatter_on"].tooltip() == "Switches the edge scatter on or off in the rig."
    # The noise row stays on and the sensor response row off, so the render does not change.
    assert g["noise_on"].value() is True and g["sensorResponse_on"].value() is False
    # A panel with the marker is not rebuilt again.
    knobs = g.allKnobs()
    lnuke.on_create(g)
    assert g.allKnobs() == knobs


def test_a_node_without_the_memory_share_is_rebuilt_once_and_gains_it(panel):
    lnuke = panel.lnuke
    g = panel.group()
    # A node of the last shipped panel: the rows marker, no GPU memory share knob.
    g.removeKnob(g.knob("memory_share"))
    g["ghosts_gain"].setValue(0.37)
    before = _snapshot(g)
    lnuke.on_create(g)
    assert g.knob("memory_share") is not None
    assert g["memory_share"].value() == 0.7
    after = _snapshot(g)
    after.pop("memory_share")
    assert after == before
    knobs = g.allKnobs()
    lnuke.on_create(g)
    assert g.allKnobs() == knobs


# ---- The round trip to the app ----

def app_open(scene):
    """The rig document and frame the app holds after opening a link scene (nuke_link_app.mjs)."""
    out = subprocess.run([NODE, str(HERE / "nuke_link_app.mjs"), str(REPO_ROOT)], input=json.dumps(scene), capture_output=True, text=True, encoding="utf-8", check=True)
    data = json.loads(out.stdout)
    return data["doc"], data["frame"]


def lens_key(doc):
    """The rig without the values the app's answer reports apart (host/web/app.js lensKey)."""
    rig = copy.deepcopy(doc)
    rig["render"].pop("exposure", None)
    rig["render"].pop("ghostScale", None)
    rig["sources"].pop("threshold", None)
    if rig["sources"].get("track"):
        rig["sources"]["track"].pop("enabled", None)
    return json.dumps(rig, sort_keys=True)


def round_trip(p, group, edit=None, frame=None):
    """Sends the Group to the stand in app, applies `edit(doc)` to the rig there, and applies the app's answer to the Group (host/web/app.js answerLink); returns the scene sent."""
    scene = p.link.build_scene(group, None, None, frame)
    scene["link"] = {"manualPx": p.link.manual_px(group)}
    doc, _ = app_open(scene)
    base = lens_key(doc)
    if edit:
        edit(doc)
    answer = {"kind": "scene", "rig": doc, "view": {"exposure": doc["render"]["exposure"], "layers": scene["view"]["layers"]}, "emitters": scene["emitters"],
              "link": {"action": "accept", "lensEdited": lens_key(doc) != base, "ghostScaleEdited": False, "lookOn": True, "manualPx": scene["link"]["manualPx"]}}
    p.link.apply_return(group, answer)
    return scene, answer


@needs_node
def test_rows_switched_on_in_the_app_come_back_on(panel):
    g = panel.group()

    def edit(doc):
        doc["sensor"]["halation"]["enabled"] = True
        doc["lensBlur"]["enabled"] = True
        doc["starburst"]["enabled"] = False

    _, answer = round_trip(panel, g, edit)
    assert answer["link"]["lensEdited"]
    assert rows_of(panel, g) == dict(ROWS_FROM_DGAUSS, halation=True, lensBlur=True, starburst=False, sensorResponse=True)
    for path in panel.lnuke.ROW_SWITCHES["sensorResponse"]:
        assert _get(panel.rig.merged_rig(g), path) is True


@needs_node
def test_no_edit_in_the_app_changes_no_row_gain_or_override(panel):
    g = panel.group()
    g["ghosts_gain"].setValue(0.0)
    g["glare_gain"].setValue(0.123456789)
    rows, overrides, rig_file = rows_of(panel, g), panel.overrides(g), g["rig_file"].value()
    _, answer = round_trip(panel, g)
    assert not answer["link"]["lensEdited"]
    assert rows_of(panel, g) == rows and panel.overrides(g) == overrides and g["rig_file"].value() == rig_file
    # A gain of 0 stays 0 with its row on, and a gain the app did not change keeps its digits.
    assert g["ghosts_gain"].value() == 0.0 and g["ghosts_on"].value() is True
    assert g["glare_gain"].value() == 0.123456789


@needs_node
def test_a_gain_changed_in_the_app_is_applied(panel):
    g = panel.group()
    scene = panel.link.build_scene(g, None)
    scene["view"]["layers"]["rows"]["glare"]["gain"] = -1.0
    doc, _ = app_open(scene)
    panel.link.apply_return(g, {"kind": "scene", "rig": doc, "view": scene["view"], "emitters": scene["emitters"], "link": {"action": "accept", "lensEdited": False}})
    assert g["glare_gain"].value() == 0.5


@needs_node
def test_sensor_response_keeps_olpf_and_mosaic_after_a_lens_edit(panel):
    g = panel.group()

    def f_number(doc):
        doc["iris"]["fNumber"] = 4.0

    round_trip(panel, g, f_number)
    written = json.loads(Path(g["rig_file"].value()).read_text(encoding="utf-8"))
    for path in panel.lnuke.ROW_SWITCHES["sensorResponse"]:
        assert _get(written, path) is True
    assert g["sensorResponse_on"].value() is True
    # With the row off the lens edit writes the switches off, and switching the row on again brings back all three.
    panel.change(g, "sensorResponse_on", False)
    round_trip(panel, g, lambda doc: doc["iris"].update(fNumber=5.6))
    assert g["sensorResponse_on"].value() is False
    panel.change(g, "sensorResponse_on", True)
    for path in panel.lnuke.ROW_SWITCHES["sensorResponse"]:
        assert _get(panel.rig.merged_rig(g), path) is True


@needs_node
def test_fit_to_plate_stays_on_and_fits_a_lens_chosen_in_the_app(panel, monkeypatch):
    focal = {"efl": 50.0, "focus": 51.0, "plate": 51.0}
    camera = {"tanX": 0.36, "tanY": 0.2025, "fovX": 39.6, "fovY": 22.9}
    monkeypatch.setattr(panel.focus, "plate_camera", lambda group: camera)
    monkeypatch.setattr(panel.focus, "frame_focal", lambda group: dict(focal))
    g = panel.group()
    assert g["plate_fit"].value() is True and g["plate_fit"].enabled() is True
    assert panel.rig.value(g, "sensor.width") == round(2.0 * 51.0 * 0.36, 4)
    sent_plate = panel.rig.value(g, "depthOfField.plateFocalMm")
    other = json.loads((REPO_ROOT / "lenses" / OTHER_LENS).read_text(encoding="utf-8"))

    def choose(doc):
        # As host/web/app.js loadLensFromRigText: the file's name, lens, meta with the file, and sensor width.
        doc["name"] = other["name"]
        doc["lens"] = other["lens"]
        doc["meta"] = dict(other.get("meta") or {}, file=OTHER_LENS)
        doc["sensor"]["width"] = other["sensor"]["width"]
        # The new lens focuses the frame at another focal length.
        focal["focus"] = 52.0

    round_trip(panel, g, choose)
    assert g["plate_fit"].value() is True
    assert panel.rig.value(g, "sensor.width") == round(2.0 * 52.0 * 0.36, 4)
    assert panel.rig.value(g, "depthOfField.plateFocalMm") == round(2.0 * 52.0 * 0.36, 4) / (2.0 * 0.36)
    written = json.loads(Path(g["rig_file"].value()).read_text(encoding="utf-8"))
    assert _get(written, "depthOfField.plateFocalMm") != sent_plate
    # A width typed in the app for the same lens switches Fit to plate off and keeps the typed width.
    round_trip(panel, g, lambda doc: doc["sensor"].update(width=30.0))
    assert g["plate_fit"].value() is False
    assert panel.rig.value(g, "sensor.width") == 30.0


@needs_node
def test_the_app_opens_on_the_nodes_frame(panel, monkeypatch):
    g = panel.group()
    nuke_stub.FRAME[0] = 1042
    monkeypatch.setattr(panel.link, "_render_plate", lambda group, path, frame: False)
    monkeypatch.setattr(panel.link, "_render_depth", lambda group, paths, frame: None)
    monkeypatch.setattr(panel.link, "_launch", lambda link: "browser")
    monkeypatch.setattr(panel.link, "watch", lambda group, path, proc=None: None)
    panel.link.open_in_app(g)
    scene = json.loads(Path(panel.link._paths(g)["link"]).read_text(encoding="utf-8"))
    assert scene["frame"] == 1042 and scene["link"]["frame"] == 1042
    _, frame = app_open(scene)
    assert frame == 1042
