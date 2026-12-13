# Render farm

Renders Lensed on render nodes with no user at the machine: the OpenFX plugin inside a Nuke render, or the `lensed render` command line.

## Every render node

| Needs | Detail |
|---|---|
| A GPU adapter | DirectX 12, Vulkan, or Metal through wgpu. There is no CPU renderer; without an adapter the render fails with an error. |
| Backend choice | Vulkan before DirectX 12 where both exist; `LENSED_BACKEND` lists the backends allowed (`engine/lensed-gpu/README.md`, Backend). |
| DirectX 12 shader compiler | On the DirectX 12 backend only: the `dxcompiler.dll` that `LENSED_DXC` names, else one on `PATH`, else the newest Windows SDK's. |
| GPU memory | About 1 GB per GPU engine at 1280 by 720 (`docs/PLUGINS.md`, Engine pool). |
| Kernels | The `kernels/` folder of the same build: `Contents/Resources/kernels` of the bundle, `kernels/` beside `lensed.exe`, or the folder `LENSED_KERNELS` or `--kernels` names. |
| Lens files | Library lenses ship in the bundle (`Contents/Resources/lenses`) and in the command line's release zip (`lenses/`). A rig file outside the library must be at the same path on every node. |
| Lens packs | Installed on the node or in a shared studio folder (Lens packs below). |
| License | None for Lensed: it is licensed under the Apache License 2.0 and checks no license, activation, or license server. Nuke needs its own render licenses. |
| Python sidecar | Not used. The plugins and the command line read EXR, PNG, and JPEG files themselves. |

## Lens packs

| Item | Value |
|---|---|
| Lens reference | `pack:<pack id>/<file>` or `user:<file>`, stored by the Nuke panel in the inner node's `lensRef` and by a scene in `rig.path` (`docs/PACKS.md`) |
| Folders searched | the built in lenses, then each folder of `LENSED_LENS_PATH` (separated by `;` on Windows), then the user folder of the account the render runs as (`%APPDATA%\Lensed` on Windows) |
| Shared folder | `lensed pack install <pack.zip> --to <folder>` installs a pack into a studio folder; `LENSED_LENS_PATH` names that folder on every node |
| A pack the node lacks | The render fails with `lens pack <id> is not installed (lens <file>). Install it, or add its folder to LENSED_LENS_PATH.`; no other lens is drawn in its place. |

A `user:` lens resolves in the user folder of the account the render runs as, which on a render node is usually not the artist's.

## Nuke

| Item | Value |
|---|---|
| Plugin | `lensed.ofx.bundle` in `C:\Program Files\Common Files\OFX\Plugins` or in a folder of `OFX_PLUGIN_PATH`; the panel module finds it only in a folder of `NUKE_PATH` |
| Panel module | `plugins/nuke` on `NUKE_PATH`; a render needs it only with Sources on 3D or Plate + 3D, whose scene lights are a Python expression of the module (`docs/NUKE.md`, Sources) |
| Lens | The inner node's `rigFile`, else the file its `lensRef` resolves to on the node (`docs/NUKE.md`, Group) |
| A lens edited in the app | `<node>.<hash>.rig.json` in `<script name>_lensed/` beside the script (`docs/NUKE.md`, Open in Lensed); the node reads it from the same path |
| GPU engines per Nuke process | `LENSED_ENGINES`, 1 to 64; 2 when unset (`docs/NUKE.md`, Many nodes in one script) |
| Command | `Nuke -x -X <Write> script.nk <first>-<last>`, one Write per process |

- Frames may render in any order and in any split across nodes. A tracked frame rendered alone in a new process matches the same frame rendered in sequence within 2e-8 relative (`docs/PLUGINS.md`, After Effects plugin, the tracking table).
- The first frame a process renders out of order reads every earlier frame of the source once to track it, and with Backward on every later frame too (`docs/PLUGINS.md`, Render).
- On a 48 frame 1080p plate in Nuke, frame 30 rendered first took 18 s and a frame in order 1.5 s (`docs/PLUGINS.md`, Render).
- The scene of the Scene input is read in Nuke's own Python with `usd.py` of the bundle (`Contents/Resources/python/usd.py`).

## Command line

`lensed render` draws one frame per run and writes `<name>_ghosts.exr` (every layer) and `<name>_beauty.exr` into the `--out` folder, where `<name>` comes from the rig's name (`engine/lensed-gpu/README.md`, Command line).

```
lensed render shot.lensedscene.json --frame 1012 --out renders/1012
```

| Item | Value |
|---|---|
| Frames | One per run, set by `--frame`; the file names carry no frame number, and each frame takes its own `--out` folder. |
| Plate | `inputs.plate` or a frame of `inputs.sequence` of the scene: EXR, PNG, or JPEG. |
| Depth of field | `inputs.depth` of the scene, or `--depth-layer` with `--rig`. |
| Input color spaces | Linear Rec. 709, sRGB, ACEScg, and ACES2065-1. |
| Paths in a scene | Relative to the scene file's folder unless absolute. |
| Sources | Those the app emits for the scene: the plate's sources when `emitters.plate` is on, then each manual source that is on; none when `emitters.enabled` is false. A scene with `emitters.mode` `"extracted"` gives the plate's sources alone. |
| Exit code | 0 on success, 1 on an error, with the message on standard error after `lensed: `. |

What it does not do:

| Case | Behavior |
|---|---|
| Sources on 3D, Plate + 3D, or a position pass | Refused with `sources.mode "<mode>" needs the sidecar` when `emitters.plate` is on or `emitters.mode` is `"extracted"`. It reads no USD stage. `--rig` with `--scene-lights` takes the lights and camera of one frame as a scene lights document, the dict `lights_and_camera` of `host/py/lensed_host/usd.py` returns (`docs/INPUTS.md`). |
| Tracking | Each frame's sources are extracted on that frame alone: no tracking, no carried sources past the frame edge (`docs/TRACKING.md`, `docs/EDGE.md`). |
| Video | Refused; a video is rendered in the app or converted to an EXR sequence first (`docs/INPUTS.md`, Video). |
| Log and display encoded plates | Refused; their OpenColorIO conversion is in the sidecar. |

## After Effects

`aerender.exe` renders a saved project with the effect, and `AfterFX.com -noui -r` runs a script that renders the render queue (`docs/PLUGINS.md`, After Effects plugin, Host check). The plugin folder, lens files, kernels, and GPU needs are those of every render node above.
