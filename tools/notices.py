"""Third party notices of the release files: the license files of the Rust crates a package links and of the Python packages the desktop app carries.

Usage: python tools/notices.py app <out file> [--python <installation>] [--target <rust target triple>]
       python tools/notices.py web [<out file>] [--check]

`app` writes the notices of the desktop app: the Rust crates of app/src-tauri, the Python installation it carries (its LICENSE file), every package in that installation's site-packages with its license files, and the libraries bundled in the PyAV wheel with the license texts of tools/licenses they need.
The FFmpeg section states the license and configuration the FFmpeg libraries report, read from the library files, and names the GPL components the build carries.
It warns on a license text tools/licenses lacks and on an FFmpeg build that carries GPL or nonfree components; tools/package.py and tools/check_release_files.py refuse such a release (ffmpeg_problems).
The app's notices also carry the crates of the two WebAssembly modules (web_sections).
`web` writes host/web/THIRD_PARTY_NOTICES.txt, the notices of the WebAssembly modules host/web/wasm/lensed_wasm_bg.wasm (crate lensed-wasm) and host/web/engine/lensed_gpu_web_bg.wasm (crate lensed-gpu-web): the crates they link on wasm32-unknown-unknown, read from the local cargo registry without network access.
`web --check` compares the file with what it would write and exits with status 1 when they differ; host/py/tests/test_release_licenses.py runs the same comparison.
tools/package.py imports rust_notices for the OpenFX, Nuke, and command line archives, and tools/stage_python.py writes the app's notices beside the staged installation, which the installer carries (app/src-tauri/tauri.conf.json resources).
"""

import argparse
import email.parser
import json
import os
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
ENGINE = REPO / "engine"
APP = REPO / "app" / "src-tauri"
LICENSE_PREFIXES = ("license", "licence", "copying", "notice", "copyright", "third-party", "authors")
# Suffixes of files in a license folder that are not license text.
BINARY_SUFFIXES = {".dll", ".pyd", ".so", ".dylib", ".exe", ".lib", ".a"}
RULE = "\n\n" + "=" * 78 + "\n\n"
# The WebAssembly modules of the browser host: the crate each is built from and its file from the repository root (tools/wasm.mjs MODULES).
WASM_MODULES = (("lensed-wasm", "host/web/wasm/lensed_wasm_bg.wasm"), ("lensed-gpu-web", "host/web/engine/lensed_gpu_web_bg.wasm"))
WASM_TARGET = "wasm32-unknown-unknown"
WEB_NOTICES = REPO / "host" / "web" / "THIRD_PARTY_NOTICES.txt"
# License texts the PyAV section names and its wheel does not carry.
LICENSE_TEXTS = REPO / "tools" / "licenses"

FFMPEG_PREFIXES = ("avcodec", "avdevice", "avfilter", "avformat", "avutil", "swresample", "swscale")
# Libraries the PyAV wheel bundles (av.libs) without their license files, as separate library files or linked into the FFmpeg libraries.
# Each entry: the file name prefixes of the library, the configure options that enable it in FFmpeg, its name, its license, its source, and the license texts of tools/licenses it needs.
# An entry is listed when a file matches or its option is enabled; the FFmpeg entry's license is the one the build reports (ffmpeg_build), and its texts are chosen from that license.
PYAV_BUNDLED = [
    (FFMPEG_PREFIXES, (), "FFmpeg", None, "https://ffmpeg.org/legal.html, source at https://ffmpeg.org/download.html", ()),
    (("libx264",), ("libx264",), "x264", "GPL-2.0-or-later", "https://code.videolan.org/videolan/x264", ("GPL-2.0.txt",)),
    (("libx265",), ("libx265",), "x265", "GPL-2.0-or-later", "https://bitbucket.org/multicoreware/x265_git", ("GPL-2.0.txt",)),
    (("libdav1d",), ("libdav1d",), "dav1d", "BSD-2-Clause", "https://code.videolan.org/videolan/dav1d", ("dav1d.txt",)),
    (("libSvtAv1Enc",), ("libsvtav1",), "SVT-AV1", "BSD-3-Clause-Clear, with the Alliance for Open Media Patent License 1.0", "https://gitlab.com/AOMediaCodec/SVT-AV1", ("SVT-AV1.txt", "SVT-AV1-PATENTS.txt")),
    (("libopus",), ("libopus",), "Opus", "BSD-3-Clause", "https://opus-codec.org", ("opus.txt",)),
    (("libvpx",), ("libvpx",), "libvpx", "BSD-3-Clause, with the WebM project's patent grant", "https://chromium.googlesource.com/webm/libvpx", ("libvpx.txt", "libvpx-PATENTS.txt")),
    (("libwebp", "libwebpmux", "libsharpyuv"), ("libwebp",), "libwebp", "BSD-3-Clause, with the WebM project's patent grant", "https://chromium.googlesource.com/webm/libwebp", ("libwebp.txt", "libwebp-PATENTS.txt")),
    (("libvmaf",), ("libvmaf",), "libvmaf", "BSD-2-Clause-Patent", "https://github.com/Netflix/vmaf", ("libvmaf.txt",)),
    (("libvpl",), ("libvpl",), "Intel Video Processing Library", "MIT", "https://github.com/intel/libvpl", ("libvpl.txt",)),
    (("zlib1", "libz"), ("zlib",), "zlib", "Zlib", "https://zlib.net", ("zlib.txt",)),
    (("libiconv",), ("iconv",), "GNU libiconv", "LGPL-2.1-or-later", "https://www.gnu.org/software/libiconv/", ("LGPL-2.1.txt",)),
    (("libgcc_s", "libstdc++"), (), "GCC runtime libraries", "GPL-3.0-or-later with the GCC Runtime Library Exception 3.1", "https://gcc.gnu.org/onlinedocs/libstdc++/manual/license.html", ("GPL-3.0.txt", "GCC-RUNTIME-EXCEPTION-3.1.txt")),
    (("libwinpthread",), ("pthreads",), "mingw-w64 winpthreads", "MIT and BSD-3-Clause", "https://www.mingw-w64.org", ("winpthreads.txt",)),
    ((), ("libmp3lame",), "LAME", "LGPL-2.0-or-later", "https://lame.sourceforge.io", ("LGPL-2.0.txt",)),
    ((), ("nvenc", "nvdec", "ffnvcodec"), "NVIDIA codec headers (nv-codec-headers)", "MIT", "https://github.com/FFmpeg/nv-codec-headers", ("nv-codec-headers.txt",)),
    ((), ("amf",), "AMD AMF headers", "MIT", "https://github.com/GPUOpen-LibrariesAndSDKs/AMF", ("AMF.txt",)),
]
# External libraries FFmpeg's configure lists as GPL (EXTERNAL_LIBRARY_GPL_LIST) and as nonfree (EXTERNAL_LIBRARY_NONFREE_LIST), https://github.com/FFmpeg/FFmpeg/blob/master/configure.
FFMPEG_GPL_LIBRARIES = ("avisynth", "frei0r", "libcdio", "libdavs2", "libdvdnav", "libdvdread", "librubberband", "libvidstab", "libx264", "libx265", "libxavs", "libxavs2", "libxvid")
FFMPEG_NONFREE_LIBRARIES = ("decklink", "libfdk_aac", "libfdk_xhe_aac", "libmpeghdec")
# Configure options that link third party code, beyond the --enable-lib* options, and the options of those this list names (by the library file or as built in code) or that use the operating system's own frameworks.
FFMPEG_EXTERNAL_OPTIONS = ("zlib", "bzlib", "lzma", "iconv", "nvenc", "nvdec", "cuvid", "cuda-llvm", "cuda-nvcc", "amf", "openssl", "gnutls", "mbedtls", "opencl", "vulkan", "sdl2", "ffnvcodec", "fontconfig", "lcms2", "gmp", "chromaprint", "lv2", "openal", "vapoursynth", "pthreads")
# Configure options that use the operating system's own frameworks, which carry no third party license.
FFMPEG_SYSTEM_OPTIONS = ("mediafoundation", "d3d11va", "d3d12va", "dxva2", "schannel", "videotoolbox", "audiotoolbox", "vaapi", "vdpau")
FFMPEG_NAMED_OPTIONS = {f"--enable-{n}" for n in (*FFMPEG_SYSTEM_OPTIONS, *(o for _, options, *_ in PYAV_BUNDLED for o in options))}
# The license texts that go with each license string an FFmpeg build reports.
FFMPEG_TEXTS = {
    "LGPL version 2.1 or later": ("LGPL-2.1.txt",),
    "LGPL version 3 or later": ("LGPL-3.0.txt", "GPL-3.0.txt"),
    "GPL version 2 or later": ("GPL-2.0.txt",),
    "GPL version 3 or later": ("GPL-3.0.txt",),
}


def site_packages(installation):
    """The site-packages folder of a Python installation, or None."""
    installation = Path(installation)
    return next((p for p in (installation / "Lib" / "site-packages", *installation.glob("lib/python3*/site-packages")) if p.is_dir()), None)


def pyav_libs(site):
    """The folder of the libraries the PyAV wheel bundles: av.libs on Windows and Linux, av/.dylibs on macOS, or None."""
    if site is None:
        return None
    return next((p for p in (Path(site) / "av.libs", Path(site) / "av" / ".dylibs") if p.is_dir()), None)


def _named(name, prefixes):
    """True when a library file name starts with one of the prefixes, with or without the lib prefix of a macOS or Linux name."""
    return name.startswith(prefixes) or (name.startswith("lib") and name[3:].startswith(prefixes))


def ffmpeg_build(libs):
    """The configuration and license an FFmpeg build reports, read as printable strings from its libraries without loading them.

    Returns {"files", "configuration", "license", "gpl", "nonfree"}: `gpl` lists the GPL components the build carries (`--enable-gpl`, an enabled library of FFmpeg's GPL list, or a bundled x264 or x265 library), `nonfree` the nonfree ones.
    Returns None when the folder holds no FFmpeg library.
    """
    libs = Path(libs)
    files = sorted(p for p in libs.iterdir() if p.is_file() and _named(p.name, FFMPEG_PREFIXES))
    if not files:
        return None
    configuration, license_ = "", ""
    for f in sorted(files, key=lambda p: not _named(p.name, ("avutil",))):
        data = f.read_bytes()
        for run in re.findall(rb"[\x20-\x7e]{16,}", data):
            text = run.decode("ascii")
            if text.startswith("--") and ("--enable-" in text or "--disable-" in text) and len(text) > len(configuration):
                configuration = text
            match = re.match(r"lib\w+ license: (.+)$", text)
            if match and not license_:
                license_ = match.group(1).strip()
        if configuration and license_:
            break
    options = configuration.split()
    gpl = [o for o in options if o == "--enable-gpl" or o in {f"--enable-{n}" for n in FFMPEG_GPL_LIBRARIES}]
    gpl += [p.name for p in sorted(libs.iterdir()) if p.is_file() and _named(p.name, ("x264", "x265"))]
    if license_.startswith("GPL") and "--enable-gpl" not in gpl:
        gpl.insert(0, f"license {license_}")
    nonfree = [o for o in options if o == "--enable-nonfree" or o in {f"--enable-{n}" for n in FFMPEG_NONFREE_LIBRARIES}]
    if "nonfree" in license_ and not nonfree:
        nonfree.append(f"license {license_}")
    return {"files": [f.name for f in files], "configuration": configuration, "license": license_, "gpl": gpl, "nonfree": nonfree}


def ffmpeg_problems(libs, allow_gpl=False):
    """The reasons a release may not carry the FFmpeg build in `libs`: an unreadable configuration, nonfree components, and GPL components unless `allow_gpl`."""
    build = ffmpeg_build(libs)
    if build is None:
        return []
    problems = []
    if not build["configuration"] or not build["license"]:
        problems.append(f"the FFmpeg libraries in {libs} report no configuration or license")
    if build["nonfree"]:
        problems.append(f"the FFmpeg build in {libs} carries nonfree components, which may not be redistributed: {', '.join(build['nonfree'])}")
    if build["gpl"] and not allow_gpl:
        problems.append(f"the FFmpeg build in {libs} carries GPL components ({', '.join(build['gpl'])}) and reports \"{build['license']}\"; "
                        "a release that carries it is distributed under GPL terms: pass --gpl-ffmpeg to release it knowingly, or stage an FFmpeg build without them")
    return problems


def pyav_entries(libs):
    """The bundled libraries of `libs` as (name, license, source, texts, files) entries, and the file names no entry covers."""
    names = sorted(p.name for p in Path(libs).iterdir() if p.is_file())
    build = ffmpeg_build(libs)
    entries = []
    options = build["configuration"].split() if build else []
    for prefixes, enabling, title, spdx, source, texts in PYAV_BUNDLED:
        found = [n for n in names if prefixes and _named(n, prefixes)]
        if not found and not any(f"--enable-{o}" in options for o in enabling):
            continue
        if prefixes is FFMPEG_PREFIXES:
            reported = build["license"] if build else ""
            spdx = f"{reported or 'no license reported'} (as the build reports it)"
            texts = FFMPEG_TEXTS.get(reported, ())
            if build and build["gpl"]:
                texts = tuple(dict.fromkeys([*texts, "GPL-3.0.txt" if "--enable-version3" in options else "GPL-2.0.txt"]))
        elif not found:
            title += " (linked into the FFmpeg libraries)"
        entries.append((title, spdx, source, tuple(texts), found))
    if "-static-libgcc" in options_text(build) and not any(e[0].startswith("GCC runtime") for e in entries):
        entries.append(("GCC runtime library (libgcc, linked into the FFmpeg libraries)", "GPL-3.0-or-later with the GCC Runtime Library Exception 3.1",
                        "https://gcc.gnu.org/onlinedocs/libstdc++/manual/license.html", ("GPL-3.0.txt", "GCC-RUNTIME-EXCEPTION-3.1.txt"), []))
    if re.search(r"(?<![\w-])-static(?![\w-])", options_text(build)) and not any(e[0].startswith("mingw-w64 winpthreads") for e in entries):
        entries.append(("mingw-w64 winpthreads (linked into the FFmpeg libraries)", "MIT and BSD-3-Clause", "https://www.mingw-w64.org", ("winpthreads.txt",), []))
    covered = {n for *_, files in entries for n in files}
    return entries, [n for n in names if n not in covered]


def options_text(build):
    """The configure line of an FFmpeg build, or an empty string."""
    return build["configuration"] if build else ""


def unnamed_options(libs):
    """The configure options of the FFmpeg build in `libs` that link third party code this list does not name."""
    build = ffmpeg_build(libs)
    if build is None:
        return []
    return [o for o in build["configuration"].split()
            if (o.startswith("--enable-lib") or o in {f"--enable-{n}" for n in FFMPEG_EXTERNAL_OPTIONS}) and o not in FFMPEG_NAMED_OPTIONS]


def missing_texts(libs):
    """The license texts the bundled libraries of `libs` need that tools/licenses does not hold."""
    entries, _ = pyav_entries(libs)
    return sorted({t for _, _, _, texts, _ in entries for t in texts if not (LICENSE_TEXTS / t).is_file()})


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, encoding="utf-8", check=True).stdout
    return next(line.split(": ", 1)[1] for line in out.splitlines() if line.startswith("host: "))


def _license_texts(folder):
    return [f"--- {f.name}\n\n" + f.read_text(encoding="utf-8", errors="replace").strip()
            for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(LICENSE_PREFIXES[:5])]


def _cargo(args, cwd, offline):
    """The standard output of a cargo command; with `offline` it reads only the local registry."""
    if offline:
        args = [*args, "--offline"]
    env = {**os.environ, "CARGO_NET_OFFLINE": "true"} if offline else None
    return subprocess.run(["cargo", *args], cwd=cwd, env=env, capture_output=True, text=True, encoding="utf-8", check=True).stdout


def rust_sections(package, target, cwd, offline=False):
    """One section per crate the package, or each package of a list, links on the target: normal dependencies only, not build or dev dependencies, without the workspace's own crates."""
    wanted = set()
    for name in ([package] if isinstance(package, str) else package):
        tree = _cargo(["tree", "-p", name, "-e", "normal", "--prefix", "none", "--no-dedupe", "--target", target, "--format", "{p}"], cwd, offline)
        wanted |= {(p[0], p[1].lstrip("v")) for p in (line.split() for line in tree.splitlines()) if len(p) >= 2}
    meta = json.loads(_cargo(["metadata", "--format-version", "1"], cwd, offline))
    workspace = set(meta["workspace_members"])
    sections = []
    for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if pkg["id"] in workspace or (pkg["name"], pkg["version"]) not in wanted or pkg["source"] is None:
            continue
        texts = _license_texts(Path(pkg["manifest_path"]).parent)
        header = f"{pkg['name']} {pkg['version']} (Rust crate), {pkg.get('license') or 'license not declared'}"
        if pkg.get("repository"):
            header += f"\n{pkg['repository']}"
        sections.append(header + "\n\n" + ("\n\n".join(texts) if texts else "(the crate ships no license file; its declared license is above)"))
    return sections


def rust_notices(package, title, target, extra=(), cwd=ENGINE):
    """The notices text of one Rust package of the engine workspace, with `extra` sections first."""
    return f"Third party software in {title}\n\n" + RULE.join([*extra, *rust_sections(package, target, cwd)]) + "\n"


def python_sections(installation):
    """One section for the Python installation and one per package of its site-packages, with every license file the package's metadata carries."""
    installation = Path(installation)
    sections = []
    python_license = next((p for p in (installation / "LICENSE.txt", installation / "LICENSE", *installation.glob("lib/python3*/LICENSE.txt")) if p.is_file()), None)
    sections.append("Python (the interpreter the app carries), PSF-2.0\nhttps://www.python.org\n\n"
                    + (python_license.read_text(encoding="utf-8", errors="replace").strip() if python_license else "(the installation ships no LICENSE file)"))
    site = site_packages(installation)
    if site is None:
        return sections
    for dist in sorted(site.glob("*.dist-info"), key=lambda p: p.name.lower()):
        meta = email.parser.Parser().parsestr((dist / "METADATA").read_text(encoding="utf-8", errors="replace"), headersonly=True)
        name, version = meta.get("Name", dist.name), meta.get("Version", "")
        declared = meta.get("License-Expression") or (meta.get("License") or "").splitlines()[0:1]
        declared = declared if isinstance(declared, str) else (declared[0] if declared else "license not declared")
        files = []
        for folder in (dist / "licenses", dist):
            if folder.is_dir():
                files += [f for f in sorted(folder.rglob("*") if folder.name == "licenses" else folder.iterdir())
                          if f.is_file() and f.suffix.lower() not in BINARY_SUFFIXES and (folder.name == "licenses" or f.name.lower().startswith(LICENSE_PREFIXES))]
        texts = [f"--- {f.relative_to(dist).as_posix()}\n\n" + f.read_text(encoding="utf-8", errors="replace").strip() for f in files]
        header = f"{name} {version} (Python package), {declared}"
        url = next((v.split(",", 1)[-1].strip() for k, v in meta.items() if k == "Project-URL" and v.lower().startswith(("source", "homepage", "repository"))), meta.get("Home-page"))
        if url:
            header += f"\n{url}"
        sections.append(header + "\n\n" + ("\n\n".join(texts) if texts else "(the package ships no license file; its declared license is above)"))
    libs = pyav_libs(site)
    if libs is not None:
        sections += pyav_sections(libs, libs.relative_to(site).as_posix())
    return sections


def ffmpeg_source_note(libs):
    """The text of FFmpeg-SOURCE.txt, which tools/build_pyav_lgpl.py writes into the wheel's license files, or None."""
    libs = Path(libs)
    site = libs.parent if libs.name == "av.libs" else libs.parent.parent
    note = next(iter(sorted(site.glob("av-*.dist-info/licenses/FFmpeg-SOURCE.txt"))), None)
    return note.read_text(encoding="utf-8") if note else None


def pyav_sections(libs, label):
    """The section naming every library the PyAV wheel bundles with its license, then one section per license text they need."""
    entries, unknown = pyav_entries(libs)
    build = ffmpeg_build(libs)
    note = ffmpeg_source_note(libs)
    parts = []
    if build:
        parts.append(f"Lensed uses these FFmpeg libraries under the {build['license']}.")
        parts.append(f"FFmpeg build: the libraries report the license \"{build['license']}\" and the configuration\n  {build['configuration']}")
    if note:
        parts.append("Source of this build (FFmpeg-SOURCE.txt in the av package's license files):\n  " + "\n  ".join(note.strip().splitlines()))
    if build:
        if build["gpl"]:
            parts.append("The build carries GPL components: " + ", ".join(build["gpl"]) + ". "
                         "FFmpeg's configure lists libx264 and libx265 as GPL libraries, and FFmpeg's LICENSE.md states that FFmpeg combined with them is licensed under the GPL.")
    for title, spdx, source, texts, files in entries:
        line = f"{title}: {spdx}. {source}"
        if texts:
            line += "\n  License texts: " + ", ".join(texts)
        if files:
            line += "\n  " + ", ".join(files)
        parts.append(line)
    if unknown:
        parts.append("Libraries not identified by this list, under the licenses their projects state:\n  " + ", ".join(unknown))
    unnamed = unnamed_options(libs)
    if unnamed:
        parts.append("Code the FFmpeg configuration enables that this list does not name, under the licenses its projects state:\n  " + ", ".join(unnamed))
    origin = ("Their source is named below." if note else
              "Their source is available from the projects named; the PyAV project builds them, with its patches, by the scripts at https://github.com/PyAV-Org/pyav-ffmpeg.")
    sections = [f"Libraries bundled in the PyAV wheel ({label}), loaded as separate shared libraries\n\n"
                f"Each library is dynamically linked and may be replaced with another build of the same library. {origin}\n\n" + "\n\n".join(parts)]
    for name in sorted({t for *_, texts, _ in entries for t in texts}):
        if (LICENSE_TEXTS / name).is_file():
            sections.append(f"--- {name}\n\n" + (LICENSE_TEXTS / name).read_text(encoding="utf-8").strip())
    return sections


def web_sections(offline=True):
    """One section per crate the WebAssembly modules link on wasm32-unknown-unknown."""
    return rust_sections([crate for crate, _ in WASM_MODULES], WASM_TARGET, ENGINE, offline)


def web_notices(offline=True):
    """The text of host/web/THIRD_PARTY_NOTICES.txt."""
    files = "\n".join(f"  {path} (crate {crate})" for crate, path in WASM_MODULES)
    intro = f"The WebAssembly modules of the browser host link these Rust crates statically, built for {WASM_TARGET}:\n{files}"
    return "Third party software in the Lensed WebAssembly modules\n\n" + RULE.join([intro, *web_sections(offline)]) + "\n"


def app_notices(installation, target):
    """The notices text of the desktop app: its Rust crates and those of the WebAssembly modules it carries, then the Python installation it carries."""
    sections = list(dict.fromkeys(rust_sections("app", target, APP) + web_sections(offline=False))) + python_sections(installation)
    return "Third party software in the Lensed desktop app\n\n" + RULE.join(sections) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("what", choices=["app", "web"])
    parser.add_argument("out", type=Path, nargs="?")
    parser.add_argument("--python", type=Path, default=APP / "pyenv-stage" / "python", help="the Python installation the app carries")
    parser.add_argument("--target", default=None)
    parser.add_argument("--check", action="store_true", help="web: compare the file with what it would write")
    args = parser.parse_args()
    if args.what == "web":
        out = args.out or WEB_NOTICES
        text = web_notices()
        if args.check:
            current = out.read_text(encoding="utf-8") if out.is_file() else None
            if current != text:
                sys.exit(f"{out} is out of date: run python tools/notices.py web")
            print(f"{out} is up to date")
            return
        out.write_text(text, encoding="utf-8", newline="\n")
        print(f"wrote {out} ({len(text) // 1024} KB, {text.count(RULE) + 1} sections)")
        return
    if args.out is None:
        sys.exit("app needs an output file")
    if not args.python.is_dir():
        sys.exit(f"no Python installation at {args.python}")
    text = app_notices(args.python, args.target or host_target())
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {args.out} ({len(text) // 1024} KB, {text.count(RULE) + 1} sections)")
    libs = pyav_libs(site_packages(args.python))
    if libs is not None:
        for name in missing_texts(libs):
            print(f"warning: tools/licenses has no {name}, which a library in {libs} needs", file=sys.stderr)
        for name in [*pyav_entries(libs)[1], *unnamed_options(libs)]:
            print(f"warning: tools/notices.py does not name the license of {name} in {libs}", file=sys.stderr)
        for problem in ffmpeg_problems(libs):
            print(f"warning: {problem}", file=sys.stderr)


if __name__ == "__main__":
    main()
