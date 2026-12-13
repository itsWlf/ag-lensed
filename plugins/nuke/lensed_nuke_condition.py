"""Condition of the Lensed Group (lensed_nuke.py): the Build, Wear, and Seed knobs of the Lensed tab, written as rig overrides with the presets of lensed_condition.py (core/conditionpresets.js).

Build writes the figure of every glass surface and the rim finish, so its override holds the lens's surface list and is made again for each lens; Wear writes the contamination of both elements.
Import lensed_nuke, which holds every name of this module, not this module.
"""

import copy

import nuke

import lensed_condition as lcond
import lensed_nuke as lnuke

# The choice each menu shows when the rig matches no preset.
CONDITION_CUSTOM = "custom"
BUILD_CHOICES = tuple(lcond.BUILD_PRESETS) + (CONDITION_CUSTOM,)
WEAR_CHOICES = tuple(lcond.WEAR_PRESETS) + (CONDITION_CUSTOM,)
# The largest seed on the Seed knob's slider; a typed seed may go to CONDITION_SEED_MAX.
SEED_SLIDER_MAX = 1000

CONDITION_TIPS = {
    "condition_build": "Sets the figure error of every glass surface and the rim finish from a build quality; custom is a lens edited by hand.",
    "condition_wear": "Sets the dust, cleaning marks, smear, and film of both elements from a wear level; custom is contamination edited by hand.",
    "condition_seed": "Seeds the build quality and the wear level: surface k takes this seed plus k, and each contamination component its own offset.",
}


def add_condition_knobs(group):
    """The Build, Wear, and Seed knobs, with the hidden knob that names the lens the Build override was made for."""
    build = nuke.Enumeration_Knob("condition_build", "Build", list(BUILD_CHOICES))
    build.setFlag(nuke.STARTLINE)
    build.setTooltip(CONDITION_TIPS["condition_build"])
    group.addKnob(build)
    wear = nuke.Enumeration_Knob("condition_wear", "Wear", list(WEAR_CHOICES))
    wear.setFlag(nuke.STARTLINE)
    wear.setTooltip(CONDITION_TIPS["condition_wear"])
    group.addKnob(wear)
    seed = nuke.Int_Knob("condition_seed", "Seed")
    seed.setRange(0, SEED_SLIDER_MAX)
    seed.setValue(1)
    seed.setFlag(nuke.STARTLINE)
    seed.setTooltip(CONDITION_TIPS["condition_seed"])
    group.addKnob(seed)
    lens = nuke.String_Knob("condition_rig", "condition_rig")
    lens.setVisible(False)
    group.addKnob(lens)


def _docs(group):
    """The rig file and the rig it renders with (the file under the overrides), as dicts."""
    import lensed_rig
    base = lensed_rig.rig_document(group)
    return base, lensed_rig._merge_patch(base, lensed_rig.overrides(group))


def _seed(group, doc):
    """The condition seed the rig carries, else the Seed knob's."""
    seed = lcond.condition_seed(doc) if doc.get("lens") else None
    if seed is None and group.knob("condition_seed") is not None:
        seed = int(group["condition_seed"].value())
    return int(seed or 0)


def _write(group, base, after, build=True, wear=True):
    """Writes the condition fields of `after` as overrides against the rig file `base`: the surface list and rim finish, the edge scatter switch, and the contamination."""
    import lensed_rig
    data = lensed_rig.overrides(group)
    if build:
        lens = data.setdefault("lens", {})
        if after["lens"]["surfaces"] != base.get("lens", {}).get("surfaces"):
            lens["surfaces"] = after["lens"]["surfaces"]
        else:
            lens.pop("surfaces", None)
        if "edgeFinish" in after["lens"]:
            lens["edgeFinish"] = after["lens"]["edgeFinish"]
        elif "edgeFinish" in base.get("lens", {}):
            lens["edgeFinish"] = None
        else:
            lens.pop("edgeFinish", None)
        if not lens:
            data.pop("lens", None)
        if (after.get("edgeScatter") or {}).get("enabled"):
            data.setdefault("edgeScatter", {})["enabled"] = True
    if wear and after.get("contamination") is not None:
        data["contamination"] = after["contamination"]
    lensed_rig.write_overrides(group, data)


def _show_row(group, key):
    """Switches a layer row on, so a section a preset switched on shows."""
    knob = group.knob(key + "_on")
    if knob is not None and not knob.value():
        knob.setValue(True)


def build_chosen(group):
    """Writes the chosen build quality for the lens and the seed; custom leaves the lens as it is."""
    _build(group, group["condition_build"].value())


def _build(group, name):
    """Writes build quality `name` for the lens and the seed; custom leaves the lens as it is."""
    if name == CONDITION_CUSTOM or name not in lcond.BUILD_PRESETS:
        sync_condition(group)
        return
    base, doc = _docs(group)
    if not doc.get("lens"):
        return
    after = copy.deepcopy(doc)
    lcond.apply_build(after, name, _seed(group, doc))
    _write(group, base, after, wear=False)
    group["condition_rig"].setValue(lnuke.rig_path(group) or "")
    if lcond.BUILD_PRESETS[name]["edgeFinish"] != "none":
        _show_row(group, "edgeScatter")
    sync_condition(group)


def wear_chosen(group):
    """Writes the chosen wear level with the seed; custom leaves the contamination as it is."""
    name = group["condition_wear"].value()
    if name == CONDITION_CUSTOM or name not in lcond.WEAR_PRESETS:
        sync_condition(group)
        return
    base, doc = _docs(group)
    if not doc.get("lens"):
        return
    after = copy.deepcopy(doc)
    lcond.apply_wear(after, name, _seed(group, doc))
    _write(group, base, after, build=False)
    if name != "clean":
        _show_row(group, "contamination")
    sync_condition(group)


def seed_changed(group):
    """Writes the build quality and the wear level the rig matches again with the new seed (reseed_condition)."""
    base, doc = _docs(group)
    if not doc.get("lens"):
        return
    after = copy.deepcopy(doc)
    lcond.reseed_condition(after, int(group["condition_seed"].value()))
    _write(group, base, after)
    sync_condition(group)


def condition_follow_lens(group):
    """After the lens changed, drops the surface list made for the last lens and writes the Build menu's quality for the new one."""
    import lensed_rig
    if group.knob("condition_rig") is None:
        return
    path = lnuke.rig_path(group) or ""
    if group["condition_rig"].value() == path:
        return
    # The menu is read first: dropping the old surface list syncs it to the new lens's own build.
    name = group["condition_build"].value()
    data = lensed_rig.overrides(group)
    lens = data.get("lens") if isinstance(data.get("lens"), dict) else None
    had = lens is not None and ("surfaces" in lens or "edgeFinish" in lens)
    if had:
        lens.pop("surfaces", None)
        lens.pop("edgeFinish", None)
        if not lens:
            data.pop("lens", None)
        lensed_rig.write_overrides(group, data)
    group["condition_rig"].setValue(path)
    if had and name in lcond.BUILD_PRESETS and name != "perfect":
        _build(group, name)


def _matched(read, doc, seed):
    """The preset a rig matches by read (build_of or wear_of), or custom when the rig cannot be read as one."""
    try:
        return read(doc, seed)
    except (TypeError, KeyError, AttributeError):
        return CONDITION_CUSTOM


def sync_condition(group):
    """Sets the Build, Wear, and Seed knobs to the preset and seed the rig matches, custom for none."""
    if group.knob("condition_build") is None:
        return
    try:
        _, doc = _docs(group)
    except Exception:
        return
    if not doc.get("lens"):
        return
    seed = _seed(group, doc)
    lnuke._SYNCING[0] += 1
    try:
        lnuke._set_if_changed(group["condition_build"], _matched(lcond.build_of, doc, seed))
        lnuke._set_if_changed(group["condition_wear"], _matched(lcond.wear_of, doc, seed))
        lnuke._set_if_changed(group["condition_seed"], seed)
    finally:
        lnuke._SYNCING[0] -= 1
