# Headless Natron script for the Lensed OpenFX plugin.
# Run with NatronRenderer -t render_frame.py (NatronRenderer.exe on Windows).
# docs/PLUGINS.md (Natron section) lists the command lines that use this script.
#
# The graph is Read (fr.inria.openfx.ReadOIIO) -> Lensed (org.lensed.lens) -> Write (fr.inria.openfx.WriteOIIO).
# Natron predefines "app" when it sources a hand written script.
# This file relies on that and does not define createInstance.
#
# Every setting is read from the environment so one script serves the three checks of docs/PLUGINS.md.
# NatronRenderer has no command line flags for node parameters, and environment variables stand in for them.
#
# LENSED_PLATE: path to the source image or sequence pattern (default: the two disc EXR plate next to this script).
# LENSED_OUT: path (or ###-style sequence pattern) of the EXR to write.
# LENSED_RIG: path to the rig document (default: lenses/dgauss.50mm.json in the repo).
# LENSED_FIRST, LENSED_LAST: frame range to render, inclusive (default 1, 1).
# LENSED_THRESHOLD: sources.threshold override (default 4, matching the discs fixture).
# LENSED_TRACK: 1 to enable the tracker, 0 (default) to extract emitters fresh every frame.
# LENSED_OUTPUT: the output parameter's choice index (default 1, "Beauty"). 0 is "Composite", 2+ is a registry layer.
# LENSED_COLORSPACE: the colorspace parameter's choice index (default 0, Linear Rec. 709).
# LENSED_GHOST_SCALE: render.ghostScale override, 0 keeps the rig's value (default 0).
# LENSED_REPO: the repo root, since Natron execs this script without a usable __file__.
# LENSED_REPO defaults to the current directory.

import os
import sys


def env(name, default):
    return os.environ.get(name, default)


repo_root = os.path.abspath(env("LENSED_REPO", "."))
script_dir = os.path.join(repo_root, "plugins", "ofx", "natron")

plate_path = env("LENSED_PLATE", os.path.join(script_dir, "fixtures", "discs.exr"))
out_path = env("LENSED_OUT", os.path.join(script_dir, "out", "natron_render.exr"))
rig_path = env("LENSED_RIG", os.path.join(repo_root, "lenses", "dgauss.50mm.json"))
first_frame = int(env("LENSED_FIRST", "1"))
last_frame = int(env("LENSED_LAST", "1"))
threshold = float(env("LENSED_THRESHOLD", "4"))
track = int(env("LENSED_TRACK", "0"))
output_index = int(env("LENSED_OUTPUT", "1"))
colorspace_index = int(env("LENSED_COLORSPACE", "0"))
ghost_scale = float(env("LENSED_GHOST_SCALE", "0"))

out_dir = os.path.dirname(out_path)
if out_dir and not os.path.isdir(out_dir):
    os.makedirs(out_dir)

reader = app.createReader(plate_path)
reader.setScriptName("lensedPlate")

lensed = app.createNode("org.lensed.lens")
lensed.setScriptName("lensed1")
lensed.connectInput(0, reader)

lensed.getParam("rigFile").setValue(rig_path)
lensed.getParam("colorspace").setValue(colorspace_index)
lensed.getParam("threshold").setValue(threshold)
lensed.getParam("track").setValue(bool(track))
lensed.getParam("exposure").setValue(0.0)
lensed.getParam("ghostScale").setValue(ghost_scale)
lensed.getParam("output").setValue(output_index)

writer = app.createWriter(out_path)
writer.setScriptName("lensedOut")
writer.connectInput(0, lensed)
# The source plates are linear float EXR; write the same, no display transform.
# WriteOIIO's bit depth choice (bitDepth) writes half float on "auto"; "32f" writes float.
bit_depth = writer.getParam("bitDepth")
options = [bit_depth.getOption(i) for i in range(bit_depth.getNumOptions())]
bit_depth.setValue(options.index("32f"))

# One app.render call per frame renders the frames in order; a ranged app.render(writer, first, last) calls the plugin out of order (docs/PLUGINS.md, Natron section).
for frame in range(first_frame, last_frame + 1):
    app.render(writer, frame, frame)

# NatronRenderer -t opens an interactive Python prompt after the script, and with stdin closed it crashes on exit, also with no lensed node.
# os._exit skips the prompt; the output file is written before it, and a caller checks that file.
sys.stdout.flush()
os._exit(0)
