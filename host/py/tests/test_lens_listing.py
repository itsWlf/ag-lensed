"""Which lenses the listings leave out: serve.py lens_listing and the Nuke panel's lensed_nuke.library, on a lens folder under tmp_path.

lensed_nuke imports nuke, which only Nuke provides, so a stand in module takes its place while it is imported.
"""

import json
import sys
import types
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]
NUKE_DIR = REPO_ROOT / "plugins" / "nuke"
sys.path.insert(0, str(REPO_ROOT))

import serve  # noqa: E402

# Lens files by path under the lens folder, with their name and meta.source.
FILES = {
    # A public copy carries another name and source than its original.
    "anamorphic-patents/US1_Example01.json": ("Long patent name", "US1, Example01"),
    "patents/anamorphic/US1_Example01.json": ("Maker anamorphic lens", "US 1, Example 1"),
    "p2p/US2_Example01P.json": ("P2P name", "P"),
    "patents/photo/US2_Example01P.json": ("Picked name", "Q"),
    # A collection lens with no public copy stays.
    "anamorphic-patents/US3_Example01.json": ("Kept", "R"),
    # A file of the same name outside the public patent folders hides nothing.
    "other/US3_Example01.json": ("Other", "S"),
    # A collection lens with the same meta.source and name as a lens elsewhere is left out.
    "p2p/same.json": ("Same", "T"),
    "same_copy.json": ("Same", "T"),
}

LISTED = [
    "anamorphic-patents/US3_Example01.json",
    "other/US3_Example01.json",
    "patents/anamorphic/US1_Example01.json",
    "patents/photo/US2_Example01P.json",
    "same_copy.json",
]


@pytest.fixture
def lens_folder(tmp_path):
    root = tmp_path / "lenses"
    for rel, (name, source) in FILES.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"name": name, "lens": {"surfaces": []}, "meta": {"source": source}}), encoding="utf-8")
    yield root
    serve._LENS_HASHES.pop(root, None)


def _import_lensed_nuke():
    saved = {name: sys.modules.get(name) for name in ("nuke", "lensed_nuke")}
    sys.modules["nuke"] = types.ModuleType("nuke")
    sys.modules.pop("lensed_nuke", None)
    sys.path.insert(0, str(NUKE_DIR))
    try:
        import lensed_nuke
        return lensed_nuke
    finally:
        sys.path.remove(str(NUKE_DIR))
        for name, module in saved.items():
            if module is None:
                sys.modules.pop(name, None)
            else:
                sys.modules[name] = module


def test_serve_listing_leaves_out_a_collection_lens_with_a_public_copy(lens_folder):
    listed = sorted(entry["name"] for entry in serve.lens_listing(root=lens_folder)["lenses"])
    assert listed == LISTED


def test_nuke_library_leaves_out_a_collection_rig_with_a_public_copy(lens_folder, monkeypatch):
    lensed_nuke = _import_lensed_nuke()
    monkeypatch.setattr(lensed_nuke, "lenses_dir", lambda: lens_folder.as_posix())
    # The lenses of lens packs and the user lens folder, which follow the bundle's, are left out (test_nuke_packs.py checks them).
    monkeypatch.setattr(lensed_nuke, "_packs", lambda: None)
    listed = sorted(entry["rel"] for entry in lensed_nuke.library(refresh=True))
    assert listed == LISTED
