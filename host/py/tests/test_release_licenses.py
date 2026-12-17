"""The release tools read the FFmpeg build a release carries, name its libraries and licenses in the notices, and refuse a build with GPL components unless told it is knowingly GPL.

The FFmpeg libraries here are stand-in files holding the configuration and license strings a real build stores; one test reads the PyAV wheel this environment runs.
host/web/THIRD_PARTY_NOTICES.txt names the crates the WebAssembly modules link, read from the local cargo registry.
The staging cleanup of tools/stage_python.py removes the files that name the build machine's folders, and its last check finds any that remain.
"""

import shutil
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO_ROOT / "tools"))

import check_release_files  # noqa: E402
import notices  # noqa: E402
import package  # noqa: E402
import stage_python  # noqa: E402

LGPL_CONFIG = "--disable-static --enable-shared --enable-version3 --enable-libdav1d --enable-libopus --enable-zlib"
GPL_CONFIG = LGPL_CONFIG + " --enable-libx265 --enable-libx264"


def _library(path, configuration, license_):
    path.write_bytes(b"MZ\0\0" + configuration.encode() + b"\0\0" + f"libavutil license: {license_}".encode() + b"\0padding\0")


def _installation(root, configuration, license_, extra=()):
    """A Python installation whose site-packages holds a stand-in PyAV library folder."""
    libs = root / "Lib" / "site-packages" / "av.libs"
    libs.mkdir(parents=True)
    for name in ("avutil-61-0.dll", "avcodec-63-0.dll", "avformat-63-0.dll", "swscale-10-0.dll", "libdav1d-0.dll", "libopus-0-0.dll", "zlib1-0.dll", *extra):
        if name.startswith(("avutil", "avcodec")):
            _library(libs / name, configuration, license_)
        else:
            (libs / name).write_bytes(b"MZ\0\0")
    return libs


def test_the_build_reports_its_configuration_and_license(tmp_path):
    libs = _installation(tmp_path, GPL_CONFIG, "LGPL version 3 or later", ["libx264-165-0.dll", "libx265-0.dll"])
    build = notices.ffmpeg_build(libs)
    assert build["configuration"] == GPL_CONFIG
    assert build["license"] == "LGPL version 3 or later"
    assert build["gpl"] == ["--enable-libx265", "--enable-libx264", "libx264-165-0.dll", "libx265-0.dll"]
    assert build["nonfree"] == []


def test_a_build_without_gpl_components_passes(tmp_path):
    libs = _installation(tmp_path, LGPL_CONFIG, "LGPL version 3 or later")
    assert notices.ffmpeg_build(libs)["gpl"] == []
    assert notices.ffmpeg_problems(libs) == []


def test_gpl_components_are_refused_unless_the_release_is_knowingly_gpl(tmp_path):
    libs = _installation(tmp_path, GPL_CONFIG, "LGPL version 3 or later", ["libx264-165-0.dll"])
    problems = notices.ffmpeg_problems(libs)
    assert len(problems) == 1 and "--enable-libx264" in problems[0] and "--gpl-ffmpeg" in problems[0]
    assert notices.ffmpeg_problems(libs, allow_gpl=True) == []


def test_a_gpl_license_string_alone_counts_as_gpl(tmp_path):
    libs = _installation(tmp_path, LGPL_CONFIG + " --enable-gpl", "GPL version 3 or later")
    assert notices.ffmpeg_build(libs)["gpl"] == ["--enable-gpl"]
    libs = _installation(tmp_path / "b", LGPL_CONFIG, "GPL version 2 or later")
    assert notices.ffmpeg_build(libs)["gpl"] == ["license GPL version 2 or later"]


def test_nonfree_and_unreadable_builds_are_refused_even_when_gpl_is_allowed(tmp_path):
    libs = _installation(tmp_path, LGPL_CONFIG + " --enable-nonfree --enable-libfdk_aac", "nonfree and unredistributable")
    assert any("nonfree" in p for p in notices.ffmpeg_problems(libs, allow_gpl=True))
    blank = tmp_path / "blank"
    blank.mkdir()
    (blank / "avutil-61-0.dll").write_bytes(b"MZ\0\0")
    assert any("no configuration" in p for p in notices.ffmpeg_problems(blank, allow_gpl=True))


def test_the_notices_name_every_library_its_license_and_carry_the_texts(tmp_path):
    libs = _installation(tmp_path, GPL_CONFIG, "LGPL version 3 or later", ["libx264-165-0.dll", "libx265-0.dll", "libmystery-0.dll"])
    sections = notices.pyav_sections(libs, "av.libs")
    head = sections[0]
    assert '"LGPL version 3 or later"' in head and GPL_CONFIG in head
    assert "The build carries GPL components" in head
    assert "x264: GPL-2.0-or-later" in head and "x265: GPL-2.0-or-later" in head
    assert "Libraries not identified by this list" in head and "libmystery-0.dll" in head
    for name in ("avutil-61-0.dll", "libdav1d-0.dll", "libopus-0-0.dll", "zlib1-0.dll", "libx264-165-0.dll"):
        assert name in head
    texts = {s.split("\n", 1)[0] for s in sections[1:]}
    assert {"--- LGPL-3.0.txt", "--- GPL-3.0.txt", "--- GPL-2.0.txt", "--- dav1d.txt", "--- opus.txt", "--- zlib.txt"} <= texts
    assert "LGPL-2.1-or-later" not in head.split("FFmpeg:", 1)[1].split("\n", 1)[0]


def test_libraries_linked_into_ffmpeg_are_named_from_the_configuration(tmp_path):
    libs = tmp_path / "av.libs"
    libs.mkdir()
    for name in ("avutil-61.dll", "avcodec-63.dll"):
        _library(libs / name, LGPL_CONFIG + " --enable-libvpx --enable-ffnvcodec --enable-mediafoundation", "LGPL version 3 or later")
    entries, unknown = notices.pyav_entries(libs)
    titles = [e[0] for e in entries]
    assert "dav1d (linked into the FFmpeg libraries)" in titles and "libvpx (linked into the FFmpeg libraries)" in titles
    assert "NVIDIA codec headers (nv-codec-headers) (linked into the FFmpeg libraries)" in titles
    assert unknown == [] and notices.unnamed_options(libs) == []


def test_the_texts_a_build_needs_follow_its_license(tmp_path):
    libs = _installation(tmp_path, "--enable-shared --disable-static", "LGPL version 2.1 or later")
    entries, unknown = notices.pyav_entries(libs)
    ffmpeg = next(e for e in entries if e[0] == "FFmpeg")
    assert ffmpeg[3] == ("LGPL-2.1.txt",) and unknown == []


def test_package_refuses_an_installer_with_a_gpl_build(tmp_path):
    gpl = tmp_path / "gpl"
    _installation(gpl, GPL_CONFIG, "LGPL version 3 or later", ["libx264-165-0.dll"])
    problems = package.installer_problems([gpl, tmp_path / "absent"], allow_private=True)
    assert len(problems) == 1 and "GPL components" in problems[0]
    assert package.installer_problems([gpl], gpl_ffmpeg=True, allow_private=True) == []
    clean = tmp_path / "clean"
    _installation(clean, LGPL_CONFIG, "LGPL version 3 or later")
    assert package.installer_problems([clean], allow_private=True) == []


def test_package_refuses_missing_license_texts_unless_private(tmp_path, monkeypatch):
    clean = tmp_path / "clean"
    _installation(clean, LGPL_CONFIG + " --enable-libmp3lame", "LGPL version 3 or later")
    texts = tmp_path / "licenses"
    texts.mkdir()
    for name in ("LGPL-3.0.txt", "GPL-3.0.txt", "dav1d.txt", "opus.txt", "zlib.txt"):
        (texts / name).write_text("text\n", encoding="utf-8")
    monkeypatch.setattr(notices, "LICENSE_TEXTS", texts)
    info = clean / "Lib" / "site-packages" / "av-19.0.1.dist-info" / "licenses"
    info.mkdir(parents=True)
    (info / "FFmpeg-SOURCE.txt").write_text("FFmpeg 9.1\n", encoding="utf-8")
    problems = package.installer_problems([clean])
    assert len(problems) == 1 and "LGPL-2.0.txt" in problems[0]
    assert package.installer_problems([clean], allow_private=True) == []


def test_package_refuses_libraries_the_notices_do_not_name_unless_private(tmp_path):
    root = tmp_path / "python"
    libs = _installation(root, LGPL_CONFIG + " --enable-libaom --enable-mediafoundation", "LGPL version 3 or later", ["libmystery-0.dll"])
    assert notices.unnamed_options(libs) == ["--enable-libaom"]
    assert "--enable-libaom" in notices.pyav_sections(libs, "av.libs")[0]
    problems = [p for p in package.installer_problems([root]) if "does not name" in p]
    assert len(problems) == 1 and "libmystery-0.dll" in problems[0] and "--enable-libaom" in problems[0]
    assert not [p for p in package.installer_problems([root], allow_private=True) if "does not name" in p]


def test_the_source_statement_is_required_and_shown_and_static_runtimes_are_named(tmp_path):
    root = tmp_path / "python"
    libs = _installation(root, LGPL_CONFIG + " --extra-ldflags='-static-libgcc -static'", "LGPL version 2.1 or later")
    assert any("FFmpeg-SOURCE.txt" in p for p in package.installer_problems([root]))
    info = libs.parent / "av-19.0.1.dist-info" / "licenses"
    info.mkdir(parents=True)
    (info / "FFmpeg-SOURCE.txt").write_text("Corresponding source: the FFmpeg 9.1 release.\n", encoding="utf-8")
    assert not any("FFmpeg-SOURCE.txt" in p for p in package.installer_problems([root]))
    head = notices.pyav_sections(libs, "av.libs")[0]
    assert "Lensed uses these FFmpeg libraries under the LGPL version 2.1 or later." in head
    assert "Corresponding source: the FFmpeg 9.1 release." in head
    assert "GCC runtime library (libgcc, linked into the FFmpeg libraries)" in head
    assert "mingw-w64 winpthreads (linked into the FFmpeg libraries)" in head


def _release(tmp_path, configuration, license_, extra=()):
    """A release folder with an installer and the resource folder it was built from, read without 7-Zip."""
    files = tmp_path / "files"
    files.mkdir()
    (files / "lensed_0.1.0_x64-setup.exe").write_bytes(b"MZ")
    resources = tmp_path / "repo"
    (resources / "lenses").mkdir(parents=True)
    (resources / "lenses" / "a.json").write_text("{}", encoding="utf-8")
    _installation(resources / "host" / "py" / "python", configuration, license_, extra)
    lenses = tmp_path / "lenses"
    lenses.mkdir()
    (lenses / "a.json").write_text("{}", encoding="utf-8")
    return ["check_release_files.py", str(files), "--lenses", str(lenses), "--installer-resources", str(resources)]


def test_check_release_files_fails_an_installer_with_a_gpl_build(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(check_release_files.shutil, "which", lambda name: None)
    argv = _release(tmp_path, GPL_CONFIG, "LGPL version 3 or later", ["libx264-165-0.dll"])
    monkeypatch.setattr(sys, "argv", argv)
    with pytest.raises(SystemExit) as stop:
        check_release_files.main()
    assert "FFmpeg build it may not carry" in str(stop.value)
    assert "FAIL  lensed_0.1.0_x64-setup.exe" in capsys.readouterr().out
    monkeypatch.setattr(sys, "argv", argv + ["--gpl-ffmpeg"])
    check_release_files.main()
    assert "passed by --gpl-ffmpeg" in capsys.readouterr().out


def test_check_release_files_passes_an_installer_without_gpl_components(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(check_release_files.shutil, "which", lambda name: None)
    monkeypatch.setattr(sys, "argv", _release(tmp_path, LGPL_CONFIG, "LGPL version 3 or later"))
    check_release_files.main()
    assert "without GPL or nonfree components" in capsys.readouterr().out


def test_the_pyav_wheel_this_environment_runs():
    av = pytest.importorskip("av")
    libs = notices.pyav_libs(Path(av.__file__).resolve().parents[1])
    if libs is None:
        pytest.skip("this PyAV build keeps its FFmpeg libraries outside the wheel")
    build = notices.ffmpeg_build(libs)
    assert build["configuration"] == av._core.library_meta["libavutil"]["configuration"]
    assert build["license"] == av._core.library_meta["libavutil"]["license"]
    options = build["configuration"].split()
    assert ("--enable-libx264" in options) == ("--enable-libx264" in build["gpl"])
    assert bool(build["gpl"]) == bool(notices.ffmpeg_problems(libs))
    # The notices name the libraries of the Windows wheel, the one an installer carries.
    if sys.platform == "win32":
        _, unknown = notices.pyav_entries(libs)
        assert unknown == [] and notices.unnamed_options(libs) == []


def test_the_web_notices_are_current():
    if shutil.which("cargo") is None:
        pytest.skip("no cargo on the path")
    try:
        text = notices.web_notices(offline=True)
    except subprocess.CalledProcessError as error:
        pytest.skip(f"cargo cannot read the crates from the local registry: {error.stderr.strip().splitlines()[-1:]}")
    assert notices.WEB_NOTICES.read_text(encoding="utf-8") == text, "run python tools/notices.py web"
    for crate, path in notices.WASM_MODULES:
        assert path in text and (REPO_ROOT / path).is_file(), path


def _dist_info(site, name, record_lines):
    info = site / name
    info.mkdir(parents=True)
    (info / "RECORD").write_text("".join(line + "\n" for line in record_lines), encoding="utf-8")
    return info


def test_staging_removes_direct_urls_and_their_record_lines(tmp_path):
    site = tmp_path / "Lib" / "site-packages"
    av = _dist_info(site, "av-19.0.1.dist-info", ["av/__init__.py,sha256=x,1", "av-19.0.1.dist-info/direct_url.json,sha256=y,2", "av-19.0.1.dist-info/RECORD,,"])
    (av / "direct_url.json").write_text('{"url": "file:///D:/wheels/av.whl"}', encoding="utf-8")
    numpy = _dist_info(site, "numpy-2.0.dist-info", ["numpy/__init__.py,sha256=z,3", "numpy-2.0.dist-info/RECORD,,"])
    removed = stage_python.remove_direct_urls(site)
    assert removed == [av / "direct_url.json"] and not (av / "direct_url.json").exists()
    assert (av / "RECORD").read_text(encoding="utf-8") == "av/__init__.py,sha256=x,1\nav-19.0.1.dist-info/RECORD,,\n"
    assert (numpy / "RECORD").read_text(encoding="utf-8") == "numpy/__init__.py,sha256=z,3\nnumpy-2.0.dist-info/RECORD,,\n"


def test_staging_removes_installed_scripts_and_their_record_lines(tmp_path):
    site = tmp_path / "Lib" / "site-packages"
    scripts = tmp_path / "Scripts"
    scripts.mkdir()
    (scripts / "f2py.exe").write_bytes(b"MZ")
    info = _dist_info(site, "numpy-2.0.dist-info", ["../../Scripts/f2py.exe,sha256=a,2", "numpy/__init__.py,sha256=z,3"])
    stage_python.remove_installed(site, [scripts / "f2py.exe"])
    assert not (scripts / "f2py.exe").exists()
    assert (info / "RECORD").read_text(encoding="utf-8") == "numpy/__init__.py,sha256=z,3\n"


def test_staging_removes_every_bytecode_folder(tmp_path):
    for folder in ("Lib/__pycache__", "Lib/json/__pycache__", "Lib/site-packages/numpy/__pycache__/__pycache__"):
        (tmp_path / folder).mkdir(parents=True, exist_ok=True)
        (tmp_path / folder / "x.cpython-312.pyc").write_bytes(b"\0")
    (tmp_path / "Lib" / "json" / "decoder.py").write_text("", encoding="utf-8")
    assert len(stage_python.remove_bytecode(tmp_path)) == 4
    assert not [p for p in tmp_path.rglob("*") if p.name == "__pycache__"]
    assert (tmp_path / "Lib" / "json" / "decoder.py").is_file()


def test_the_staging_check_finds_a_path_in_any_spelling(tmp_path):
    stage = Path("D:\\Build\\pyenv-stage\\python")
    files = {
        "backslash.pyc": b"\0" + b"D:\\Build\\pyenv-stage\\python\\Lib\\os.py" + b"\0",
        "slash.json": b'{"url": "file:///d:/build/pyenv-stage/python/x"}',
        "wide.exe": "MZ C:\\x D:\\Build\\pyenv-stage\\python\\python.exe".encode("utf-16-le"),
        "clean.txt": b"D:\\Build\\other D:/Build/pyenv-stage/site",
    }
    for name, data in files.items():
        (tmp_path / name).write_bytes(data)
    leaks = stage_python.path_leaks(sorted(tmp_path.iterdir()), [stage])
    assert sorted(p.name for p in leaks) == ["backslash.pyc", "slash.json", "wide.exe"]


def test_only_linux_release_binaries_are_stripped(tmp_path):
    plain = tmp_path / "lenslib.py"
    plain.write_bytes(b"text")
    assert package.release_bytes("windows-x64") is Path.read_bytes
    assert package.release_bytes("macos-arm64") is Path.read_bytes
    assert package.release_bytes("linux-x64")(plain) == b"text"
