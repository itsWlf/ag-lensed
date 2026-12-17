"""The lens library of Lensed: the built in, studio, and user lens folders, lens references, installed lens packs, and the menu and gallery listings (docs/PACKS.md).

This module mirrors the Rust crate engine/lensed-library (roots.rs, reference.rs, manifest.rs, library.rs) without install, verify, or remove, which only the Rust crate does.
It imports nothing outside the standard library, so the OpenFX bundle carries it to the Nuke panel as Resources/python/lenslib.py.
host/py/tests/test_lenslib.py compares its listings with those of the `lensed` command line on the fixture pack.
"""

import hashlib
import json
import os
import sys
from pathlib import Path

# The version of this build of Lensed and the rig schema version it reads (core/version.js LENSED_VERSION, core/rig.js RIG_VERSION).
LENSED_VERSION = "0.1.1"
RIG_VERSION = 1

# The environment variable that lists the studio lens folders, separated by ";" on Windows and ":" elsewhere.
LENS_PATH_VAR = "LENSED_LENS_PATH"
# The manifest format version this build reads, and the manifest's file name.
MANIFEST_VERSION = 1
MANIFEST_FILE = "lensed-pack.json"
# The group name of the user's own lenses in listings.
MY_LENSES = "My lenses"

WINDOWS, MACOS, LINUX = "windows", "macos", "linux"


class LibraryError(Exception):
    """An error of the lens library; `kind` names it as the Rust LibraryError variant does, and the message is the same text."""

    def __init__(self, kind, message, **fields):
        super().__init__(message)
        self.kind = kind
        self.fields = fields


def _bad_reference(reference, reason):
    return LibraryError("BadReference", f"lens reference {json.dumps(reference)}: {reason}", reference=reference, reason=reason)


def _pack_not_installed(id_, file):
    return LibraryError(
        "PackNotInstalled",
        f"lens pack {id_} is not installed (lens {file}). Install it, or add its folder to {LENS_PATH_VAR}.",
        id=id_,
        file=file,
    )


def _lens_not_in_pack(id_, version, file):
    return LibraryError(
        "LensNotInPack", f"lens pack {id_} {version} has no lens {file}. Install the version of the pack that has it.", id=id_, version=version, file=file
    )


def _lens_missing(reference):
    return LibraryError("LensMissing", f"lens {reference} is not in the lens library", reference=reference)


def _no_root(root):
    return LibraryError("NoRoot", f"no {root} lens folder on this machine", root=root)


def _refused(pack, findings):
    message = f"lens pack {pack} refused: {findings[0] if findings else 'no reason given'}"
    if len(findings) > 1:
        message += f" (and {len(findings) - 1} more)"
    return LibraryError("Refused", message, pack=pack, findings=findings)


def current_os():
    """The system whose folder rules apply; every system that is not Windows or macOS takes the Linux rules."""
    if sys.platform == "win32":
        return WINDOWS
    if sys.platform == "darwin":
        return MACOS
    return LINUX


def shown(path):
    """A path as hosts are handed it: forward slashes, so a network path reads //server/share/..., without the verbatim prefix of a canonical Windows path."""
    text = str(path).replace("\\", "/")
    if text.startswith("//?/UNC/"):
        return "//" + text[len("//?/UNC/") :]
    if text.startswith("//?/"):
        return text[len("//?/") :]
    return text


def lens_hash(data):
    """The hash a lens file is known by: the first 16 hex digits of the SHA-1 of its bytes, the name of its gallery preview."""
    return hashlib.sha1(data).hexdigest()[:16]


def split_lens_path(value, os_name):
    """The folders of a LENSED_LENS_PATH value: separated by ";" on Windows and ":" elsewhere, empty entries skipped."""
    sep = ";" if os_name == WINDOWS else ":"
    return [Path(p.strip()) for p in value.split(sep) if p.strip()]


def user_root(os_name, get):
    """The per user folder of `os_name` from the environment `get` reads, or None when the variables it needs are not set."""

    def var(name):
        value = get(name)
        return Path(value) if value else None

    if os_name == WINDOWS:
        appdata = var("APPDATA")
        return appdata / "Lensed" if appdata else None
    if os_name == MACOS:
        home = var("HOME")
        return home / "Library" / "Application Support" / "Lensed" if home else None
    data = var("XDG_DATA_HOME")
    if data is not None and not (data.is_absolute() or str(get("XDG_DATA_HOME")).startswith("/")):
        data = None
    if data is None:
        home = var("HOME")
        data = home / ".local" / "share" if home else None
    return data / "lensed" if data else None


class Root:
    """One root: its kind ("builtin", "studio", or "user") and its folder."""

    def __init__(self, kind, path):
        self.kind = kind
        self.path = Path(path)

    def packs_dir(self):
        return self.path / "packs"

    def __eq__(self, other):
        return isinstance(other, Root) and (self.kind, self.path) == (other.kind, other.path)

    def __repr__(self):
        return f"Root({self.kind!r}, {shown(self.path)!r})"


class Roots:
    """The roots of one host: the built in lenses/ it ships, the studio folders of LENSED_LENS_PATH, and the per user folder."""

    def __init__(self, builtin=None, studio=(), user=None):
        self.builtin = Path(builtin) if builtin is not None else None
        self.studio = [Path(p) for p in studio]
        self.user = Path(user) if user is not None else None

    @classmethod
    def from_env(cls, builtin=None, environ=None, os_name=None):
        """The roots of this process, or of the mapping `environ` on `os_name`."""
        env = os.environ if environ is None else environ
        os_name = os_name or current_os()
        studio = split_lens_path(env.get(LENS_PATH_VAR, ""), os_name)
        return cls(builtin, studio, user_root(os_name, env.get))

    def pack_roots(self):
        """The roots that hold packs, in search order: the studio folders, then the user folder."""
        out = [Root("studio", p) for p in self.studio]
        if self.user is not None:
            out.append(Root("user", self.user))
        return out

    def all(self):
        """Every root in search order."""
        out = [Root("builtin", self.builtin)] if self.builtin is not None else []
        return out + self.pack_roots()

    def user_lenses(self):
        return self.user / "lenses" if self.user is not None else None

    def user_thumbs(self):
        return self.user / "thumbs" if self.user is not None else None


def _reserved_name(name):
    stem = name.split(".")[0].lower()
    return stem in ("con", "prn", "aux", "nul") or (stem[:3] in ("com", "lpt") and len(stem) == 4 and stem[3].isdigit() and stem[3].isascii())


_ID_CHARS = set("abcdefghijklmnopqrstuvwxyz0123456789.-")
_NAME_CHARS = _ID_CHARS | {"_"}


def valid_pack_id(id_):
    """Whether `id_` is a pack id: 3 to 64 of a to z, 0 to 9, ".", and "-", starting with a letter or digit and not ending with "."."""
    return (
        3 <= len(id_.encode("utf-8")) <= 64
        and id_[0] in "abcdefghijklmnopqrstuvwxyz0123456789"
        and all(c in _ID_CHARS for c in id_)
        and not id_.endswith(".")
        and not _reserved_name(id_)
    )


def valid_pack_name(name):
    """Whether `name` is one part of a lower case pack path."""
    return (
        bool(name)
        and len(name.encode("utf-8")) <= 128
        and all(c in _NAME_CHARS for c in name)
        and not name.startswith(".")
        and not name.endswith(".")
        and not _reserved_name(name)
    )


def check_path(path, lower):
    """Returns why a relative reference path is refused, or None: forward slashes, no empty, ".", or ".." part, no drive letter, colon, backslash, or leading slash."""
    if not path:
        return "the path is empty"
    if "\\" in path:
        return "a backslash is not allowed; use forward slashes"
    if path.startswith("/"):
        return "an absolute path is not allowed"
    if ":" in path:
        return "a drive letter or colon is not allowed"
    if any(ord(c) < 32 or 127 <= ord(c) < 160 for c in path):
        return "a control character is not allowed"
    for part in path.split("/"):
        if part == "":
            return "an empty path part is not allowed"
        if part in (".", ".."):
            return "a . or .. path part is not allowed"
        if lower and not valid_pack_name(part):
            return f"{json.dumps(part)} is not a lower case name of a to z, 0 to 9, dots, underscores, and dashes"
    return None


def is_reference(text):
    """Whether `text` is a pack or user reference, the forms a scene or a script takes in place of a file path."""
    return text.startswith("pack:") or text.startswith("user:")


def parse_reference(text):
    """Parses a reference into ("builtin", path), ("pack", id, file), or ("user", path); raises LibraryError for one that is refused."""
    if text.startswith("pack:"):
        rest = text[len("pack:") :].lower()
        if "/" not in rest:
            raise _bad_reference(text, "expected pack:<pack id>/<file>")
        id_, file = rest.split("/", 1)
        if not valid_pack_id(id_):
            raise _bad_reference(text, "a pack id is 3 to 64 of a to z, 0 to 9, dots, and dashes, starting with a letter or digit")
        reason = check_path(file, True)
        if reason:
            raise _bad_reference(text, reason)
        return ("pack", id_, file)
    if text.startswith("user:"):
        rest = text[len("user:") :]
        reason = check_path(rest, False)
        if reason:
            raise _bad_reference(text, reason)
        return ("user", rest)
    rest = text[len("lenses/") :] if text.startswith("lenses/") else text
    reason = check_path(rest, False)
    if reason:
        raise _bad_reference(text, reason)
    return ("builtin", rest)


def parse_version(text):
    """A version of three numbers, such as 1.2.0, as a tuple that compares in version order, or None."""
    parts = text.split(".") if isinstance(text, str) else []
    if len(parts) != 3 or not all(p and len(p) <= 9 and p.isascii() and p.isdigit() for p in parts):
        return None
    return tuple(int(p) for p in parts)


def preview_key(text):
    """Whether `text` is a preview version or hash: 1 to 32 lower case letters or digits."""
    return isinstance(text, str) and 1 <= len(text) <= 32 and all(c in "abcdefghijklmnopqrstuvwxyz0123456789" for c in text)


def _plain_name(name, suffix):
    return (
        isinstance(name, str)
        and len(name) > len(suffix)
        and len(name) <= 128
        and name.lower().endswith(suffix)
        and not name.startswith(".")
        and all(c.isascii() and (c.isalnum() or c in "._-") for c in name)
    )


class Manifest:
    """A pack manifest, lensed-pack.json, read as the Rust Manifest reads it."""

    REQUIRED = ("lensedPack", "id", "name", "version", "license", "lenses")

    def __init__(self, doc):
        self.doc = doc
        self.lensed_pack = doc["lensedPack"]
        self.id = doc["id"]
        self.name = doc["name"]
        self.version = doc["version"]
        self.author = doc.get("author", "")
        self.license = doc["license"]
        self.license_line = doc.get("licenseLine", "")
        requires = doc.get("requires") or {}
        self.requires_lensed = requires.get("lensed", "")
        self.requires_rig = requires.get("rig", 0)
        self.readme = doc.get("readme")
        self.preview_version = doc.get("previewVersion")
        self.lenses = [dict(file=l["file"], name=l.get("name", ""), sha1=l["sha1"], preview=l.get("preview")) for l in doc["lenses"]]
        self.presets = list(doc.get("presets") or [])
        self.scenes = list(doc.get("scenes") or [])
        self.aliases = dict(doc.get("aliases") or {})

    @classmethod
    def from_json(cls, text):
        """Reads a manifest from its JSON text; raises ValueError with the reason when it does not read."""
        try:
            doc = json.loads(text)
        except ValueError as e:
            raise ValueError(f"{MANIFEST_FILE} is not valid JSON: {e}") from None
        version = doc.get("lensedPack") if isinstance(doc, dict) else None
        if isinstance(version, bool) or not isinstance(version, int) or version < 0:
            version = None
        if version is not None and version > MANIFEST_VERSION:
            raise ValueError(f"{MANIFEST_FILE} is format version {version}, newer than this build of Lensed reads (up to {MANIFEST_VERSION}); update Lensed")
        if not version:
            raise ValueError(f"{MANIFEST_FILE}: lensedPack must be a format version from 1 to {MANIFEST_VERSION}")
        for key in cls.REQUIRED:
            if key not in doc:
                raise ValueError(f"{MANIFEST_FILE}: missing field `{key}`")
        strings = ("id", "name", "version", "license")
        if not all(isinstance(doc[k], str) for k in strings) or not isinstance(doc["lenses"], list):
            raise ValueError(f"{MANIFEST_FILE}: id, name, version, and license must be strings and lenses a list")
        for lens in doc["lenses"]:
            if not (isinstance(lens, dict) and isinstance(lens.get("file"), str) and isinstance(lens.get("sha1"), str)):
                raise ValueError(f"{MANIFEST_FILE}: every lens must have a file and a sha1")
        return cls(doc)

    def stamp(self):
        """The stamp a lens of this pack carries in meta.pack."""
        return {"id": self.id, "name": self.name, "version": self.version}

    def lens(self, file):
        """The manifest entry of a lens file, following one alias."""
        file = self.aliases.get(file, file)
        return next((l for l in self.lenses if l["file"] == file), None)

    def check(self):
        """Every finding of the manifest's own fields, empty when it is well formed and this build reads it."""
        out = []
        if not valid_pack_id(self.id):
            out.append(f"id {json.dumps(self.id)} is not a pack id (3 to 64 of a to z, 0 to 9, dots, and dashes)")
        if not self.name.strip():
            out.append("name is empty")
        if parse_version(self.version) is None:
            out.append(f"version {json.dumps(self.version)} is not a version of three numbers such as 1.2.0")
        if not _plain_name(self.license, ".txt"):
            out.append(f"license {json.dumps(self.license)} must name a .txt file at the top of the pack")
        if self.readme is not None and not _plain_name(self.readme, ".md"):
            out.append(f"readme {json.dumps(self.readme)} must name a .md file at the top of the pack")
        need = parse_version(self.requires_lensed)
        if need is None:
            out.append(f"requires.lensed {json.dumps(self.requires_lensed)} is not a version such as 0.1.0")
        elif need > parse_version(LENSED_VERSION):
            out.append(f"the pack requires Lensed {self.requires_lensed} or later; this is Lensed {LENSED_VERSION}")
        rig = self.requires_rig if isinstance(self.requires_rig, int) and not isinstance(self.requires_rig, bool) else 0
        if rig < 1:
            out.append("requires.rig must be the highest rig schema version of the pack's lenses, 1 or more")
        elif rig > RIG_VERSION:
            out.append(f"the pack's lenses are rig schema {rig}, newer than this build of Lensed reads (up to {RIG_VERSION}); update Lensed")
        if self.preview_version is not None and not preview_key(self.preview_version):
            out.append(f"previewVersion {json.dumps(self.preview_version)} must be 1 to 32 lower case letters or digits")
        if not self.lenses:
            out.append("the pack lists no lenses")
        files = set()
        for l in self.lenses:
            reason = check_path(l["file"], True)
            if reason:
                out.append(f"lens {json.dumps(l['file'])}: {reason}")
            elif not l["file"].endswith(".json"):
                out.append(f"lens {json.dumps(l['file'])} is not a .json file")
            if l["file"] in files:
                out.append(f"lens {json.dumps(l['file'])} is listed twice")
            files.add(l["file"])
            if not (len(l["sha1"]) == 16 and all(c in "0123456789abcdef" for c in l["sha1"])):
                out.append(f"lens {json.dumps(l['file'])}: sha1 must be 16 lower case hex digits")
            if l["preview"] is not None:
                v = self.preview_version
                if v is None:
                    out.append(f"lens {json.dumps(l['file'])} names a preview and the manifest names no previewVersion")
                elif l["preview"] != f"previews/{v}/{l['sha1']}.webp":
                    out.append(f"lens {json.dumps(l['file'])}: preview must be previews/{v}/{l['sha1']}.webp")
        for items, suffix, label in ((self.presets, ".lens.json", "preset"), (self.scenes, ".lensedscene.json", "scene")):
            for p in items:
                reason = check_path(p, True)
                if reason:
                    out.append(f"{label} {json.dumps(p)}: {reason}")
                elif not p.endswith(suffix):
                    out.append(f"{label} {json.dumps(p)} is not a {suffix} file")
        for src, dst in sorted(self.aliases.items()):
            if check_path(src, True) or check_path(dst, True):
                out.append(f"alias {json.dumps(src)} to {json.dumps(dst)} is not a pair of lower case lens paths")
            elif src in files:
                out.append(f"alias {json.dumps(src)} names a lens the pack lists")
            elif dst not in files:
                out.append(f"alias {json.dumps(src)} points to {json.dumps(dst)}, which the pack does not list")
        return out


class InstalledPack:
    """A pack folder found in a root: its manifest when it reads, why it cannot be used, and whether an earlier root holds the same id."""

    def __init__(self, id_, root):
        self.id = id_
        self.root = root
        self.dir = root.packs_dir() / id_
        self.manifest = None
        self.error = None
        self.shadowed = False
        try:
            text = (self.dir / MANIFEST_FILE).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as e:
            self.error = f"{MANIFEST_FILE} cannot be read: {e}"
            return
        try:
            self.manifest = Manifest.from_json(text)
        except ValueError as e:
            self.error = str(e)
            return
        if self.manifest.id != id_:
            self.error = f"the manifest id {json.dumps(self.manifest.id)} is not the folder name {json.dumps(id_)}"
        else:
            findings = self.manifest.check()
            self.error = findings[0] if findings else None

    @property
    def name(self):
        return self.manifest.name if self.manifest else self.id

    @property
    def version(self):
        return self.manifest.version if self.manifest else ""

    def usable(self):
        return self.error is None and not self.shadowed and self.manifest is not None

    def to_json(self):
        """The pack as pack lists show it, in the key order of the Rust InstalledPack::to_json."""
        o = {"id": self.id, "name": self.name, "version": self.version}
        if self.manifest:
            o["author"] = self.manifest.author
            o["licenseLine"] = self.manifest.license_line
            o["lenses"] = len(self.manifest.lenses)
        o["root"] = self.root.kind
        o["rootPath"] = shown(self.root.path)
        o["dir"] = shown(self.dir)
        if self.shadowed:
            o["shadowed"] = True
        if self.error is not None:
            o["error"] = self.error
        return o


def _inside(path, root):
    """Whether `path` lies inside `root`, both made canonical; False when either does not exist."""
    if not (os.path.exists(path) and os.path.exists(root)):
        return False
    p, r = os.path.realpath(path), os.path.realpath(root)
    try:
        return os.path.commonpath([p, r]) == r
    except ValueError:
        return False


def _number(value):
    return float(value) if isinstance(value, (int, float)) and not isinstance(value, bool) else None


def _focal(meta):
    tags = meta.get("tags") if isinstance(meta, dict) else None
    f = _number(tags.get("focalMm")) if isinstance(tags, dict) else None
    if f is not None and f != 0.0:
        return f
    f = _number(meta.get("nominalEflMm")) if isinstance(meta, dict) else None
    return f if f is not None else 0.0


def _rig_meta(data, rel):
    """The title, meta, and error of a rig file's bytes."""
    stem = rel.rsplit("/", 1)[-1]
    stem = stem[: -len(".json")] if stem.endswith(".json") else stem
    try:
        doc = json.loads(data.decode("utf-8"))
    except ValueError as e:
        return stem, {}, f"not valid JSON: {e}"
    if not (isinstance(doc, dict) and "lens" in doc):
        return stem, {}, "not a rig (it holds no lens)"
    meta = doc.get("meta") if isinstance(doc.get("meta"), dict) else {}
    name = doc.get("name")
    title = name if isinstance(name, str) and name else stem
    return title, meta, None


def _json_files(folder):
    """Every .json file under `folder` with its path from `folder`, dot names skipped, in path order."""
    out = []

    def walk(d, prefix):
        try:
            entries = list(os.scandir(d))
        except OSError:
            return
        for e in entries:
            if e.name.startswith("."):
                continue
            rel = f"{prefix}/{e.name}" if prefix else e.name
            path = Path(e.path)
            if path.is_dir():
                walk(path, rel)
            elif path.is_file() and e.name.lower().endswith(".json"):
                out.append((rel, path))

    walk(folder, "")
    out.sort(key=lambda x: (x[0], str(x[1])))
    return out


class LensEntry:
    """One lens of the library."""

    def __init__(self, reference, path, root, title, meta, hash_, size, pack, error):
        self.reference = reference
        self.path = path
        self.root = root
        self.title = title
        self.meta = meta
        self.hash = hash_
        self.bytes = size
        self.pack = pack
        self.error = error


def _loose_entry(reference, path, root, rigs_only):
    try:
        data = path.read_bytes()
    except OSError:
        return None
    title, meta, error = _rig_meta(data, reference)
    if rigs_only and error is not None:
        return None
    return LensEntry(reference, path, root, title, meta, lens_hash(data), len(data), None, error)


class Library:
    """The lens library of one host over its roots."""

    def __init__(self, roots):
        self.roots = roots

    @classmethod
    def from_env(cls, builtin=None, environ=None, os_name=None):
        return cls(Roots.from_env(builtin, environ, os_name))

    def packs(self):
        """Every pack folder of every studio and user root, in search order and by id within a root; a later copy of an id is marked shadowed."""
        out, seen = [], set()
        for root in self.roots.pack_roots():
            try:
                entries = list(os.scandir(root.packs_dir()))
            except OSError:
                continue
            ids = sorted(e.name for e in entries if Path(e.path).is_dir() and not e.name.startswith("."))
            for id_ in ids:
                p = InstalledPack(id_, root)
                if not valid_pack_id(id_):
                    p.error = f"the folder name {json.dumps(id_)} is not a pack id"
                p.shadowed = id_ in seen
                seen.add(id_)
                out.append(p)
        return out

    def find_pack(self, id_):
        """The pack of an id that resolution uses: the copy in the first root that holds the id."""
        if not valid_pack_id(id_):
            return None
        for root in self.roots.pack_roots():
            if (root.packs_dir() / id_).is_dir():
                return InstalledPack(id_, root)
        return None

    def resolve(self, reference):
        """Returns (canonical reference, path, root, pack stamp or None) for a reference; raises LibraryError, never falling back to another lens."""
        parsed = parse_reference(reference)
        if parsed[0] == "builtin":
            rel = parsed[1]
            if self.roots.builtin is None:
                raise _no_root("built in")
            path = self.roots.builtin / rel
            if not (path.is_file() and _inside(path, self.roots.builtin)):
                raise _lens_missing(rel)
            return rel, path, Root("builtin", self.roots.builtin), None
        if parsed[0] == "user":
            rel = parsed[1]
            if self.roots.user is None:
                raise _no_root("user")
            lenses = self.roots.user / "lenses"
            path = lenses / rel
            if not (path.is_file() and _inside(path, lenses)):
                raise _lens_missing(f"user:{rel}")
            return f"user:{rel}", path, Root("user", self.roots.user), None
        _, id_, file = parsed
        pack = self.find_pack(id_)
        if pack is None:
            raise _pack_not_installed(id_, file)
        if pack.error is not None:
            raise _refused(f"{id_} in {shown(pack.dir)}", [pack.error])
        m = pack.manifest
        entry = m.lens(file)
        if entry is None:
            raise _lens_not_in_pack(id_, m.version, file)
        lenses = pack.dir / "lenses"
        path = lenses / entry["file"]
        if not (path.is_file() and _inside(path, lenses)):
            raise _lens_not_in_pack(id_, m.version, file)
        return f"pack:{id_}/{entry['file']}", path, pack.root, m.stamp()

    def resolve_path(self, reference):
        """The file a reference names, as resolve finds it."""
        return self.resolve(reference)[1]

    def lenses(self):
        """Every lens of every root: the built in rigs, the lenses of each usable pack, and the user's own lenses."""
        out = []
        if self.roots.builtin is not None:
            root = Root("builtin", self.roots.builtin)
            for rel, path in _json_files(self.roots.builtin):
                e = _loose_entry(rel, path, root, True)
                if e is not None:
                    out.append(e)
        return out + self._added_lenses()

    def _added_lenses(self):
        out = []
        for p in self.packs():
            if not p.usable():
                continue
            m = p.manifest
            stamp = m.stamp()
            for l in m.lenses:
                path = p.dir / "lenses" / l["file"]
                try:
                    size = path.stat().st_size
                except OSError:
                    size = 0
                try:
                    title, meta, error = _rig_meta(path.read_bytes(), l["file"])
                except OSError as e:
                    title, meta, error = "", {}, str(e)
                title = l["name"] or title
                out.append(LensEntry(f"pack:{m.id}/{l['file']}", path, p.root, title, meta, l["sha1"], size, dict(stamp), error))
        lenses = self.roots.user_lenses()
        if lenses is not None:
            root = Root("user", self.roots.user)
            for rel, path in _json_files(lenses):
                e = _loose_entry(f"user:{rel}", path, root, False)
                if e is not None:
                    out.append(e)
        return out

    def menu(self):
        """The menu listing of the pack and user lenses: [{ref, label, path}], each usable pack by name, then "My lenses"; within a group by focal length, then name."""
        rows = []
        for e in self._added_lenses():
            if e.error is not None:
                continue
            rank, group = (0, e.pack["name"]) if e.pack else (1, MY_LENSES)
            rows.append((rank, group, _focal(e.meta), e.title, e.reference, shown(e.path)))
        rows.sort(key=lambda r: (r[0], r[1].lower(), r[2], r[3], r[4]))

        def clean(text):
            return "".join(c for c in text if c not in "[]{}\\")

        labels = [clean(f"{r[1]}  |  {r[3]}") for r in rows]
        out = []
        for k, r in enumerate(rows):
            twice = labels.count(labels[k]) > 1
            file = r[4].replace(":", "/").rsplit("/", 1)[-1]
            label = clean(f"{labels[k]} ({file})") if twice else labels[k]
            out.append({"ref": r[4], "label": label, "path": r[5]})
        return out

    def gallery(self, preview_version=None):
        """The gallery listing of the pack and user lenses, the entry shape of GET /api/lenses plus ref, root, rootPath, and pack."""
        out = []
        for e in self._added_lenses():
            o = {
                "name": e.reference,
                "ref": e.reference,
                "path": shown(e.path),
                "kind": "rig",
                "bytes": e.bytes,
                "hash": e.hash,
                "title": e.title,
                "meta": e.meta,
                "root": e.root.kind,
                "rootPath": shown(e.root.path),
            }
            if e.pack is not None:
                o["pack"] = e.pack
            if e.error is not None:
                o["error"] = e.error
            if preview_version is not None:
                o["thumb"] = self.preview(e.hash, preview_version) is not None
            out.append(o)
        return out

    def preview(self, hash_, version):
        """The stored preview of a lens hash at a preview version: the one a usable pack ships, else the one rendered on this machine in the user root."""
        if not (preview_key(hash_) and preview_key(version)):
            return None
        for p in self.packs():
            if not p.usable():
                continue
            m = p.manifest
            if m.preview_version == version and any(l["sha1"] == hash_ and l["preview"] is not None for l in m.lenses):
                path = p.dir / "previews" / version / f"{hash_}.webp"
                if path.is_file():
                    return path
        store = self.preview_store(hash_, version)
        return store if store is not None and store.is_file() else None

    def preview_store(self, hash_, version):
        """Where a preview rendered on this machine is stored, <user>/thumbs/<v>/<hash>.webp; None without a user root or for a malformed hash or version."""
        if not (preview_key(hash_) and preview_key(version)):
            return None
        thumbs = self.roots.user_thumbs()
        return thumbs / version / f"{hash_}.webp" if thumbs is not None else None
