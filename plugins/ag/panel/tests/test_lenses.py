"""The gallery's lens index: the same lenses, labels, and order as the effect's Lens menu, the thumbnails, and the search.

Run: uv run --no-project --with pytest python -I -m pytest plugins/ag/panel/tests
"""
import hashlib
import json
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("LENSED_PANEL_DIR") or os.path.dirname(HERE))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
LENSES = os.path.join(REPO, "lenses")

import lensed_ag_lenses as L  # noqa: E402

_INDEX = []


def index():
    if not _INDEX:
        _INDEX.extend(L.build_index(LENSES))
    return _INDEX


def menu():
    with open(os.path.join(HERE, "data", "lens_menu.json"), encoding="utf-8") as f:
        return json.load(f)["entries"]


def test_index_is_the_effect_menu():
    """Every library lens, labelled and ordered as the effect's Lens menu (whose last entry is Custom rig file...)."""
    entries = menu()
    assert entries[-1] == "Custom rig file..."
    labels = [e["label"] for e in index()]
    assert len(labels) == 271
    assert labels == entries[:-1]


def test_fields_from_the_lens_files():
    e = next(x for x in index() if x["rel"] == "dgauss.50mm.json")
    assert e["name"] == "Double Gauss 50mm"
    assert e["label"] == "Spherical  |  Double Gauss 50mm"
    assert e["focalText"] == "50.3 mm" and e["fText"] == "f/2"
    assert e["elements"] == 6 and e["groups"] == 4
    assert e["use"] == "photo" and e["category"] == "Spherical"
    zooms = [x for x in index() if x["kind"] == "zoom"]
    assert len(zooms) == 41
    assert all(x["fNumber"] > 0 for x in index())
    # every tag is a text the gallery can join (some lens files give a list, as tags.use or tags.format)
    assert all(isinstance(t, str) and t for x in index() for t in x["tags"])
    assert any(len(x["tags"]) > 4 for x in index())
    ranged = [x for x in zooms if "-" in x["focalText"]]
    assert ranged and all(x["focalText"].endswith(" mm") for x in ranged)


def test_category_rules():
    assert L.category({"name": "Super Anamorphic 50"}) == "Anamorphic"
    assert L.category({"name": "Fisheye-Nikkor 8mm"}) == "Fisheye"
    assert L.category({"name": "Vario", "meta": {"tags": {"kind": "zoom"}}}) == "Zoom"
    assert L.category({"name": "Zoom-Nikkor"}) == "Zoom"
    assert L.category({"name": "Planar 50"}) == "Spherical"
    # anamorphic wins over zoom, as in the effect
    assert L.category({"name": "Anamorphic zoom", "meta": {"tags": {"kind": "zoom"}}}) == "Anamorphic"


def test_sort_focal_and_label():
    assert L.sort_focal("a.35.5mm.json", {}) == 35.5
    assert L.sort_focal("x/biogon-1951.21mm.json", {}) == 21.0
    assert L.sort_focal("noname.json", {}) == 0.0
    assert L.sort_focal("x.50mm.json", {"meta": {"tags": {"focalMm": 0}, "nominalEflMm": "48"}}) == 48.0
    assert L.menu_label("r.json", {"name": "Lens [v2] {x}\\"}) == "Spherical  |  Lens v2 x"
    assert L.menu_label("r.json", {}) == "Spherical  |  r.json"


def test_collection_rigs_left_out():
    """A collection rig is left out when its public copy or the same lens is elsewhere, as in the effect's menu."""
    doc = {"lens": {}, "name": "A", "meta": {"source": "S1"}}
    with tempfile.TemporaryDirectory() as d:
        def put(rel, content):
            p = os.path.join(d, *rel.split("/"))
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w", encoding="utf-8") as f:
                json.dump(content, f)
        put("patents/photo/US1.json", doc)
        put("p2p/US1.json", dict(doc, name="other"))                         # public copy by file name
        put("p2p/US2.json", {"lens": {}, "name": "A", "meta": {"source": "S1"}})  # same lens
        put("p2p/US3.json", {"lens": {}, "name": "C", "meta": {"source": "S3"}})  # kept
        put("notes.json", {"text": "not a rig"})
        rels = sorted(e["rel"] for e in L.build_index(d))
    assert rels == ["p2p/US3.json", "patents/photo/US1.json"]


def test_thumbnails_are_the_app_previews():
    """A lens's preview is lenses/.thumbs/v3/<first 16 hex of the SHA-1 of its bytes>.webp, as serve.py names it."""
    path = os.path.join(LENSES, "dgauss.50mm.json")
    with open(path, "rb") as f:
        key = hashlib.sha1(f.read()).hexdigest()[:16]
    e = next(x for x in index() if x["rel"] == "dgauss.50mm.json")
    assert e["thumbKey"] == key
    webp = set(os.listdir(os.path.join(LENSES, ".thumbs", "v3")))
    have = sum(1 for x in index() if x["thumbKey"] + ".webp" in webp)
    assert have >= 266
    with tempfile.TemporaryDirectory() as d:
        open(os.path.join(d, key + ".jpg"), "wb").close()
        staged = L.build_index(LENSES, d)
    assert [x["rel"] for x in staged if x["thumb"]] == ["dgauss.50mm.json"]


def test_search_and_filters():
    idx = index()
    assert L.search(idx, "") == idx
    hits = L.search(idx, "zeiss 50")
    assert hits and all("zeiss" in e["search"] and "50" in e["search"] for e in hits)
    assert len(L.search(idx, "zeiss")) > len(hits)
    assert all(e["category"] == "Anamorphic" for e in L.search(idx, "", cat="Anamorphic"))
    assert len(L.search(idx, "", cat="Anamorphic")) == sum(1 for e in idx if e["category"] == "Anamorphic") > 0
    assert all(e["use"] == "cinema" for e in L.search(idx, "", use="cinema"))
    assert all(e["era"] == "1950s" for e in L.search(idx, "", era="1950s"))
    assert L.search(idx, "f/2") and all("f/2" in e["search"] for e in L.search(idx, "f/2"))
    assert "dgauss.50mm.json" in [e["rel"] for e in L.search(idx, "Double GAUSS")]
    assert L.search(idx, "no-such-lens-anywhere") == []
    vals = L.filter_values(idx)
    assert vals["category"] == ["Spherical", "Zoom", "Fisheye", "Anamorphic"]
    assert vals["use"] == ["cinema", "photo"]
    assert vals["era"][0] == "pre-1930" and vals["era"][-1] == "2020s"


def test_builder_in_steps():
    b = L.IndexBuilder(LENSES)
    steps = 1
    while not b.step(20):
        steps += 1
    assert steps == (b.total + 19) // 20
    assert [e["rel"] for e in b.entries] == [e["rel"] for e in index()]


def test_find():
    e = L.find_by_path(index(), os.path.join(LENSES, "dgauss.50mm.json").replace("/", "\\"))
    assert e is not None and e["rel"] == "dgauss.50mm.json"
    assert L.find_by_path(index(), os.path.join(LENSES, "missing.json")) is None
    assert L.find_by_label(index(), "Spherical  |  Double Gauss 50mm")["rel"] == "dgauss.50mm.json"


def test_odd_lens_files_are_left_out_one_by_one():
    """A lens file of an unexpected shape is left out with a note; the rest of the library stays, and the filters still work."""
    with open(os.path.join(LENSES, "dgauss.50mm.json"), encoding="utf-8") as f:
        good = json.load(f)
    with tempfile.TemporaryDirectory() as d:
        def put(name, doc, raw=None):
            with open(os.path.join(d, name), "w", encoding="utf-8") as f:
                f.write(raw if raw is not None else json.dumps(doc))
        put("good.json", good)
        listy = json.loads(json.dumps(good))
        listy["meta"]["tags"]["use"] = ["photo", "cinema"]
        listy["meta"]["tags"]["era"] = ["1950s"]
        listy["name"] = "Listy <b>bold</b>"
        put("listy.json", listy)
        odd = json.loads(json.dumps(good))
        odd["meta"]["tags"]["structure"]["elements"] = "six"
        odd["name"] = "Odd"
        put("odd.json", odd)
        broken = json.loads(json.dumps(good))
        broken["meta"]["tags"] = ["not", "a", "dict"]
        broken["name"] = "Broken"
        put("broken.json", broken)
        put("truncated.json", None, raw='{"lens": {')
        b = L.IndexBuilder(d)
        while not b.step(2):
            pass
    names = sorted(e["name"] for e in b.entries)
    assert names == ["Double Gauss 50mm", "Listy <b>bold</b>", "Odd"]
    assert sorted(rel for rel, _ in b.skipped) == ["broken.json", "truncated.json"]
    listy_e = next(e for e in b.entries if e["name"].startswith("Listy"))
    assert listy_e["use"] == "photo" and listy_e["era"] == "1950s"
    assert next(e for e in b.entries if e["name"] == "Odd")["elements"] == 0
    vals = L.filter_values(b.entries)
    assert vals["use"] == ["photo"] and "1950s" in vals["era"]
    assert all(isinstance(t, str) for e in b.entries for t in e["tags"])
