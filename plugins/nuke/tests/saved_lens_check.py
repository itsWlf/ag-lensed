"""Headless check of saved scripts whose Lensed nodes are on a lens the lens library no longer lists: Nuke -ti saved_lens_check.py <out dir> <script.nk> [<script.nk> ...].

Opens each script and prints the errors scriptOpen raised, then for each Lensed Group: the rig knob, the Lens dropdown, the line under Lens, and the inner node's lensRef.
A Group on a lens the library lists must show that lens; one on a lens it does not list must keep its rig and show the "Not in library" entry and the message naming the lens.
The script is then saved again under <out dir>; the inner nodes must not write their Lens choice, and the saved copy must open with no error from a Lens choice or an unknown knob.
Prints one PASS or FAIL line per check and exits nonzero when any check failed.
"""

import os
import re
import sys

import nuke

out = sys.argv[1].replace("\\", "/")
scripts = [s.replace("\\", "/") for s in sys.argv[2:]]
if not os.path.isdir(out):
    os.makedirs(out)
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%s %s%s" % ("PASS" if ok else "FAIL", name, (": %s" % detail) if detail else ""))


def open_script(path):
    """Opens a script and returns the error text scriptOpen raised, empty when it raised none."""
    nuke.scriptClear()
    try:
        nuke.scriptOpen(path)
        return ""
    except RuntimeError as error:
        return str(error)


def groups():
    return [n for n in nuke.allNodes("Group") if n.knob("rig") is not None and n.knob("lens_choice") is not None]


import lensed_nuke as lnuke  # noqa: E402

for path in scripts:
    name = os.path.splitext(os.path.basename(path))[0]
    errors = open_script(path)
    print("scriptOpen %s: %s" % (name, errors.replace("\n", " | ") or "no error"))
    check("%s: no error from the Group's Lens dropdown" % name, "lens_choice" not in errors, errors)
    check("%s: no unknown knob of an earlier version" % name, "no such knob" not in errors, errors)
    for g in groups():
        rel, label, info = g["rig"].value(), g["lens_choice"].value(), g["lens_info"].value()
        inner = lnuke._inner(g)
        ref = inner["lensRef"].value() if inner is not None and inner.knob("lensRef") is not None else None
        entry = lnuke._entry_for_rel(rel) if rel else None
        print("  %s: rig %s, Lens %s, lensRef %s, line %s" % (g.name(), rel, label, ref, re.sub(r"<[^>]+>", " ", info)))
        if g["rig_file"].value():
            check("%s %s: a rig file from the app shows %s" % (name, g.name(), lnuke.EDITED_LABEL), label == lnuke.EDITED_LABEL, label)
        elif entry is not None:
            check("%s %s: the dropdown shows the rig's lens" % (name, g.name()), label == entry["label"], "%s for %s" % (label, rel))
        else:
            check("%s %s: the dropdown names the missing lens and no library lens" % (name, g.name()),
                  label.startswith(lnuke.MISSING_GROUP + "  |  ") and all(label != e["label"] for e in lnuke.library()), label)
            check("%s %s: the line under Lens names the missing lens" % (name, g.name()), lnuke.missing_message(rel) in info, info)
            check("%s %s: the inner node keeps the reference" % (name, g.name()), ref in (None, rel), ref)
    saved = "%s/%s.resaved.nk" % (out, name)
    nuke.scriptSaveAs(saved, overwrite=1)
    with open(saved, encoding="utf-8", errors="replace") as fh:
        text = fh.read()
    # The inner plugin node of each Group is the block of OFXorg.lensed.lens_v0 named lensed; it must hold no lens line.
    # Nuke indents the nodes inside a Group, so a block is matched without its indent and closes at the indent it opened with.
    blocks, block, indent = [], None, ""
    for line in text.splitlines():
        if block is None and line.strip() == "OFXorg.lensed.lens_v0 {":
            block, indent = [], line[:len(line) - len(line.lstrip())]
        elif block is not None and line == indent + "}":
            blocks.append(block)
            block = None
        elif block is not None:
            block.append(line.strip())
    inner_blocks = [b for b in blocks if "name lensed" in b]
    written = [b for b in inner_blocks if any(line.startswith("lens ") for line in b)]
    check("%s: the inner nodes do not save their Lens choice" % name, inner_blocks and not written, "%d of %d inner nodes write lens" % (len(written), len(inner_blocks)))
    again = open_script(saved)
    print("scriptOpen %s again: %s" % (name, again.replace("\n", " | ") or "no error"))
    check("%s: the saved copy opens without a Lens choice or unknown knob error" % name,
          not re.search(r"lensed\.lens:|lens_choice|no such knob", again), again)

failed = results.count(False)
print("%d checks, %d failed" % (len(results), failed))
sys.exit(1 if failed else 0)
