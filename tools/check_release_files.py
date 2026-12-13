"""Reads the release files and checks that the lens files in them are this checkout's own.

Usage: python tools/check_release_files.py <files dir> [--lenses <dir>] [--installer-resources <dir>] [--gpl-ffmpeg]

Run in the public export, whose `lenses/` is the public set, after tools/package.py.
Every zip is read and each entry under a `lenses/` path is matched against that folder; an entry it does not hold fails the run.
The NSIS installer is read with 7-Zip when `7z` is on the path, and otherwise through the app's resource folder (`--installer-resources`, default app/src-tauri/target/release/repo).
The macOS disk image is read by mounting it with hdiutil, and otherwise through the same resource folder.
The FFmpeg libraries an installer or disk image carries (PyAV's av.libs or av/.dylibs) are read the same ways, and the file fails when their build carries nonfree components, reports no configuration, or carries GPL components (tools/notices.py ffmpeg_problems).
`--gpl-ffmpeg` passes a build with GPL components, for a release knowingly distributed under GPL terms.
The run prints one line per file and exits nonzero when a file fails.
"""

import argparse
import contextlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "tools"))
from notices import ffmpeg_problems, pyav_libs, site_packages  # noqa: E402
# A library file the PyAV wheel bundles, by its path inside a release file.
PYAV_LIB = re.compile(r"(^|/)(av\.libs|av/\.dylibs)/[^/]+$")
# Folders of a working copy that link to a local lens collection, which no release file carries.
COLLECTIONS = {"p2p", "anamorphic-patents"}


def reference(lenses):
    names = set()
    for dirpath, dirnames, filenames in os.walk(lenses):
        dirnames[:] = sorted(d for d in dirnames if not (Path(dirpath) == Path(lenses) and d in COLLECTIONS))
        for name in filenames:
            names.add((Path(dirpath) / name).relative_to(lenses).as_posix())
    return names


def lens_entries(paths):
    """The part after a `lenses/` folder of every path that lies under one."""
    out = set()
    for p in paths:
        parts = p.split("/")
        if "lenses" in parts:
            out.add("/".join(parts[parts.index("lenses") + 1:]))
    return {p for p in out if p}


def installer_paths(path):
    """The paths inside an NSIS installer, read with 7-Zip, or None when 7-Zip is not on the path."""
    seven = shutil.which("7z") or shutil.which("7za")
    if not seven:
        return None
    out = subprocess.run([seven, "l", "-ba", "-slt", str(path)], capture_output=True, text=True, check=True).stdout
    return [line[7:].replace("\\", "/") for line in out.splitlines() if line.startswith("Path = ")]


@contextlib.contextmanager
def mounted(path):
    """The mount folder of a macOS disk image, mounted read only with hdiutil, or None when hdiutil is not on the path."""
    hdiutil = shutil.which("hdiutil")
    if not hdiutil:
        yield None
        return
    with tempfile.TemporaryDirectory() as mount:
        subprocess.run([hdiutil, "attach", "-nobrowse", "-readonly", "-mountpoint", mount, str(path)], check=True, capture_output=True)
        try:
            yield Path(mount)
        finally:
            subprocess.run([hdiutil, "detach", mount], check=True, capture_output=True)


def disk_image_paths(path):
    """The paths inside a macOS disk image, read by mounting it with hdiutil, or None when hdiutil is not on the path."""
    with mounted(path) as mount:
        return None if mount is None else [p.relative_to(mount).as_posix() for p in mount.rglob("*") if p.is_file()]


def folder_libs(root):
    """The PyAV library folder under `root`: the resource folder's host/py/python first, else the first one found."""
    known = pyav_libs(site_packages(Path(root) / "host" / "py" / "python")) if (Path(root) / "host" / "py" / "python").is_dir() else None
    if known is not None:
        return known
    return next((p for p in sorted(Path(root).rglob("*")) if p.is_dir() and PYAV_LIB.search(p.as_posix() + "/x")), None)


@contextlib.contextmanager
def release_libs(path, resources):
    """The folder of the PyAV libraries a release file carries, read the way its lens paths are, or None when it carries none."""
    seven = shutil.which("7z") or shutil.which("7za")
    if path.suffix == ".exe" and seven:
        inside = [p for p in installer_paths(path) if PYAV_LIB.search(p)]
        if not inside:
            yield None
            return
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run([seven, "e", "-y", f"-o{tmp}", str(path), *inside], check=True, capture_output=True)
            yield Path(tmp)
        return
    if path.suffix == ".dmg":
        with mounted(path) as mount:
            if mount is not None:
                yield folder_libs(mount)
                return
    yield folder_libs(resources) if Path(resources).is_dir() else None


def report_ffmpeg(label, libs, allow_gpl):
    if libs is None:
        print(f"ok    {label}: carries no FFmpeg libraries")
        return True
    problems = ffmpeg_problems(libs, allow_gpl=allow_gpl)
    for problem in problems:
        print(f"FAIL  {label}: {problem}")
    if not problems:
        print(f"ok    {label}: FFmpeg build" + (" with GPL components, passed by --gpl-ffmpeg" if allow_gpl else " without GPL or nonfree components"))
    return not problems


def report(label, found, allowed):
    extra = sorted(found - allowed)
    if extra:
        print(f"FAIL  {label}: {len(extra)} lens files are not in the lens folder, the first {extra[0]}")
        return False
    print(f"ok    {label}: {len(found)} lens files, every one of the lens folder's")
    return True


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("files", type=Path)
    parser.add_argument("--lenses", type=Path, default=REPO / "lenses")
    parser.add_argument("--installer-resources", type=Path, default=REPO / "app" / "src-tauri" / "target" / "release" / "repo")
    parser.add_argument("--gpl-ffmpeg", action="store_true", help="pass an installer whose FFmpeg build carries GPL components, for a release distributed under GPL terms")
    args = parser.parse_args()

    allowed = reference(args.lenses)
    if not allowed:
        sys.exit(f"{args.lenses} holds no lens files")
    print(f"lens folder {args.lenses}: {len(allowed)} files")
    ok = True
    checked = 0
    for path in sorted(args.files.iterdir()):
        if path.suffix == ".zip":
            with zipfile.ZipFile(path) as z:
                ok &= report(path.name, lens_entries(z.namelist()), allowed)
            checked += 1
        elif path.suffix in (".exe", ".dmg"):
            inside = installer_paths(path) if path.suffix == ".exe" else disk_image_paths(path)
            if inside is None:
                found = lens_entries(
                    p.relative_to(args.installer_resources).as_posix()
                    for p in args.installer_resources.rglob("*") if p.is_file()
                )
                ok &= report(f"{path.name} (through {args.installer_resources})", found, allowed)
            else:
                ok &= report(path.name, lens_entries(inside), allowed)
            with release_libs(path, args.installer_resources) as libs:
                ok &= report_ffmpeg(path.name, libs, args.gpl_ffmpeg)
            checked += 1
    if not checked:
        sys.exit(f"no release files in {args.files}")
    if not ok:
        sys.exit("a release file holds a lens file the lens folder does not, or an FFmpeg build it may not carry")
    print(f"checked {checked} release files")


if __name__ == "__main__":
    main()
