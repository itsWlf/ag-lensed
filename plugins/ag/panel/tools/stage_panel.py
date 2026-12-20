"""Stages the Lensed panel for Autograph as it is installed: plugins/ag/build/panel/lensed_autograph.

Usage (from the repository root; Pillow reads the WebP previews):
    uv run --no-project --with pillow python -I plugins/ag/panel/tools/stage_panel.py [out_dir]

The folder holds the panel's Python and QML, and what the panel reads from the rest of the repository:
- icon.svg                 brand/lensed-mark-small.svg
- data/sensorpresets.json  core/sensorpresets.json (the sensor noise and film grain presets)
- lensed_ag_condition.py   plugins/nuke/lensed_condition.py (the build and wear presets, a Python port of core/conditionpresets.js)
- thumbs/<hash>.jpg        lenses/.thumbs/v3/<hash>.webp, the standalone app's lens previews, as JPEG at 192x128
                           (Autograph's Qt has no WebP reader). Without Pillow the panel is staged without previews.
"""
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PANEL = os.path.dirname(HERE)
REPO = os.path.normpath(os.path.join(PANEL, "..", "..", ".."))
THUMB_SIZE = (192, 128)
MARK = ".lensed-staged"


def main():
    out = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.path.join(REPO, "plugins", "ag", "build", "panel", "lensed_autograph")
    if os.path.exists(out):
        # Only a folder this script made is replaced: a wrong argument never deletes anything else.
        if not os.path.isfile(os.path.join(out, MARK)):
            sys.exit("stage_panel: %s exists and was not made by this script (no %s); not replaced" % (out, MARK))
        shutil.rmtree(out)
    os.makedirs(os.path.join(out, "qml"))
    with open(os.path.join(out, MARK), "w", encoding="ascii") as f:
        f.write("staged by plugins/ag/panel/tools/stage_panel.py\n")
    os.makedirs(os.path.join(out, "data"))
    for f in sorted(os.listdir(PANEL)):
        if f.endswith(".py") and not f.startswith("test_"):
            shutil.copyfile(os.path.join(PANEL, f), os.path.join(out, f))
    for f in sorted(os.listdir(os.path.join(PANEL, "qml"))):
        if f.endswith(".qml"):
            shutil.copyfile(os.path.join(PANEL, "qml", f), os.path.join(out, "qml", f))
    shutil.copyfile(os.path.join(REPO, "brand", "lensed-mark-small.svg"), os.path.join(out, "icon.svg"))
    shutil.copyfile(os.path.join(REPO, "core", "sensorpresets.json"), os.path.join(out, "data", "sensorpresets.json"))
    shutil.copyfile(os.path.join(REPO, "plugins", "nuke", "lensed_condition.py"), os.path.join(out, "lensed_ag_condition.py"))

    src = os.path.join(REPO, "lenses", ".thumbs", "v3")
    made = 0
    try:
        from PIL import Image
    except ImportError:
        Image = None
        print("stage_panel: Pillow is not available; the panel is staged without lens previews")
    if Image is not None and os.path.isdir(src):
        os.makedirs(os.path.join(out, "thumbs"))
        for f in sorted(os.listdir(src)):
            if not f.endswith(".webp"):
                continue
            with Image.open(os.path.join(src, f)) as im:
                im = im.convert("RGB")
                im.thumbnail(THUMB_SIZE, Image.LANCZOS)
                im.save(os.path.join(out, "thumbs", f[:-5] + ".jpg"), "JPEG", quality=88, optimize=True)
            made += 1
    print("stage_panel: %s (%d previews)" % (out, made))


if __name__ == "__main__":
    main()
