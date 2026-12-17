# Testing

Lists the test suites, the generators of the test inputs under `out/` and `tests/fixtures/sequences/`, and the headless checks.

`out/` is ignored by git. The generators in this file rebuild everything in it.

## Test suites

| Suite | Command | Does |
|---|---|---|
| Node tests | `node --test tests/` | Runs the tests of `core/` and of the host modules that load in Node. |
| Python tests | `uv run pytest` inside `host/py` | Runs the tests of the sidecar. |
| GPU parity | `node tools/parity.mjs` | Compares `kernels/trace.wgsl` with `core/trace.js` on the GPU in a headless browser. |
| App page smoke check | `node tools/smoke.mjs` | Loads the app page headless and fails on a page exception or console error, or when the engine drew no frame to the viewport canvas. |
| Lens library | `cargo test --release -p lensed-library` in `engine` | Checks folders, references, the manifest, and install, verify, and remove of the fixture pack `tests/fixtures/packs/lensed-test.fixture` and its zip on temporary folders, with hostile and broken packs and zips refused and nothing left installed. |
| Pack commands | `cargo test --release -p lensed-cli --test packs` in `engine` | Runs `lensed pack install`, `list`, `verify`, `remove`, and `lensed lenses` on the fixture pack with a temporary user folder, and checks that a render naming a pack that is not installed is refused. |
| Pack render | `cargo test --release -p lensed-cli --test pack_render` in `engine` | Renders a scene that names the fixture pack's lens by reference and by path and compares the pixels, then removes the pack and checks the refusal; uses the GPU. |
| Pack routes | `cargo test -p lensed-session --lib api::packs` in `engine` | Installs, lists, reads, and removes the fixture pack through the session routes on a temporary user folder, and refuses a zip that is not a pack and references that escape. |
| Lens references in the C ABI | `cargo test -p lensed-ffi --test lens_refs` in `engine` | Lists and resolves the fixture pack's lens through `lensed_lens_menu` and `lensed_lens_resolve` on a temporary user folder, and checks the missing pack message. |
| Python lens library | `pytest tests/test_lenslib.py` inside `host/py` | Compares `lensed_host/lenslib.py` with `lensed pack list --json`, `lensed lenses --json`, and `lensed lenses --menu --json` on the fixture pack in temporary user and studio folders; skipped without `engine/target/release/lensed` or `LENSED_CLI`. |
| Nuke lens packs | `pytest tests/test_nuke_packs.py` inside `host/py` | Builds the Nuke panel against the stand in `nuke` module and checks the fixture pack's lens in the Lens dropdown, its reference, the inner `lensRef`, and the missing pack message. |
| Packed tables | `cargo test --release -p lensed-pack --test packed_tables` in `engine` | Packs the gate scenes on the CPU and compares every table's length and checksum (and the sum and largest value of a float table) with `engine/lensed-pack/tests/fixtures/packed_tables.json`. |
| Barrel sweep | `cargo test --release -p lensed-pack --test barrel_sweep` in `engine` | Normalizes every lens under `lenses/` with the barrel and the hood on at 7 focus distances and 5 zoom positions, and checks that every stage, the depth of field shot included, takes each state the lens reaches without them. |
| Packed table fixture | `LENSED_WRITE_PACKED_TABLES=1 cargo test --release -p lensed-pack --test packed_tables` in `engine` | Writes the fixture from the packer of the tree. |
| Browser references against a new draw | `node tools/refs.mjs --only native --out <folder>`, then `node tools/refs.mjs --compare <folder> --gate` | Draws the gate scenes in the page into a folder and compares them with `tests/equiv/`. |
| Engine timings and error paths in the page | `node tools/enginebench.mjs frames\|settle\|start\|playback\|perf\|interact\|fill\|extensions\|hostview\|faults\|races\|resources` | Prints frame, scene change, startup, and playback times, runs `tests/perf.html` (`perf profile` adds the packer's stage times), times a capture after an emitter move and a present after a starburst gain change (`interact`), fills and scrubs a playback cache of 12 frames (`fill [scene] [flicker]`), and checks draft quality, cull headroom, the stats, and the display transforms; `faults` checks the engine's error paths, `races` checks calls that overlap on one engine and Workers that die without an error event, and `resources` counts the GPU textures and buffers an engine leaves live over three cycles of scene, draft, export, playback, and plate changes and after its disposal. |
| Playback cache and flicker frame | `node tools/enginebench.mjs cache [emitter\|plate\|edge] [half]`, `node tools/enginebench.mjs flicker` | `cache` captures a frame with every gate stage into a playback cache entry, presents it, and compares the presented frame with the frame rendered directly. `flicker` compares `renderLayers` at a request frame with the same frame set on the scene. Each exits 1 when the two differ by more than 1e-4 in a sum or peak (`cache` only without `half`). |
| App page UI check | `node tools/uicheck.mjs` | Drives the app page headless through its main controls and checks the result of each step. |
| Nuke checks | `Nuke -ti <script> ...` | Runs the scripts of `plugins/nuke/tests/` in Nuke's terminal mode. |
| Lint | `node tools/lint.mjs [engine] [app] [ae] [js]` | Runs `cargo clippy` with warnings as errors over the engine workspace (also for `wasm32-unknown-unknown`), the desktop shell, and the After Effects plugin, and the TypeScript checker over the files `jsconfig.json` names; a step whose program is missing is skipped. |
| Look check | `node tools/lookcheck.mjs` | Renders a fixed set of lenses and scenes and compares each frame with its reference in `tests/look/`. |
| Every battery | `node tools/check.mjs` | Runs every suite this machine can run and prints one table of the results. |

`node tools/check.mjs --quick` runs the doc text tests, the checks of the pre-commit hook `tools/hooks/pre-commit`, which `git config core.hooksPath tools/hooks` turns on.

The Python tests that run Node take it from the `LENSED_NODE` environment variable, else from the path in a `.lensed-node` file at the repository root, else from `node` on PATH (`host/py/tests/test_crosscheck_core.py` `_node`). They skip without it.

## Generators

`tests/fixtures/sequences/` holds the generator scripts.

| Script | Does |
|---|---|
| `make_synthetic.py` | Writes luminance mode EXR plates with `lensed_host.exr.write`. |
| `blender_shots.py` | Renders three procedural Cycles scenes with a Position pass, headless with Blender's Python. |
| `stamp_camera.py` | Adds `cameraToWorld`, `focalLength`, and `cameraAperture` to each Blender frame's header with OpenImageIO, without encoding the pixels again. |

### Synthetic EXR plates (`make_synthetic.py`)

| Scene | Holds |
|---|---|
| `edge_light` | one light crossing the right edge at constant speed |
| `twenty_lights` | twenty lights of varied brightness, two of them crossing paths near the middle of the sequence |

| Option | Default | Does |
|---|---|---|
| `--out` | `.` | Sets the output folder; one subfolder per scene is made inside it. |
| `--width` | 320 | Sets the plate width in pixels. |
| `--height` | 180 | Sets the plate height in pixels. |
| `--frames` | 30 | Sets the frame count. |
| `--scenes` | both | Picks the scenes to write. |
| `--tiny` | off | Names the output folders `<scene>_tiny`. |

```
cd host/py
uv run python ../../tests/fixtures/sequences/make_synthetic.py --out ../../out/synthetic --width 320 --height 180 --frames 30
```

The small fixtures `tests/fixtures/sequences/edge_light_tiny/` and `twenty_lights_tiny/` (16 by 12, 4 frames) are written with `--out ../../tests/fixtures/sequences --width 16 --height 12 --frames 4 --tiny`. Git ignores their EXR files.

### Blender shots (`blender_shots.py`)

| Shot | Holds |
|---|---|
| `dolly_lights` | a dolly past a row of practical lights |
| `sun_corner` | a bright sun disc entering frame from a corner while the camera pans |
| `night_street` | a night street with speculars on wet ground and a headlight crossing the frame edge |

| Option | Default | Does |
|---|---|---|
| `--shot` | required | Picks the shot; `all` renders all three into `<out>/<shot>/`. |
| `--out` | required | Sets the output folder, as an absolute path; a relative one resolves against Blender's working directory. |
| `--width` | 960 | Sets the frame width in pixels. |
| `--height` | 540 | Sets the frame height in pixels. |
| `--samples` | 32 | Sets the Cycles sample count. |
| `--frames` | 24 | Sets the frame count. |
| `--video` | off | Writes one Rec. 709 H.264 MP4 with no Position pass in place of the EXR sequence. |

Run from the repository root:

```
blender -b -P tests/fixtures/sequences/blender_shots.py -- --shot night_street --out "<repo>\out\blender\night_street" --width 960 --height 540 --samples 32 --frames 24
```

- OptiX is used when the preferences list a device of that type, the CPU otherwise.
- On an RTX 4080 Super, the 24 frames of one shot render in under 10 seconds.
- The script writes `<shot>.cameras.json` next to the frames: world matrix, focal length, and sensor width per frame.
- `--video` renders with `scene.view_settings.view_transform = "Standard"`, a Rec. 709 gamma encode that matches the importer's Rec. 709 (BT.1886) space.
- Blender's bundled FFmpeg has no high10 x264 build: a 10 bit request writes 8 bit, and the script prints the `color_depth` it used.

`stamp_camera.py` reads `<shot>.cameras.json` and writes the camera attributes `host/py/lensed_host/exr.py` reads:

```
cd host/py
uv run python ../../tests/fixtures/sequences/stamp_camera.py ../../out/blender/night_street/night_street
```

## Rendering a sequence

1. Run `python serve.py <port>` from the repository root and open `http://127.0.0.1:<port>/` (port 8190 by default).
2. Load a lens from the library (top bar, Library).
3. For a position mode input (the Blender shots), set `sources.mode` to `position` before loading the plate. `ViewLayer.Position.X/Y/Z` matches the `generic` preset's `position` names and `ViewLayer.Combined` matches `combined`.
4. In the source row of the sources pane, type the first frame's path (or a `%04d` or `####` pattern) and load it. A file name carrying a frame number opens the whole sequence (`docs/TRACKING.md`).
5. For a shot that crosses the frame edge, press Track, which turns on "track out of frame" (`sources.track.enabled`).
6. Press Render in the top bar, choose the Sequence preset, and press Run.

Render dialog (`host/web/export/renderPanel.js`), which runs `runRender` in `host/web/export/jobs.js`:

| Control | Default | Values | Does |
|---|---|---|---|
| Output folder | `out/` | a path, relative to the repository root or absolute | Sets where the files are written. |
| File name pattern | `{rig}.%04d.exr` | `{rig}` is the rig name, `%04d` the frame number | Names each frame's file. |
| Frames | Current frame | Current frame, or Sequence range with a first and last frame | Picks the frames to render; the range defaults to the loaded sequence's. |
| File type | EXR half | EXR half or EXR float | Sets the sample format of the EXR files. |
| PNG preview | off | checkbox | Writes an sRGB PNG of the beauty frame at `render.exposure` beside each EXR. |
| Ghost resolution | the rig's `render.ghostScale` | 1/16 to 1 | Overrides `render.ghostScale` for this render. |
| Layers | every layer but the plate, every ghost | one checkbox per layer, and per ghost | Picks the layers written into each frame's EXR. |
| STMaps | off | Mono (550 nm), Chromatic (red, green, blue) | Writes the distort and undistort STMaps once per run. |
| Presets | | Beauty, Ghost layers, STMaps, Sequence | Sets the frame mode, layers, and STMaps together. |
| Cancel | | | Stops the run after the current frame; the files written stay on disk. |

- Each frame's EXR holds the beauty frame as bare R, G, B and the requested layers, all at the sensor size.
- A range steps the app through the loaded sequence's frames, and the sources pane's extraction and tracking run for each (`docs/TRACKING.md`).
- The lens presets' default sensor is 1920 by 1280 (`sensor.cols`, `sensor.rows`).
- A render needs the sidecar (`/api/exr/write`), or the desktop app's native engine.

## Nuke, headless

`plugins/nuke/tests/` runs in Nuke's terminal mode with an interactive license (`Nuke -ti <script> ...`), with `NUKE_PATH` holding `plugins/nuke` and the folder of `lensed.ofx.bundle`, and `OFX_PLUGIN_PATH` holding that folder too. Each script prints one PASS or FAIL line per check and exits nonzero when a check failed.

| Script | Does |
| --- | --- |
| `run_in_nuke.py <plate.exr or synthetic> <out dir> [return.json]` | Checks the Group, its render, its outputs, and the link file. |
| `build_light_scene.py <script.nk> <stage.usda>` | Builds and saves the light test scene in the USD based 3D system and exports the stage. |
| `panel_check.py <out dir>` | Checks the panel against the app's quick panel. |
| `scene_check.py <script.nk> <out dir> [return.json]` | Checks the Group on the light test scene. |
| `tabs_check.py <out dir>` | Checks the Lensed node's tabs and rig overrides. |
| `dof_check.py <out dir>` | Checks the DoF tab, the focus pick, the setup views, and the sensor presets. |
| `limits_check.py <out dir>` | Checks that no value set on the node breaks its render. |
| `features_check.py <out dir>` | Checks the lens dropdown, flare tint, contamination, Plate + 3D sources, light rows, camera units, and the colorspace tag. |
| `lens_change_check.py <out dir>` | Checks that three lenses accepted one after another each reach the render. |
| `plate_check.py <out dir>` | Checks a new node's defaults, the tabs' layout, the plate camera, Fit to plate, Build, Wear, and Seed, the link file's sections, and the Source's depth channel. |
| `roundtrip_check.py <out dir>` | Round trips every setting between the Group and the app window. |
| `extras_check.py <out dir>` | Checks two Groups in one script, undo, and copy and paste. |
| `watch_check.py <out dir>` | Checks the link watcher. |

`run_in_nuke.py`:

- the bundle and lens library load;
- the Group builds with Open in Lensed and no Designer, and renders;
- every Output choice renders, the light layers add up to Beauty, and Beauty is the composite less the plate;
- the frame and link file for the app are written;
- with a return file, the return is applied and changes the render.

`build_light_scene.py`:

- a ground card, three point lights with emissive bulbs (one crossing the frame), an Axis4 beacon with a bulb, and a 35 mm camera panning over frames 1 to 48;
- ScanlineRender2 renders the plate into the Lensed Group, which takes the scene (lights and camera) on its Scene input;
- the script prints the plate and Group levels.

`panel_check.py`:

- a new node has the first look: Sources on with the manual source at its place, brightness, and size, Sensor response on with its three switches, Fit to plate on and disabled without camera metadata, depth of field off at medium, and a flare with no clicks;
- the panel holds the quick panel's controls and fourteen rows;
- a new node's rows are the lens's sections;
- a row's switch switches on a section the rig has off;
- the Input view is the plate;
- the manual source makes a flare.

`scene_check.py`:

- the panel of a Group saved with an older panel is rebuilt on load with its values;
- the flare follows the moving headlight;
- every Output renders and the light layers add up to Beauty;
- the Input view is the plate;
- the manual source alone makes a flare;
- a light row is linked to the Beacon Axis through the camera;
- tracked sources run over frames in order;
- the link file holds every layer row;
- with a return file, the answer is applied to every row.

`tabs_check.py`:

- the tabs come in order with the main controls on the first;
- every rig field of `RIG_FIELDS` has its knob on its tab and shows the rig;
- a field changed on the node is a rig override that reaches the render;
- the barrel preset sets the barrel's fields;
- a field set through `lensed_rig` shows on the node, and Reset to lens clears it;
- a barrel edit sets the lens's own wall list aside;
- every rig field knob shows the value the rig renders with, a quality's rung values included;
- a Group whose panel has no tabs, or no Exact blur knob, is rebuilt with them, keeps its values, shows its quality's rung, and has the focus slider of 100 mm to 100 m;
- the mount throat's own settings start from the barrel's, leave the render unchanged, and then change the barrel layer through the throat alone (the Sigma 35 mm F1.4 Art patent example of `lenses/patents/photo/` at f/1.981 on a 16:9 sensor, a manual source past the right edge).

`dof_check.py`:

- the DoF tab holds the focus, the setup views, the depth unit, and the depth of field fields;
- Focus point sets Focus distance (mm) to the depth under it in m, cm, mm, and ft, with inverse depth, and at infinity;
- Focus point on a rig whose `sensor.z` is a number sets `sensor.z` to `"auto"`;
- the depth comes from the Source's `depth.Z` with nothing on the Depth input;
- Separate layers puts Layer1 to Layer3 and their depth inputs in place of Depth as Layers asks, carrying the Depth and Source nodes to Layer1_depth and Layer1, picks from Layer1_depth, and off gives Depth Layer1_depth's node;
- a Depth input with its depth in `depth.Z`, an image in RGBA, and a smaller bounding box renders a checkerboard in focus at the picked depth and soft at 0.6 m;
- the plugin's depth clips are connected only while depth of field is on;
- FG and FG_depth inputs of an earlier version are removed, the Depth input takes FG_depth's node, and Separate layers stays off;
- the focal plane setup shows red, green, or blue as the depth lies in front of, at, or behind the focus;
- the layer setup draws the depth bands, and Result passes the render;
- each quality sets the mode and sample knobs to its rung and removes their overrides, and custom keeps the values shown;
- a sample knob edited by hand (Band, Max conv radius, Exact blur, Mode) sets Quality to custom and renders with the other knobs at the rung's values;
- a rig file whose quality names a rung shows the rung's values over its own fields, and a section without a quality reads custom with the values of high;
- the layer setup's bands follow the band that renders: preview's, high's, and a band set by hand;
- Focus distance (mm) takes 1 mm and keeps it as the override;
- the grain and noise presets set their fields and switch their rows on, and an edit reads custom.

`limits_check.py`:

- every rig field of the tabs, every contamination field, and every knob the plugin takes is set to -1e9 and to 1e9 in turn;
- the node renders after each and keeps the field in its range (`lensed_rig.LIMITS`); a focus distance the lens cannot reach fails the render, and the node renders again with the earlier value;
- an out of range override saved in a script is clamped on load;
- the node renders as before after Reset to lens.

`features_check.py`:

- the Lens dropdown lists the library, sets the rig, shows Edited in Lensed for a rig file from the app, and a library lens replaces it;
- the flare tint multiplies the ghosts per channel and leaves the primary image;
- a contamination preset writes its overrides, shows on the node, and reaches the render, an edited field reads as custom, and clean switches it off;
- Plate + 3D adds a scene light away from the plate's sources and drops the plate source a scene light stands for;
- the scene light rows reach the plugin and the link, and choices from the app come back;
- the bundle's USD reader returns a camera's lens values in millimeters (focal length 32, horizontal aperture 20.955);
- the link's plate EXR names its colorspace.

`plate_check.py`, on a gray 2000 by 2000 plate with the camera metadata of a 70 mm camera on a 20.955 mm gate:

- a new node starts with Sources and every row but Plate off, and Look and Layers on;
- a lens change keeps the rows;
- the Lensed tab links Quality, Compensate vignetting, Compensate distortion, Focus distance (mm), Flare output, Plate effects output, and Max sources to their own knobs, and holds the plate camera line, Fit to plate, Build, Wear, and Seed; Flare tint and Iris are on the Flare tab, and the barrel on Barrel and hood;
- a plate without camera metadata says so and leaves Fit to plate disabled;
- the plate camera's field of view is 17.03 degrees from `exr/worldToCamera` and `exr/worldToNDC`, and the recommended focal length is the lens's own sensor width over 2 tan(8.51 degrees);
- Fit to plate on sets `sensor.width` and `depthOfField.plateFocalMm`, and the frame at a 400 mm focus then sees that field of view, with a focus focal length longer than the efl;
- Fit to plate fits again when the focus moves to 5 m;
- a hand edit of Plate focal (mm) switches Fit to plate off, and off removes both overrides;
- an answer from the app that kept the fit leaves the lens's own sensor width in the rig file and the fit as the override, and one that set 30 mm switches the fit off and keeps 30 mm;
- Build standard, Wear worn, and Seed write the condition the rig then reads as those presets, switch the Edge scatter and Contamination rows on, carry Build to another lens's surface list, and Reset to lens clears them;
- the link file's rig has the ghosts, starburst, glare, and bloom sections switched as their rows;
- a Source with a `depth_extra.z` channel gives its depth.

`roundtrip_check.py`, with the release app (`LENSED_APP` or the repository's build) started by the Group and driven by `app_driver.mjs` over its debugging port:

- luminance sources join as the threshold passes each one;
- the manual source and three light rows add up;
- every rig field of the tabs, every Contamination field, and the source gain, flare tint, scene unit, lens fit, Hood and Sensor response rows, and every tracking and flicker knob, set to an unusual value on the node, show in the link's rig as the knobs show them;
- every setting the link carries shows in the app, and the app's section switches follow the node's rows;
- each of those fields shows in the app's rig as the node sent it, an automatic field included; with the iris mechanism on, the rotation and roundness are the ones the blades give;
- every setting changed in the app and accepted shows on the Group; a row that can switch its section on is on only while the app's rig has the section on;
- a sample of rig fields and link settings changed in the app (`app_driver.mjs edit:<patch file>`), automatic to a number and a number to automatic among them, shows on the Group's knobs after Accept;
- Cancel, and closing the window, leave every knob of the Group as it was, the rig field knobs included;
- a second Open is refused.

`extras_check.py`:

- two Groups in one script, each opened in its own app window, take their own answers;
- in Nuke's window only, an accepted answer is one undo step: Undo puts every knob back, and Redo applies them again;
- a copied and pasted Group renders, keeps the copy's values, and opens its own window.

`watch_check.py`:

- the link watcher applies an accepted answer, ignores a cancel, and stops after either or when the app exits.

`synthetic` is a black 1920 by 1080 frame with one disc of value 200.
The tests that open app windows set `LENSED_REMOTE_DEBUG` to one port (9341) for every window: the windows share a WebView2 browser process, and `app_driver.mjs` reaches each page by its link file name.

The same scripts run inside Nuke's window with these settings:

- `NUKE_PATH` holds `plugins/nuke/tests/gui` first.
- `LENSED_GUI_TESTS` lists `script|arg|arg` entries separated by `;`.
- `LENSED_GUI_LOG` names the log.

Nuke runs the entries one after another once its window is up, writes their output to the log, and quits.
In Nuke's window a Group with an older panel is rebuilt on a timer after the script loads (`lensed_nuke._inside_later`).

## GPU parity, headless

`tests/parity.html` compares `kernels/trace.wgsl` against `core/trace.js` on the GPU, and runs the energy, sensor stage, radiance, and layer stack checks listed in the comment at the top of `tests/parity.js`.
Opened by hand (`python serve.py`, then `http://127.0.0.1:8190/tests/parity.html`), it prints a PASS or FAIL line per section into the page body.
`tools/parity.mjs` runs the same page in a headless browser:

```
node tools/parity.mjs
```

| Step | Does |
|---|---|
| Server | Starts a `node:http` static server over the repository root on an ephemeral port, with no caching. |
| Browser | Launches a headless Chromium browser with a new `--user-data-dir` per run. |
| Page | Opens `tests/parity.html` and polls it over the Chrome DevTools Protocol. |
| Result | Prints the page body and exits 0 when every section passed, 1 otherwise. |
| Cleanup | Stops the browser and the server it started. |

| Setting | Value |
|---|---|
| Timeout for every section to print PASS or FAIL | 180 seconds |
| Timeout for the browser's DevTools port | 20 seconds |
| Browser lookup order | the `LENSED_BROWSER` environment variable (a full path to the executable), Microsoft Edge, Google Chrome, at their usual Windows install locations |
| No browser found | prints a message and exits 1 |
| npm dependencies | none: the DevTools Protocol runs over Node's global `WebSocket` and `fetch` |

Browser flags:

```
--headless=new --enable-unsafe-webgpu --use-angle=d3d11 --use-gl=angle --disable-gpu-sandbox --ignore-gpu-blocklist --disable-gpu-driver-bug-workarounds --no-first-run --remote-debugging-port=0
```

`tests/gpu.test.js` runs `tools/parity.mjs` as a child process from `node --test tests/` and asserts it exits 0.
It skips, with a message, when the `LENSED_SKIP_GPU` environment variable is set or when no browser is found.
`.github/workflows/tests.yml` sets `LENSED_SKIP_GPU`.

## App page smoke check, headless

`tools/smoke.mjs` loads `index.html` through the server, browser, and DevTools helpers of `tools/parity.mjs`, with no sidecar and no host link:

```
node tools/smoke.mjs
```

It enables the DevTools Runtime domain before the page loads, prints every page exception and `console.error`, and exits 0 only when the page started and there was none.

| Setting | Value |
|---|---|
| The page counts as started | once it has set `window.lensed` (`host/web/app.js`) |
| Wait after the page started | 5 seconds |
| Time a loaded page has to set `window.lensed` | 15 seconds |
| Longest wait for the page to start | 60 seconds |

`tests/smoke.test.js` runs it from `node --test tests/` and skips as `tests/gpu.test.js` does.
The Node suite imports no browser only module under `host/web/`; this check is the one that loads them.

## Every battery

`tools/check.mjs` runs the batteries, writes each one's output to a log, and prints a table of pass, fail, timeout, or skip with the time each took:

```
node tools/check.mjs [--quick] [--changed [ref]] [--only a,b] [--skip a,b] [--serial] [--logs <folder>]
```

| Battery | Runs | Quick | GPU lane | Runs under --changed for |
|---|---|---|---|---|
| docs | `node --test tests/docs.test.js tests/nukepanel.test.js tests/wasm.test.js` | yes | | every change |
| node | `node --test tests/` | | | `core/`, `kernels/`, `host/`, `tests/`, `lenses/`, `plugins/`, `tools/` |
| smoke | `node tools/smoke.mjs` | | yes | `core/`, `kernels/`, `host/web/`, `index.html` |
| doccheck | `node tools/doccheck.mjs` | | yes | `host/web/`, `index.html` |
| ui | `node tools/uicheck.mjs` | | yes | `core/`, `kernels/`, `host/web/`, `index.html` |
| parity | `node tools/parity.mjs` | | yes | `core/`, `kernels/`, `host/web/gpu/` |
| look | `node tools/lookcheck.mjs` | | yes | `core/`, `kernels/`, `lenses/`, `host/web/gpu/`, `tests/look/` |
| python | `uv run pytest -q` in `host/py` | | | `host/py/`, `serve.py`, `core/`, `README.md` |
| rust | `cargo test --release -- --test-threads=1` in `engine` | | yes | `engine/`, `core/`, `kernels/`, `host/web/gpu/`, `tests/equiv/`, `plugins/ofx/`, `plugins/ae/` |
| shell | `cargo test --lib --test native_equivalence -- --test-threads=1` in `app/src-tauri` | | yes | `app/`, `engine/lensed-gpu/`, `engine/lensed-pack/`, `engine/lensed-core/`, `tests/equiv/` |
| lint | `node tools/lint.mjs` | | | `engine/`, `app/src-tauri/`, `plugins/ae/`, the JavaScript files of `core/` and `host/web/io/`, `jsconfig.json`, `rustfmt.toml` |

- `--changed` compares against the merge base with `origin/main` (else `main`), or the ref given, and counts uncommitted and untracked files; a change to `tools/check.mjs` or `tools/parity.mjs` runs every battery. Each battery's own tool also selects it.
- The quick batteries run first. Then the GPU lane and the other batteries run at the same time, each lane one battery after another; `--serial` runs them all in one lane.
- `tests/check.test.js` checks the selection.

A battery whose program is not on PATH (uv, cargo) is skipped and listed as skipped.
Every `tools/*.battery.mjs` file adds batteries: its `FIRST` list runs before the table's batteries and its `LAST` list after them.
The shell battery creates the ignored folders `app/dist` and `app/src-tauri/pyenv-stage/python` when they are missing.

## Look check, headless

`tools/lookcheck.mjs` draws the frames of its `RUNS` list with `tools/screenshots.mjs` at 480 by 320 and compares each with its reference in `tests/look/` (the PNG and its row in `reference.json`):

```
node tools/lookcheck.mjs [--update] [--out <folder>] [--only <text>]
```

| Frames | Lenses | Scenes | Variant |
|---|---|---|---|
| 20 | dgauss.50mm, masterprime-2004.50mm, speedpanchro-1931.50mm, fisheye-nikkor-1970.6mm, cooke-anamorphic-zoom-2013.40mm | axis, mid, edge, outside | on |
| 4 | dgauss.50mm, summicron-1976.50mm | axis, edge | off |

| Tolerance | Value |
|---|---|
| Mean absolute difference of the display picture | 0.1 of an 8 bit step |
| Pixels differing by more than 8 steps in any channel | 0.05 percent |
| Each layer energy (ghost, starburst, glare, scatter) above 1e-6 | 1 percent |
| Ghost paths | equal |
| Ghosts drawn | 2 percent |

A failing frame gets a difference picture, four times amplified, named `<frame>__diff.png` in the output folder.
`--update` renders the set and writes it to `tests/look/` as the new reference.
On the GeForce RTX 4080 SUPER the set takes about 6 minutes, and a second run matches the references exactly.
Removing the quarter wave coating of one surface of dgauss.50mm raises its axis ghost energy by 115 percent; a change of 0.15 stops in render.exposure moves the picture by 0.08 steps and no energy, since the energies are measured before exposure.

## App page UI check, headless

`tools/uicheck.mjs` loads `index.html` through the same harness as `tools/smoke.mjs`, with no sidecar and no host link, and drives it through the DevTools Input domain:

```
node tools/uicheck.mjs
```

Clicks, drags, and keys land on the elements a person uses, found by their `data-doc` keys.
A frame counts as drawn when the viewport's frame text is written with a frame time and `app.viewportEngine.idle()` resolves.
The lens library reads a listing of the top level `lenses/*.json` files in place of `lenses/.thumbs/index.json`, served through the DevTools Fetch domain.
The web startup scene `host/web/web.lensedscene.json` is answered with 404 through the same domain, so the page starts from the start lens and the default scene.
A page exception or `console.error` fails the step it happened in.
It prints one line per step, ok, FAIL with the reason, or skip with the reason, and exits 0 only when every step passed.
The focus picker steps run in a second tab on a `serve.py` of their own, started with `LENSED_PYTHON` or the interpreter of `host/py/.venv` on a free port, since the sidecar reads EXR plates and answers `POST /api/depth/sample`.
The scene file steps save through the page's downloads into a temporary folder, open saved files through `app.openFiles`, and answer the page's dialogs as each step sets.
The lens pack steps run in a third tab on a `serve.py` whose `APPDATA`, `HOME`, and `XDG_DATA_HOME` name a temporary folder, so the user lens folder of the machine is not read or written; they install `tests/fixtures/packs/lensed-test.fixture-1.0.0.zip` through the library's Install button and print skip without `engine/target/release/lensed`.
The focus picker and footage steps read the EXR files of the folder named by `LENSED_DEPTH_SAMPLES` and print skip without it: `attic_shot01_depth.exr` (RGBA and Z in meters, with sky at 1e10 m), and `depth_near.exr`, `depth_mid.exr`, and `depth_far.exr`, three layers whose nearest lies at about 0.8 m.
The sample files are not distributed with the repository; the tests of `app/src-tauri/tests/` that read `LENSED_DEPTH_SAMPLES` skip without it as well.

| Step | Checks |
|---|---|
| page starts | `window.lensed` is set and a first frame is drawn |
| start state | the rig is the lens of `FIRST_LOOK.lens` with its name in the top bar and its file in `meta.file`, every section switch of `host/web/switches.js` is that lens's with the sensor response on (`firstLook`), each Mix row, Depth of field and Sensor response included, shows its section, the Sources switch and the manual source (4.5, 2.5 degrees, 200000) are on, the plate sources are off, and the frame has a sum above 0 |
| library opens a lens | typing in the library search and clicking the row of `lenses/dgauss.50mm.json` sets the rig name and surface count, keeps the barrel, the hood, and every section switch, and a frame is drawn |
| drag on the viewport | pressing and dragging on the canvas moves the manual source, and the manual emitter points at it |
| rig section switches | each header switch of the rig panel, and the Flicker switch of the Sources tab, changes the rig and goes back, with a frame after each click; the second click gives back every row's on or off and every field but those switching a row on writes (`core/switches.js` `switchRow`) |
| typed scrub values | typed `render.exposure` and `ghosts.gridSize` reach the document; Ctrl+Z, Undo, Ctrl+Y, and Undo take them back and forth |
| quick panel layers | the ghosts Mix checkbox switches `render.ghosts` off and the rig panel's Ghosts header shows it, and that header switches it on and the checkbox shows it; Alt click solos the primary row and clears the solo, leaving the rig as it was |
| quick panel f-number | a typed f-number reaches `iris.fNumber`, the rig panel field, and the frame; ArrowUp moves it one third stop |
| quick panel zoom | the zoom row is hidden for a lens without `lens.zoom`; a typed 135 mm on `lenses/zoom-nikkor-1981.80mm.json` gives that focal length, the rig panel's zoom position, and a new frame; a typed 50 mm on `lenses/patents/photo/US007075731_Example01P.json` gives that focal length |
| Condition | build standard and wear worn set surface figures, the rim finish with the edge scatter on, and dust and marks on both elements; a typed seed rerolls the seeds and figures and keeps both menus; the quick panel shows the same three values, and wear used chosen on it reaches the rig and the rig panel; Advanced opens on the surface table |
| quick panel names | with the rig column collapsed, double clicking the f-number name brings the column back and focuses `iris.fNumber` in the open Iris group |
| rig panel layout | the headings Lens, Condition, Effects, Camera and sensor, and Render hold their groups in order; the focus distance is in the Depth of field group and not in Lens or Sensor; Flicker is in the Sources tab and not in the rig panel; a typed 3 in the quick panel focus field sets `sensor.focusDistanceMm` to 3000, the rig panel field shows it, and a `sensor.z` of 51 becomes `"auto"` |
| quick panel keyboard | with the rig column collapsed, the Ghosts name takes focus with the label Open Ghosts in the rig panel, and Enter brings the column back with the Ghosts group open |
| flare tint above 1 | a rig tint of (2, 1, 0.5) shows as the swatch #ff8040 and a gain of 2, exposure edits leave it, and a typed gain of 4 gives (4, 2, 1) |
| condition custom | with the rig column collapsed, custom in the quick panel build menu brings the column back with Advanced open and focused, and custom in the wear menu opens the Contamination group; the rig and the shown level stay as they were |
| panel tabs | the left column panel opens on its Quick tab, which takes the panel's height; clicking Sources shows the sections alone and saves the choice; ArrowLeft selects and focuses Quick |
| jump to the Sources tab | double clicking the Threshold name selects the Sources tab, opens Detection, and focuses `sources.threshold` |
| depth of field quality | choosing `preview` then `high` in the quality menu of the Depth of field group shows each rung's pupil samples and draws a frame, and a typed pupil samples value makes the menu read custom |
| sensor presets | the noise and grain preset menus of the Sensor response group fill, the first preset of each switches its section on and shows in its menu, and a hand edit makes the menu read custom |
| Render and Library | each opens from the top bar and closes with Escape |
| Docs | a search for "ghost" lists results, Escape closes the overlay, and F1 over `ghosts.gridSize` opens its entry |
| PNG sequence | 8 frames of 96 x 54 pixels built in the page and opened through `app.openFiles` open as a sequence with the transport bar |
| play and pause | the play button advances frames, the pause button stops them, and space does both with the viewport focused |
| background fill | with the fill set to full, every sample of the frame progress while frames are uncached reads `<ready>/<total> cached` with the bar at that share, and the fill ends with all 8 frames cached and the frame text |
| frame progress | a 1920 x 1280 frame after a change of `render.wavelengths` shows a work label with an indeterminate bar while it runs and ends on the frame time with no draft or stale tag |
| stale | a change made while a frame runs shows the image as stale, with the tag, until the next frame |
| draft while dragging | a drag of the manual source shows draft frames, and a full frame follows the release |
| opened rigs | a dropped lens file keeps every section switch, and a dropped rig with `meta.writtenBy` opens with its own switches |
| New | the top bar New button gives back the rig the page started with, the Sources switch and the manual source (4.5, 2.5 degrees, 200000) on, the plate sources off, Mix rows that show their sections, and a frame with a sum above 0 |
| unsaved mark | an edit puts ` *` after the document name in the top bar and the window title |
| Save | Save downloads a version 1 scene whose rig equals the session rig with `sensor.z` as `auto`, and clears the unsaved mark |
| Save As | Ctrl+Shift+S downloads the scene again |
| dropped scene | after edits, the dropped saved scene asks the unsaved changes question, opens with the saved rig and manual sources, and draws a frame whose sum is within 1e-6 and peak within 1e-5 relative of the saved session's |
| New answered no | New asks about unsaved changes and keeps the rig when the answer is no |
| Save Lens | Save Lens downloads a lens preset with the lens, iris, and ghost edits and without the sensor, camera, sources, render, or depth of field |
| dropped preset | a dropped lens preset puts in its lens, iris, and starburst gain, keeps the focus, the exposure, and the starburst and glare switches, and names itself in `meta.file` |
| refused scene files | a dropped scene of version 99 and a dropped scene file cut in half each show their error in the status line, ask nothing, and leave the rig, the manual sources, and the file name as they were |
| Plate with depth | `attic_shot01_depth.exr` opened in the source row fills the FG depth layer with channel Z in meters, leaves the depth of field switch of the Depth layers section off, and enables the pick buttons |
| focus pick | the quick panel button arms the picker (the stage's picking class and the armed status text); a click at the frame center puts the plane in focus at the depth the route answers there within 1e-6 relative, disarms, and is undone by one Undo |
| Shift click and Escape | a Shift click sets the focus and stays armed, a Shift click on the sky sets 1e9 mm, and Escape disarms |
| filled layer | clearing the plate removes the FG layer it filled; an FG layer typed by hand stays when the plate opens again |
| depth layers | with `depth_near.exr`, `depth_mid.exr`, and `depth_far.exr` as FG, MG, and BG, a pick where the route answers 0.7 to 0.9 m puts the plane in focus at that depth |
| not armed | a drag moves the manual source and leaves the focus, and an Alt drag pans the image 120 px |
| scene with footage | a saved scene holds the EXR plate, its depth layer, depth of field on, and a file table entry for the plate; after New, the dropped scene opens the plate, the same depth layers, and the same rig |
| moved plate | a scene whose plate path names a missing file lists it in the missing files bar with one Locate button, opens the depth layers without the plate, says missing in the status, saves the plate path again, and the bar hides on dismiss |
| lens pack install | Install with the fixture zip writes `packs/lensed-test.fixture/` into the temporary user folder, the status line reads the install summary, and the library lists the pack's group |
| lens pack lens | the pack group's lens opens with its reference in `meta.file` and `meta.pack`, draws a frame, and a saved scene keeps `meta.pack` |
| lens pack remove | Remove on the pack group's head deletes the pack folder, the status line reads the remove summary, and the group leaves the library |
| missing pack | the saved scene opened after the remove opens from its inline rig and the status line ends with "Lens from Lensed Test Fixture 1.0.0, which is not installed." |
| refused zip | a file that is not a zip, chosen with Install, puts the refusal in the status line and installs nothing |

| Setting | Value |
|---|---|
| Page size | 1600 x 1000 |
| Longest wait for the page to start | 60 seconds |
| Longest wait for a frame | 30 seconds |
| Time a paused sequence must hold its frame | 1.5 seconds |

## Lens screenshots, headless

`tools/screenshots.mjs` draws one frame per lens, scene, and variant with the browser engine, through the same harness, and writes each as a PNG with an `INDEX.md` of frame times, ghost counts, and layer energies:

```
node tools/screenshots.mjs --out <folder> [--lenses a,b] [--scenes axis,mid,edge,outside,startup] [--variants off,on] [--width 1920] [--height 1280] [--exposure stops] [--barrel <json>] [--patch <json>] [--source-deg r] [--results <file.json>]
```

| Option | Default | Does |
|---|---|---|
| `--out` | required | Sets the output folder. |
| `--lenses` | every lens of `LENSES` | Picks the lenses by name. |
| `--scenes` | all five | Picks the scenes. |
| `--variants` | `off,on` | Picks the variants. |
| `--width`, `--height` | 1920, 1280 | Set the canvas size in pixels. |
| `--exposure` | 0 | Adds stops to each rig's `render.exposure` for the composite. |
| `--barrel` | none | Sets `lens.barrel` of every frame to a JSON object and drops the rig's own `lens.walls`. |
| `--patch` | none | Merges a JSON object into each frame's rig, one level deep. |
| `--source-deg` | 0.3 | Sets the angular radius in degrees of the source of the axis, mid, edge, and outside scenes. |
| `--results` | none | Keeps the per frame results in a file; a later run draws only the missing and failed frames. |

| Scene | Source |
|---|---|
| `axis` | white, radiance 300, at (0, 0) degrees |
| `mid` | white, radiance 300, at (12, 5) degrees |
| `edge` | white, radiance 300, at the paraxial field edge 2 percent inside the frame corner |
| `outside` | white, radiance 300, 1.5 degrees past the paraxial frame edge on the long axis |
| `startup` | the first manual emitter of the startup scene `project/startup.lensedscene.json` (`docs/SCENE.md`, Startup scene), when the file exists |

| Variant | Rig |
|---|---|
| `off` | the rig as saved |
| `on` | adds `iris.faceReflectance` 0.05, `lens.barrel` at `clearanceMm` 0.25, `lens.edgeFinish` anodized with `edgeScatter.maxSamples` 65536, and a `sensor.stack` of two coated N-BK7 plates |

- Each frame is drawn at the full quality (`real_rig` in `engine/lensed-pack/src/draft.rs`) with the rig's own sections.
- It is composited to the canvas through `fsDisplay` at `render.exposure` with the viewport's default highlight rolloff, and read with `toDataURL`.
- Files are named `<lens>__<scene>__<variant>.png`.
- Frames run one at a time. A frame that loses the device, or does not finish within 20 minutes, is recorded in the index, and the browser is started again.

## Video import comparison

Compares an EXR sequence and a video of the same shot through the same lens.

| Step | Does |
|---|---|
| Render | `blender_shots.py` writes `out/blender/night_street` as an EXR sequence (Position pass, 24 frames, numbered 1 to 24) and, with `--video`, as a Rec. 709 H.264 MP4. |
| Import | `POST /api/video/import` with `colorspace: "rec709_bt1886"` writes a linear EXR sequence under `project/plates/<name>/`, numbered 0 to 23. |
| Pair | EXR frame f pairs with video frame f - 1. |
| Extract | `emitters_from_luminance` in `host/py/lensed_host/sources.py` runs on both sequences in luminance mode: emitter count and matched directions. |
| Render | Both run through the same lens with tracking on; the rendered layered EXRs give the ghost energy per frame. |

## Known limits

- An 8 bit, display referred video does not carry the dynamic range ghosts are computed from. Video input gives source position and timing, not ghost or flare energy.
- Position mode does not apply to a video plate.
- Hosted CI runners have no WebGPU; the GPU parity and smoke checks skip there, and the UI check needs a WebGPU adapter.
