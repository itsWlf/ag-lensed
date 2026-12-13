"""The Python lens library (lensed_host.lenslib) against the Rust one, through the `lensed` command line on the fixture pack.

The command line is engine/target/release/lensed[.exe] (cargo build --release -p lensed-cli in engine/), or the program LENSED_CLI names; the comparisons are skipped when it is absent, or fail with LENSED_REQUIRE_CLI=1.
Every comparison runs on a temporary user folder and a temporary studio folder, never on the user folder of this machine.
"""

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from lensed_host import lenslib

REPO_ROOT = Path(__file__).resolve().parents[3]
FIXTURE = REPO_ROOT / "tests" / "fixtures" / "packs"
FIXTURE_ID = "lensed-test.fixture"
FIXTURE_ZIP = FIXTURE / f"{FIXTURE_ID}-1.0.0.zip"


def _cli():
    named = os.environ.get("LENSED_CLI")
    if named:
        return Path(named)
    candidate = REPO_ROOT / "engine" / "target" / "release" / ("lensed.exe" if sys.platform == "win32" else "lensed")
    return candidate if candidate.is_file() else None


CLI = _cli()
if CLI is None and os.environ.get("LENSED_REQUIRE_CLI"):
    raise RuntimeError("the lensed command line is not built: cargo build --release -p lensed-cli")
needs_cli = pytest.mark.skipif(CLI is None, reason="the lensed command line is not built")


def _env(user_parent, studio=None):
    """The environment of a run whose user folder is under `user_parent` on every system, and whose studio folders are `studio`."""
    env = {k: v for k, v in os.environ.items() if k not in ("LENSED_LENS_PATH", "XDG_DATA_HOME")}
    env["APPDATA"] = str(user_parent)
    env["HOME"] = str(user_parent)
    env["XDG_DATA_HOME"] = str(user_parent)
    if studio:
        env["LENSED_LENS_PATH"] = (";" if sys.platform == "win32" else ":").join(str(s) for s in studio)
    return env


def _run(env, *args):
    done = subprocess.run([str(CLI), *args], capture_output=True, text=True, encoding="utf-8", env=env, timeout=120)
    assert done.returncode == 0, done.stderr
    return done.stdout


def _library(env):
    return lenslib.Library.from_env(None, env)


@pytest.fixture
def installed(tmp_path):
    """The fixture zip installed into a temporary user folder, and a copy of the fixture folder as a studio folder that also holds a second pack."""
    user_parent = tmp_path / "appdata"
    studio = tmp_path / "studio"
    shutil.copytree(FIXTURE / FIXTURE_ID, studio / "packs" / FIXTURE_ID)
    env = _env(user_parent, [studio])
    user = lenslib.user_root(lenslib.current_os(), env.get)
    _run(env, "pack", "install", str(FIXTURE_ZIP), "--to", str(user))
    (user / "lenses" / "mine").mkdir(parents=True)
    shutil.copy(REPO_ROOT / "lenses" / "dgauss.50mm.json", user / "lenses" / "mine" / "my-dgauss.lens.json")
    (user / "lenses" / "notes.json").write_text('{"not": "a rig"}', encoding="utf-8")
    return env, user, studio


def test_the_versions_are_those_of_core():
    version = re.search(r"LENSED_VERSION = '([^']+)'", (REPO_ROOT / "core" / "version.js").read_text(encoding="utf-8")).group(1)
    rig = re.search(r"export const RIG_VERSION = (\d+);", (REPO_ROOT / "core" / "rig.js").read_text(encoding="utf-8")).group(1)
    assert (lenslib.LENSED_VERSION, lenslib.RIG_VERSION) == (version, int(rig))


def test_references_parse_and_escapes_are_refused():
    assert lenslib.parse_reference("lenses/dgauss.50mm.json") == ("builtin", "dgauss.50mm.json")
    assert lenslib.parse_reference("pack:Example.Set/Lens.50MM.json") == ("pack", "example.set", "lens.50mm.json")
    assert lenslib.parse_reference("user:My Tweak.lens.json") == ("user", "My Tweak.lens.json")
    for bad in [
        "pack:abc/../x.json", "pack:abc/./x.json", "pack:abc//x.json", "pack:abc/a\\b.json", "pack:abc/C:x.json", "pack:abc/x y.json",
        "pack:abc/con.json", "pack:abc", "pack:ab/x.json", "pack:.abc/x.json", "pack:abc./x.json", "pack:nul/x.json", "user:../x.json",
        "user:/etc/passwd", "user:C:/x.json", "user:a\\..\\b.json", "../outside.json", "/abs.json", "C:/abs.json", "",
    ]:
        with pytest.raises(lenslib.LibraryError) as caught:
            lenslib.parse_reference(bad)
        assert caught.value.kind == "BadReference", bad
    for good in ["abc", "example.anamorphic-a", "a-1.b", "a" * 64]:
        assert lenslib.valid_pack_id(good), good
    for bad in ["ab", "Abc", "-abc", ".abc", "abc.", "ab_c", "ab c", "a" * 65, "com1", "aux.x"]:
        assert not lenslib.valid_pack_id(bad), bad


def test_the_user_folder_follows_each_system():
    env = {"APPDATA": r"C:\Profiles\me\AppData\Roaming", "HOME": "/home/me/u", "XDG_DATA_HOME": "/data/a"}
    assert lenslib.shown(lenslib.user_root(lenslib.WINDOWS, env.get)).endswith("/Lensed")
    assert lenslib.shown(lenslib.user_root(lenslib.MACOS, env.get)) == "/home/me/u/Library/Application Support/Lensed"
    assert lenslib.shown(lenslib.user_root(lenslib.LINUX, env.get)) == "/data/a/lensed"
    assert lenslib.shown(lenslib.user_root(lenslib.LINUX, {"HOME": "/home/me/u", "XDG_DATA_HOME": "data"}.get)) == "/home/me/u/.local/share/lensed"
    for os_name in (lenslib.WINDOWS, lenslib.MACOS, lenslib.LINUX):
        assert lenslib.user_root(os_name, {}.get) is None
    assert lenslib.split_lens_path("/a/b:/c;d: :/e", lenslib.LINUX) == [Path("/a/b"), Path("/c;d"), Path("/e")]


def test_a_missing_pack_is_refused_by_name(tmp_path):
    library = _library(_env(tmp_path))
    with pytest.raises(lenslib.LibraryError) as caught:
        library.resolve("pack:example.anamorphic-a/anamorphic-a.50mm.json")
    assert str(caught.value) == (
        "lens pack example.anamorphic-a is not installed (lens anamorphic-a.50mm.json). Install it, or add its folder to LENSED_LENS_PATH."
    )


def test_the_fixture_manifest_checks_clean():
    m = lenslib.Manifest.from_json((FIXTURE / FIXTURE_ID / lenslib.MANIFEST_FILE).read_text(encoding="utf-8"))
    assert m.check() == []
    assert m.lens("tessar.50mm.json")["file"] == "tessar-1902.50mm.json"


@needs_cli
def test_pack_list_matches_the_command_line(installed):
    env, user, studio = installed
    library = _library(env)
    rust = json.loads(_run(env, "pack", "list", "--json"))
    roots = [{"kind": r.kind, "path": lenslib.shown(r.path)} for r in library.roots.pack_roots()]
    assert {"roots": roots, "packs": [p.to_json() for p in library.packs()]} == rust
    assert [p["shadowed"] for p in rust["packs"] if "shadowed" in p] == [True]
    assert rust["packs"][0]["root"] == "studio"


@needs_cli
def test_lenses_and_menu_match_the_command_line(installed):
    env, user, studio = installed
    library = _library(env)
    rust = json.loads(_run(env, "lenses", "--json"))
    python = [{"ref": e.reference, "title": e.title, "path": lenslib.shown(e.path), "root": e.root.kind, "pack": e.pack, "hash": e.hash, "error": e.error} for e in library.lenses()]
    # A file that is not valid JSON or not a rig carries the reader's own message; both name the same files.
    assert [{**l, "error": l["error"] is not None} for l in python] == [{**l, "error": l["error"] is not None} for l in rust["lenses"]]
    assert {l["ref"] for l in rust["lenses"]} == {f"pack:{FIXTURE_ID}/tessar-1902.50mm.json", "user:mine/my-dgauss.lens.json", "user:notes.json"}
    menu = json.loads(_run(env, "lenses", "--menu", "--json"))
    assert library.menu() == menu["menu"]
    assert [m["label"] for m in menu["menu"]][0] == "Lensed Test Fixture  |  Tessar 50mm f/5.5"


@needs_cli
def test_references_resolve_as_the_command_line_resolves_them(installed):
    env, user, studio = installed
    library = _library(env)
    reference, path, root, pack = library.resolve(f"pack:{FIXTURE_ID}/tessar.50mm.json")
    assert reference == f"pack:{FIXTURE_ID}/tessar-1902.50mm.json"
    assert root.kind == "studio" and lenslib.shown(path).startswith(lenslib.shown(studio))
    assert pack == {"id": FIXTURE_ID, "name": "Lensed Test Fixture", "version": "1.0.0"}
    assert library.resolve("user:mine/my-dgauss.lens.json")[1] == user / "lenses" / "mine" / "my-dgauss.lens.json"
    with pytest.raises(lenslib.LibraryError) as caught:
        library.resolve(f"pack:{FIXTURE_ID}/missing.json")
    assert caught.value.kind == "LensNotInPack"
    shutil.rmtree(studio / "packs" / FIXTURE_ID)
    assert _library(env).resolve(f"pack:{FIXTURE_ID}/tessar-1902.50mm.json")[2].kind == "user"


@needs_cli
def test_gallery_previews_come_from_the_pack(installed):
    env, user, studio = installed
    shutil.rmtree(studio / "packs" / FIXTURE_ID)
    library = _library(env)
    entry = next(e for e in library.gallery("v3") if e["ref"].startswith("pack:"))
    assert entry["thumb"] is True
    assert library.preview(entry["hash"], "v3") == user / "packs" / FIXTURE_ID / "previews" / "v3" / f"{entry['hash']}.webp"
    mine = next(e for e in library.gallery("v3") if e["ref"] == "user:mine/my-dgauss.lens.json")
    assert mine["thumb"] is False
    assert library.preview_store(mine["hash"], "v3") == user / "thumbs" / "v3" / f"{mine['hash']}.webp"
