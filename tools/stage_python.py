"""Stages the Python interpreter and the sidecar's packages that the desktop app's installer carries.

Usage: python tools/stage_python.py [dest] [--pyav-wheel <wheel>]   (default dest app/src-tauri/pyenv-stage/python)

Run it with the Python 3.12 the app should carry: it copies that installation (sys.base_prefix) to dest, leaving out its site packages, scripts, headers, documentation, tests, and Tk.
On macOS that Python is a relocatable build, such as the one `uv python install 3.12` installs, since the copy runs from inside the app bundle.
It then installs the packages of host/py/uv.lock without the dev group into the copy with uv (uv export, then uv pip install).
`--pyav-wheel` installs the PyAV wheel given (tools/build_pyav_lgpl.py) in place of the locked PyAV, whose FFmpeg build carries GPL components that tools/package.py refuses.
The copy runs from any folder: python.exe finds its standard library beside itself, and no file names the source installation.
On macOS the copy's _sysconfigdata files name the build prefix /install in place of the source installation's folder, and libpython's install name is @rpath/libpython3.12.dylib, re-signed ad hoc (relocate_macos).
After installing, it removes the scripts the install wrote, each package's direct_url.json, and their lines in the packages' RECORD files.
The script then imports every sidecar package with the copy, isolated from the environment and writing no bytecode, and removes every __pycache__ folder of the copy.
It writes the app's third party notices to THIRD_PARTY_NOTICES.txt beside the copy (tools/notices.py), which the installer carries.
It ends by failing when a file of the copy or the notices holds the path of the copy, of the source installation, or of the PyAV wheel, as text or as UTF-16, with either slash direction, in any letter case.
"""

import argparse
import csv
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
HOST_PY = REPO / "host" / "py"
DEFAULT_DEST = REPO / "app" / "src-tauri" / "pyenv-stage" / "python"

# Top level folders of the installation the sidecar does not run.
SKIP_TOP = {"scripts", "doc", "tools", "include", "libs", "tcl", "share"}
# Folders under Lib the sidecar does not run.
SKIP_LIB = {"site-packages", "test", "idlelib", "tkinter", "turtledemo", "ensurepip", "venv"}
# Files of the installation the sidecar does not run.
SKIP_FILES = {"pyvenv.cfg", "externally-managed", "_tkinter.pyd", "tcl86t.dll", "tk86t.dll", "pythonw.exe"}
# Folders under lib of a macOS or Linux installation that hold Tcl and Tk, by name prefix.
SKIP_UNIX_LIB = ("tcl", "tk", "itcl", "thread", "tdbc", "sqlite3.")
# The prefix python-build-standalone builds with, which the copy's _sysconfigdata files name in place of the source installation's folder.
BUILD_PREFIX = "/install"
# The packages the sidecar imports, by import name.
IMPORTS = ["numpy", "scipy", "OpenImageIO", "pxr.Usd", "av", "PyOpenColorIO"]


def stdlib(root):
    """The standard library folder of an installation: Lib on Windows, lib/python3.12 elsewhere."""
    return Path(root) / "Lib" if os.name == "nt" else Path(root) / "lib" / f"python{sys.version_info[0]}.{sys.version_info[1]}"


def ignore(src, names):
    here = Path(src).resolve()
    base = Path(sys.base_prefix).resolve()
    skipped = set()
    for name in names:
        low = name.lower()
        if low == "__pycache__" or low in SKIP_FILES:
            skipped.add(name)
        elif here == base and low in SKIP_TOP:
            skipped.add(name)
        elif here == stdlib(base).resolve() and low in SKIP_LIB:
            skipped.add(name)
        elif here == base / "lib" and os.name != "nt" and low.startswith(SKIP_UNIX_LIB):
            skipped.add(name)
    return skipped


def scripts_folder(root):
    """The folder an install writes console scripts to: Scripts on Windows, bin elsewhere."""
    return Path(root) / "Scripts" if os.name == "nt" else Path(root) / "bin"


def remove_installed(site, paths):
    """Deletes installed files and drops their lines from the RECORD file of every dist-info folder under site."""
    site = Path(site)
    gone = {os.path.normcase(os.path.abspath(p)) for p in paths}
    for path in paths:
        Path(path).unlink()
    for record in site.glob("*.dist-info/RECORD"):
        lines = record.read_text(encoding="utf-8").splitlines(keepends=True)
        kept = [line for line in lines if not line.strip() or os.path.normcase(os.path.abspath(site / next(csv.reader([line]))[0])) not in gone]
        if len(kept) != len(lines):
            record.write_text("".join(kept), encoding="utf-8", newline="")


def remove_direct_urls(site):
    """Removes the direct_url.json of every dist-info folder under site, which names the local file a package was installed from."""
    found = sorted(Path(site).glob("*.dist-info/direct_url.json"))
    remove_installed(site, found)
    return found


def remove_bytecode(root):
    """Removes every __pycache__ folder under root."""
    found = sorted((p for p in Path(root).rglob("*") if p.is_dir() and p.name.lower() == "__pycache__"), key=lambda p: len(p.parts), reverse=True)
    for folder in found:
        shutil.rmtree(folder)
    return found


def path_forms(paths):
    """The byte strings that spell each path: both slash directions, lowercased, in UTF-8 and UTF-16 little endian."""
    forms = set()
    for path in paths:
        text = str(path)
        for spelled in (text, text.replace("\\", "/"), text.replace("/", "\\")):
            forms.add(spelled.lower().encode("utf-8"))
            forms.add(spelled.lower().encode("utf-16-le"))
    return sorted(forms)


def path_leaks(files, paths):
    """The files among files whose bytes, lowercased, hold any spelling of any of paths."""
    forms = path_forms(paths)
    leaks = []
    for file in files:
        data = Path(file).read_bytes().lower()
        if any(form in data for form in forms):
            leaks.append(Path(file))
    return leaks


def relocate_macos(dest, base):
    """Replaces the source installation's folder in the copy's _sysconfigdata files with BUILD_PREFIX, and sets libpython's install name to @rpath with an ad hoc signature."""
    base = str(Path(base).resolve())
    for data in sorted(stdlib(dest).glob("_sysconfigdata_*.py")):
        text = data.read_text(encoding="utf-8")
        if base in text:
            data.write_text(text.replace(base, BUILD_PREFIX), encoding="utf-8", newline="\n")
            print(f"replaced {base} with {BUILD_PREFIX} in {data.name}", flush=True)
    for lib in sorted((Path(dest) / "lib").glob("libpython*.dylib")):
        if lib.is_symlink():
            continue
        run(["install_name_tool", "-id", f"@rpath/{lib.name}", str(lib)])
        run(["codesign", "--force", "--sign", "-", str(lib)])


def run(args, **kw):
    print("+ " + " ".join(str(a) for a in args), flush=True)
    return subprocess.run(args, check=True, **kw)


def main():
    if sys.version_info[:2] != (3, 12):
        sys.exit(f"host/py requires Python 3.12; this is {sys.version.split()[0]}")
    parser = argparse.ArgumentParser()
    parser.add_argument("dest", type=Path, nargs="?", default=DEFAULT_DEST)
    parser.add_argument("--pyav-wheel", type=Path, default=None, help="a PyAV wheel installed in place of the locked PyAV")
    args = parser.parse_args()
    dest = args.dest.resolve()
    wheel = args.pyav_wheel.resolve() if args.pyav_wheel else None
    if wheel is not None and not wheel.is_file():
        sys.exit(f"no PyAV wheel at {wheel}")
    if dest.exists():
        shutil.rmtree(dest)
    print(f"copying {sys.base_prefix} to {dest}", flush=True)
    shutil.copytree(sys.base_prefix, dest, ignore=ignore)
    (stdlib(dest) / "site-packages").mkdir(parents=True, exist_ok=True)
    if sys.platform == "darwin":
        relocate_macos(dest, sys.base_prefix)

    exe = dest / ("python.exe" if os.name == "nt" else "bin/python3")
    scripts = scripts_folder(dest)
    before = set(scripts.iterdir()) if scripts.is_dir() else set()
    with tempfile.TemporaryDirectory() as tmp:
        reqs = Path(tmp) / "requirements.txt"
        run(["uv", "export", "--frozen", "--no-dev", "--no-hashes", "--no-emit-project", "--format", "requirements-txt", "--output-file", str(reqs)], cwd=HOST_PY)
        if wheel is not None:
            # The locked PyAV line is replaced by the wheel's path.
            lines = reqs.read_text(encoding="utf-8").splitlines()
            reqs.write_text("\n".join([line for line in lines if not line.startswith("av==")] + [str(wheel)]) + "\n", encoding="utf-8")
        run(["uv", "pip", "install", "--python", str(exe), "--break-system-packages", "--link-mode", "copy", "--no-deps", "-r", str(reqs)], cwd=tmp)

    site = stdlib(dest) / "site-packages"
    # The console scripts the install wrote name the copy's interpreter by its full path.
    added = sorted(p for p in (scripts.iterdir() if scripts.is_dir() else []) if p not in before and p.is_file())
    remove_installed(site, added)
    print(f"removed {len(added)} installed scripts", flush=True)
    removed = remove_direct_urls(site)
    print(f"removed {len(removed)} direct_url.json files", flush=True)

    # Isolated from PYTHONPATH, the user site, and the current folder, so only the copy's own packages count.
    code = "import sys, importlib; [importlib.import_module(m) for m in sys.argv[1:]]; print(sys.version.split()[0], sys.prefix)"
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("PYTHON")}
    run([str(exe), "-I", "-B", "-c", code, *IMPORTS], cwd=tempfile.gettempdir(), env=env)
    print(f"removed {len(remove_bytecode(dest))} __pycache__ folders", flush=True)
    size = sum(f.stat().st_size for f in dest.rglob("*") if f.is_file())
    print(f"staged {dest}, {size / 1e6:.1f} MB")
    sys.path.insert(0, str(REPO / "tools"))
    from notices import app_notices, host_target
    notices = dest.parent / "THIRD_PARTY_NOTICES.txt"
    notices.write_text(app_notices(dest, host_target()), encoding="utf-8", newline="\n")
    print(f"wrote {notices}")

    paths = [dest, Path(sys.base_prefix).resolve()] + ([wheel] if wheel is not None else [])
    leaks = path_leaks([f for f in dest.rglob("*") if f.is_file()] + [notices], paths)
    if leaks:
        names = "\n  ".join(str(f) for f in leaks[:10])
        sys.exit(f"{len(leaks)} staged files hold the path of {' or '.join(str(p) for p in paths)}, among them:\n  {names}")
    print("no staged file holds the path of the copy, the source installation, or the wheel")


if __name__ == "__main__":
    main()
