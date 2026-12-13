"""Checks of the Nuke node's lens pack entries (docs/PACKS.md) without Nuke: the Lens dropdown, the rig knob's reference, the inner node's lensRef, the missing pack message, and the menu commands.

The panel is built against the stand in nuke module (nuke_stub.py) as in test_nuke_switches.py.
The lens library module is the repository's host/py/lensed_host/lenslib.py, which the panel loads when no bundle is on the plugin path.
The fixture pack (tests/fixtures/packs/lensed-test.fixture) is copied into a temporary user folder; the user folder of this machine is never read.
"""

import shutil
import sys
from pathlib import Path

import pytest

import nuke_stub

REPO_ROOT = Path(__file__).resolve().parents[3]
FIXTURE = REPO_ROOT / "tests" / "fixtures" / "packs" / "lensed-test.fixture"
LENS = "dgauss.50mm.json"
OTHER = "summicron-1976.50mm.json"
OTHER_NAME = "Leica Summicron 50mm f/2 (M, v4)"
EARLIER = "biogon-1951.21mm.json"
PACK_REF = "pack:lensed-test.fixture/tessar-1902.50mm.json"
PACK_LABEL = "Lensed Test Fixture  |  Tessar 50mm f/5.5"
MISSING = "Lensed: lens pack lensed-test.fixture is not installed (lens tessar-1902.50mm.json). Install it, or add its folder to LENSED_LENS_PATH."


def _user_folder(home):
    if sys.platform == "win32":
        return home / "Lensed"
    if sys.platform == "darwin":
        return home / "Library" / "Application Support" / "Lensed"
    return home / "lensed"


@pytest.fixture
def panel(tmp_path, monkeypatch):
    saved = {name: sys.modules.get(name) for name in ("nuke",) + nuke_stub.PANEL_MODULES}
    home = tmp_path / "home"
    for name in ("APPDATA", "HOME", "XDG_DATA_HOME"):
        monkeypatch.setenv(name, str(home))
    monkeypatch.delenv("LENSED_LENS_PATH", raising=False)
    user = _user_folder(home)
    shutil.copytree(FIXTURE, user / "packs" / FIXTURE.name)
    mods = nuke_stub.load()
    lnuke, build = mods["lensed_nuke"], mods["lensed_nuke_build"]
    lenses = tmp_path / "lenses"
    lenses.mkdir()
    shutil.copy(REPO_ROOT / "lenses" / LENS, lenses / LENS)
    mods["lensed_nuke_focus"]._ENGINE[0] = False
    monkeypatch.setattr(lnuke, "lenses_dir", lambda: lenses.as_posix())
    lnuke.library(refresh=True)
    for module in (lnuke, build):
        for name in ("_make_plate_fallback", "_ensure_scene_input", "_ensure_depth_inputs"):
            monkeypatch.setattr(module, name, lambda group: None)
    monkeypatch.setattr(lnuke, "_ensure_focus_preview", lambda group: None)
    monkeypatch.setattr(lnuke, "_update_focus_preview", lambda group: None)
    monkeypatch.setattr(lnuke, "_wire_depth", lambda group: None)
    nuke_stub.MESSAGES.clear()

    def group():
        g = nuke_stub.nodes.Group()
        g.setName("Lensed1")
        g.setInput(0, nuke_stub.Node("Read", "Read1", fmt=nuke_stub.Format()))
        lnuke._DEFERRED[0] += 1
        try:
            build._create(g, [])
        finally:
            lnuke._DEFERRED[0] -= 1
        return g

    yield lnuke, group, user
    nuke_stub.unload(saved)


def _choose(lnuke, g, label):
    g["lens_choice"].setValue(label)
    lnuke.knob_changed(g, g["lens_choice"])


def test_the_pack_lens_follows_the_library_lenses_in_the_dropdown(panel):
    lnuke, group, user = panel
    entries = lnuke.library()
    assert [e["rel"] for e in entries] == [LENS, PACK_REF]
    assert entries[1]["label"] == PACK_LABEL
    assert entries[1]["path"] == (user / "packs" / "lensed-test.fixture" / "lenses" / "tessar-1902.50mm.json").as_posix()
    g = group()
    assert PACK_LABEL in g["lens_choice"].values()
    assert g["lens_choice"].values()[-1] == lnuke.EDITED_LABEL


def test_choosing_a_pack_lens_stores_its_reference(panel):
    lnuke, group, user = panel
    g = group()
    _choose(lnuke, g, PACK_LABEL)
    inner = lnuke._inner(g)
    assert g["rig"].value() == PACK_REF
    assert inner["rigFile"].value() == (user / "packs" / "lensed-test.fixture" / "lenses" / "tessar-1902.50mm.json").as_posix()
    assert inner["lensRef"].value() == PACK_REF
    assert lnuke.rig_path(g) == inner["rigFile"].value()
    _choose(lnuke, g, lnuke._entry_for_rel(LENS)["label"])
    assert g["rig"].value() == LENS and inner["lensRef"].value() == LENS


def test_a_script_whose_pack_is_not_installed_names_the_pack(panel):
    lnuke, group, user = panel
    g = group()
    _choose(lnuke, g, PACK_LABEL)
    shutil.rmtree(user / "packs" / "lensed-test.fixture")
    lnuke.library(refresh=True)
    assert lnuke.resolve_rig(PACK_REF) == ("", MISSING)
    lnuke.on_create(g)
    lnuke._apply_rig(g)
    assert MISSING in g["lens_info"].value()
    assert lnuke._inner(g)["lensRef"].value() == PACK_REF
    assert PACK_LABEL not in g["lens_choice"].values()
    # The dropdown names the missing lens, never Edited in Lensed or another lens.
    assert g["lens_choice"].value() == "Not in library  |  Tessar 50mm f/5.5"
    assert g["rig"].value() == PACK_REF and g["lens_name"].value() == "Tessar 50mm f/5.5"


def _lose(lnuke, lenses, rel):
    """The library of a later build, without the lens rel."""
    (lenses / rel).unlink()
    lnuke.library(refresh=True)


def test_a_script_on_a_lens_the_library_no_longer_holds_names_it(panel):
    lnuke, group, _ = panel
    lenses = Path(lnuke.lenses_dir())
    shutil.copy(REPO_ROOT / "lenses" / OTHER, lenses / OTHER)
    lnuke.library(refresh=True)
    g = group()
    _choose(lnuke, g, lnuke._entry_for_rel(OTHER)["label"])
    rig = sys.modules["lensed_rig"]
    overrides = rig.overrides(g)
    assert overrides
    # A later library lists the lens no more and puts another lens at its index.
    _lose(lnuke, lenses, OTHER)
    nuke_stub.ERRORS.clear()
    lnuke.on_create(g)
    assert not nuke_stub.ERRORS
    assert g["rig"].value() == OTHER and lnuke._inner(g)["lensRef"].value() == OTHER
    assert g["lens_choice"].value() == "Not in library  |  " + OTHER_NAME
    assert all(g["lens_choice"].value() != e["label"] for e in lnuke.library())
    assert g["lens_name"].value() == OTHER_NAME
    assert "Lensed: lens %s is not in the lens library" % OTHER in g["lens_info"].value()
    assert rig.overrides(g) == overrides
    # Choosing the entry again keeps the rig; choosing a library lens replaces it.
    _choose(lnuke, g, g["lens_choice"].value())
    assert g["rig"].value() == OTHER
    _choose(lnuke, g, lnuke._entry_for_rel(LENS)["label"])
    assert g["rig"].value() == LENS and "Not in library  |  " + OTHER_NAME not in g["lens_choice"].values()


def test_an_earlier_node_on_a_lens_the_library_no_longer_holds_is_rebuilt_without_a_bad_value(panel):
    lnuke, group, _ = panel
    lenses = Path(lnuke.lenses_dir())
    shutil.copy(REPO_ROOT / "lenses" / OTHER, lenses / OTHER)
    lnuke.library(refresh=True)
    g = group()
    _choose(lnuke, g, lnuke._entry_for_rel(OTHER)["label"])
    # A Group of an earlier panel, rebuilt on load, whose saved Lens entry the new dropdown lacks.
    g.removeKnob(g.knob("rows_switch_sections"))
    _lose(lnuke, lenses, OTHER)
    nuke_stub.ERRORS.clear()
    lnuke.on_create(g)
    assert g.knob("rows_switch_sections") is not None
    assert not nuke_stub.ERRORS
    assert g["rig"].value() == OTHER
    assert g["lens_choice"].value() == "Not in library  |  " + OTHER_NAME


def test_a_saved_lens_keeps_its_entry_when_the_library_grows(panel):
    lnuke, group, _ = panel
    lenses = Path(lnuke.lenses_dir())
    g = group()
    assert g["lens_choice"].value() == lnuke._entry_for_rel(LENS)["label"]
    # A later library adds a lens listed before the saved one.
    shutil.copy(REPO_ROOT / "lenses" / EARLIER, lenses / EARLIER)
    lnuke.library(refresh=True)
    assert [e["rel"] for e in lnuke.library()].index(EARLIER) < [e["rel"] for e in lnuke.library()].index(LENS)
    lnuke.on_create(g)
    assert g["rig"].value() == LENS and g["lens_choice"].value() == lnuke._entry_for_rel(LENS)["label"]


def test_the_inner_lens_choice_is_not_saved(panel):
    lnuke, group, _ = panel
    g = group()
    knob = lnuke._inner(g).knob("lens")
    assert knob.getFlag(nuke_stub.DO_NOT_WRITE)
    # A Group saved before the flag gets it when the script loads.
    knob.clearFlag(nuke_stub.DO_NOT_WRITE)
    lnuke.on_create(g)
    assert knob.getFlag(nuke_stub.DO_NOT_WRITE)


def test_refresh_lists_a_pack_extracted_into_the_packs_folder(panel, monkeypatch):
    lnuke, group, user = panel
    g = group()
    # The stand in keeps a Group outside the script's node list, so the list Refresh walks is given here.
    monkeypatch.setattr(nuke_stub, "allNodes", lambda kind=None, group=None, recurseGroups=False: [g])
    shutil.rmtree(user / "packs" / "lensed-test.fixture")
    lnuke.refresh_library()
    assert PACK_LABEL not in g["lens_choice"].values()
    assert lnuke.packs_folder() == (user / "packs").as_posix()
    shutil.copytree(FIXTURE, user / "packs" / FIXTURE.name)
    lnuke.refresh_library()
    assert PACK_LABEL in g["lens_choice"].values()


def test_a_reference_that_escapes_is_refused(panel):
    lnuke, _, _ = panel
    path, message = lnuke.resolve_rig("pack:lensed-test.fixture/../x.json")
    assert path == "" and message.startswith("Lensed: lens reference")
