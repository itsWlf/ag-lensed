"""Builds the PyAV wheel the desktop app carries: a minimal FFmpeg with no GPL components, built from its source release, and PyAV built against it, with the FFmpeg libraries inside the wheel.

Usage: python tools/build_pyav_lgpl.py <inputs dir> <work dir> <out dir> --msys <MSYS2 folder> [--jobs N]

Run it on Windows x64 with the Python 3.12 the app carries, the Microsoft C++ build tools, and MSYS2 with gcc, nasm, meson, ninja, pkgconf, make, diffutils, and dlltool in its MINGW64 environment.
`<inputs dir>` holds the files of PINNED; each is found by its name anywhere under the folder and checked against its SHA-256.
`<work dir>` must be new or empty: each source is unpacked into its own folder there, and the builds and the virtual environments are made there.
dav1d is built as a static library with meson (DAV1D_OPTIONS) and FFmpeg as shared libraries with FFMPEG_CONFIGURE, both by MSYS2's MINGW64 gcc, with the GCC runtime and winpthreads linked statically; FFmpeg's build writes MSVC import libraries with dlltool.
PyAV's `include/hwcontext_cuda.pxd` gets two CUDA type declarations that FFmpeg 9.1's `libavutil/hwcontext_cuda.h` needs (patch_source), and PyAV is built with MSVC against the FFmpeg build.
The build environment takes setuptools from the Python installation (setuptools 78 or newer) and Cython from the inputs folder, with no package index.
The wheel is PyAV's bdist_wheel output with the FFmpeg DLLs added under `av.libs/`, a statement of the FFmpeg source, version, configure line, and license added to the wheel's license files as FFmpeg-SOURCE.txt, and two lines added at the top of `av/__init__.py` that add `av.libs` to the DLL search path (os.add_dll_directory).
The run refuses an FFmpeg DLL that imports a DLL other than its siblings and the ones in the Windows system folder.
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
        "file": "av-19.0.1.tar.gz",
        "url": "https://files.pythonhosted.org/packages/90/bc/a2a40e503250fe5d4174471911828f31658864eb69a8a7cb960c715e17b7/av-19.0.1.tar.gz",
        "sha256": "08674930eaf1af78a3ed8f93d3ba49383323b3a867e84349d9c399e36f7497da",
    },
    "cython": {
        "file": "cython-3.3.2-cp312-cp312-win_amd64.whl",
        "url": "https://pypi.org/project/Cython/3.3.2/#files",
        "sha256": "1fdb32187141db8bdbe172636d4892187b9115ccba425a39cf1fa5d9575ac86e",
    },
}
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
# The lines added at the top of av/__init__.py.
DLL_PATCH = (
    "import os as _os; _libs = _os.path.join(_os.path.dirname(_os.path.dirname(_os.path.abspath(__file__))), 'av.libs')  # FFmpeg DLLs bundled by tools/build_pyav_lgpl.py\n"
    "_libs_handle = _os.add_dll_directory(_libs) if hasattr(_os, 'add_dll_directory') and _os.path.isdir(_libs) else None\n"
)
# PyAV declares only the CUDA types of AVCUDADeviceContext before it includes libavutil/hwcontext_cuda.h; the FFmpeg 9.1 header also names CUarray and CUDA_ARRAY3D_DESCRIPTOR, declared here with the layout of NVIDIA's cuda.h.
CUDA_STUB_AFTER = "    typedef struct CUstream_st *CUstream;\n"
CUDA_STUB = (
    "    typedef struct CUarray_st *CUarray;\n"
    "    typedef struct { size_t Width; size_t Height; size_t Depth; int Format; unsigned int NumChannels; unsigned int Flags; } CUDA_ARRAY3D_DESCRIPTOR;\n"
)


def patch_source(source):
    """Adds the CUDA type declarations FFmpeg 9.1's hwcontext_cuda.h needs to PyAV's include/hwcontext_cuda.pxd."""
    pxd = source / "include" / "hwcontext_cuda.pxd"
    text = pxd.read_text(encoding="utf-8")
    if CUDA_STUB_AFTER not in text:
        sys.exit(f"{pxd} does not declare CUstream as this script expects")
    pxd.write_text(text.replace(CUDA_STUB_AFTER, CUDA_STUB_AFTER + CUDA_STUB, 1), encoding="utf-8", newline="\n")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def find_inputs(folder):
    """The pinned files under `folder`, each checked against its SHA-256."""
    found = {}
    for key, pin in PINNED.items():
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
    return Path(venv) / "Scripts" / "python.exe"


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


def check(wheel, work):
    """Installs the wheel into a new environment with no FFmpeg on PATH, imports it, and exits when its FFmpeg build may not be released."""
    venv = work / "check-venv"
    run([sys.executable, "-m", "venv", venv])
    run([venv_python(venv), "-m", "pip", "install", "--no-index", "--no-deps", wheel])
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("PYTHON")}
    system = Path(os.environ.get("SystemRoot", "C:/Windows"))
    env["PATH"] = os.pathsep.join([str(system / "System32"), str(system)])
    code = "import av, sys; m = av._core.library_meta['libavcodec']; print(av.__version__, av.__file__); print(m['license']); print(m['configuration'])"
    run([venv_python(venv), "-I", "-c", code], cwd=work, env=env)
    libs = venv / "Lib" / "site-packages" / "av.libs"
    build = ffmpeg_build(libs)
    problems = ffmpeg_problems(libs)
    if problems:
        sys.exit("\n".join(problems))
    print(f"ok  {wheel.name}: FFmpeg reports \"{build['license']}\" with no GPL or nonfree components")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs", type=Path)
    parser.add_argument("work", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--msys", type=Path, required=True, help="the MSYS2 installation folder")
    parser.add_argument("--jobs", type=int, default=6)
    args = parser.parse_args()
    if sys.platform != "win32" or sys.version_info[:2] != (3, 12):
        sys.exit("this build runs on Windows with Python 3.12")
    if args.work.exists() and any(args.work.iterdir()):
        sys.exit(f"{args.work} is not empty")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    inputs = find_inputs(args.inputs)
    dav1d = unpack(inputs["dav1d"], work / "dav1d")
    ffmpeg_src = unpack(inputs["ffmpeg"], work / "ffmpeg")
    source = unpack(inputs["pyav"], work / "pyav")
    patch_source(source)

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
