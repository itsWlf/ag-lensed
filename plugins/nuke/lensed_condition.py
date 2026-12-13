"""Condition presets of a lens for the Nuke node: a build quality and a wear level that, with one seed, write existing rig fields.

Mirrors core/conditionpresets.js and the isAir rule of core/glass.js.
Build sets the figure error of every glass surface (surface.figure, docs/schema/surfaces.md) and the rim finish (lens.edgeFinish, docs/schema/edgefinish.md).
Wear sets the dust, scratches, smudge, and haze of the front and rear elements (rig.contamination, docs/schema/contamination.md).
The functions read or change a parsed rig document (plain dicts and lists) in place.
tests: host/py/tests/test_condition_parity.py compares every function with the JS module.
"""

import math
from decimal import ROUND_HALF_UP, Context, Decimal, localcontext

# The HeNe wavelength surface figure is specified at, in nm.
FIGURE_LAMBDA_NM = 632.8
# Peak to valley over rms of a low order figure error: 2 sqrt 3 for defocus.
FIGURE_PV_OVER_RMS = 2 * math.sqrt(3)
# The share of its tolerance a surface's figure error reaches is drawn per surface from [FIGURE_SPREAD, 1].
FIGURE_SPREAD = 0.4
# The irregularity cell length of a surface is its semi diameter times this, at least FIGURE_MIN_CELL_MM.
FIGURE_CELL_PER_SEMI_DIAMETER = 0.5
FIGURE_MIN_CELL_MM = 0.5

# Build qualities: irregularity peak to valley in waves at 632.8 nm, the ripple of an aspheric surface (amplitude in nm and period in mm), and the rim finish.
BUILD_PRESETS = {
    "perfect": {"label": "perfect", "note": "The design as drawn: no figure error and no rim scatter.", "pvWaves": 0, "rippleNm": 0, "ripplePeriodMm": 0.5, "edgeFinish": "none"},
    "precision": {"label": "precision", "note": "Surfaces to 1/10 wave, fine ripple on aspheres, inked rims.", "pvWaves": 0.1, "rippleNm": 3, "ripplePeriodMm": 0.5, "edgeFinish": "inked"},
    "standard": {"label": "standard", "note": "Surfaces to 1/4 wave, light ripple on aspheres, inked rims.", "pvWaves": 0.25, "rippleNm": 8, "ripplePeriodMm": 0.5, "edgeFinish": "inked"},
    "commercial": {"label": "commercial", "note": "Surfaces to 1/2 wave, molded ripple on aspheres, ground rims.", "pvWaves": 0.5, "rippleNm": 20, "ripplePeriodMm": 0.5, "edgeFinish": "ground"},
    "economy": {"label": "economy", "note": "Surfaces to 1 wave, strong ripple on aspheres, ground rims.", "pvWaves": 1, "rippleNm": 40, "ripplePeriodMm": 1, "edgeFinish": "ground"},
}

# The components a wear level sets, with the fields it sets on each; a component a level leaves out is switched off.
WEAR_FIELDS = {
    "dust": ["level", "minSizeUm"],
    "scratches": ["count", "lengthMm", "widthUm", "angle", "angleSpread", "arcRadiusMm", "strength"],
    "smudge": ["radiusMm", "thicknessNm", "rmsNm", "wipeAngle", "ridgeCount"],
    "haze": ["rmsNm", "correlationUm"],
}

# Wear levels: the components on each element; dust levels are IEST-STD-CC1246E cleanliness levels.
WEAR_PRESETS = {
    "clean": {"label": "clean", "note": "No dust, marks, or film on either element.", "front": {}, "rear": {}},
    "used": {
        "label": "used", "note": "Light dust on the front element.",
        "front": {"dust": {"level": 600, "minSizeUm": 50}},
        "rear": {},
    },
    "worn": {
        "label": "worn", "note": "Dust on both elements and a few cleaning marks on the front.",
        "front": {
            "dust": {"level": 800, "minSizeUm": 50},
            "scratches": {"count": 12, "lengthMm": 10, "widthUm": 2, "angle": 30, "angleSpread": 60, "arcRadiusMm": 150, "strength": 0.5},
        },
        "rear": {"dust": {"level": 400, "minSizeUm": 50}},
    },
    "neglected": {
        "label": "neglected", "note": "Dust on both elements, cleaning marks, a smear, and a light film on the front.",
        "front": {
            "dust": {"level": 1000, "minSizeUm": 50},
            "scratches": {"count": 40, "lengthMm": 12, "widthUm": 3, "angle": 30, "angleSpread": 90, "arcRadiusMm": 150, "strength": 0.6},
            "smudge": {"radiusMm": 10, "thicknessNm": 200, "rmsNm": 40, "wipeAngle": 45, "ridgeCount": 30},
            "haze": {"rmsNm": 4, "correlationUm": 2},
        },
        "rear": {"dust": {"level": 600, "minSizeUm": 50}},
    },
}

# The seed of each contamination component is the condition seed plus this offset.
WEAR_SEED_OFFSETS = {
    "front": {"dust": 1, "scratches": 2, "smudge": 3},
    "rear": {"dust": 11, "scratches": 12, "smudge": 13},
}

# The largest condition seed, so that every surface seed, the seed plus the surface index, stays a 32 bit integer.
CONDITION_SEED_MAX = 2 ** 32 - 1 - 1024

_MASK = 0xFFFFFFFF
_ELEMENTS = ("front", "rear")


def is_air(glass):
    """Returns True for air, a missing glass, or null; mirrors isAir of core/glass.js."""
    return glass is None or (isinstance(glass, str) and glass == "air")


def _to_uint32(v):
    """Converts a number to a 32 bit unsigned integer as the JS ToUint32 operation does."""
    if isinstance(v, float):
        if not math.isfinite(v):
            return 0
        v = math.trunc(v)
    return int(v) & _MASK


def _imul(a, b):
    """Multiplies two numbers modulo 2 to the 32 as JS Math.imul does, returned as an unsigned 32 bit integer."""
    return (_to_uint32(a) * _to_uint32(b)) & _MASK


def _signed(u):
    """Reads an unsigned 32 bit integer as a signed one."""
    return u - 0x100000000 if u & 0x80000000 else u


def unit(seed, salt):
    """Returns a number in [0, 1) from a seed and a salt (a 32 bit integer hash after mulberry32); mirrors unit of core/conditionpresets.js."""
    # The JS adds the seed to a signed 32 bit product as doubles and then wraps the sum.
    t = _to_uint32(seed + _signed(_imul(salt, 0x9E3779B9)))
    t = _imul(t ^ (t >> 15), t | 1)
    t ^= (_signed(t) + _signed(_imul(t ^ (t >> 7), t | 61))) & _MASK
    return ((t ^ (t >> 14)) & _MASK) / 4294967296


def round_digits(v, digits):
    """Rounds a number as JS Number(v.toFixed(digits)) does: the exact binary value, halves away from zero; mirrors round of core/conditionpresets.js."""
    if not math.isfinite(v) or abs(v) >= 1e21:
        return float(v)
    if v == 0:
        return 0.0
    with localcontext(Context(prec=200)):
        q = Decimal(v).quantize(Decimal(1).scaleb(-digits), rounding=ROUND_HALF_UP)
    return float(str(q))


def _truthy(v):
    """Returns the JS truthiness of a JSON value."""
    if v is None or v is False:
        return False
    if v is True:
        return True
    if isinstance(v, (int, float)):
        return v == v and v != 0
    if isinstance(v, str):
        return v != ""
    return True


def _get(obj, key):
    """Reads obj?.[key] for a JSON value, with None for undefined."""
    return obj.get(key) if isinstance(obj, dict) else None


def _spread(v):
    """Copies the own keys of a JSON object as the JS spread of (v || {}) does."""
    return dict(v) if isinstance(v, dict) else {}


def _strict_equal(a, b):
    """Compares two JSON values as the JS === operator does for primitives."""
    if isinstance(a, bool) or isinstance(b, bool):
        return isinstance(a, bool) and isinstance(b, bool) and a == b
    if isinstance(a, (dict, list)) or isinstance(b, (dict, list)):
        return a is b
    return a == b


def _is_integer(v):
    """Returns True for an integral finite number, as JS Number.isInteger does."""
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return False
    return math.isfinite(v) and v == math.floor(v)


def _set_seed(obj, value):
    """Sets obj.seed as JS strict mode assignment does: an object takes the key, an array ignores it, a primitive raises."""
    if isinstance(obj, dict):
        obj["seed"] = value
    elif not isinstance(obj, list):
        raise TypeError("Cannot create property 'seed' on a primitive")


def figured_surface(surfaces, k):
    """Returns True when surface k has a figure: every surface but the stop and a surface with air on both sides; mirrors figuredSurface."""
    s = surfaces[k]
    if _get(s, "type") == "stop":
        return False
    before = "air" if k == 0 else _get(surfaces[k - 1], "glass")
    return not (is_air(before) and is_air(_get(s, "glass")))


def build_figure(surfaces, k, name, seed):
    """Returns the figure a build quality gives surface k for a condition seed, or None for none; mirrors buildFigure."""
    b = BUILD_PRESETS.get(name)
    if not b or b["pvWaves"] == 0:
        return None
    s = surfaces[k]
    k0 = seed + k
    rms = (b["pvWaves"] * FIGURE_LAMBDA_NM) / FIGURE_PV_OVER_RMS

    def share(salt):
        return FIGURE_SPREAD + (1 - FIGURE_SPREAD) * unit(k0, salt)

    semi = _get(s, "semiDiameter")
    semi = semi if _truthy(semi) else 0
    return {
        "ringsNm": round_digits(b["rippleNm"] * share(2), 1) if _get(s, "type") == "asphere" else 0,
        "ringsPeriodMm": b["ripplePeriodMm"],
        "irregularityNm": round_digits(rms * share(1), 1),
        "irregularityMm": round_digits(max(FIGURE_MIN_CELL_MM, FIGURE_CELL_PER_SEMI_DIAMETER * semi), 2),
        "seed": k0,
    }


def apply_build(doc, name, seed):
    """Writes a build quality into a rig document: the figure of every glass surface and the rim finish; mirrors applyBuild."""
    b = BUILD_PRESETS.get(name)
    if not b:
        raise ValueError(f"condition: no build quality {name}")
    surfaces = doc["lens"]["surfaces"]
    for k, s in enumerate(surfaces):
        s.pop("edgeFinish", None)
        f = build_figure(surfaces, k, name, seed) if figured_surface(surfaces, k) else None
        if f:
            s["figure"] = f
        else:
            s.pop("figure", None)
    if b["edgeFinish"] == "none":
        doc["lens"].pop("edgeFinish", None)
    else:
        doc["lens"]["edgeFinish"] = b["edgeFinish"]
        scatter = _spread(doc.get("edgeScatter") if _truthy(doc.get("edgeScatter")) else None)
        scatter["enabled"] = True
        doc["edgeScatter"] = scatter


def build_of(doc, seed):
    """Returns the build quality a rig document matches for a condition seed, or 'custom'; mirrors buildOf."""
    surfaces = doc["lens"]["surfaces"]
    if any(isinstance(s, dict) and "edgeFinish" in s for s in surfaces):
        return "custom"
    finish = doc["lens"].get("edgeFinish")
    if finish is None:
        finish = "none"
    for name, b in BUILD_PRESETS.items():
        if not _strict_equal(b["edgeFinish"], finish):
            continue
        if finish != "none" and _get(doc.get("edgeScatter"), "enabled") is False:
            continue
        same = True
        for k, s in enumerate(surfaces):
            figure = _get(s, "figure")
            if not figured_surface(surfaces, k):
                ok = not _truthy(figure)
            else:
                want = build_figure(surfaces, k, name, seed)
                if not want:
                    ok = not _truthy(figure)
                else:
                    ok = _truthy(figure) and all(isinstance(figure, dict) and key in figure and _strict_equal(figure[key], v) for key, v in want.items())
            if not ok:
                same = False
                break
        if same:
            return name
    return "custom"


def apply_wear(doc, name, seed):
    """Writes a wear level into a rig document: the components of both elements, their seeds, and contamination switched on; mirrors applyWear."""
    w = WEAR_PRESETS.get(name)
    if not w:
        raise ValueError(f"condition: no wear level {name}")
    c = _spread(doc.get("contamination") if _truthy(doc.get("contamination")) else None)
    doc["contamination"] = c
    c["enabled"] = True
    for element in _ELEMENTS:
        e = _spread(c.get(element) if _truthy(c.get(element)) else None)
        c[element] = e
        for kind in WEAR_FIELDS:
            set_ = w[element].get(kind)
            comp = _spread(e.get(kind) if _truthy(e.get(kind)) else None)
            comp["enabled"] = _truthy(set_)
            e[kind] = comp
            if _truthy(set_):
                comp.update(set_)
            offset = WEAR_SEED_OFFSETS[element].get(kind)
            if offset is not None:
                comp["seed"] = seed + offset


def wear_of(doc, seed):
    """Returns the wear level a rig document matches for a condition seed, or 'custom'; contamination switched off reads as clean; mirrors wearOf."""
    c = doc.get("contamination")

    def on(element, kind):
        return _truthy(_get(_get(_get(c, element), kind), "enabled"))

    if not _truthy(c) or _get(c, "enabled") is False or all(not on(e, k) for e in _ELEMENTS for k in WEAR_FIELDS):
        return "clean"
    for name, w in WEAR_PRESETS.items():
        same = True
        for element in _ELEMENTS:
            for kind in WEAR_FIELDS:
                set_ = w[element].get(kind)
                if not _truthy(set_):
                    ok = not on(element, kind)
                else:
                    # The JS reads c[element][kind] before testing it, which throws when c[element] is null or missing.
                    holder = c.get(element) if isinstance(c, dict) else None
                    if holder is None:
                        raise TypeError(f"Cannot read properties of undefined (reading '{kind}')")
                    comp = _get(holder, kind)
                    offset = WEAR_SEED_OFFSETS[element].get(kind)
                    ok = (
                        on(element, kind)
                        and all(key in comp and _strict_equal(comp[key], v) for key, v in set_.items())
                        and (offset is None or ("seed" in comp and _strict_equal(comp["seed"], seed + offset)))
                    )
                if not ok:
                    same = False
                    break
            if not same:
                break
        if same:
            return name
    return "custom"


def condition_seed(doc):
    """Returns the condition seed a rig document carries, from its first figured surface, else its front dust, else None; mirrors conditionSeed."""
    surfaces = doc["lens"]["surfaces"]
    for k, s in enumerate(surfaces):
        figure = _get(s, "figure")
        if figured_surface(surfaces, k) and _truthy(figure) and _is_integer(_get(figure, "seed")):
            return max(0, figure["seed"] - k)
    dust = _get(_get(doc.get("contamination"), "front"), "dust")
    if _truthy(_get(dust, "enabled")) and _is_integer(_get(dust, "seed")):
        return max(0, dust["seed"] - WEAR_SEED_OFFSETS["front"]["dust"])
    return None


def reseed_condition(doc, seed):
    """Rerolls a rig document to a new condition seed, writing a matched build or wear level again; mirrors reseedCondition."""
    old = condition_seed(doc)
    if old is None:
        old = seed
    build = build_of(doc, old)
    wear = wear_of(doc, old)
    if build != "custom":
        apply_build(doc, build, seed)
    else:
        surfaces = doc["lens"]["surfaces"]
        for k, s in enumerate(surfaces):
            figure = _get(s, "figure")
            if _truthy(figure) and figured_surface(surfaces, k):
                _set_seed(figure, seed + k)
    # Contamination that reads custom or clean keeps its values and takes the new seeds.
    if wear in ("custom", "clean"):
        for element in _ELEMENTS:
            for kind, offset in WEAR_SEED_OFFSETS[element].items():
                comp = _get(_get(doc.get("contamination"), element), kind)
                if _truthy(comp):
                    _set_seed(comp, seed + offset)
    else:
        apply_wear(doc, wear, seed)
