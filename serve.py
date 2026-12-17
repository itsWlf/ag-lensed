"""Development server and Python sidecar entry point for lensed.

Serves the repository root as static files with caching disabled, bound to 127.0.0.1, and exposes the JSON API from docs/MODULES.md on the same port.
Usage: python serve.py [port]

API:

- GET /api/health: Python and library versions, and whether the sidecar imported.
- GET /api/lenses?thumbs=v: files under lenses/, each with its title, meta (a stub built from the header comments for pbrt files), and `hash`, the first 16 hex digits of the SHA-1 of its bytes; with `thumbs`, also `thumb`, whether a gallery preview of preview version `v` is stored.
- GET /api/lenses/thumb?hash=&v=: the library gallery's WebP preview of the lens file of that hash, rendered by the app at preview version `v`, from `lenses/.thumbs/<v>/<hash>.webp`, or from `<project>/lens-thumbs/<v>/<hash>.webp` for a lens in a linked folder; 404 when none is stored.
- POST /api/lenses/thumb {hash, v, webp}: stores a preview, `webp` the base64 WebP bytes, at most THUMB_MAX_BYTES, in the folder of the lens file of that hash, and in `project/lens-thumbs/` when no lens file has it.
  The lenses of installed lens packs and the user's own lenses (`lensed_host.lenslib`, docs/PACKS.md) follow those of lenses/ in the listing, each with `ref`, `root`, `rootPath`, and `pack`; their previews are read from the pack or the user folder's `thumbs/`, where a preview stored for one of them goes.
- GET /api/lenses/file?ref=: the lens file a lens reference names, read only from inside a lens folder.
- GET /api/packs: `{packs, roots, user}`, every installed lens pack, the lens folders searched, and the user folder.
- GET /api/packs/readme?id=&root=: `{id, name, version, file, text}`, the readme of an installed pack, from the folder `root` names (a `rootPath` of GET /api/packs) or the copy in use.
- POST /api/packs/install with the bytes of a pack zip as the body and its percent encoded file name in X-File-Name: installs the pack into the user folder through `lensed pack install` (engine/target/release/lensed), and returns `{ok, id, name, version, lenses, dir, replaced, summary}`; 404 without that program.
- POST /api/packs/remove {id}: removes a pack from the user folder through `lensed pack remove`.
- GET /api/exr/info?path=&frame=&inputSpace=: parts, channels, resolution, metadata, camera.
- POST /api/exr/preview {path, frame, channels, exposure, maxSize, inputSpace}: PNG of 1, 3, or 4 channels.
- POST /api/exr/emitters {path, frame, rig, channels, preset, cameraToWorld, eflMm, eflXMm, imageScaleMm, colorspace, inputSpace}: emitters for `rig.sources.mode` luminance or position.
- POST /api/depth/sample {kind, u, v, frame, ...}: the depth under the plate point (u, v), fractions of the plate's width and height from its top left, for the focus picker (`lensed_host.depth.sample`).
  `kind` is `layers` with `depth`, a scene's inputs.depth; `plate` with `path`, `layer`, `depthChannel`, `depthUnit`, and `depthInverse`; or `position` with `path`, `channels` (three position channels), `cameraToWorld`, and `sceneUnitToMm`.
  The answer is `{kind, x, y, width, height, layer, covered, depthMm, samples}`, `depthMm` null for a depth at infinity or a pixel no layer covers.
  Relative depth layer paths resolve against the repository root.
- POST /api/depth/reading {depth, frame}: the evidence of each depth layer's reading for the Depth layers readout (docs/SCENE.md, Depth from), `{layers: [{attributes, channel, stats} or {error}]}` (`lensed_host.depth.evidence`).
- POST /api/usd/emitters {path, rig, cameraPrim, lights, includeDome, time, occlusion, occlusionIgnore}: emitters from the stage lights, seen from the camera; distances use the stage's authored metersPerUnit, else the rig's camera.sceneUnitToMm.
  `occlusion` (default false) skips a light the stage's meshes hide, and places and sizes a partly hidden one by the part the camera sees; `occlusionIgnore` lists prim path patterns (fnmatch, separated by commas or spaces) of meshes that do not block.
  `lights` is an optional {lightPath: {enabled, gain}} selection; a light left out is enabled at gain 1. `includeDome` (default false) includes dome lights as a placeholder emitter. `skipped` in the response lists lights that produced no emitter and why.
  In place of `path`, `cameraPrim`, and `time`, the body can carry `scene`, the dict `lensed_host.usd.lights_and_camera` returns (a host's scene lights, docs/SCENE.md `link.sceneLights`); the stage read is then skipped.
- POST /api/usd/camera {path, cameraPrim, time, sceneUnitToMm}: the stage camera, whose cameraToWorld can be passed to /api/exr/emitters for a position pass without camera metadata.
- POST /api/usd/inventory {path, sceneUnitToMm}: every camera and every light of the stage, with a value per authored time code, for the sources pane's camera and light pickers.
  A camera's focal length and apertures are in tenths of a scene unit; for a stage that does not author metersPerUnit, `sceneUnitToMm` (or the rig's camera.sceneUnitToMm in /api/usd/emitters) converts them to millimeters (`lensed_host.usd.lens_unit_mm`).
- POST /api/exr/write?path= with a raw little endian Float32Array body (pixel interleaved, row 0 at the top) and X-Width, X-Height, X-Channels (comma separated names) headers.
  An optional X-Metadata header holds a percent encoded JSON object of string or number header attributes.
  With Content-Type application/x-lensed-layers the body is instead one framed frame of RGB layers at their own sizes, float16 or float32 (`lensed_host.exr.parse_layers_body`): smaller layers are upsampled bilinearly to the image size, and an optional sRGB PNG preview of the bare R, G, B layer is written.
- GET /api/sequence?path=: the frame sequence a frame file or a pattern belongs to (`lensed_host.sequence.list_sequence`), or the frames of a video file (`lensed_host.video.sequence`).
- POST /api/files/exist {paths}: `{exists}`, one boolean per path: true for a file, or a frame pattern of which a frame exists; relative paths are looked up as input paths are.
- POST /api/upload with the raw file as the body and its percent encoded name in X-File-Name: streams an EXR, USD, or video file to `<project>/plates/<name>` and returns `{path, name, bytes}`.
  At most UPLOAD_MAX_BYTES per file; a file of the same name is replaced.
- POST /api/browse {kind}: opens a native file dialog on the machine running this server (`kind` is `exr`, `usd`, `video`, `source` for plate images and videos together, or `folder` for a folder dialog) and returns `{path}`, null when canceled.
- POST /api/reveal {path}: opens a folder (or the folder of a file) in Explorer on the machine running this server; Windows only.
- GET /api/startup: the scene document of `<project>/startup.lensedscene.json`, which the app opens in place of its defaults when it starts without a host link; 404 when the file is absent.
- GET /api/link/read?path=: the scene document of a host link file (`*.lensedlink.json`), written by a host such as the Nuke node (plugins/nuke/lensed_link.py) that opened the app on it.
- GET /api/link/view?path=: the host's viewer transform that a link file names (`link.view`: its OCIO config, input colorspace, display, and view), as a 3D LUT built through the log2 shaper of `link.view.shaperMinStops` and `shaperRangeStops`: little endian float32 RGB triplets, red fastest, `link.view.size` points per axis (`lensed_host.color.display_view_lut`).
- POST /api/link/write {path, scene}: writes the scene to the return file of that link, `<stem>.lensedreturn.json` beside it, which the host watches; only a path ending in `.lensedlink.json` that exists is accepted.
  It works only when the browser and the server run on the same machine.
- GET /api/video/info?path=: probes an mp4, mov, mxf, mkv, or webm file (`lensed_host.video.probe`): size, frame rate, frame count, pixel format, and color tags.
- GET /api/video/frame?path=&frame=&inputSpace=&maxSize=: one frame of a video file as raw pixels, the width and height as little endian uint32 followed by float32 RGB, pixel interleaved, rows top first, scene linear Rec. 709; `maxSize` box averages it to at most that many pixels on the longer side.
- POST /api/video/import {path, name, colorspace, firstFrame, lastFrame, maxSize}: starts a background job converting the video to a linear EXR sequence under `<project>/plates/<name>/<name>.<frame>.exr`, returns `{job}`.
  `colorspace` is one of the ids `/api/health` lists under `colorspaces`; `firstFrame` and `lastFrame` (0 based, inclusive) and `maxSize` are optional.
- GET /api/video/progress?job=: polls an import job, `{frame, total, done, error, result}`; `result` is the summary `lensed_host.video.import_to_exr` returns, present once `done` is true and `error` is null. The job is forgotten once polled after it finishes.

`frame` is a frame number; with it, `path` is a sequence pattern (`%04d`, `%d`, or `####`) and the frame's file is read.
A `path` that names a video file reads the frame of that index, 0 based, as an image of float channels R, G, B in scene linear Rec. 709 (`lensed_host.footage`); without `frame` it reads frame 0.
`inputSpace` is the id of the color space a video is encoded in, one of the ids `/api/health` lists under `colorspaces`; it defaults to the space the file's color tags name, then `rec709_bt1886`.
Paths are cleaned first: surrounding whitespace, one pair of surrounding quotes, and a file:// prefix are removed.
Input paths that are relative resolve against the repository root, then against `<project>/plates/`; one found in neither is an error that names both places.
The project folder defaults to `project/` beside this file and is set with `--project`.
Output paths (`/api/exr/write`) that are relative resolve against the output root, the repository root unless set with `--output-root`.
`channels` for emitters is `{"color": [r, g, b], "position": [x, y, z]}`, and missing entries are guessed with the `preset` (default generic).
`cameraToWorld` defaults to the EXR camera metadata, `eflMm` defaults to the paraxial efl of `rig.lens`, and `eflXMm`, the x z section focal length of an anamorphic lens, defaults to `eflMm`.
`imageScaleMm` is the image scale [across, down] in mm of `imageScale(rig, rig.sources.assumedDistanceMm)` in core/sources.js, the pinhole that maps plate pixels to directions; it defaults to [`eflXMm`, `eflMm`], and radiance is the plate value times across down over `eflXMm` `eflMm` (`lensed_host.sources`).
`colorspace` is `rec709`, `acescg`, or `aces2065-1`; it defaults to the EXR header hint (`exr.colorspace_hint`), then `rec709`, and the color pass is converted to the rig's working space (`rig.render.colorspace`, defaulting to `rec709`) before extraction.
The response's `workingColorspace` names the space the emitters' `radiance` ended up in.
API requests must carry a Host of 127.0.0.1 or localhost, and a same origin Origin header when one is present.
Static GET and HEAD requests must carry the same Host, and a path through a folder or file whose name starts with a dot is not served, except `lenses/.thumbs`.
JSON POST bodies must be sent as application/json.
"""

import argparse
import base64
import functools
import hashlib
import json
import math
import os
import platform
import re
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import traceback
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

REPO_ROOT = Path(__file__).resolve().parent
HOST_PY = REPO_ROOT / "host" / "py"
DEFAULT_PORT = 8190
BIND_ADDRESS = "127.0.0.1"
REEXEC_ENV = "LENSED_SIDECAR_REEXEC"
LENS_KINDS = {".json": "rig", ".txt": "pbrt", ".dat": "pbrt"}
DEFAULT_PROJECT = REPO_ROOT / "project"
# Largest file /api/upload accepts, in bytes (4 GiB).
UPLOAD_MAX_BYTES = 4 * 1024**3
UPLOAD_CHUNK_BYTES = 1024 * 1024
VIDEO_TYPES = {".mp4", ".mov", ".mxf", ".mkv", ".webm"}
# Image formats the page uploads for OpenImageIO to read, SIDECAR_IMAGE_TYPES of host/web/panes/sourcesInput.js.
SIDECAR_IMAGE_TYPES = {".tif", ".tiff", ".dpx", ".webp", ".bmp", ".tga", ".gif"}
UPLOAD_TYPES = {".exr", ".usd", ".usda", ".usdc", ".usdz"} | VIDEO_TYPES | SIDECAR_IMAGE_TYPES
BROWSE_TYPES = {
    "exr": [("OpenEXR", "*.exr"), ("All files", "*.*")],
    "usd": [("USD stage", "*.usd *.usda *.usdc *.usdz"), ("All files", "*.*")],
    "video": [("Video", "*.mp4 *.mov *.mxf *.mkv *.webm"), ("All files", "*.*")],
    # The sources pane's source row: plate images and videos in one dialog.
    "source": [
        ("Images and video", "*.exr *.hdr *.pic *.png *.jpg *.jpeg *.tif *.tiff *.dpx *.webp *.bmp *.tga *.gif *.mp4 *.mov *.mxf *.mkv *.webm"),
        ("Images", "*.exr *.hdr *.pic *.png *.jpg *.jpeg *.tif *.tiff *.dpx *.webp *.bmp *.tga *.gif"),
        ("Video", "*.mp4 *.mov *.mxf *.mkv *.webm"),
        ("All files", "*.*"),
    ],
    # A folder dialog, for export output folders.
    "folder": None,
}
# Dialog titles of the kinds that are not named by a file type.
BROWSE_TITLES = {"source": "Open an image or video"}
# Background video import jobs, keyed by a job id: {frame, total, done, error, result}. Polled by GET /api/video/progress.
_VIDEO_JOBS_LOCK = threading.Lock()
_VIDEO_JOBS = {}
_VIDEO_JOB_NEXT_ID = [1]


def _import_sidecar():
    """Import the sidecar package from host/py and return (modules, error)."""
    if str(HOST_PY) not in sys.path:
        sys.path.insert(0, str(HOST_PY))
    try:
        import lensed_host
        from lensed_host import channels, color, depth, exr, footage, sources, usd, video
    except ImportError as error:
        return None, error
    return {
        "package": lensed_host, "channels": channels, "color": color, "depth": depth, "exr": exr,
        "footage": footage, "sources": sources, "usd": usd, "video": video,
    }, None


SIDECAR, SIDECAR_ERROR = _import_sidecar()
# Errors of the sidecar whose message is written for the person who opened the file, answered 400 with the message alone.
PLAIN_ERRORS = (SIDECAR["usd"].StageError,) if SIDECAR else ()

# Sequence listing reads file names only and needs none of the sidecar's libraries.
from lensed_host import sequence as SEQUENCE  # noqa: E402
# The lens library (lens packs and the user's own lenses) needs only the standard library.
from lensed_host import lenslib as LENSLIB  # noqa: E402


def venv_python():
    """Return the interpreter of host/py/.venv, or None when the environment does not exist."""
    for relative in ("Scripts/python.exe", "bin/python"):
        candidate = HOST_PY / ".venv" / relative
        if candidate.is_file():
            return candidate
    return None


class ApiError(Exception):
    def __init__(self, status, message):
        super().__init__(message)
        self.status = status


def jsonable(value):
    """Convert numpy values and non finite floats to plain JSON values."""
    if isinstance(value, dict):
        return {str(k): jsonable(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [jsonable(v) for v in value]
    if hasattr(value, "tolist"):
        return jsonable(value.tolist())
    if isinstance(value, float) and not math.isfinite(value):
        return None
    return value


def clean_path(text):
    """Return a typed or pasted path without surrounding whitespace, one pair of surrounding quotes, or a file:// prefix.

    Windows Explorer's "Copy as path" wraps the path in double quotes, and macOS Finder can add single quotes.
    Matches cleanPath in host/web/io/files.js.
    """
    path = str(text or "").strip()
    if len(path) >= 2 and path[0] in "\"'" and path[-1] == path[0]:
        path = path[1:-1].strip()
    if path.lower().startswith("file://"):
        path = unquote(re.sub(r"^file://(localhost)?", "", path, flags=re.IGNORECASE))
        # A Windows file URL keeps a slash before the drive letter.
        if re.match(r"^/[A-Za-z]:", path):
            path = path[1:]
    return path


def output_root(handler):
    """Return the folder relative output paths resolve against, the server's `output_root` or the repository root."""
    return Path(getattr(handler.server, "output_root", REPO_ROOT))


def resolve_path(handler, text):
    """Return an output path: a relative one resolves against the output root."""
    text = clean_path(text)
    if not text:
        raise ApiError(HTTPStatus.BAD_REQUEST, "path is required")
    path = Path(text).expanduser()
    if not path.is_absolute():
        path = output_root(handler) / path
    return path.resolve()


def plates_dir(handler):
    """Return the folder uploads are stored in, `<project>/plates`."""
    return Path(getattr(handler.server, "project_dir", DEFAULT_PROJECT)) / "plates"


def _frame_number(value):
    if value is None or value == "":
        return None
    try:
        frame = int(value)
    except (TypeError, ValueError):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"frame must be an integer, got {value!r}") from None
    if frame < 0:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"frame must be >= 0, got {frame}")
    return frame


def _candidates(handler, given):
    """Return the places a path is looked up: itself when absolute, else the repository root and the plates folder."""
    return [given] if given.is_absolute() else [REPO_ROOT / given, plates_dir(handler) / given]


def _not_found(handler, given, shown):
    if given.is_absolute():
        return ApiError(HTTPStatus.NOT_FOUND, f"no such file: {shown}")
    places = " and ".join(str(c.parent.resolve()) for c in _candidates(handler, given))
    return ApiError(
        HTTPStatus.NOT_FOUND,
        f"{shown} not found: a relative path is looked up in {places}. Use Browse, drop the file on the app, or enter an absolute path.",
    )


def resolve_input(handler, text, frame=None):
    """Resolve a path to an existing input file, substituting `frame` into a sequence pattern.

    An absolute path is used as given.
    A relative path is looked up against the repository root, then against the plates folder of the project.
    A path found nowhere raises a 404 whose message names the places it was looked up in.
    """
    text = clean_path(text)
    if not text:
        raise ApiError(HTTPStatus.BAD_REQUEST, "path is required")
    frame = _frame_number(frame)
    given = Path(text).expanduser()
    for candidate in _candidates(handler, given):
        path = Path(SEQUENCE.frame_path(candidate, frame)) if frame is not None else candidate
        if path.is_file():
            return path.resolve()
    raise _not_found(handler, given, SEQUENCE.frame_path(given, frame) if frame is not None else str(given))


def _require_sidecar():
    if SIDECAR is None:
        raise ApiError(HTTPStatus.SERVICE_UNAVAILABLE, f"sidecar unavailable: {SIDECAR_ERROR}")
    return SIDECAR


def api_health(handler, query, body):
    versions = SIDECAR["package"].library_versions() if SIDECAR else {}
    colorspaces, colorspace_notes = SIDECAR["color"].input_spaces() if SIDECAR else ([], [])
    return {
        "ok": SIDECAR is not None,
        "python": platform.python_version(),
        "executable": sys.executable,
        "versions": versions,
        "error": None if SIDECAR else str(SIDECAR_ERROR),
        "channelPresets": sorted(SIDECAR["channels"].PRESETS) if SIDECAR else [],
        "colorspaces": colorspaces,
        "colorspaceNotes": colorspace_notes,
    }


def _pbrt_stub_meta(path, text):
    """Build a meta object for a pbrt lens file from its file name and header comments."""
    comments = []
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        if not line.startswith("#"):
            break
        comments.append(line.lstrip("#").strip().strip('"').strip())
    source = ""
    notes = []
    for line in comments:
        if line.lower().startswith("source:"):
            source = line.split(":", 1)[1].strip()
        elif line.lower().startswith("pbrt lens file") or line.lower().split()[:1] == ["radius"]:
            continue
        elif line:
            notes.append(line)
    meta = {"category": "reference", "maker": "pbrt-v4 scenes", "source": source, "type": notes[0] if notes else "pbrt lens file"}
    efl = re.search(r"(\d+(?:\.\d+)?)mm$", path.stem)
    if efl:
        meta["nominalEflMm"] = float(efl.group(1))
    f_number = re.search(r"\bf/?(\d+(?:\.\d+)?)\b", " ".join(notes), re.IGNORECASE)
    if f_number:
        meta["nominalFNumber"] = float(f_number.group(1))
    meta["notes"] = "; ".join(notes)
    meta["stub"] = True
    return meta


def _lens_meta(path, kind, data):
    """Return (title, meta, error) for a lens file from its bytes."""
    if kind not in ("pbrt", "rig"):
        return path.stem, {}, None
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        return path.stem, {}, str(error)
    if kind == "pbrt":
        return path.stem, _pbrt_stub_meta(path, text), None
    try:
        rig = json.loads(text)
    except json.JSONDecodeError as error:
        return path.stem, {}, f"not valid JSON: {error}"
    if not isinstance(rig, dict):
        return path.stem, {}, "not a rig object"
    meta = rig.get("meta") if isinstance(rig.get("meta"), dict) else {}
    title = rig.get("name") if isinstance(rig.get("name"), str) and rig.get("name") else path.stem
    return title, meta, None


# Hashes of the lens files of each lenses folder, (linked, stored): those under linked folders, whose previews are kept apart, and the others.
# The lens listing fills them, and a preview stored for a hash in neither has them read again from the files.
_LENS_HASHES = {}


def _linked(path, root):
    """Whether a file under root sits in a folder that is a link (a symbolic link or a junction), as a local lens collection outside the repository is."""
    folder = path.parent
    while folder != root and root in folder.parents:
        if folder.is_symlink() or (hasattr(folder, "is_junction") and folder.is_junction()):
            return True
        folder = folder.parent
    return False


# Folders of lenses/ that hold a local collection, linked or copied in.
COLLECTION_FOLDERS = ("p2p", "anamorphic-patents")
# Folders of lenses/ that hold the public copies of collection lenses, each under the file name of its original.
PUBLIC_PATENT_FOLDERS = ("patents/anamorphic", "patents/photo")


def _same_lens_key(kind, title, meta):
    """The key two lens files share when they hold the same lens: (meta.source, title) of a rig with a source, else None."""
    source = meta.get("source")
    if kind != "rig" or not isinstance(source, str) or not source:
        return None
    return (source, title)


def _lens_files(root):
    """The files under a lenses folder, outside its dot folders, in order, with linked folders followed."""
    if not root.is_dir():
        return []
    found = []
    for folder, dirs, files in os.walk(root, followlinks=True):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        found.extend(Path(folder) / name for name in files if not name.startswith("."))
    return sorted(found)


def _file_hash(path):
    return hashlib.sha1(path.read_bytes()).hexdigest()[:16]


def lens_hashes(root):
    """Reads the hashes of the lens files under root, (linked, stored), and keeps them for _thumb_path."""
    linked, stored = set(), set()
    for path in _lens_files(root):
        (linked if _linked(path, root) else stored).add(_file_hash(path))
    _LENS_HASHES[root] = (linked, stored)
    return linked, stored


def lens_listing(thumb_stored=None, root=None):
    """The files under lenses/ (or root), each with its title, meta, and hash; `thumb_stored(hash)` says whether a gallery preview of that file is stored, and adds `thumb` to each entry.
    A lens of a collection folder is left out when a file of the same name is stored in a public patent folder.
    A lens of a linked folder or a collection folder is left out when a lens stored elsewhere has the same meta.source and name."""
    root = Path(root) if root is not None else REPO_ROOT / "lenses"
    lenses = []
    keys = []
    public_names = set()
    linked_hashes, stored_hashes = set(), set()
    # Each file is read once; its hash is kept before the previews are looked up, so each lens finds its own folder.
    files = []
    for path in _lens_files(root):
        try:
            data = path.read_bytes()
        except OSError as error:
            data, read_error = b"", str(error)
        else:
            read_error = None
        files.append((path, data, read_error, hashlib.sha1(data).hexdigest()[:16], _linked(path, root)))
    for _, _, _, hash_, linked in files:
        (linked_hashes if linked else stored_hashes).add(hash_)
    _LENS_HASHES[root] = (linked_hashes, stored_hashes)
    for path, data, read_error, hash_, linked in files:
        kind = LENS_KINDS.get(path.suffix.lower(), "other")
        title, meta, error = _lens_meta(path, kind, data)
        error = read_error or error
        entry = {
            "name": path.relative_to(root).as_posix(),
            "path": (Path("lenses") / path.relative_to(root)).as_posix(),
            "kind": kind,
            "bytes": len(data),
            "hash": hash_,
            "title": title,
            "meta": meta,
        }
        if linked:
            entry["linked"] = True
        if error:
            entry["error"] = error
        if thumb_stored is not None:
            entry["thumb"] = bool(thumb_stored(entry["hash"]))
        lenses.append(entry)
        rel = path.relative_to(root)
        keys.append((linked or rel.parts[0] in COLLECTION_FOLDERS, rel.parts[0] in COLLECTION_FOLDERS, path.name, _same_lens_key(kind, title, meta)))
        if not linked and rel.parent.as_posix() in PUBLIC_PATENT_FOLDERS:
            public_names.add(path.name)
    stored = {key for collected, _, _, key in keys if key is not None and not collected}
    lenses = [entry for entry, (collected, in_collection, file_name, key) in zip(lenses, keys) if not ((in_collection and file_name in public_names) or (collected and key in stored))]
    return {"lenses": lenses}


def _library(handler):
    """The lens library of a server: its lenses folder, the studio folders of LENSED_LENS_PATH, and the user folder, read from the environment on each call."""
    return LENSLIB.Library.from_env(_lenses_dir(handler))


def api_lenses(handler, query, body):
    thumbs = query.get("thumbs", [""])[0]
    listing = lens_listing((lambda hash_: _thumb_path(handler, hash_, thumbs).is_file()) if thumbs else None, _lenses_dir(handler))
    listing["lenses"].extend(_library(handler).gallery(thumbs or None))
    return listing


def _library_error(error):
    """A lens library error as an answer: 404 for a pack or lens that is not there, 400 otherwise, with the message of the Rust routes."""
    missing = error.kind in ("PackNotInstalled", "LensNotInPack", "LensMissing", "NotInstalled")
    return ApiError(HTTPStatus.NOT_FOUND if missing else HTTPStatus.BAD_REQUEST, str(error))


def api_lens_file(handler, query, body):
    """The lens file a reference names, read only from inside a lens folder."""
    reference = query.get("ref", [""])[0]
    if not reference:
        raise ApiError(HTTPStatus.BAD_REQUEST, "ref is required")
    try:
        path = _library(handler).resolve_path(reference)
    except LENSLIB.LibraryError as error:
        raise _library_error(error) from None
    return ("application/json", path.read_bytes())


def api_packs(handler, query, body):
    library = _library(handler)
    roots = [{"kind": r.kind, "path": LENSLIB.shown(r.path)} for r in library.roots.all()]
    user = LENSLIB.shown(library.roots.user) if library.roots.user is not None else None
    return {"packs": [p.to_json() for p in library.packs()], "roots": roots, "user": user}


# Largest readme GET /api/packs/readme reads, in bytes (MAX_FILE_BYTES of engine/lensed-library).
PACK_FILE_MAX_BYTES = 10 * 1024 * 1024


def api_packs_readme(handler, query, body):
    """The readme text of an installed pack, from the folder `root` names (a `rootPath` of GET /api/packs), else from the copy in use."""
    id_ = query.get("id", [""])[0]
    root = query.get("root", [""])[0]
    pack = next((p for p in _library(handler).packs() if p.id == id_ and (LENSLIB.shown(p.root.path) == root if root else not p.shadowed)), None)
    if pack is None:
        raise ApiError(HTTPStatus.NOT_FOUND, f"lens pack {id_} is not installed")
    file = pack.manifest.readme if pack.manifest else None
    if not (isinstance(file, str) and file and not file.startswith(".") and not any(c in file for c in "/\\:")):
        raise ApiError(HTTPStatus.NOT_FOUND, f"lens pack {id_} has no readme")
    path = pack.dir / file
    try:
        size = path.stat().st_size
    except OSError:
        raise ApiError(HTTPStatus.NOT_FOUND, f"lens pack {id_} has no readme") from None
    if size > PACK_FILE_MAX_BYTES:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"the readme of lens pack {id_} is larger than {PACK_FILE_MAX_BYTES} bytes")
    text = path.read_bytes().decode("utf-8", errors="replace")
    return {"id": pack.id, "name": pack.name, "version": pack.version, "file": file, "text": text}


# The command line that installs and removes lens packs, built by `cargo build --release -p lensed-cli` in engine/.
LENSED_CLI = REPO_ROOT / "engine" / "target" / "release" / ("lensed.exe" if sys.platform == "win32" else "lensed")
# Largest pack zip POST /api/packs/install accepts, in bytes (PACK_MAX_BYTES of engine/lensed-session/src/api/packs.rs).
PACK_MAX_BYTES = 100 * 1024 * 1024


def _pack_user_root(library):
    if library.roots.user is None:
        raise ApiError(HTTPStatus.BAD_REQUEST, "no user lens folder on this machine: APPDATA (Windows) or HOME is not set")
    return library.roots.user


def _run_cli(args, shown_as=None):
    """Runs the lensed command line; returns its standard output, or raises ApiError with its message, a refusal's findings joined by semicolons and a temporary path shown as `shown_as`."""
    if not LENSED_CLI.is_file():
        raise ApiError(HTTPStatus.NOT_FOUND, "Install lens packs with the desktop app or lensed pack install")
    done = subprocess.run([str(LENSED_CLI), *args], capture_output=True, text=True, encoding="utf-8", timeout=600)
    if done.returncode == 0:
        return done.stdout
    message = done.stderr.strip()
    message = message[len("lensed: ") :] if message.startswith("lensed: ") else message
    head, sep, findings = message.partition(" refused:\n")
    if sep:
        message = f"{head} refused: " + "; ".join(line.strip() for line in findings.splitlines() if line.strip())
    if shown_as:
        message = message.replace(args[2], shown_as).replace(args[2].replace("\\", "/"), shown_as)
    status = HTTPStatus.NOT_FOUND if " is not installed in " in message else HTTPStatus.BAD_REQUEST
    raise ApiError(status, message)


def api_packs_install(handler, query, body):
    """Installs the pack zip of the body into the user folder through `lensed pack install --json`."""
    if not body:
        raise ApiError(HTTPStatus.BAD_REQUEST, "the body must hold the bytes of a lens pack zip")
    if len(body) > PACK_MAX_BYTES:
        raise ApiError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, f"lens pack zips are at most {PACK_MAX_BYTES} bytes")
    label = unquote(handler.headers.get("X-File-Name") or "").strip() or "pack.zip"
    root = _pack_user_root(_library(handler))
    with tempfile.TemporaryDirectory(prefix="lensed-pack-") as folder:
        zip_path = Path(folder) / "pack.zip"
        zip_path.write_bytes(body)
        report = json.loads(_run_cli(["pack", "install", str(zip_path), "--to", str(root), "--json"], label))
    return {"ok": True, **report}


def api_packs_remove(handler, query, body):
    """Removes a pack from the user folder through `lensed pack remove --json`; a pack the app uses from a studio folder is refused."""
    id_ = body.get("id")
    if not isinstance(id_, str):
        raise ApiError(HTTPStatus.BAD_REQUEST, "id must be a pack id")
    # An id that is not a pack id is refused here, so no request text reaches the command line as an option.
    if not LENSLIB.valid_pack_id(id_):
        raise _library_error(LENSLIB._bad_reference(id_, "not a pack id"))
    library = _library(handler)
    root = _pack_user_root(library)
    found = library.find_pack(id_)
    if found is not None and found.root.kind != "user":
        raise ApiError(HTTPStatus.BAD_REQUEST, f"lens pack {id_} is installed in the studio folder {LENSLIB.shown(found.root.path)}, which the app does not change")
    report = json.loads(_run_cli(["pack", "remove", id_, "--from", str(root), "--json"]))
    return {"ok": True, **report}


# The static lens listing a copy of the app served without serve.py reads in place of GET /api/lenses.
LENS_INDEX = REPO_ROOT / "lenses" / ".thumbs" / "index.json"


def write_lens_index(version):
    """Writes lenses/.thumbs/index.json: the listing of GET /api/lenses?thumbs=<version> without the lenses of linked folders, with `thumbs`, the preview version its `thumb` flags are for."""
    stored = REPO_ROOT / "lenses" / ".thumbs" / version
    listing = lens_listing(lambda hash_: (stored / (hash_ + ".webp")).is_file())
    lenses = [entry for entry in listing["lenses"] if not entry.get("linked")]
    LENS_INDEX.parent.mkdir(parents=True, exist_ok=True)
    LENS_INDEX.write_text(json.dumps({"thumbs": version, "lenses": lenses}, indent=1) + "\n", encoding="utf-8")
    return len(lenses)


# Largest gallery preview accepted, in bytes of WebP.
THUMB_MAX_BYTES = 1024 * 1024
_THUMB_KEY = re.compile(r"^[0-9a-z]{1,32}$")


def _lenses_dir(handler):
    """The lenses folder of a server, `lenses/` or the server's `lenses_dir`."""
    return Path(getattr(handler.server, "lenses_dir", REPO_ROOT / "lenses"))


def _thumb_path(handler, hash_, version, write=False):
    """The file of one gallery preview, `lenses/.thumbs/<v>/<hash>.webp` (or the server's `thumbs_dir`), or `<project>/lens-thumbs/<v>/<hash>.webp` for a lens in a linked folder; hash and version are short lowercase words, so no path can leave the folder.
    The folder is decided by the lens file of that hash; with `write`, a hash not yet seen has the lens files read again, and one no lens file has goes to the project folder.
    The previews sit beside the lenses, so every user of one install shares them and an app build carries them; the lens listing skips the dot folder."""
    hash_, version = str(hash_ or ""), str(version or "")
    if not _THUMB_KEY.match(hash_) or not _THUMB_KEY.match(version):
        raise ApiError(HTTPStatus.BAD_REQUEST, "hash and v must be 1 to 32 lowercase letters or digits")
    shared = Path(getattr(handler.server, "thumbs_dir", REPO_ROOT / "lenses" / ".thumbs")) / version / (hash_ + ".webp")
    # A lens in a linked folder keeps its preview in the project folder, which is not part of the repository or of an app build.
    project = Path(getattr(handler.server, "project_dir", DEFAULT_PROJECT))
    local = Path(getattr(handler.server, "local_thumbs_dir", project / "lens-thumbs")) / version / (hash_ + ".webp")
    root = _lenses_dir(handler)
    linked, stored = _LENS_HASHES.get(root, (set(), set()))
    if write and hash_ not in linked and hash_ not in stored:
        linked, stored = lens_hashes(root)
    if hash_ in linked:
        return local
    if hash_ in stored:
        return shared
    if write:
        return local
    return local if local.is_file() and not shared.is_file() else shared


def api_lens_thumb(handler, query, body):
    hash_, version = query.get("hash", [""])[0], query.get("v", [""])[0]
    path = _thumb_path(handler, hash_, version)
    if not path.is_file():
        path = _library(handler).preview(hash_, version) or path
    if not path.is_file():
        raise ApiError(HTTPStatus.NOT_FOUND, "no preview stored")
    return ("image/webp", path.read_bytes())


def api_lens_thumb_write(handler, query, body):
    """Stores a gallery preview through a temporary file and a rename, so a reader never gets half a file."""
    library = _library(handler)
    store = library.preview_store(str(body.get("hash") or ""), str(body.get("v") or ""))
    if store is not None and any(e["hash"] == body.get("hash") for e in library.gallery()):
        path = store
    else:
        path = _thumb_path(handler, body.get("hash"), body.get("v"), write=True)
    data = base64.b64decode(str(body.get("webp", "")), validate=True)
    if not (data[:4] == b"RIFF" and data[8:12] == b"WEBP"):
        raise ApiError(HTTPStatus.BAD_REQUEST, "webp is not a WebP file")
    if len(data) > THUMB_MAX_BYTES:
        raise ApiError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, f"previews are at most {THUMB_MAX_BYTES} bytes")
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".%d.tmp" % threading.get_ident())
    tmp.write_bytes(data)
    os.replace(tmp, path)
    return {"ok": True, "bytes": len(data)}


def _footage(handler, sidecar, path, frame, input_space):
    """The source of one frame of footage (`lensed_host.footage.source`): the resolved image file, or the frame of a video file read from `input_space`."""
    return sidecar["footage"].source(resolve_input(handler, path, frame), _frame_number(frame), input_space or None)


def api_exr_info(handler, query, body):
    sidecar = _require_sidecar()
    src = _footage(handler, sidecar, query.get("path", [""])[0], query.get("frame", [None])[0], query.get("inputSpace", [None])[0])
    return sidecar["footage"].info(src)


def api_exr_preview(handler, query, body):
    sidecar = _require_sidecar()
    png = sidecar["footage"].preview_png(
        _footage(handler, sidecar, body.get("path"), body.get("frame"), body.get("inputSpace")),
        body.get("channels"),
        exposure=float(body.get("exposure", 0.0)),
        max_size=body.get("maxSize"),
        colorspace=body.get("colorspace") or None,
    )
    return ("image/png", png)


def _rig(body):
    rig = body.get("rig")
    if not isinstance(rig, dict):
        raise ApiError(HTTPStatus.BAD_REQUEST, "rig is required")
    return rig


def api_exr_emitters(handler, query, body):
    sidecar = _require_sidecar()
    exr, sources = sidecar["footage"], sidecar["sources"]
    path = _footage(handler, sidecar, body.get("path"), body.get("frame"), body.get("inputSpace"))
    rig = _rig(body)
    mode = (rig.get("sources") or {}).get("mode")
    if mode not in ("luminance", "position"):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"sources.mode {mode!r} does not read an EXR")

    described = exr.info(path)
    requested = body.get("channels") or {}
    if isinstance(requested, list):
        requested = {"color": requested}
    guessed = sidecar["channels"].guess(described["channels"], body.get("preset", "generic"))
    color = requested.get("color") or guessed["color"]
    if not color:
        raise ApiError(HTTPStatus.BAD_REQUEST, "no color channels found, pass channels.color")
    used = {"color": color}
    efl = body.get("eflMm")
    efl_x = body.get("eflXMm")
    image_scale = body.get("imageScaleMm")
    if image_scale is not None and not (isinstance(image_scale, list) and len(image_scale) == 2 and all(isinstance(v, (int, float)) for v in image_scale)):
        raise ApiError(HTTPStatus.BAD_REQUEST, "imageScaleMm must be two numbers [across, down]")
    hint = described.get("colorspace")
    colorspace = body.get("colorspace") or (hint["colorspace"] if hint else "rec709")
    if colorspace not in sources.PRIMARIES:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"colorspace must be one of {sorted(sources.PRIMARIES)}, got {colorspace!r}")

    if mode == "luminance":
        planes = exr.read_channels(path, color)
        image = _stack([planes[n] for n in color])
        emitters = sources.emitters_from_luminance(image, rig, efl_mm=efl, colorspace=colorspace, efl_x_mm=efl_x, image_scale_mm=image_scale)
    else:
        position = requested.get("position") or guessed["position"]
        if not position:
            raise ApiError(HTTPStatus.BAD_REQUEST, "no position channels found, pass channels.position")
        used["position"] = position
        camera_to_world = body.get("cameraToWorld") or (described["camera"] or {}).get("cameraToWorld")
        if camera_to_world is None:
            raise ApiError(HTTPStatus.BAD_REQUEST, "no camera matrix in the EXR, pass cameraToWorld")
        planes = exr.read_channels(path, list(color) + list(position))
        emitters = sources.emitters_from_positions(
            _stack([planes[n] for n in position]), _stack([planes[n] for n in color]), camera_to_world, rig,
            efl_mm=efl, colorspace=colorspace, efl_x_mm=efl_x, image_scale_mm=image_scale,
        )
    return {
        "path": str(path),
        "mode": mode,
        "channels": used,
        "colorspace": colorspace,
        "colorspaceHint": hint,
        "workingColorspace": sources.working_space(rig),
        "camera": described["camera"],
        "emitters": emitters,
    }


def _depth_layer(text, frame):
    """An existing depth layer file: relative to the repository root, with the frame filled into its token, as document.rs depth_files resolves it."""
    text = clean_path(text)
    if not text:
        raise ApiError(HTTPStatus.BAD_REQUEST, "every depth layer needs a path")
    path = Path(SEQUENCE.frame_path(text, frame))
    if not path.is_absolute():
        path = REPO_ROOT / path
    if not path.is_file():
        raise ApiError(HTTPStatus.NOT_FOUND, f"no such file: {path}")
    return path.resolve()


def api_depth_sample(handler, query, body):
    sidecar = _require_sidecar()
    return sidecar["depth"].sample(body, lambda text, frame: resolve_input(handler, text, frame), _depth_layer)


def api_depth_reading(handler, query, body):
    sidecar = _require_sidecar()
    return sidecar["depth"].evidence(body, _depth_layer)


def _stack(planes):
    import numpy

    return numpy.stack(planes, axis=-1)


def _stage_unit_to_mm(scene, rig):
    """Millimeters per stage unit: the stage's authored metersPerUnit times 1000, else the rig's camera.sceneUnitToMm."""
    if scene.get("metersPerUnitAuthored") and scene.get("metersPerUnit", 0) > 0:
        return scene["metersPerUnit"] * 1000.0, "stage"
    return float((rig.get("camera") or {}).get("sceneUnitToMm", 10.0)), "rig"


def _scene_lights(value):
    """A host's scene lights dict, checked for the fields the emitter mapping reads, with the optional ones filled in."""
    if not isinstance(value, dict):
        raise ApiError(HTTPStatus.BAD_REQUEST, "scene must be an object")
    lights = value.get("lights")
    if not isinstance(lights, list) or not all(isinstance(light, dict) for light in lights):
        raise ApiError(HTTPStatus.BAD_REQUEST, "scene.lights must be a list of objects")
    camera = value.get("camera")
    if camera is not None:
        matrix = camera.get("cameraToWorld") if isinstance(camera, dict) else None
        if not isinstance(matrix, list) or len(matrix) != 16:
            raise ApiError(HTTPStatus.BAD_REQUEST, "scene.camera.cameraToWorld must be 16 numbers")
    return {
        "camera": camera,
        "lights": lights,
        "metersPerUnit": value.get("metersPerUnit", 0.01),
        "metersPerUnitAuthored": bool(value.get("metersPerUnitAuthored", False)),
        "upAxis": value.get("upAxis", "Y"),
        "timeCode": value.get("timeCode"),
    }


def _visible_fraction(light):
    """The light's `visibleFraction` clamped to [0, 1], 1 when absent."""
    fraction = light.get("visibleFraction")
    return 1.0 if fraction is None else min(1.0, max(0.0, float(fraction)))


def _occlusion(body):
    """The body's `occlusion` switch (default false) and its `occlusionIgnore` prim path patterns, split at commas and white space as the Nuke node's Ignore knob is."""
    occlusion = body.get("occlusion", False)
    if not isinstance(occlusion, bool):
        raise ApiError(HTTPStatus.BAD_REQUEST, "occlusion must be a boolean")
    ignore = body.get("occlusionIgnore", "")
    if ignore is None:
        ignore = ""
    if not isinstance(ignore, str):
        raise ApiError(HTTPStatus.BAD_REQUEST, "occlusionIgnore must be a string")
    return occlusion, tuple(p for p in re.split(r"[\s,]+", ignore) if p)


def _no_camera(name):
    """The message for a stage or a host's scene without a camera, which USD sources are placed from."""
    return f"{name} has no camera to place its lights from"


def api_usd_emitters(handler, query, body):
    """Emitters for one frame of a USD stage.

    `lights` is an optional {lightPath: {enabled, gain, color, intensity, exposure, shape, radius}} selection (`sources.usd.lights` of the rig document, docs/INPUTS.md); a light left out is enabled at gain 1, and a mesh or xform that is not a light is read only when its entry has `enabled` true.
    `includeDome` (default false) includes dome lights as a single placeholder emitter pointed down the camera axis.
    `time` is an optional time code for an animated stage; omitted, the stage start time is used when authored, else the default time.
    `skipped` lists lights that did not become emitters, each with its `path`, `type`, and `reason` (`disabled`, `dome`, `unsupportedType`, `occluded`, or `behindCameraOrNoDirection`).
    `scene`, given in place of `path`, `cameraPrim`, and `time`, is a `lights_and_camera` dict already read by a host, and the stage is not opened.
    `occlusion` (default false) gives each light of a stage file the share of its area the camera sees past the stage's meshes, and `occlusionIgnore` names meshes that do not block (_occlusion, `lensed_host.usd.light_visibility`); a host's `scene` carries its own.
    """
    sidecar = _require_sidecar()
    rig = _rig(body)
    if body.get("scene") is not None:
        scene = _scene_lights(body["scene"])
        name = "the scene"
    else:
        path = resolve_input(handler, body.get("path"))
        occlusion, ignore = _occlusion(body)
        scene = sidecar["usd"].lights_and_camera(path, body.get("cameraPrim"), body.get("time"),
                                                 scene_unit_mm=(rig.get("camera") or {}).get("sceneUnitToMm"), selection=body.get("lights"),
                                                 occlusion=occlusion, occlusion_ignore=ignore)
        name = path.name
    if scene["camera"] is None:
        raise ApiError(HTTPStatus.BAD_REQUEST, _no_camera(name))
    unit_to_mm, unit_source = _stage_unit_to_mm(scene, rig)
    staged = {**rig, "camera": {**(rig.get("camera") or {}), "sceneUnitToMm": unit_to_mm}}
    selection = body.get("lights")
    include_dome = bool(body.get("includeDome", False))
    emitters = sidecar["sources"].emitters_from_lights(
        scene["lights"], scene["camera"]["cameraToWorld"], staged, selection=selection, include_dome=include_dome
    )
    emitted_paths = {emitter.get("lightPath") for emitter in emitters}
    skipped = []
    for light in scene["lights"]:
        path = light.get("path")
        if path in emitted_paths:
            continue
        choice = (selection or {}).get(path, {})
        kind = light.get("type", "")
        if choice.get("enabled") is False:
            reason = "disabled"
        elif kind == "DomeLight":
            reason = "dome"
        elif kind in ("GeometryLight", "PluginLight", "PortalLight") or (light.get("isGeometryLight") and light.get("radius") is None):
            reason = "unsupportedType"
        elif _visible_fraction(light) <= 0.0:
            reason = "occluded"
        else:
            reason = "behindCameraOrNoDirection"
        skipped.append({"path": path, "type": kind, "reason": reason})
    return {
        "camera": scene["camera"],
        "lights": len(scene["lights"]),
        "metersPerUnit": scene["metersPerUnit"],
        "sceneUnitToMm": unit_to_mm,
        "sceneUnitSource": unit_source,
        "upAxis": scene["upAxis"],
        "timeCode": scene["timeCode"],
        "emitters": emitters,
        "skipped": skipped,
    }


def api_usd_camera(handler, query, body):
    """The camera of a USD stage, for position mode plates whose EXR carries no camera matrix."""
    sidecar = _require_sidecar()
    path = resolve_input(handler, body.get("path"))
    scene = sidecar["usd"].lights_and_camera(path, body.get("cameraPrim"), body.get("time"), scene_unit_mm=_scene_unit(body))
    if scene["camera"] is None:
        raise ApiError(HTTPStatus.BAD_REQUEST, _no_camera(path.name))
    return {"camera": scene["camera"], "metersPerUnit": scene["metersPerUnit"], "upAxis": scene["upAxis"]}


def api_usd_inventory(handler, query, body):
    """Every camera and every light of a USD stage, with a value per authored time code (`lensed_host.usd.stage_inventory`), for the sources pane's camera and light pickers."""
    sidecar = _require_sidecar()
    return sidecar["usd"].stage_inventory(resolve_input(handler, body.get("path")), scene_unit_mm=_scene_unit(body))


def _scene_unit(body):
    """The body's sceneUnitToMm, millimeters per scene unit for a stage that does not author metersPerUnit, or None."""
    value = body.get("sceneUnitToMm")
    return float(value) if isinstance(value, (int, float)) and value > 0 else None


def _write_metadata(text):
    """Parse the optional X-Metadata header: a percent encoded JSON object of string or number values."""
    if not text:
        return None
    try:
        value = json.loads(unquote(text))
    except json.JSONDecodeError as error:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"X-Metadata is not valid JSON: {error}") from None
    return _check_metadata(value, "X-Metadata")


def _check_metadata(value, label):
    if not isinstance(value, dict):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{label} must be a JSON object")
    for key, item in value.items():
        if isinstance(item, bool) or not isinstance(item, (str, int, float)):
            raise ApiError(HTTPStatus.BAD_REQUEST, f"{label} value {key!r} must be a string or a number")
    return value


def _write_layers(handler, sidecar, path, body):
    """Write a framed layers body (`lensed_host.exr.parse_layers_body`): every layer upsampled to the image size, float16 or float32, plus the optional PNG preview of the bare R, G, B layer."""
    exr = sidecar["exr"]
    try:
        header, layers = exr.parse_layers_body(body)
    except (ValueError, UnicodeDecodeError) as error:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"layers body: {error}") from None
    metadata = _check_metadata(header.get("metadata") or {}, "metadata")
    width, height = int(header["width"]), int(header["height"])
    png = header.get("png")
    png_path = None
    if png:
        png_path = resolve_path(handler, png.get("path", ""))
        if png_path.suffix.lower() != ".png":
            raise ApiError(HTTPStatus.BAD_REQUEST, "png.path must end in .png")
    names = [name for name, *_ in layers]
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        exr.write_layers(path, width, height, [(name, array) for name, array, *_ in layers], header["dtype"] == "half", metadata)
    except ValueError as error:
        raise ApiError(HTTPStatus.BAD_REQUEST, str(error)) from None
    result = {"ok": True, "path": str(path), "width": width, "height": height, "layers": names, "dtype": header["dtype"]}
    if png_path is not None:
        beauty = next((array for name, array, *_ in layers if name == ""), None)
        if beauty is None or beauty.shape[:2] != (height, width):
            raise ApiError(HTTPStatus.BAD_REQUEST, "png needs a full size layer named \"\"")
        png_path.parent.mkdir(parents=True, exist_ok=True)
        result["png"] = exr.write_preview(png_path, beauty, float(png.get("exposure", 0.0)))
    return result


def api_exr_write(handler, query, body):
    sidecar = _require_sidecar()
    import numpy

    path = resolve_path(handler, query.get("path", [""])[0])
    if path.suffix.lower() != ".exr":
        raise ApiError(HTTPStatus.BAD_REQUEST, "path must end in .exr")
    if handler.headers.get("Content-Type", "").split(";")[0].strip() == sidecar["exr"].LAYERS_CONTENT_TYPE:
        return _write_layers(handler, sidecar, path, body)
    try:
        width = int(handler.headers.get("X-Width", ""))
        height = int(handler.headers.get("X-Height", ""))
    except ValueError:
        raise ApiError(HTTPStatus.BAD_REQUEST, "X-Width and X-Height must be integers") from None
    names = [n.strip() for n in handler.headers.get("X-Channels", "").split(",") if n.strip()]
    if width <= 0 or height <= 0 or not names:
        raise ApiError(HTTPStatus.BAD_REQUEST, "X-Width, X-Height, and X-Channels are required")
    expected = width * height * len(names) * 4
    if len(body) != expected:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"body has {len(body)} bytes, expected {expected}")
    metadata = _write_metadata(handler.headers.get("X-Metadata", ""))
    pixels = numpy.frombuffer(body, dtype="<f4").reshape(height, width, len(names))
    path.parent.mkdir(parents=True, exist_ok=True)
    sidecar["exr"].write(path, {name: pixels[:, :, k] for k, name in enumerate(names)}, metadata)
    return {"ok": True, "path": str(path), "width": width, "height": height, "channels": names}


def _frame_shape(path):
    """The display window size and the channel names of every part of an image file, which the frames of one sequence share."""
    return [(tuple(part["displayWindow"][2:]), tuple(part["rawChannels"])) for part in SIDECAR["exr"].parts(path)]


def api_sequence(handler, query, body):
    text = clean_path(query.get("path", [""])[0])
    if not text:
        raise ApiError(HTTPStatus.BAD_REQUEST, "path is required")
    given = Path(text).expanduser()
    error = None
    for candidate in _candidates(handler, given):
        try:
            if SIDECAR is not None and SIDECAR["video"].is_video(candidate):
                return SIDECAR["video"].sequence(candidate.resolve())
            listing = SEQUENCE.list_sequence(candidate.resolve())
            if SIDECAR is None:
                return listing
            return SEQUENCE.apart_from_neighbors(listing, candidate.resolve(), _frame_shape)
        except FileNotFoundError as missing:
            error = missing
    if given.is_absolute():
        raise ApiError(HTTPStatus.NOT_FOUND, str(error))
    raise _not_found(handler, given, text)


def _upload_name(text):
    """Return the file name from the percent encoded X-File-Name header, refusing anything but a bare EXR or USD file name."""
    name = unquote(text or "").strip()
    if not name or name in (".", "..") or "/" in name or "\\" in name:
        raise ApiError(HTTPStatus.BAD_REQUEST, "X-File-Name must hold a bare file name")
    if any(ch in name for ch in '<>:"|?*') or any(ord(ch) < 32 for ch in name):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"X-File-Name {name!r} has characters a file name cannot hold")
    if Path(name).suffix.lower() not in UPLOAD_TYPES:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"only {', '.join(sorted(UPLOAD_TYPES))} files are uploaded, got {name!r}")
    return name


def api_upload(handler, query, body):
    """Stream the request body to `<project>/plates/<name>` through a `.part` file, replaced into place when complete."""
    name = _upload_name(handler.headers.get("X-File-Name"))
    try:
        length = int(handler.headers.get("Content-Length", ""))
    except ValueError:
        raise ApiError(HTTPStatus.LENGTH_REQUIRED, "Content-Length is required") from None
    if length < 0 or length > UPLOAD_MAX_BYTES:
        handler.close_connection = True
        raise ApiError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, f"{name} is {length} bytes; uploads are limited to {UPLOAD_MAX_BYTES} bytes")
    if length == 0:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{name} is empty")
    folder = plates_dir(handler)
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / name
    partial = folder / (name + ".part")
    remaining = length
    try:
        with open(partial, "wb") as out:
            while remaining > 0:
                chunk = handler.rfile.read(min(UPLOAD_CHUNK_BYTES, remaining))
                if not chunk:
                    raise ApiError(HTTPStatus.BAD_REQUEST, f"{name}: the body ended after {length - remaining} of {length} bytes")
                out.write(chunk)
                remaining -= len(chunk)
        if SIDECAR is not None and SIDECAR["video"].is_video(target):
            SIDECAR["video"].replace_file(partial, target.resolve())
        else:
            os.replace(partial, target)
    finally:
        if partial.exists():
            partial.unlink()
    return {"path": str(target.resolve()), "name": name, "bytes": length}


_BROWSE_LOCK = threading.Lock()
_BROWSE_STATE = {"directory": None}


def _ask_open_file(title, filetypes, initial):
    """Show a native open dialog on its own thread, wait for it, and return the chosen path or None; filetypes None asks for a folder."""
    result = {}

    def run():
        import tkinter
        from tkinter import filedialog

        root = tkinter.Tk()
        root.withdraw()
        root.attributes("-topmost", True)
        try:
            if filetypes is None:
                result["path"] = filedialog.askdirectory(parent=root, title=title, initialdir=initial, mustexist=False)
            else:
                result["path"] = filedialog.askopenfilename(parent=root, title=title, filetypes=filetypes, initialdir=initial)
        finally:
            root.destroy()

    thread = threading.Thread(target=run, name="lensed-browse", daemon=True)
    thread.start()
    thread.join()
    return result.get("path") or None


def api_browse(handler, query, body):
    kind = body.get("kind", "exr")
    if kind not in BROWSE_TYPES:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"kind must be one of {sorted(BROWSE_TYPES)}, got {kind!r}")
    if not _BROWSE_LOCK.acquire(blocking=False):
        raise ApiError(HTTPStatus.CONFLICT, "a file dialog is already open on the server machine")
    try:
        if kind == "folder":
            out = output_root(handler) / "out"
            initial = _BROWSE_STATE.get("folder") or str(out if out.is_dir() else output_root(handler))
            path = _ask_open_file("Choose an output folder", None, initial)
        else:
            plates = plates_dir(handler)
            initial = _BROWSE_STATE["directory"] or str(plates if plates.is_dir() else REPO_ROOT)
            path = _ask_open_file(BROWSE_TITLES.get(kind, f"Open {kind.upper()}"), BROWSE_TYPES[kind], initial)
    finally:
        _BROWSE_LOCK.release()
    if path:
        path = str(Path(path).resolve())
        if kind == "folder":
            _BROWSE_STATE["folder"] = path
        else:
            _BROWSE_STATE["directory"] = str(Path(path).parent)
    return {"path": path}


def api_reveal(handler, query, body):
    """Open a folder in the file manager of the machine running this server; a file path opens its folder."""
    path = resolve_path(handler, body.get("path", ""))
    folder = path if path.is_dir() else path.parent
    if not folder.is_dir():
        raise ApiError(HTTPStatus.NOT_FOUND, f"{folder} is not a folder")
    if not hasattr(os, "startfile"):
        raise ApiError(HTTPStatus.NOT_IMPLEMENTED, f"opening a folder is supported on Windows only; the folder is {folder}")
    os.startfile(str(folder))
    return {"ok": True, "path": str(folder)}


def api_video_info(handler, query, body):
    sidecar = _require_sidecar()
    return sidecar["video"].probe(resolve_input(handler, query.get("path", [""])[0]))


def api_video_release(handler, query, body):
    """Close the sidecar's open reader of a video file, for a server in another process that is about to replace the file (`Api::upload` of the desktop app)."""
    sidecar = _require_sidecar()
    path = resolve_path(handler, body.get("path", ""))
    sidecar["video"].release(path)
    return {"ok": True, "path": str(path)}


def api_video_frame(handler, query, body):
    """One frame of a video file as raw pixels: the width and height as little endian uint32, then float32 RGB, pixel interleaved, rows top first, scene linear Rec. 709.

    `maxSize` limits the longer side: the frame is box averaged by the smallest integer step that fits.
    """
    sidecar = _require_sidecar()
    path = resolve_input(handler, query.get("path", [""])[0])
    if not sidecar["video"].is_video(path):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name} is not a video file")
    frame = sidecar["video"].Frame(path, _frame_number(query.get("frame", [None])[0]) or 0, query.get("inputSpace", [None])[0] or None)
    pixels = sidecar["video"].frame_pixels(frame)
    limit = query.get("maxSize", [None])[0]
    step = max(1, math.ceil(max(pixels.shape[:2]) / int(limit))) if limit else 1
    if step > 1:
        planes = sidecar["video"].frame_channels(frame, ["R", "G", "B"], step=step)
        pixels = _stack([planes[n] for n in ("R", "G", "B")])
    height, width = pixels.shape[:2]
    return ("application/octet-stream", struct.pack("<II", width, height) + pixels.astype("<f4", copy=False).tobytes())


def _video_job_id():
    with _VIDEO_JOBS_LOCK:
        job_id = str(_VIDEO_JOB_NEXT_ID[0])
        _VIDEO_JOB_NEXT_ID[0] += 1
    return job_id


def api_video_import(handler, query, body):
    """Start a video import job in the background and return its id; GET /api/video/progress polls it.

    Body: {path, name, colorspace, firstFrame, lastFrame, maxSize}.
    `colorspace` is one of the ids `/api/health` lists under `colorspaces`.
    The EXR sequence is written to `<project>/plates/<name>/<name>.<frame>.exr`.
    """
    sidecar = _require_sidecar()
    path = resolve_input(handler, body.get("path"))
    name = str(body.get("name") or Path(path).stem).strip()
    if not name:
        raise ApiError(HTTPStatus.BAD_REQUEST, "name is required")
    space_id = body.get("colorspace")
    if not space_id:
        raise ApiError(HTTPStatus.BAD_REQUEST, "colorspace is required")
    first_frame = body.get("firstFrame")
    last_frame = body.get("lastFrame")
    max_size = body.get("maxSize")
    sidecar["video"].check_import(path, space_id, first_frame, last_frame)
    folder = plates_dir(handler)

    job_id = _video_job_id()
    state = {"frame": 0, "total": None, "done": False, "error": None, "result": None}
    with _VIDEO_JOBS_LOCK:
        _VIDEO_JOBS[job_id] = state

    def on_progress(frame, total):
        state["frame"] = frame
        state["total"] = total

    def run():
        try:
            state["result"] = sidecar["video"].import_to_exr(
                path, folder, name, space_id,
                first_frame=first_frame, last_frame=last_frame, max_size=max_size, on_progress=on_progress,
            )
        except Exception as error:  # noqa: BLE001 - reported to the poller, not raised on a background thread
            state["error"] = f"{type(error).__name__}: {error}"
        finally:
            state["done"] = True

    threading.Thread(target=run, name="lensed-video-import", daemon=True).start()
    return {"job": job_id}


def api_video_progress(handler, query, body):
    job_id = query.get("job", [""])[0]
    with _VIDEO_JOBS_LOCK:
        state = _VIDEO_JOBS.get(job_id)
        if state is not None and state["done"]:
            del _VIDEO_JOBS[job_id]
    if state is None:
        raise ApiError(HTTPStatus.NOT_FOUND, f"no such video import job: {job_id!r}")
    out = {"frame": state["frame"], "total": state["total"], "done": state["done"], "error": state["error"]}
    if state["done"] and state["error"] is None:
        out["result"] = state["result"]
    return out


LINK_SUFFIX = ".lensedlink.json"
RETURN_SUFFIX = ".lensedreturn.json"


def _link_path(handler, text):
    """A host link file: it must exist and end in .lensedlink.json, so the return path derived from it can only be its sibling."""
    path = resolve_path(handler, text)
    if not path.name.endswith(LINK_SUFFIX):
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name} is not a link file (*{LINK_SUFFIX})")
    if not path.is_file():
        raise ApiError(HTTPStatus.NOT_FOUND, f"{path} does not exist")
    return path


STARTUP_SCENE = "startup.lensedscene.json"


def input_exists(handler, text):
    """Whether a path names an input on disk: a file, or a frame pattern of which a frame exists; a relative path is looked up as `resolve_input` looks it up."""
    if not isinstance(text, str):
        return False
    text = clean_path(text)
    if not text:
        return False
    for candidate in _candidates(handler, Path(text).expanduser()):
        if candidate.is_file():
            return True
        parts = SEQUENCE.split_name(candidate.name)
        if parts is not None and parts["frame"] is None:
            try:
                SEQUENCE.list_sequence(candidate)
                return True
            except FileNotFoundError:
                pass
    return False


def api_files_exist(handler, query, body):
    """One boolean per path of `paths`, for the footage of a scene file the app opens (docs/SCENE.md, Scene files)."""
    paths = body.get("paths")
    if not isinstance(paths, list):
        raise ApiError(HTTPStatus.BAD_REQUEST, "paths must be an array of strings")
    return {"exists": [input_exists(handler, p) for p in paths]}


def api_startup(handler, query, body):
    """The startup scene of the project folder, `<project>/startup.lensedscene.json`; 404 when there is none."""
    path = Path(getattr(handler.server, "project_dir", DEFAULT_PROJECT)) / STARTUP_SCENE
    if not path.is_file():
        raise ApiError(HTTPStatus.NOT_FOUND, f"{path} does not exist")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as err:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name}: {err}") from err


def api_link_read(handler, query, body):
    path = _link_path(handler, query.get("path", [""])[0])
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as err:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name}: {err}") from err


def api_link_view(handler, query, body):
    """The viewer transform a link file names (link.view: {config, colorspace, display, view, size, shaperMinStops, shaperRangeStops}), built from the host's OCIO config (lensed_host.color.display_view_lut)."""
    path = _link_path(handler, query.get("path", [""])[0])
    try:
        view = (json.loads(path.read_text(encoding="utf-8")).get("link") or {}).get("view") or {}
    except ValueError as err:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name}: {err}") from err
    if not isinstance(view.get("config"), str) or not view.get("config") or not isinstance(view.get("view"), str):
        raise ApiError(HTTPStatus.NOT_FOUND, f"{path.name} names no viewer transform")
    size = int(view.get("size") or 0)
    if not 2 <= size <= 128:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"{path.name}: view size must be 2 to 128, got {size}")
    color = _require_sidecar()["color"]
    try:
        rgb = color.display_view_lut(view["config"], view.get("colorspace") or "scene_linear", view.get("display") or "", view["view"], size,
                                     float(view.get("shaperMinStops", -12.0)), float(view.get("shaperRangeStops", 22.0)))
    except Exception as err:
        raise ApiError(HTTPStatus.BAD_REQUEST, f"viewer transform: {err}") from err
    return ("application/octet-stream", rgb.astype("<f4").tobytes())


def api_link_write(handler, query, body):
    """Writes the scene beside the link file, through a temporary file and a rename, so the host never reads half a file."""
    path = _link_path(handler, body.get("path", ""))
    scene = body.get("scene")
    if not isinstance(scene, dict):
        raise ApiError(HTTPStatus.BAD_REQUEST, "scene must be an object")
    out = path.with_name(path.name[: -len(LINK_SUFFIX)] + RETURN_SUFFIX)
    tmp = out.with_name(out.name + ".tmp")
    tmp.write_text(json.dumps(scene, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, out)
    return {"ok": True, "path": str(out)}


GET_ROUTES = {
    "/api/health": api_health,
    "/api/lenses": api_lenses,
    "/api/lenses/thumb": api_lens_thumb,
    "/api/lenses/file": api_lens_file,
    "/api/packs": api_packs,
    "/api/packs/readme": api_packs_readme,
    "/api/exr/info": api_exr_info,
    "/api/sequence": api_sequence,
    "/api/video/info": api_video_info,
    "/api/video/frame": api_video_frame,
    "/api/video/progress": api_video_progress,
    "/api/link/read": api_link_read,
    "/api/link/view": api_link_view,
    "/api/startup": api_startup,
}
POST_ROUTES = {
    "/api/exr/preview": api_exr_preview,
    "/api/exr/emitters": api_exr_emitters,
    "/api/depth/sample": api_depth_sample,
    "/api/depth/reading": api_depth_reading,
    "/api/usd/emitters": api_usd_emitters,
    "/api/usd/camera": api_usd_camera,
    "/api/usd/inventory": api_usd_inventory,
    "/api/exr/write": api_exr_write,
    "/api/upload": api_upload,
    "/api/browse": api_browse,
    "/api/reveal": api_reveal,
    "/api/video/import": api_video_import,
    "/api/video/release": api_video_release,
    "/api/link/write": api_link_write,
    "/api/lenses/thumb": api_lens_thumb_write,
    "/api/files/exist": api_files_exist,
    "/api/packs/install": api_packs_install,
    "/api/packs/remove": api_packs_remove,
}
RAW_BODY_ROUTES = {"/api/exr/write", "/api/packs/install"}
# Routes that read the request body from the socket themselves.
STREAM_ROUTES = {"/api/upload"}


# Dot folders the page reads files from, as tuples of path segments from the repository root.
STATIC_DOT_FOLDERS = {("lenses", ".thumbs")}


def _dot_segment_allowed(segments):
    """Whether every segment of a path that starts with a dot opens one of STATIC_DOT_FOLDERS."""
    for index, segment in enumerate(segments):
        if segment.startswith(".") and tuple(segments[: index + 1]) not in STATIC_DOT_FOLDERS:
            return False
    return True


def static_path_allowed(url_path, file_path, root):
    """Whether a static file may be served: no segment of the URL path, and no segment of the file's resolved path under root, starts with a dot outside STATIC_DOT_FOLDERS.
    The resolved path catches another spelling of a dot folder, such as a Windows short name."""
    segments = []
    for segment in re.split(r"[/\\]", unquote(url_path)):
        if segment in ("", "."):
            continue
        if segment == "..":
            if segments:
                segments.pop()
            continue
        segments.append(segment)
    if not _dot_segment_allowed(segments):
        return False
    try:
        relative = Path(os.path.realpath(file_path)).relative_to(os.path.realpath(root))
    except ValueError:
        # A file reached through a linked folder resolves outside the root, and only its URL path is checked.
        return True
    return _dot_segment_allowed(relative.parts)


class Handler(SimpleHTTPRequestHandler):
    """Static files from the repository root plus the JSON API, with caching disabled."""

    extensions_map = {
        **SimpleHTTPRequestHandler.extensions_map,
        ".js": "text/javascript",
        ".mjs": "text/javascript",
        ".json": "application/json",
        ".wgsl": "text/plain; charset=utf-8",
        ".md": "text/plain; charset=utf-8",
        ".txt": "text/plain; charset=utf-8",
        ".usda": "text/plain; charset=utf-8",
        ".exr": "image/x-exr",
        ".hdr": "image/vnd.radiance",
        ".wasm": "application/wasm",
    }

    def end_headers(self):
        self.send_header("Cache-Control", "no-store, no-cache, must-revalidate, max-age=0")
        self.send_header("Pragma", "no-cache")
        self.send_header("Expires", "0")
        super().end_headers()

    def log_message(self, format, *args):
        if not getattr(self.server, "quiet", False):
            super().log_message(format, *args)

    def do_GET(self):
        route = urlsplit(self.path).path
        if route.startswith("/api/"):
            self._api(GET_ROUTES)
        elif self._static_allowed():
            super().do_GET()

    def do_HEAD(self):
        if self._static_allowed():
            super().do_HEAD()

    def _static_allowed(self):
        """Whether a static request may be answered: it must be addressed to this server, and its file must not sit under a dot folder; a refused request is answered here."""
        if not self._host_allowed():
            self.send_error(HTTPStatus.FORBIDDEN, "requests must be addressed to 127.0.0.1 or localhost")
            return False
        if not static_path_allowed(urlsplit(self.path).path, self.translate_path(self.path), self.directory):
            self.send_error(HTTPStatus.NOT_FOUND, "File not found")
            return False
        return True

    def _host_allowed(self):
        port = self.server.server_address[1]
        return self.headers.get("Host", "") in {f"127.0.0.1:{port}", f"localhost:{port}", "127.0.0.1", "localhost"}

    def do_POST(self):
        self._api(POST_ROUTES)

    def _send(self, status, content_type, payload):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def _send_json(self, status, value):
        self._send(status, "application/json", json.dumps(jsonable(value)).encode("utf-8"))

    def _check_origin(self):
        port = self.server.server_address[1]
        if not self._host_allowed():
            raise ApiError(HTTPStatus.FORBIDDEN, "API requests must be addressed to 127.0.0.1 or localhost")
        origin = self.headers.get("Origin")
        if origin is not None and origin not in {f"http://127.0.0.1:{port}", f"http://localhost:{port}"}:
            raise ApiError(HTTPStatus.FORBIDDEN, f"cross origin API request from {origin} refused")

    def _api(self, routes):
        parts = urlsplit(self.path)
        try:
            self._check_origin()
            route = routes.get(parts.path)
            if route is None:
                raise ApiError(HTTPStatus.NOT_FOUND, f"no API route {self.command} {parts.path}")
            length = int(self.headers.get("Content-Length") or 0)
            if parts.path == "/api/packs/install" and length > PACK_MAX_BYTES:
                self.close_connection = True
                raise ApiError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, f"lens pack zips are at most {PACK_MAX_BYTES} bytes")
            raw = self.rfile.read(length) if length and parts.path not in STREAM_ROUTES else b""
            body = raw
            if self.command == "POST" and parts.path not in RAW_BODY_ROUTES and parts.path not in STREAM_ROUTES:
                content_type = self.headers.get("Content-Type", "").split(";")[0].strip().lower()
                if content_type != "application/json":
                    raise ApiError(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, "POST bodies must be application/json")
                try:
                    body = json.loads(raw or b"{}")
                except json.JSONDecodeError as error:
                    raise ApiError(HTTPStatus.BAD_REQUEST, f"invalid JSON: {error}") from None
                if not isinstance(body, dict):
                    raise ApiError(HTTPStatus.BAD_REQUEST, "JSON body must be an object")
            result = route(self, parse_qs(parts.query), body)
            if isinstance(result, tuple):
                self._send(HTTPStatus.OK, result[0], result[1])
            else:
                self._send_json(HTTPStatus.OK, result)
        except ApiError as error:
            self._send_json(error.status, {"error": str(error)})
        except FileNotFoundError as error:
            self._send_json(HTTPStatus.NOT_FOUND, {"error": str(error)})
        except PLAIN_ERRORS as error:
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": str(error)})
        except (ValueError, KeyError, TypeError) as error:
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"{type(error).__name__}: {error}"})
        except Exception as error:
            traceback.print_exc()
            self._send_json(HTTPStatus.INTERNAL_SERVER_ERROR, {"error": f"{type(error).__name__}: {error}"})


class Server(ThreadingHTTPServer):
    """The threaded server, listening with the largest backlog the system allows.

    Windows refuses a connection that arrives while the backlog is full, and socketserver's backlog is 5.
    """

    request_queue_size = socket.SOMAXCONN


def make_server(port=DEFAULT_PORT, quiet=False, project=None, output_root=None):
    """Create a threaded server on 127.0.0.1 serving the repository root, without starting it.

    `project` is the project folder, whose `plates/` holds uploaded files; it defaults to `project/` beside this file.
    `output_root` is the folder relative output paths resolve against; it defaults to the repository root.
    """
    handler = functools.partial(Handler, directory=str(REPO_ROOT))
    server = Server((BIND_ADDRESS, port), handler)
    server.daemon_threads = True
    server.quiet = quiet
    server.project_dir = Path(project).resolve() if project else DEFAULT_PROJECT
    server.output_root = Path(output_root).resolve() if output_root else REPO_ROOT
    return server


def _reexec_under_venv():
    """Run this script under host/py/.venv when the sidecar did not import, and return its exit code or None."""
    if SIDECAR is not None or os.environ.get(REEXEC_ENV):
        return None
    python = venv_python()
    if python is None or Path(sys.executable).resolve() == python.resolve():
        return None
    env = dict(os.environ, **{REEXEC_ENV: "1"})
    child = subprocess.Popen([str(python), str(Path(__file__).resolve()), *sys.argv[1:]], env=env)
    while True:
        try:
            return child.wait()
        except KeyboardInterrupt:
            continue


def parse_args(argv=None):
    """The command line of serve.py: the port, the project folder, the output root, and --write-lens-index."""
    parser = argparse.ArgumentParser(description="Lensed dev server and sidecar")
    parser.add_argument("port", nargs="?", type=int, default=DEFAULT_PORT)
    parser.add_argument("--project", default=str(DEFAULT_PROJECT), help="project folder; dropped files are stored in its plates folder")
    parser.add_argument("--output-root", default=str(REPO_ROOT), help="folder relative output paths resolve against")
    parser.add_argument("--write-lens-index", metavar="VERSION", help="write lenses/.thumbs/index.json for gallery preview version VERSION (v3, as host/web/panes/lensPreview.js PREVIEW_VERSION) and exit")
    parser.add_argument("--end-with", metavar="PID", type=int, help="end when process PID ends (macOS)")
    return parser.parse_args(argv)


def end_with(pid):
    """Ends this process when process pid ends, however it ends, through the kernel's exit event (kqueue, macOS)."""
    import select

    queue = select.kqueue()
    event = select.kevent(pid, filter=select.KQ_FILTER_PROC, flags=select.KQ_EV_ADD | select.KQ_EV_ONESHOT, fflags=select.KQ_NOTE_EXIT)
    try:
        queue.control([event], 0)
    except ProcessLookupError:
        os._exit(0)

    def wait():
        queue.control(None, 1)
        os._exit(0)

    threading.Thread(target=wait, daemon=True).start()


def main():
    args = parse_args()
    if args.end_with:
        end_with(args.end_with)
    if args.write_lens_index:
        count = write_lens_index(args.write_lens_index)
        print(f"lensed: wrote {LENS_INDEX} with {count} lenses", flush=True)
        return

    code = _reexec_under_venv()
    if code is not None:
        sys.exit(code)
    if SIDECAR is None:
        if venv_python() is None:
            reason = f"sidecar environment {HOST_PY / '.venv'} not found"
        else:
            reason = f"sidecar failed to import under {sys.executable} ({SIDECAR_ERROR})"
        print(f"lensed: {reason}; serving static files only, /api routes answer 503.", flush=True)

    server = make_server(args.port, project=args.project, output_root=args.output_root)
    print(f"lensed: serving {REPO_ROOT} at http://{BIND_ADDRESS}:{args.port}/", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
