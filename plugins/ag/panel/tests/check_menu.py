"""Compares the effect's own Lens menu (the test host's `print-options lens`, one "option <i>\\t<label>" line per entry) with
the panel's lens index of the same bundle and with tests/data/lens_menu.json, so neither can drift from the effect.

Usage: python -I check_menu.py <test host output> <bundle's lenses folder>
Exit status 0 when all three agree.
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("LENSED_PANEL_DIR") or os.path.dirname(HERE))
import lensed_ag_lenses as L  # noqa: E402


def main():
    with open(sys.argv[1], encoding="utf-8", errors="replace") as f:
        effect = [line.rstrip("\r\n").split("\t", 1)[1] for line in f if line.startswith("option ") and "\t" in line]
    index = [e["label"] for e in L.build_index(sys.argv[2])]
    with open(os.path.join(HERE, "data", "lens_menu.json"), encoding="utf-8") as f:
        fixture = json.load(f)["entries"]
    bad = 0
    if not effect:
        print("FAIL the test host listed no Lens options")
        return 1
    if index != effect[:-1] or effect[-1] != "Custom rig file...":
        bad += 1
        first = next((i for i, (a, b) in enumerate(zip(index, effect)) if a != b), min(len(index), len(effect)))
        print("FAIL the panel's lens index differs from the effect's Lens menu at entry %d (%d against %d entries)" % (first, len(index), len(effect)))
    else:
        print("ok   the panel's lens index is the effect's Lens menu (%d lenses)" % len(index))
    if fixture != effect:
        bad += 1
        print("FAIL tests/data/lens_menu.json differs from the effect's Lens menu (%d against %d entries); write it again from the test host" % (len(fixture), len(effect)))
    else:
        print("ok   tests/data/lens_menu.json is the effect's Lens menu")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
