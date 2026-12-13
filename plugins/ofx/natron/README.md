# Natron check

Holds the headless check of the Lensed OpenFX plugin in Natron 2.5 on Windows and Linux. The commands and their results are in the Natron section of `docs/PLUGINS.md`.

| File | Does |
|---|---|
| `render_frame.py` | Builds a Read, Lensed, Write graph in NatronRenderer and renders it. |
| `fixtures/discs.exr` | Holds the two disc plate, 960 by 540. |
| `fixtures/discs.lensedscene.json` | Holds the scene document of the two disc plate, with the sensor size the plugin sets from the frame. |
| `fixtures/make_discs_track.py` | Writes `fixtures/discs_track/`, 21 frames of the discs plate with its second disc moving off the right edge. |
| `out/` | Receives the renders of the commands in `docs/PLUGINS.md`. |

`render_frame.py` reads every node parameter from an environment variable:

| Variable | Default | Sets |
|---|---|---|
| `LENSED_PLATE` | `fixtures/discs.exr` | the source image or sequence pattern |
| `LENSED_OUT` | `out/natron_render.exr` | the EXR, or `###` sequence pattern, to write |
| `LENSED_RIG` | `lenses/dgauss.50mm.json` | the rig document |
| `LENSED_FIRST`, `LENSED_LAST` | 1, 1 | the frame range, inclusive |
| `LENSED_THRESHOLD` | 4 | Source threshold |
| `LENSED_TRACK` | 0 | Track sources |
| `LENSED_OUTPUT` | 1 (Beauty) | the Output choice index |
| `LENSED_COLORSPACE` | 0 (Linear Rec. 709) | the Colorspace choice index |
| `LENSED_GHOST_SCALE` | 0 | Ghost scale |
| `LENSED_REPO` | the current directory | the repository root |

Build commands:

- `cargo run --release -p lensed-ffi --example reference -- discs lenses/dgauss.50mm.json 960 540 4 1 plugins/ofx/natron/fixtures` writes `fixtures/discs.exr` and `fixtures/discs.lensedscene.json`.
- `uv run python ../../plugins/ofx/natron/fixtures/make_discs_track.py`, run from `host/py`, writes `fixtures/discs_track/`.
- `plugins/ofx/test.ps1` (Windows) or `plugins/ofx/test.sh` (Linux), or `cmake --build plugins/ofx/build/cmake` once configured, builds the bundle the script loads.

The moving disc sequence has the plate and the step of the tracking check in `plugins/ofx/testhost/testhost.cpp`.

`*.exr` is in the root `.gitignore`: `fixtures/discs.exr`, `fixtures/discs_track/`, and `out/` are not committed.
