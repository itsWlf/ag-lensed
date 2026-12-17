"""Writes the release files of one platform from the build outputs of this checkout, and their SHA-256 list.

Usage: python tools/package.py <out dir> [--platform windows-x64|linux-x64|macos-arm64] [--target <rust target triple>]

Reads, when present:
  plugins/ofx/build/cmake/lensed.ofx.bundle         (plugins/ofx/test.ps1 or test.sh, or the CMake build)
  engine/target/release/lensed[.exe]                (cargo build --release -p lensed-cli)
  plugins/ae/build/lensed/                          (plugins/ae/build.ps1, Windows only)
  app/src-tauri/target/release/bundle/nsis/lensed_<app version>_x64-setup.exe  (npm run build in app/)
  app/src-tauri/target/release/bundle/macos/lensed.app  (npm run build -- --bundles app in app/, on macOS)

Writes into <out dir>, with <v> the version of engine/lensed-cli/Cargo.toml (on Linux the plugin binary and the command line stripped with strip --strip-unneeded):
  lensed-<v>-openfx-<platform>.zip    lensed.ofx.bundle/, LICENSE, NOTICE, THIRD_PARTY_NOTICES.txt
  lensed-<v>-nuke-<platform>.zip      lensed/ holding the Nuke panel files of plugins/nuke and lensed.ofx.bundle/, LICENSE, NOTICE, THIRD_PARTY_NOTICES.txt (Windows only)
  lensed-<v>-aftereffects-<platform>.zip  lensed/ without gallery previews, LICENSE, NOTICE, THIRD_PARTY_NOTICES.txt (Windows only)
  lensed-<v>-cli-<platform>.zip       lensed/ holding lensed[.exe], kernels/, lenses/ without gallery previews, LICENSE, NOTICE, THIRD_PARTY_NOTICES.txt
  lensed_<app version>_x64-setup.exe  the NSIS installer, copied, which installs LICENSE, NOTICE, and THIRD_PARTY_NOTICES.txt beside the app
  lensed_<app version>_aarch64.dmg    a disk image of the macOS app bundle, made with hdiutil
  lensed-<v>-desktop-THIRD_PARTY_NOTICES.txt  the third party notices the installer or disk image carries (app/src-tauri/pyenv-stage, tools/stage_python.py)
  SHA256SUMS-<platform>.txt           the SHA-256 of every file above, in the format sha256sum -c reads
A missing build output is skipped with a note, and the script exits nonzero when nothing was written.

The run is refused in a working copy whose lens files still carry the records of how they were made (`meta.fit`, `meta.lookalike`), which the public source set does not, and in one that holds a folder linking to a local lens collection.
It is also refused when the OpenFX bundle or the app's resource folder holds a lens file this checkout's own lenses/ does not.
A lens file that carries `meta.pack` (a lens of a separately licensed lens pack) in lenses/, the OpenFX bundle, or the app's resource folder refuses the run, with or without `--allow-private`.
`--allow-private` packages anyway, for a build that is not released.

A refused installer or disk image leaves the other release files written, and the script exits nonzero.
An installer or disk image is refused when the FFmpeg build of the Python it carries (PyAV's bundled libraries) carries GPL components, unless `--gpl-ffmpeg` states that the release is knowingly distributed under GPL terms.
It is refused, with or without that flag, when that build carries nonfree components or reports no configuration, when tools/licenses lacks a license text the bundled libraries need, and when tools/notices.py does not name a bundled library or an enabled external library, and when the PyAV wheel carries no FFmpeg-SOURCE.txt (tools/build_pyav_lgpl.py); `--allow-private` lifts only these last three.
"""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "tools"))
from notices import ffmpeg_problems, ffmpeg_source_note, missing_texts, pyav_entries, pyav_libs, rust_notices as notices, site_packages, unnamed_options  # noqa: E402
ENGINE = REPO / "engine"
BUNDLE = REPO / "plugins" / "ofx" / "build" / "cmake" / "lensed.ofx.bundle"
AFTER_EFFECTS = REPO / "plugins" / "ae" / "build" / "lensed"
NSIS = REPO / "app" / "src-tauri" / "target" / "release" / "bundle" / "nsis"
NUKE_FILES = ["lensed_nuke.py", "lensed_nuke_build.py", "lensed_nuke_lights.py", "lensed_nuke_tabs.py", "lensed_nuke_condition.py", "lensed_nuke_focus.py", "lensed_condition.py", "lensed_depth_split.py", "lensed_rig.py", "lensed_link.py", "lensed_rig_data.json", "menu.py", "lensed.png"]
STAMP = (1980, 1, 1, 0, 0, 0)
# Folders of a working copy that link to a local lens collection, which no release file carries.
COLLECTIONS = {"p2p", "anamorphic-patents"}
# The app's resource folder, whose lenses the installer packs.
APP_RESOURCES = REPO / "app" / "src-tauri" / "target" / "release" / "repo"
# The macOS app bundle (npm run build -- --bundles app in app/).
MAC_APP = REPO / "app" / "src-tauri" / "target" / "release" / "bundle" / "macos" / "lensed.app"
# The Python installations an installer or disk image is made from: the staged one, and its copies in the app's resources and the macOS app bundle.
APP_PYTHONS = [REPO / "app" / "src-tauri" / "pyenv-stage" / "python", APP_RESOURCES / "host" / "py" / "python", MAC_APP / "Contents" / "Resources" / "repo" / "host" / "py" / "python"]


def app_version():
    return json.loads((REPO / "app" / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))["version"]


def lens_files(root):
    """The lens files under `root`, as paths relative to it, without the linked collection folders."""
    found = set()
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if not (Path(dirpath) == Path(root) and d in COLLECTIONS))
        for name in filenames:
            found.add((Path(dirpath) / name).relative_to(root).as_posix())
    return found


def private_lenses(root):
    """The lens files under `root` that mark a working copy the public source set is made from: a folder linking to a local lens collection, or a lens file that still carries the records of how it was made."""
    found = []
    for name in sorted(COLLECTIONS):
        if (Path(root) / name).exists():
            found.append(f"{name}/")
    for rel in sorted(lens_files(root)):
        if not rel.endswith(".json") or rel.startswith(".thumbs/"):
            continue
        try:
            meta = json.loads((Path(root) / rel).read_text(encoding="utf-8")).get("meta") or {}
        except (ValueError, OSError):
            continue
        if "fit" in meta or "lookalike" in meta:
            found.append(rel)
    return found


def pack_lenses(root):
    """The lens files under `root` that carry `meta.pack`, the stamp of a lens pack, as paths relative to it."""
    found = []
    if not Path(root).is_dir():
        return found
    for rel in sorted(lens_files(root)):
        if not rel.endswith(".json") or rel.startswith(".thumbs/"):
            continue
        try:
            doc = json.loads((Path(root) / rel).read_text(encoding="utf-8"))
        except (ValueError, OSError):
            continue
        if isinstance(doc, dict) and isinstance(doc.get("meta"), dict) and "pack" in doc["meta"]:
            found.append(rel)
    return found


def check_lenses(label, lenses, reference):
    """Exits when `lenses` holds a lens file the repository's own lens folder does not."""
    if not Path(lenses).is_dir():
        return
    extra = sorted(lens_files(lenses) - reference)
    if extra:
        sys.exit(f"{label} holds {len(extra)} lens files this repository's lenses/ does not, the first {extra[0]}")
    print(f"ok  {label}: every lens file is one of the repository's {len(reference)}")


def installer_problems(installations, gpl_ffmpeg=False, allow_private=False):
    """The reasons the installers made from `installations` may not be released: their FFmpeg build (ffmpeg_problems) and the license texts tools/licenses lacks."""
    problems = []
    for installation in installations:
        libs = pyav_libs(site_packages(installation)) if Path(installation).is_dir() else None
        if libs is None:
            continue
        problems += ffmpeg_problems(libs, allow_gpl=gpl_ffmpeg)
        missing = missing_texts(libs)
        if missing and not allow_private:
            problems.append(f"tools/licenses lacks license texts the libraries in {libs} need: {', '.join(missing)}")
        unnamed = [*pyav_entries(libs)[1], *unnamed_options(libs)]
        if unnamed and not allow_private:
            problems.append(f"tools/notices.py does not name the license of {', '.join(unnamed)} in {libs}")
        if not ffmpeg_source_note(libs) and not allow_private:
            problems.append(f"the PyAV wheel of {libs} carries no FFmpeg-SOURCE.txt naming the FFmpeg source, version, and configure line (tools/build_pyav_lgpl.py writes it)")
    return problems


def default_platform():
    machine = platform.machine().lower()
    if sys.platform == "win32":
        return "windows-x64"
    if sys.platform == "darwin":
        return "macos-arm64" if machine in ("arm64", "aarch64") else "macos-x64"
    return "linux-x64" if machine in ("x86_64", "amd64") else f"linux-{machine}"


def cargo_version(manifest):
    text = manifest.read_text(encoding="utf-8")
    return re.search(r'^version\s*=\s*"([^"]+)"', text, re.M).group(1)


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(line.split(": ", 1)[1] for line in out.splitlines() if line.startswith("host: "))


def add_bytes(archive, name, data, mode=0o644):
    info = zipfile.ZipInfo(name, date_time=STAMP)
    info.compress_type = zipfile.ZIP_DEFLATED
    info.external_attr = (0o100000 | mode) << 16
    archive.writestr(info, data)


def add_tree(archive, root, prefix, skip=(), read=Path.read_bytes):
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if d not in skip)
        for name in sorted(filenames):
            if name in (".DS_Store", "Thumbs.db"):
                continue
            path = Path(dirpath) / name
            # Executable bits survive extraction on macOS and Linux.
            add_bytes(archive, prefix + "/" + path.relative_to(root).as_posix(), read(path), path.stat().st_mode & 0o777 or 0o644)


def stripped(path):
    """The bytes of an ELF binary after strip --strip-unneeded, which removes its symbol table and debug sections and keeps its exported symbols."""
    with tempfile.TemporaryDirectory(prefix="lensed-strip-") as folder:
        copy = Path(folder) / path.name
        shutil.copyfile(path, copy)
        subprocess.run(["strip", "--strip-unneeded", str(copy)], check=True)
        return copy.read_bytes()


def release_bytes(plat):
    """The reader of a release file's bytes: on Linux the plugin binary and the command line are stripped, other files are read as they are."""
    if not plat.startswith("linux"):
        return Path.read_bytes
    return lambda path: stripped(path) if path.suffix == ".ofx" or path.name == "lensed" else path.read_bytes()


def add_legal(archive, prefix, third_party):
    for name in ("LICENSE", "NOTICE"):
        add_bytes(archive, prefix + name, (REPO / name).read_bytes())
    add_bytes(archive, prefix + "THIRD_PARTY_NOTICES.txt", third_party.encode("utf-8"))


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--platform", default=default_platform())
    parser.add_argument("--target", default=None)
    parser.add_argument("--allow-private", action="store_true", help="package from a working copy whose lens folder is not the public source set, for a build that is not released")
    parser.add_argument("--gpl-ffmpeg", action="store_true", help="package an installer whose FFmpeg build carries GPL components, as a release distributed under GPL terms")
    args = parser.parse_args()
    target = args.target or host_target()

    # A release is built from the public source set, whose lens files carry no record of how they were made.
    private = private_lenses(REPO / "lenses")
    if private and not args.allow_private:
        sys.exit(
            f"{len(private)} of this checkout's lens entries are not in the public source set, the first {private[0]}: "
            "export the public set and run this there, or pass --allow-private for a build that is not released"
        )

    # No release file carries a lens of a lens pack (meta.pack), which is licensed separately; --allow-private does not lift this.
    for label, folder in [("lenses/", REPO / "lenses"), ("the OpenFX bundle", BUNDLE / "Contents" / "Resources" / "lenses"), ("the app's resources", APP_RESOURCES / "lenses"), ("the After Effects plugin", AFTER_EFFECTS / "Resources" / "lenses")]:
        packed = pack_lenses(folder)
        if packed:
            sys.exit(f"{label} holds {len(packed)} lens files of a lens pack (meta.pack), the first {packed[0]}; lens packs are never packaged")

    # Every lens file a release file carries is one of this checkout's own, never one of a linked collection folder.
    reference = lens_files(REPO / "lenses")
    check_lenses("the OpenFX bundle", BUNDLE / "Contents" / "Resources" / "lenses", reference)
    check_lenses("the app's resources", APP_RESOURCES / "lenses", reference)
    check_lenses("the After Effects plugin", AFTER_EFFECTS / "Resources" / "lenses", reference)
    check_lenses("the macOS app bundle", MAC_APP / "Contents" / "Resources" / "repo" / "lenses", reference)
    plat = args.platform
    # An installer or disk image carries the staged Python, whose FFmpeg build and license texts are checked before anything is written.
    # The bundle folder keeps the installers of earlier versions, which are not packaged.
    installers = sorted(NSIS.glob(f"lensed_{app_version()}_*-setup.exe")) if NSIS.is_dir() else []
    disk_image = MAC_APP.is_dir() and plat.startswith("macos")
    refused = []
    if installers or disk_image:
        refused = installer_problems(APP_PYTHONS, args.gpl_ffmpeg, args.allow_private)
        if refused:
            # The other release files carry no Python, so they are still written; the run ends nonzero.
            installers, disk_image = [], False
        elif args.gpl_ffmpeg:
            print("note: --gpl-ffmpeg: the installer's FFmpeg build carries GPL components")
    version = cargo_version(ENGINE / "lensed-cli" / "Cargo.toml")
    args.out.mkdir(parents=True, exist_ok=True)
    written = []
    openfx_license = REPO / "plugins" / "ofx" / "third_party" / "openfx" / "LICENSE"
    openfx_section = "OpenFX headers (plugins/ofx/third_party/openfx), BSD 3-Clause\n\n" + openfx_license.read_text(encoding="utf-8").strip()

    read = release_bytes(plat)
    if BUNDLE.is_dir():
        ffi_notices = notices("lensed-ffi", "the Lensed OpenFX plugin", target, [openfx_section])
        path = args.out / f"lensed-{version}-openfx-{plat}.zip"
        with zipfile.ZipFile(path, "w") as z:
            add_tree(z, BUNDLE, "lensed.ofx.bundle", read=read)
            add_legal(z, "", ffi_notices)
        written.append(path)
        if plat.startswith("windows"):
            path = args.out / f"lensed-{version}-nuke-{plat}.zip"
            with zipfile.ZipFile(path, "w") as z:
                for name in NUKE_FILES:
                    add_bytes(z, "lensed/" + name, (REPO / "plugins" / "nuke" / name).read_bytes())
                add_tree(z, BUNDLE, "lensed/lensed.ofx.bundle", read=read)
                add_legal(z, "lensed/", ffi_notices)
            written.append(path)
    else:
        print(f"note: no OpenFX bundle at {BUNDLE}")

    exe = ENGINE / "target" / "release" / ("lensed.exe" if plat.startswith("windows") else "lensed")
    if exe.is_file():
        path = args.out / f"lensed-{version}-cli-{plat}.zip"
        with zipfile.ZipFile(path, "w") as z:
            add_bytes(z, "lensed/" + exe.name, read(exe), 0o755)
            add_tree(z, REPO / "kernels", "lensed/kernels")
            add_tree(z, REPO / "lenses", "lensed/lenses", skip={".thumbs", *COLLECTIONS})
            add_legal(z, "lensed/", notices("lensed-cli", "the Lensed command line", target))
        written.append(path)
    else:
        print(f"note: no command line at {exe}")

    if plat.startswith("windows"):
        if AFTER_EFFECTS.is_dir():
            path = args.out / f"lensed-{version}-aftereffects-{plat}.zip"
            with zipfile.ZipFile(path, "w") as z:
                add_tree(z, AFTER_EFFECTS, "lensed", skip={".thumbs"})
                add_legal(z, "", notices("lensed-ae", "the Lensed After Effects plugin", target, cwd=REPO / "plugins" / "ae"))
            written.append(path)
        else:
            print(f"note: no After Effects plugin at {AFTER_EFFECTS}")

    for installer in installers:
        dest = args.out / installer.name
        shutil.copyfile(installer, dest)
        written.append(dest)
    if disk_image:
        # hdiutil makes the disk image from the app bundle, without the Finder scripting of the bundler's own dmg step.
        dest = args.out / f"lensed_{app_version()}_{'aarch64' if plat.endswith('arm64') else 'x64'}.dmg"
        dest.unlink(missing_ok=True)
        subprocess.run(["hdiutil", "create", "-volname", "lensed", "-srcfolder", str(MAC_APP), "-fs", "HFS+", "-format", "UDZO", "-ov", str(dest)], check=True)
        installers.append(dest)
        written.append(dest)
    app_notices = REPO / "app" / "src-tauri" / "pyenv-stage" / "THIRD_PARTY_NOTICES.txt"
    if installers:
        if not app_notices.is_file() or app_notices.stat().st_size < 1000:
            sys.exit(f"the installer was built without the app's third party notices at {app_notices}: run tools/stage_python.py before the app build")
        dest = args.out / f"lensed-{version}-desktop-THIRD_PARTY_NOTICES.txt"
        shutil.copyfile(app_notices, dest)
        written.append(dest)
    if plat.startswith("windows") and not installers and not refused:
        print(f"note: no NSIS installer of version {app_version()} under {NSIS}")

    refusal = "the installer is not packaged:\n  " + "\n  ".join(refused)
    if not written:
        sys.exit(refusal if refused else "nothing to package")
    sums = args.out / f"SHA256SUMS-{plat}.txt"
    lines = [f"{sha256(p)}  {p.name}" for p in written]
    sums.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    for p, line in zip(written, lines):
        print(f"{p.stat().st_size:>12}  {line}")
    print(f"wrote {sums}")
    if refused:
        sys.exit(refusal)


if __name__ == "__main__":
    main()
