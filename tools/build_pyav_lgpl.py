"""Builds the PyAV wheel the desktop app carries: a minimal FFmpeg with no GPL components, built from its source release, and PyAV built against it, with the FFmpeg libraries inside the wheel.

Usage: python tools/build_pyav_lgpl.py <inputs dir> <work dir> <out dir> [--msys <MSYS2 folder>] [--jobs N]

Run it on Windows x64 with the Python 3.12 the app carries, the Microsoft C++ build tools, and MSYS2 with gcc, nasm, meson, ninja, pkgconf, make, diffutils, and dlltool in its MINGW64 environment (--msys).
Run it on macOS arm64 with the Python 3.12 the app carries, the Xcode command line tools, and nasm, meson, ninja, and pkg-config on PATH.
`<inputs dir>` holds the files of PINNED and of the platform's entry in PINNED_PLATFORM; each is found by its name anywhere under the folder and checked against its SHA-256.
`<work dir>` must be new or empty: each source is unpacked into its own folder there, and the builds and the virtual environments are made there.
dav1d is built as a static library with meson (DAV1D_OPTIONS) and FFmpeg as shared libraries with FFMPEG_CONFIGURE, both by MSYS2's MINGW64 gcc, with the GCC runtime and winpthreads linked statically; FFmpeg's build writes MSVC import libraries with dlltool.
On macOS both are built by clang for MACOS_DEPLOYMENT_TARGET, FFmpeg with macos_configure(): pthreads in place of w32threads and the install names @rpath/<library>.
PyAV is built with MSVC against the FFmpeg build.
The build environment takes setuptools from the Python installation (setuptools 78 or newer) on Windows and from the inputs folder on macOS, and Cython from the inputs folder, with no package index.
The wheel is PyAV's bdist_wheel output with the FFmpeg DLLs added under `av.libs/`, a statement of the FFmpeg source, version, configure line, and license added to the wheel's license files as FFmpeg-SOURCE.txt, and two lines added at the top of `av/__init__.py` that add `av.libs` to the DLL search path (os.add_dll_directory).
On macOS the wheel carries the FFmpeg libraries under `av/.dylibs/`, each with the run path @loader_path, and each extension module loses its debug map (strip -S -x) and gets the run path of that folder relative to itself; every changed file is signed again ad hoc.
The run refuses an FFmpeg DLL that imports a DLL other than its siblings and the ones in the Windows system folder, and an FFmpeg dylib that loads a library other than its siblings and the ones in /usr/lib and /System/Library.
It then installs the wheel into a new environment with no FFmpeg on PATH, imports it, and refuses the wheel when its FFmpeg build carries GPL or nonfree components (tools/notices.py ffmpeg_problems).
"""

import argparse
import base64
import csv
import hashlib
import io
import os
import shutil
import struct
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "tools"))
from notices import ffmpeg_build, ffmpeg_problems  # noqa: E402

PINNED = {
    "ffmpeg": {
        "file": "ffmpeg-9.1.tar.xz",
        "url": "https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz",
        "sha256": "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433",
    },
    "dav1d": {
        "file": "dav1d-1.5.5.tar.xz",
        "url": "https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz",
        "sha256": "ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e",
    },
    "pyav": {
        "file": "av-19.0.2.tar.gz",
        "url": "https://files.pythonhosted.org/packages/23/01/76b6bf563fe907597cf58f10d10168e93fe588b6db9f2658db87e87efa7e/av-19.0.2.tar.gz",
        "sha256": "bebbc52598886480f4d861c575dc2b020785d6c04e1308680ddcc545e1b94c66",
    },
}
# The inputs of one platform: the Cython wheel, and on macOS the setuptools wheel the build environment installs.
PINNED_PLATFORM = {
    "win32": {
        "cython": {
            "file": "cython-3.3.2-cp312-cp312-win_amd64.whl",
            "url": "https://pypi.org/project/Cython/3.3.2/#files",
            "sha256": "1fdb32187141db8bdbe172636d4892187b9115ccba425a39cf1fa5d9575ac86e",
        },
    },
    "darwin": {
        "cython": {
            "file": "cython-3.3.2-cp312-cp312-macosx_11_0_arm64.whl",
            "url": "https://files.pythonhosted.org/packages/8f/cb/6bdda74eea6227d231b8239f51ecc10fdc5ee1c9c311392c2284fdc6837d/cython-3.3.2-cp312-cp312-macosx_11_0_arm64.whl",
            "sha256": "087dd0dfd85a40f17f88befdd7a9448fcc7ed6689e70aae1ca003c7b87951138",
        },
        "setuptools": {
            "file": "setuptools-84.2.1-py3-none-any.whl",
            "url": "https://files.pythonhosted.org/packages/ef/55/6dc6d6bb953bdfc52519a0059592c52b6e3b8ad51cf8256dffceb55b0610/setuptools-84.2.1-py3-none-any.whl",
            "sha256": "ca140b45d5325a9478f880e351484f62fef15f336462e449ca0c03c873d589c2",
        },
    },
}
# The oldest macOS the libraries and the extension modules load on.
MACOS_DEPLOYMENT_TARGET = "11.0"
DAV1D_OPTIONS = ["--buildtype=release", "--default-library=static", "-Denable_tools=false", "-Denable_tests=false", "-Denable_examples=false", "-Denable_docs=false"]
# The components the sidecar reads (host/py/lensed_host/video.py) and the encoders and muxers its tests write with; everything else is off.
DECODERS = ["h264", "hevc", "prores", "dnxhd", "vp8", "vp9", "libdav1d", "mpeg1video", "mpeg2video", "mpeg4", "mjpeg", "cfhd", "v210", "rawvideo", "ffv1",
            "aac", "pcm_s16le", "pcm_s16be", "pcm_s24le", "pcm_s24be", "pcm_s32le", "pcm_f32le"]
ENCODERS = ["ffv1", "prores_ks", "mpeg4"]
PARSERS = ["h264", "hevc", "mpeg4video", "mpegvideo", "vp8", "vp9", "av1", "mjpeg", "dnxhd", "aac"]
DEMUXERS = ["mov", "matroska", "mxf", "avi"]
MUXERS = ["mov", "matroska"]
FILTERS = ["buffer", "buffersink", "abuffer", "abuffersink", "format", "aformat", "null", "anull", "scale", "aresample"]
FFMPEG_CONFIGURE = [
    "--enable-shared", "--disable-static", "--disable-programs", "--disable-doc",
    "--disable-autodetect", "--disable-everything", "--disable-network", "--enable-w32threads",
    "--enable-libdav1d",
    "--enable-decoder=" + ",".join(DECODERS), "--enable-encoder=" + ",".join(ENCODERS), "--enable-parser=" + ",".join(PARSERS),
    "--enable-demuxer=" + ",".join(DEMUXERS), "--enable-muxer=" + ",".join(MUXERS), "--enable-filter=" + ",".join(FILTERS),
    "--enable-protocol=file",
    "--pkg-config-flags=--static", "--extra-ldflags=-static-libgcc -static",
]


def macos_configure():
    """FFMPEG_CONFIGURE for macOS: pthreads in place of w32threads, no static GCC runtime, and the install names @rpath/<library>."""
    swapped = ["--enable-pthreads" if a == "--enable-w32threads" else a for a in FFMPEG_CONFIGURE if not a.startswith("--extra-ldflags=")]
    return swapped + ["--install-name-dir=@rpath"]


# FFmpeg is configured with the prefix /ffmpeg and installed under the stage folder (DESTDIR), so the configure line it stores names no build machine folder.
BUILD_SH = """set -eu
STAGE="$(cygpath -u "$1")"; DAV1D="$(cygpath -u "$2")"; FFMPEG="$(cygpath -u "$3")"; JOBS="$4"; shift 4
mkdir -p "$STAGE"
gcc -dumpfullversion > "$STAGE/gcc-version"
cd "$DAV1D"
meson setup build --prefix="$STAGE/dav1d" --libdir=lib {dav1d}
ninja -C build -j "$JOBS" install
cd "$FFMPEG"
PKG_CONFIG_PATH="$STAGE/dav1d/lib/pkgconfig" ./configure --prefix=/ffmpeg "$@"
make -j "$JOBS"
make install DESTDIR="$STAGE"
"""
# The same build on macOS, with no path conversion; the compiler line is that of the system C compiler.
BUILD_SH_MACOS = """set -eu
STAGE="$1"; DAV1D="$2"; FFMPEG="$3"; JOBS="$4"; shift 4
mkdir -p "$STAGE"
cc --version | head -n 1 > "$STAGE/gcc-version"
cd "$DAV1D"
meson setup build --prefix="$STAGE/dav1d" --libdir=lib {dav1d}
ninja -C build -j "$JOBS" install
cd "$FFMPEG"
PKG_CONFIG_PATH="$STAGE/dav1d/lib/pkgconfig" ./configure --prefix=/ffmpeg "$@"
make -j "$JOBS"
make install DESTDIR="$STAGE"
"""
# The lines added at the top of av/__init__.py.
DLL_PATCH = (
    "import os as _os; _libs = _os.path.join(_os.path.dirname(_os.path.dirname(_os.path.abspath(__file__))), 'av.libs')  # FFmpeg DLLs bundled by tools/build_pyav_lgpl.py\n"
    "_libs_handle = _os.add_dll_directory(_libs) if hasattr(_os, 'add_dll_directory') and _os.path.isdir(_libs) else None\n"
)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def pins():
    """The pinned inputs of this platform."""
    return {**PINNED, **PINNED_PLATFORM[sys.platform]}


def find_inputs(folder):
    """The pinned files under `folder`, each checked against its SHA-256."""
    found = {}
    for key, pin in pins().items():
        matches = sorted(Path(folder).rglob(pin["file"]))
        if not matches:
            sys.exit(f"{pin['file']} is not under {folder} (from {pin['url']})")
        digest = sha256(matches[0])
        if digest != pin["sha256"]:
            sys.exit(f"{matches[0]} has SHA-256 {digest}, not the pinned {pin['sha256']}")
        print(f"ok  {pin['file']}  {digest}")
        found[key] = matches[0]
    return found


def unpack(archive, dest):
    """Unpacks a tar archive into the new folder `dest` and returns its single top folder."""
    dest.mkdir(parents=True)
    with tarfile.open(archive) as t:
        t.extractall(dest, filter="data")
    tops = list(dest.iterdir())
    return tops[0] if len(tops) == 1 and tops[0].is_dir() else dest


def run(args, **kw):
    print("+ " + " ".join(str(a) for a in args), flush=True)
    subprocess.run([str(a) for a in args], check=True, **kw)


def venv_python(venv):
    return Path(venv) / "Scripts" / "python.exe" if sys.platform == "win32" else Path(venv) / "bin" / "python"


def build_ffmpeg(msys, work, dav1d, ffmpeg, jobs):
    """Builds dav1d and FFmpeg under work/stage with MSYS2's MINGW64 toolchain and returns the FFmpeg folder and the gcc version."""
    stage = work / "stage"
    script = work / "build_ffmpeg.sh"
    script.write_text(BUILD_SH.format(dav1d=" ".join(DAV1D_OPTIONS)), encoding="utf-8", newline="\n")
    env = {**os.environ, "MSYSTEM": "MINGW64", "CHERE_INVOKING": "1"}
    bash = Path(msys) / "usr" / "bin" / "bash.exe"
    run([bash, "-lc", 'exec sh "$(cygpath -u "$0")" "$@"', script, stage, dav1d, ffmpeg, jobs, *FFMPEG_CONFIGURE], cwd=work, env=env)
    gcc = (stage / "gcc-version").read_text(encoding="utf-8").strip()
    return stage / "ffmpeg", gcc


def build_ffmpeg_macos(work, dav1d, ffmpeg, jobs):
    """Builds dav1d and FFmpeg under work/stage with clang for MACOS_DEPLOYMENT_TARGET and returns the FFmpeg folder and the compiler version."""
    stage = work / "stage"
    script = work / "build_ffmpeg.sh"
    script.write_text(BUILD_SH_MACOS.format(dav1d=" ".join(DAV1D_OPTIONS)), encoding="utf-8", newline="\n")
    env = {**os.environ, "MACOSX_DEPLOYMENT_TARGET": MACOS_DEPLOYMENT_TARGET}
    run(["sh", script, stage, dav1d, ffmpeg, jobs, *macos_configure()], cwd=work, env=env)
    cc = (stage / "gcc-version").read_text(encoding="utf-8").strip()
    return stage / "ffmpeg", cc


def macho_loads(path):
    """The install name and the libraries a Mach-O file loads, read with otool."""
    ident = subprocess.run(["otool", "-D", str(path)], check=True, capture_output=True, text=True).stdout.splitlines()[1:]
    lines = subprocess.run(["otool", "-L", str(path)], check=True, capture_output=True, text=True).stdout.splitlines()[1:]
    loads = [line.strip().split(" (compatibility")[0] for line in lines]
    return (ident[0].strip() if ident else None), [n for n in loads if not ident or n != ident[0].strip()]


def macos_dylibs(lib):
    """The FFmpeg dylibs under `lib`, each file keyed by the name its install name gives it (libavcodec.63.dylib), which is the name the wheel carries it under."""
    found = {}
    for path in sorted(p for p in Path(lib).glob("lib*.dylib") if not p.is_symlink()):
        ident, _ = macho_loads(path)
        if ident is None or not ident.startswith("@rpath/"):
            sys.exit(f"{path.name} has the install name {ident}, not one under @rpath")
        found[ident.removeprefix("@rpath/")] = path
    return found


def check_dylibs(dylibs):
    """Exits when an FFmpeg dylib loads a library other than its siblings, by @rpath, and the ones in /usr/lib and /System/Library."""
    own = {f"@rpath/{name}" for name in dylibs}
    for name, path in dylibs.items():
        _, loads = macho_loads(path)
        foreign = [n for n in loads if n not in own and not n.startswith(("/usr/lib/", "/System/Library/"))]
        if foreign:
            sys.exit(f"{name} loads {', '.join(foreign)}, which is neither an FFmpeg library nor a macOS system library")
        print(f"ok  {name} loads {', '.join(loads)}")


def sign_adhoc(path):
    """Signs a Mach-O file again ad hoc, which a changed load command needs on arm64."""
    run(["codesign", "--force", "--sign", "-", path])


def pe_imports(path):
    """The DLL names a PE file imports, read from its import directory."""
    data = Path(path).read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    sections_count = struct.unpack_from("<H", data, pe + 6)[0]
    optional_size = struct.unpack_from("<H", data, pe + 20)[0]
    optional = pe + 24
    magic = struct.unpack_from("<H", data, optional)[0]
    directories = optional + (112 if magic == 0x20B else 96)
    import_rva = struct.unpack_from("<I", data, directories + 8)[0]
    sections = []
    for i in range(sections_count):
        s = optional + optional_size + 40 * i
        size, rva, raw_size, raw = struct.unpack_from("<IIII", data, s + 8)
        sections.append((rva, max(size, raw_size), raw))

    def offset(rva):
        return next(raw + rva - start for start, size, raw in sections if start <= rva < start + size)

    names = []
    at = offset(import_rva) if import_rva else None
    while at is not None:
        name_rva = struct.unpack_from("<I", data, at + 12)[0]
        if name_rva == 0:
            break
        start = offset(name_rva)
        names.append(data[start:data.index(b"\0", start)].decode("ascii"))
        at += 20
    return names


def check_imports(dlls):
    """Exits when an FFmpeg DLL imports a DLL other than its siblings and the ones in the Windows system folder."""
    system = Path(os.environ.get("SystemRoot", "C:/Windows")) / "System32"
    own = {d.name.lower() for d in dlls}
    for dll in dlls:
        imports = pe_imports(dll)
        foreign = [n for n in imports if n.lower() not in own and not n.lower().startswith("api-ms-win-") and not (system / n).is_file()]
        if foreign:
            sys.exit(f"{dll.name} imports {', '.join(foreign)}, which is neither an FFmpeg library nor a Windows system DLL")
        print(f"ok  {dll.name} imports {', '.join(imports)}")


def source_note(build, gcc):
    """The text of FFmpeg-SOURCE.txt: the FFmpeg and dav1d sources, the configure line, and the licenses they are used under."""
    ffmpeg, dav1d = PINNED["ffmpeg"], PINNED["dav1d"]
    if sys.platform == "darwin":
        return "\n".join([
            f"The FFmpeg libraries in av/.dylibs are FFmpeg 9.1, used under the {build['license']}.",
            f"Corresponding source: the FFmpeg 9.1 release, unmodified, {ffmpeg['url']} (SHA-256 {ffmpeg['sha256']}).",
            f"Configure line: {build['configuration']}",
            f"dav1d 1.5.5 (BSD-2-Clause) is linked statically into avcodec, built with meson {' '.join(DAV1D_OPTIONS)} from {dav1d['url']} (SHA-256 {dav1d['sha256']}).",
            f"The libraries are built for macOS {MACOS_DEPLOYMENT_TARGET} and later by {gcc}.",
            "tools/build_pyav_lgpl.py in the Lensed source repository reproduces this build.",
            "",
        ])
    return "\n".join([
        f"The FFmpeg libraries in av.libs are FFmpeg 9.1, used under the {build['license']}.",
        f"Corresponding source: the FFmpeg 9.1 release, unmodified, {ffmpeg['url']} (SHA-256 {ffmpeg['sha256']}).",
        f"Configure line: {build['configuration']}",
        f"dav1d 1.5.5 (BSD-2-Clause) is linked statically into avcodec, built with meson {' '.join(DAV1D_OPTIONS)} from {dav1d['url']} (SHA-256 {dav1d['sha256']}).",
        f"The GCC runtime library (libgcc) is linked statically into the FFmpeg libraries under the GCC Runtime Library Exception 3.1; the compiler is MSYS2 MINGW64 gcc {gcc}.",
        "mingw-w64 winpthreads (MIT and BSD-3-Clause) is linked statically into the FFmpeg libraries.",
        "tools/build_pyav_lgpl.py in the Lensed source repository reproduces this build.",
        "",
    ])


def record_line(name, data):
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
    return [name, f"sha256={digest}", str(len(data))]


def bundle(built, dlls, note, out):
    """Writes `built` to `out` with the FFmpeg DLLs under av.libs/, the source statement in the license files, and the DLL search path lines in av/__init__.py, with a new RECORD."""
    with zipfile.ZipFile(built) as src:
        names = src.namelist()
        record = next(n for n in names if n.endswith(".dist-info/RECORD"))
        info = record.rsplit("/", 1)[0]
        entries = {}
        for name in names:
            if name == record:
                continue
            data = src.read(name)
            if name == "av/__init__.py":
                data = DLL_PATCH.encode() + data
            entries[name] = data
    for dll in dlls:
        entries[f"av.libs/{dll.name}"] = dll.read_bytes()
    entries[f"{info}/licenses/FFmpeg-SOURCE.txt"] = note.encode("utf-8")
    rows = [record_line(n, d) for n, d in entries.items()] + [[record, "", ""]]
    text = io.StringIO()
    csv.writer(text, lineterminator="\n").writerows(rows)
    entries[record] = text.getvalue().encode()
    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as dst:
        for name, data in entries.items():
            dst.writestr(name, data)


def relink_macos(entries, dylibs, work):
    """Adds the FFmpeg dylibs under av/.dylibs/ with the run path @loader_path, and gives each extension module the run path of that folder, signing every changed file again ad hoc."""
    # strip -S -x removes the debug map of an extension module, which names the build folder of every object file.
    scratch = work / "relink"
    scratch.mkdir()
    for name, path in dylibs.items():
        target = scratch / name
        shutil.copyfile(path, target)
        run(["install_name_tool", "-add_rpath", "@loader_path", target])
        sign_adhoc(target)
        entries[f"av/.dylibs/{name}"] = target.read_bytes()
    for name in [n for n in entries if n.startswith("av/") and n.endswith(".so")]:
        target = scratch / name.replace("/", "__")
        target.write_bytes(entries[name])
        rpath = "@loader_path/" + os.path.relpath("av/.dylibs", os.path.dirname(name))
        run(["strip", "-S", "-x", target])
        run(["install_name_tool", "-add_rpath", rpath, target])
        sign_adhoc(target)
        entries[name] = target.read_bytes()


def bundle_macos(built, dylibs, note, out, work):
    """Writes `built` to `out` with the FFmpeg dylibs under av/.dylibs/, the run paths of relink_macos, and the source statement in the license files, with a new RECORD."""
    with zipfile.ZipFile(built) as src:
        names = src.namelist()
        record = next(n for n in names if n.endswith(".dist-info/RECORD"))
        info = record.rsplit("/", 1)[0]
        entries = {name: src.read(name) for name in names if name != record}
    relink_macos(entries, dylibs, work)
    entries[f"{info}/licenses/FFmpeg-SOURCE.txt"] = note.encode("utf-8")
    rows = [record_line(n, d) for n, d in entries.items()] + [[record, "", ""]]
    text = io.StringIO()
    csv.writer(text, lineterminator="\n").writerows(rows)
    entries[record] = text.getvalue().encode()
    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as dst:
        for name, data in entries.items():
            dst.writestr(name, data)


def check(wheel, work):
    """Installs the wheel into a new environment with no FFmpeg on PATH, imports it, and exits when its FFmpeg build may not be released."""
    venv = work / "check-venv"
    run([sys.executable, "-m", "venv", venv])
    run([venv_python(venv), "-m", "pip", "install", "--no-index", "--no-deps", wheel])
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("PYTHON", "DYLD_"))}
    if sys.platform == "win32":
        system = Path(os.environ.get("SystemRoot", "C:/Windows"))
        env["PATH"] = os.pathsep.join([str(system / "System32"), str(system)])
    else:
        env["PATH"] = "/usr/bin:/bin"
    code = "import av, sys; m = av._core.library_meta['libavcodec']; print(av.__version__, av.__file__); print(m['license']); print(m['configuration'])"
    run([venv_python(venv), "-I", "-c", code], cwd=work, env=env)
    if sys.platform == "win32":
        libs = venv / "Lib" / "site-packages" / "av.libs"
    else:
        libs = venv / "lib" / f"python{sys.version_info[0]}.{sys.version_info[1]}" / "site-packages" / "av" / ".dylibs"
    build = ffmpeg_build(libs)
    problems = ffmpeg_problems(libs)
    if problems:
        sys.exit("\n".join(problems))
    print(f"ok  {wheel.name}: FFmpeg reports \"{build['license']}\" with no GPL or nonfree components")


def build_macos(args, work, inputs, dav1d, ffmpeg_src, source):
    """The macOS build: FFmpeg with clang, PyAV against it with the pinned setuptools and Cython, and the wheel with av/.dylibs."""
    prefix, cc = build_ffmpeg_macos(work, dav1d, ffmpeg_src, args.jobs)
    dylibs = macos_dylibs(prefix / "lib")
    check_dylibs(dylibs)
    build = ffmpeg_build(prefix / "lib")
    if build is None or not build["configuration"].startswith("--prefix=/ffmpeg "):
        sys.exit(f"the FFmpeg build in {prefix} does not report the configure line this script runs")
    if ffmpeg_problems(prefix / "lib"):
        sys.exit(f"the FFmpeg build in {prefix} may not be released: {ffmpeg_problems(prefix / 'lib')}")

    venv = work / "build-venv"
    run([sys.executable, "-m", "venv", venv])
    py = venv_python(venv)
    run([py, "-m", "pip", "install", "--no-index", "--no-deps", inputs["setuptools"], inputs["cython"]])
    dist = work / "dist"
    env = {**os.environ, "MACOSX_DEPLOYMENT_TARGET": MACOS_DEPLOYMENT_TARGET}
    run([py, "setup.py", "build_ext", f"-j{args.jobs}", f"--ffmpeg-dir={prefix}", "bdist_wheel", f"--dist-dir={dist}"], cwd=source, env=env)
    built = next(dist.glob("av-*.whl"))
    out = args.out.resolve() / built.name
    bundle_macos(built, dylibs, source_note(build, cc), out, work)
    print(f"wrote {out} with {', '.join(dylibs)}")
    check(out, work)
    print(f"{out}  {sha256(out)}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs", type=Path)
    parser.add_argument("work", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--msys", type=Path, help="the MSYS2 installation folder, on Windows")
    parser.add_argument("--jobs", type=int, default=6)
    args = parser.parse_args()
    if sys.platform not in PINNED_PLATFORM or sys.version_info[:2] != (3, 12):
        sys.exit("this build runs on Windows x64 or macOS arm64 with Python 3.12")
    if sys.platform == "darwin" and os.uname().machine != "arm64":
        sys.exit("this build runs on macOS arm64")
    if sys.platform == "win32" and args.msys is None:
        sys.exit("--msys names the MSYS2 installation folder")
    if args.work.exists() and any(args.work.iterdir()):
        sys.exit(f"{args.work} is not empty")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    inputs = find_inputs(args.inputs)
    dav1d = unpack(inputs["dav1d"], work / "dav1d")
    ffmpeg_src = unpack(inputs["ffmpeg"], work / "ffmpeg")
    source = unpack(inputs["pyav"], work / "pyav")

    if sys.platform == "darwin":
        build_macos(args, work, inputs, dav1d, ffmpeg_src, source)
        return
    prefix, gcc = build_ffmpeg(args.msys, work, dav1d, ffmpeg_src, args.jobs)
    dlls = sorted((prefix / "bin").glob("*.dll"))
    check_imports(dlls)
    # FFmpeg installs the MSVC import libraries beside the DLLs; PyAV's build reads them from lib/.
    for lib in sorted((prefix / "bin").glob("*.lib")):
        shutil.copyfile(lib, prefix / "lib" / lib.name)
    build = ffmpeg_build(prefix / "bin")
    if build is None or not build["configuration"].startswith("--prefix=/ffmpeg "):
        sys.exit(f"the FFmpeg build in {prefix} does not report the configure line this script runs")
    if ffmpeg_problems(prefix / "bin"):
        sys.exit(f"the FFmpeg build in {prefix} may not be released: {ffmpeg_problems(prefix / 'bin')}")

    venv = work / "build-venv"
    run([sys.executable, "-m", "venv", "--system-site-packages", venv])
    py = venv_python(venv)
    run([py, "-c", "import setuptools, sys; v = tuple(int(x) for x in setuptools.__version__.split('.')[:2]); sys.exit(0 if v >= (78, 0) else 'setuptools 78 or newer is needed, found ' + setuptools.__version__)"])
    run([py, "-m", "pip", "install", "--no-index", "--no-deps", inputs["cython"]])
    dist = work / "dist"
    run([py, "setup.py", "build_ext", f"-j{args.jobs}", f"--ffmpeg-dir={prefix}", "bdist_wheel", f"--dist-dir={dist}"], cwd=source)
    built = next(dist.glob("av-*.whl"))
    out = args.out.resolve() / built.name
    bundle(built, dlls, source_note(build, gcc), out)
    print(f"wrote {out} with {', '.join(d.name for d in dlls)}")
    check(out, work)
    print(f"{out}  {sha256(out)}")


if __name__ == "__main__":
    main()
