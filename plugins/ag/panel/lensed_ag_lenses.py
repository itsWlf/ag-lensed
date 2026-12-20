"""The lens library of the installed Lensed effect, as the panel's gallery lists it.

Plain Python with no Autograph or Qt import, so it is tested outside Autograph (tests/test_lenses.py).

The list follows the effect's own Lens menu (engine/lensed-ffi/src/rigfields.rs, `library`): the same files, the same
"<category>  |  <name>" labels, and the same order (category, focal length, name, file). A lens is picked on the effect by
its label, the way the Inspector's Lens menu picks it.

Thumbnails are the standalone app's lens previews (lenses/.thumbs/v3/<hash>.webp, named by the first 16 hex digits of the
SHA-1 of the lens file's bytes, as serve.py names them). Autograph's Qt reads no WebP, so the panel's staging step converts
them to JPEG under the same names (tools/stage_panel.py).
"""
import hashlib
import json
import os

# The order of the categories in the effect's Lens menu.
CATEGORIES = ("Spherical", "Zoom", "Fisheye", "Anamorphic")
# Folders of a lens library that hold a local collection, and the folders that hold their public copies (rigfields.rs).
COLLECTION_FOLDERS = ("p2p/", "anamorphic-patents/")
PUBLIC_PATENT_FOLDERS = ("patents/anamorphic/", "patents/photo/")
# The characters the effect leaves out of a menu label.
_LABEL_DROPPED = set("[]{}\\")
# The decades of the era filter, oldest first; a lens's tags.era is one of them.
ERAS = ("pre-1930", "1930s", "1940s", "1950s", "1960s", "1970s", "1980s", "1990s", "2000s", "2010s", "2020s")
ALL = "All"


def category(doc):
    """The menu category of a lens document (rigfields.rs `category`)."""
    name = str(doc.get("name") or "").lower()
    if "anamorphic" in name:
        return "Anamorphic"
    if "fisheye" in name:
        return "Fisheye"
    kind = ((doc.get("meta") or {}).get("tags") or {}).get("kind")
    if kind == "zoom" or "zoom" in name:
        return "Zoom"
    return "Spherical"


def _truthy_number(v):
    """A nonzero number, or a string that reads as one; else None (rigfields.rs `truthy_number`)."""
    if isinstance(v, bool):
        return None
    if isinstance(v, (int, float)):
        x = float(v)
    elif isinstance(v, str):
        try:
            x = float(v.strip())
        except ValueError:
            return None
    else:
        return None
    return x if x != 0.0 else None


def sort_focal(rel, doc):
    """The focal length the menu sorts by: the tags' focal length, the nominal efl, else the number before mm.json."""
    meta = doc.get("meta") or {}
    tags = meta.get("tags") or {}
    f = _truthy_number(tags.get("focalMm"))
    if f is None:
        f = _truthy_number(meta.get("nominalEflMm"))
    if f is not None:
        return f
    if not rel.endswith("mm.json"):
        return 0.0
    stem = rel[: -len("mm.json")]
    digits = stem.rsplit(".", 1)[-1]
    start = len(stem) - len(digits)
    if start == 0 or not digits.isdigit():
        return 0.0
    before = stem[: start - 1]
    if "." in before:
        whole = before.rsplit(".", 1)[-1]
        if whole.isdigit():
            return float("%s.%s" % (whole, digits))
    return float(digits)


def menu_label(rel, doc):
    """The label the effect's Lens menu gives a lens file."""
    name = doc.get("name") if isinstance(doc.get("name"), str) and doc.get("name") else rel
    return "".join(c for c in "%s  |  %s" % (category(doc), name) if c not in _LABEL_DROPPED)


def thumb_key(data):
    """The name of a lens file's preview: the first 16 hex digits of the SHA-1 of its bytes."""
    return hashlib.sha1(data).hexdigest()[:16]


def _fmt(x):
    """A number as the gallery prints it: 50, 2.8, 13.5."""
    return ("%.1f" % x).rstrip("0").rstrip(".") if x is not None else ""


def _text(v):
    """A field as one line of text: a list gives its first text, anything that is not text gives ""."""
    if isinstance(v, list):
        v = next((x for x in v if isinstance(x, str) and x), "")
    return v.replace("\n", " ").strip() if isinstance(v, str) else ""


def _int(v):
    try:
        return int(v) if not isinstance(v, bool) else 0
    except (TypeError, ValueError):
        return 0


def _entry(rel, path, data, doc, thumbs):
    meta = doc.get("meta") or {}
    tags = meta.get("tags") or {}
    structure = tags.get("structure") or {}
    projection = tags.get("projection")
    if isinstance(projection, dict):
        projection = projection.get("type") or ""
    aperture = tags.get("aperture") or {}
    f_number = _truthy_number(aperture.get("fNumber")) or _truthy_number(meta.get("nominalFNumber"))
    focal = _truthy_number(tags.get("focalMm")) or _truthy_number(meta.get("nominalEflMm"))
    rng = tags.get("focalRangeMm")
    focal_range = [float(x) for x in rng] if isinstance(rng, list) and len(rng) == 2 and all(isinstance(x, (int, float)) for x in rng) else None
    key = thumb_key(data)
    thumb = ""
    if thumbs:
        name = key + ".jpg"
        if name in thumbs:
            thumb = name
    words = []
    for w in (tags.get("use"), tags.get("era"), tags.get("specialty"), tags.get("coatingEra") and "%s coating" % tags.get("coatingEra"),
              tags.get("format"), projection if projection and projection != "spherical" else None):
        for x in (w if isinstance(w, list) else [w]):
            if isinstance(x, (str, int, float)) and not isinstance(x, bool) and str(x) and str(x) not in words:
                words.append(str(x))
    if focal_range:
        focal_text = "%s-%s mm" % (_fmt(focal_range[0]), _fmt(focal_range[1]))
    elif focal:
        focal_text = "%s mm" % _fmt(focal)
    else:
        focal_text = ""
    year = tags.get("year") or meta.get("year")
    e = {
        "rel": rel,
        "path": path.replace("\\", "/"),
        "label": menu_label(rel, doc),
        "name": doc.get("name") if isinstance(doc.get("name"), str) and doc.get("name") else rel,
        "category": category(doc),
        "maker": _text(tags.get("brand")) or _text(meta.get("maker")),
        "type": _text(meta.get("type")),
        "year": int(year) if isinstance(year, (int, float)) and not isinstance(year, bool) else 0,
        "era": _text(tags.get("era")),
        "use": _text(tags.get("use")),
        "kind": _text(tags.get("kind")),
        "focalMm": focal or 0.0,
        "focalText": focal_text,
        "fNumber": f_number or 0.0,
        "fText": "f/%s" % _fmt(f_number) if f_number else "",
        "elements": _int(structure.get("elements")),
        "groups": _int(structure.get("groups")),
        "tags": words,
        "thumb": thumb,
        "thumbKey": key,
        "sortFocal": sort_focal(rel, doc),
        "sameKey": None,
    }
    source = meta.get("source")
    if isinstance(source, str) and source and e["name"] and isinstance(doc.get("name"), str):
        e["sameKey"] = (source, doc["name"])
    hay = [e["name"], e["label"], e["maker"], e["type"], meta.get("maker") or "", tags.get("line") or "", tags.get("designer") or meta.get("designer") or "",
           e["era"], e["use"], e["kind"], e["category"], rel, e["focalText"].replace(" ", ""), e["fText"], e["fText"].replace("/", ""),
           str(e["year"]) if e["year"] else ""] + words
    e["search"] = " ".join(str(h) for h in hay if h).lower()
    return e


class IndexBuilder:
    """Builds the index a few files at a time, so a panel can spread the reading over its timer's ticks and never hold
    Autograph's main thread for long: call step() until it returns True, then read `entries`."""

    def __init__(self, lenses_dir, thumbs_dir=None):
        self.lenses_dir = os.path.normpath(lenses_dir)
        self.thumbs = set(os.listdir(thumbs_dir)) if thumbs_dir and os.path.isdir(thumbs_dir) else set()
        self.files = []
        for root, dirs, files in os.walk(self.lenses_dir):
            dirs[:] = sorted(d for d in dirs if not d.startswith("."))
            self.files.extend(os.path.join(root, f) for f in sorted(files) if f.endswith(".json"))
        self.found = []
        self.skipped = []           # (rel, why) of the files left out
        self.next = 0
        self.entries = None

    @property
    def total(self):
        return len(self.files)

    def step(self, count=25):
        """Reads up to `count` more files; True once the index is complete."""
        if self.entries is not None:
            return True
        stop = min(self.next + count, len(self.files))
        while self.next < stop:
            path = self.files[self.next]
            self.next += 1
            rel = os.path.relpath(path, self.lenses_dir).replace("\\", "/")
            try:
                with open(path, "rb") as fh:
                    data = fh.read()
                doc = json.loads(data.decode("utf-8"))
            except (OSError, ValueError) as e:
                self.skipped.append((rel, "cannot be read as JSON: %s" % str(e).splitlines()[0][:120]))
                continue
            if not isinstance(doc, dict) or "lens" not in doc:
                continue
            try:
                self.found.append(_entry(rel, path, data, doc, self.thumbs))
            except Exception as e:      # a lens file of an unexpected shape is left out, not the whole library
                self.skipped.append((rel, "%s: %s" % (type(e).__name__, e)))
        if self.next >= len(self.files):
            self.entries = _library_order(self.found)
            return True
        return False


def _library_order(found):
    """The entries the effect's menu lists, in its order: collection rigs whose public copy or same lens is elsewhere are left out."""
    def collected(rel):
        return any(rel.startswith(f) for f in COLLECTION_FOLDERS)

    def file_name(rel):
        return rel.rsplit("/", 1)[-1]

    public = {file_name(e["rel"]) for e in found
              if any(e["rel"].startswith(f) and "/" not in e["rel"][len(f):] for f in PUBLIC_PATENT_FOLDERS)}
    stored = {e["sameKey"] for e in found if not collected(e["rel"]) and e["sameKey"]}
    kept = [e for e in found if not (collected(e["rel"]) and (file_name(e["rel"]) in public or (e["sameKey"] and e["sameKey"] in stored)))]

    def rank(e):
        return CATEGORIES.index(e["category"]) if e["category"] in CATEGORIES else 99

    kept.sort(key=lambda e: (rank(e), e["sortFocal"], e["name"], e["rel"]))
    for e in kept:
        e.pop("sameKey", None)
    return kept


def build_index(lenses_dir, thumbs_dir=None):
    """Every lens of a library folder as a gallery entry, in the effect's menu order; files that are not lens rigs are left out."""
    b = IndexBuilder(lenses_dir, thumbs_dir)
    while not b.step(1000):
        pass
    return b.entries


def filter_values(index):
    """The choices of the gallery's filters that some lens has: categories, uses, and eras, each in a fixed order."""
    cats = [c for c in CATEGORIES if any(e["category"] == c for e in index)]
    uses = sorted({e["use"] for e in index if e["use"]})
    eras = [x for x in ERAS if any(e["era"] == x for e in index)]
    return {"category": cats, "use": uses, "era": eras}


def search(index, text="", cat=ALL, use=ALL, era=ALL):
    """The entries every word of `text` appears in (in any field), within the chosen category, use, and era."""
    words = [w for w in str(text or "").lower().replace(",", " ").split() if w]
    out = []
    for e in index:
        if cat not in (ALL, "", None) and e["category"] != cat:
            continue
        if use not in (ALL, "", None) and e["use"] != use:
            continue
        if era not in (ALL, "", None) and e["era"] != era:
            continue
        if all(w in e["search"] for w in words):
            out.append(e)
    return out


def find_by_path(index, path):
    """The entry of a rig file path (any slashes and case of the drive), or None."""
    if not path:
        return None
    want = os.path.normcase(os.path.normpath(path))
    for e in index:
        if os.path.normcase(os.path.normpath(e["path"])) == want:
            return e
    return None


def find_by_label(index, label):
    for e in index:
        if e["label"] == label:
            return e
    return None
