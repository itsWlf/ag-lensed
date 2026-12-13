# Rendering

## Rendering model

- For each emitter and each enabled ghost path, a `gridSize` by `gridSize` grid of rays is traced from the entrance pupil through the lens along the path. The grid becomes a quad mesh on the sensor.
- Each quad's intensity is the emitter radiance times the path throughput times the area ratio of its pupil cell to its sensor cell.
- No vertex takes a sensor area below the mesh footprint: for the direct path the larger of one pixel and the emitter's image `pi (efl tan a)^2`, for a ghost one ghost layer pixel. Cells smaller than the footprint are splatted over it.
- The iris mask is sampled at the stop UV carried by each vertex, at the larger of the mip level the path's iris edge blur asks for (`ghosts.edgeDiffraction`) and the level that spans the pixel's footprint in the mask.
- Quads with any vignetted vertex are discarded.
- Pairs that `ghosts.minEnergy` culls are traced on the coarse grid of `ghosts.culledGridSize` in one range of their own. A kept ghost pair is traced on the grid its extent on the sensor asks for (`ghosts.cellPixels`, widened for an extended source by the radius of its image through the path), the meshes of one path grouped by grid size (`ChunkParams` carries the chunk's grid size).

Radiance cap:

- A passive optical system cannot raise radiance (the brightness theorem; Born and Wolf, Principles of Optics, 7th ed., section 4.8). In pixel value units a uniform source of radiance L renders as L times the path throughput.
- No primary pixel exceeds the largest radiance among the emitters reaching it, and no pixel of a ghost exceeds that times the ghost's throughput at that point.
- Every vertex carries the cap: the largest channel of the emitter radiance times the path gain and tint, times the vertex throughput for a ghost.
- With the lens contamination screen in the iris mask, the cap is also multiplied by the screen's specular share (`DustScreen::specular`, applied by `engine/lensed-gpu/src/pack.rs`), since the mask carries only the specular light.
- Each path is drawn into a scratch target, with contributions added in rgb and caps combined with a max blend in alpha. `min(rgb, alpha)` is then added to its layer.
- Ghost paths are resolved one at a time, and different ghosts add. The quads of all emitters and wavelengths of a path go into the same scratch target.
- The cost is one clear and one full layer resolve pass per drawn path.
- Implemented in `kernels/ghost_quads.wgsl` (`fsQuad`, `fsResolve`) and `engine/lensed-gpu/src/trace.rs`.

Plate and primary layers:

- The loaded plate is its own layer, under the primary layer.
- The primary layer shows nothing of its own, the plate relensed through the chromatic distort STMaps, or the emitters drawn through the direct path (`render.primarySource`).
- An STMap export traces the direct path for every pixel, for relensing a plate outside the designer.

## Render stages and caching

The engine in the page (`host/web/gpu/wasmEngine.js`) packs a scene in a Worker (`engine/lensed-pack`) and draws it in the stages below (`engine/lensed-gpu`). Times are measured in Chrome with `tests/perf.html` on `lenses/masterprime-2004.50mm.json` (24 surfaces, 277 paths, 5 wavelengths, grid 32, 1920 by 1440) with one emitter, on a machine with 24 hardware threads and 6 probe Workers. GPU pass times are the timestamp queries of `readLayers` in the native engine (the same kernels) on Vulkan on a GeForce RTX 4080 SUPER, medians of 30 frames in two runs, with the emitter at (-13, -9), (0, 0), and (13, 3) degrees.

| Stage | Depends on | Cost | Kept |
|---|---|---|---|
| Rig preparation: normalization, paraxial trace, ghost enumeration, encounter codes, lens tables (surfaces, media, coatings table, wavelengths) | whole rig | inside the pack | per pack cache |
| Field probe geometry (`probe_field_geometry` in `engine/lensed-core/src/cutoff.rs`), per field bucket of 1 degree | surfaces without coatings, sensor z, `ghosts.maxReflections` | 310 to 420 ms per bucket for all paths on one thread; traced in the Worker pool in jobs of 24 paths | the field tables of the last 4 lens geometries |
| Field probe throughput, the fine samples only | coatings, `sensor.reflectance`, `sensor.irCut`, and the geometry probe | traced alone after a coating change | per set of coatings, 4 per lens geometry |
| Per emitter grid placement (`build_meshes` in `engine/lensed-pack/src/meshes.rs`: field reach, `ghosts.minEnergy` culling, grid rectangles, mesh table) | emitters, iris, enabled ghosts, gains and tints, `render.exposure` (through `minEnergy`), probes | 4 to 5 ms for a pack with every table kept | rebuilt when the rig or the emitters change, and when a needed probe arrives |
| GPU ghost trace (`ghost_grid.wgsl`: grid, Jacobian, density, cell cull) | mesh table, lens buffers, `ghosts.gridSize` and `culledGridSize`, wavelengths | together with the next row: 28 to 51 ms per frame in full quality (grid passes 3.3 to 8.1 ms, quads 24 to 43 ms), 1.4 to 1.7 ms in draft | not kept |
| Layer accumulation (`ghost_quads.wgsl` quads into a scratch target, radiance cap resolve per path) into the primary layer and the ghost layer | trace output, iris texture, layer sizes | see above | not kept |
| Starburst (`stages/starburst.rs`) | pattern: `rig.iris`, its radius in stop UV, wavelengths, `starburst.falloff`; billboards: emitters, efl, `starburst.gain` and `size` | pattern build 585 to 665 ms in a Worker of the pool | the last 4 patterns |
| Glare (`stages/glare.rs`) | kernel: `glare` fraction, exponent, thetaZero, efl, sensor size and resolution; halos: emitters | kernel build 19 to 22 ms in a Worker of the pool, halos 0.31 ms per frame on the GPU | the last 4 kernels |
| Lens contamination (`stages/contamination.rs`, `stages/disks.rs`): iris screen, halos, scatter, disks | `contamination`, iris, pupils, wavelengths, starburst section, layer size, emitters | model build 108 to 126 ms inside the pack | the model and its tables while their inputs hold |
| Sensor dust (`stages/sensor_dust.rs`) | `sensor.dust`, exit pupil, iris, sensor size and resolution | gain map once per change; 0.24 ms per frame to apply it at 1920 by 1440 | one gain map |
| Sensor stage: bloom and halation (`stages/sensor_stage.rs`) | the primary layer plus the plate layer, the ghost layer, and the pattern layer, `sensor.bloom`, `sensor.halation`, emitters | 0.47 to 0.50 ms per frame on the GPU, 0.29 to 0.31 ms in draft | not kept |
| Sensor response (`stages/response.rs`, `kernels/response.wgsl`) | the plate, primary, ghost, and pattern layers, `sensor.photosite`, `olpf`, `mosaic`, `noise`, `grain`, `highlights`, the frame number | 1920 by 1080, three compute passes: 0.52 ms with every section on, 0.42 to 0.54 ms with one | the grain table between packs |
| Lens blur atlas (`stages/lens_blur.rs`) | surfaces without coatings, iris, sensor size, z, focus distance, and resolution, `render.wavelengths`, `lensBlur` except `enabled` and `mix` | built in a Worker of the pool; the plate draws without the blur until it arrives | while its inputs hold |
| Lens blur pass (`kernels/psf.wgsl`) | the atlas, the source layer, `lensBlur.mix` | 1920 by 1080: 1.8 to 1.9 ms at 450 taps (Master Prime f/1.3), 0.2 to 1.3 ms at 49 taps (f/8), 3.8 to 3.9 ms at 889 taps (a 2x anamorphic 50 mm lens outside the public library) | not kept |
| Relensed plate maps (`engine/lensed-gpu/src/stages/plate.rs`) | surfaces without coatings, sensor size and z, sensor resolution | on the GPU at each scene set | not kept |
| Upsampling (`stages/resample.rs`, `kernels/resample.wgsl`), at `render.flareOutput` or `render.plateEffectsOutput` below 1 | the ghost, pattern, and plate effect layers drawn at a reduced size, `render.outputFilter` | one pass per upsampled layer | not kept |
| Composite (`composite.wgsl`) | the four layers, `render.exposure`, view gains | 0.12 to 0.13 ms | not kept |

Whole frame changes, measured with the same page in Chrome on 2026-11-20 in two runs, each to the first frame that shows the change:

| Change | Time |
|---|---|
| Drag one emitter 20 steps across the frame, from (-13, -9) to (13, 3) degrees, right after the lens loads | full quality 46.8 and 47.5 ms mean, 63.3 and 61.0 ms max; draft 8.7 and 7.9 ms mean, 13.5 and 12.6 ms max |
| Coating change on every coated surface | 263.3 ms, settled with that frame; 60.9 ms, settled 23.2 ms later |
| Exposure change | 62.0 and 61.9 ms (9.0 and 8.2 ms in draft) |
| Lens switch, Master Prime to double Gauss and back, twice | 26.2 ms (settled 145.7 ms later), 75.0, 31.0, 74.2 ms; 27.0 ms (settled 140.3 ms later), 74.8, 30.5, 72.9 ms |
| Cold load, pipelines and first frame | 1068.9 and 1074.4 ms, settled 215.1 and 215.6 ms later |

A pack of an emitter move with every table kept takes 4 to 5 ms in the Worker, and setting it on the engine under 1 ms on the main thread.

Frame time of the scenes of `tools/gatescenes.mjs` on the double Gauss rig (1920 by 1280, `render.ghostScale` 0.25), with the starburst, glare, and contamination drawn into the ghost layer and into the pattern layer at sensor resolution: median of `renderer.render` to `onSubmittedWorkDone` in Chrome, and `lensed bench` on Vulkan, on a GeForce RTX 4080 SUPER. `emitter` is one source of 0.3 degrees radius, `many` 512 sources of 0.3 degrees. "Contamination" enables every component on both elements.

| Scene and sections | Ghost layer, browser | Pattern layer, browser | Ghost layer, `lensed bench` | Pattern layer, `lensed bench` |
|---|---|---|---|---|
| `emitter`, every section | 4.8 ms | 8.5 ms | 3.1 ms | 6.2 ms |
| `emitter`, starburst, glare, contamination | 3.1 ms | 6.5 ms | 1.6 ms | 4.7 ms |
| `emitter`, no section | 3.1 ms | 4.0 ms | 1.2 ms | 1.3 ms |
| `many`, every section | 233 ms | 1672 ms | 232 ms | 1641 ms |
| `many`, starburst, glare, contamination | 195 ms | 1632 ms | 193 ms | 1606 ms |
| `many`, starburst | 101 ms | 104 ms | 97 ms | 98 ms |
| `many`, glare | 105 ms | 175 ms | 102 ms | 170 ms |
| `many`, no section | 102 ms | 102 ms | 98 ms | 98 ms |

`many` in the browser with the starburst and glare on and one contamination component on both elements:

| Component | Ghost layer | Pattern layer |
|---|---|---|
| none | 105 ms | 173 ms |
| dust | 114 ms | 319 ms |
| scratches | 140 ms | 753 ms |
| smudge | 149 ms | 820 ms |
| haze | 111 ms | 257 ms |

- While a ghost's probe has not arrived, the table places the ghost from the nearest probed bucket and the previous throughput. `renderer.stats.provisional` is then true, the viewport shows "probing", and the frame is drawn again when the probe arrives.
- `readback` and `renderLayers` await `settled()` first.

### Rim loss ledger

Records, from the field probes, the light of a path that dies at a surface's semi diameter. No layer is drawn from it.

Functions: `rimLoss`, `ledgerBlock`, `ledgerThroughput`, `table.rimLoss`, and `rimLossAt` in `core/cutoff.js`; `rim_loss`, `ledger_block`, `ledger_throughput`, `FieldTable::rim_loss`, and `rim_loss_at` in lensed-core `cutoff.rs`.

- `traceRay` returns, for a ray that leaves a semi diameter, the encounter index (`rim`) and the throughput of the light arriving there (`rimThroughput`), and for every ray that crosses the stop the throughput arriving at its first crossing (`stopThroughput`).
- The probe blocks keep each sample's `rim` and its stop radius at the first crossing (`cross`), and a probe keeps its coarse block.
- For a parallel bundle at field angle theta, with A_axis the entrance plane area the direct path passes on axis at the same iris (the area of `fit(0, directIndex)`), the ledger of encounter e of a path is

`L_e = cos(theta) / A_axis * sum over the samples s that die at e of a_s * T_s`

- `a_s` is the entrance plane area a sample stands for (twice its cell, for the mirrored half). `T_s` is the Fresnel throughput of the light arriving at the rim (s and p averaged, at `AUTO_FOCUS_LAMBDA_NM`).
- `L_e` is a fraction of the light the lens passes from an axial source of the same radiance at the same iris.
- A sample is counted where it first leaves the path: at the iris when its first stop crossing lies farther than the iris radius from the axis (the circle that holds the iris polygon, as in `fitField`), else at the encounter where it left a semi diameter.
- The ledger is summed per surface (`surfaces`, indexed by surface; the sensor plane, at the surface count, has no rim). The iris loss is reported apart (`iris`).
- A ghost path with total internal reflection at its reflecting surface carries that light at reflectance 1, and its ledger may exceed the surface reflectance.
- The ledger's ray traces and throughputs are made on first use and kept with the probe geometry and the throughput state.

Encounters that count (`ledgerEncounters`):

| Path | Counts |
|---|---|
| Direct path | Every encounter but the first, and the iris losses. |
| Two reflection ghost `i-j` | The encounters after its second reflection. The ghost with the smallest i for its j also counts those between its two reflections. |
| Cavity ghost | The encounters after its last reflection. |

Sample blocks:

| Path | Block |
|---|---|
| Direct path | Its own ledger block, `LEDGER_RADIAL` by `LEDGER_TANGENTIAL` (64 by 32) samples over the probed window, traced when the ledger is asked for. |
| Ghost | Its probe's blocks: the fine block inside its rectangle and the coarse block (16 by 8) outside it. |

Exposed as:

- `renderer.stats.rimLoss`, for the first `RIM_LOSS_EMITTERS` (4, `host/web/gpu/constants.js`) emitters: field angle, `direct` and `ghosts` per surface for the enabled ghosts, `iris`, and `complete` false while a ghost's probe has not arrived.
- The rim loss table in the rig panel's surface detail: the selected surface, for those emitters, read when its button is pressed. A read before the ledgers have arrived returns none and starts their trace in the pack Worker.
- `lensed rimloss --rig <rig.json> [--fields 0,10,20,30] [--fnumber f] [--json]` (lensed-cli, no GPU).

| Check or measurement | Result |
|---|---|
| Direct path ledger against a 400 by 200 grid, double Gauss at 10 and 20 degrees, wide open and at f/4 (`tests/probes.test.js`) | every rim within 0.6 percent of the pupil flux plus 10 percent of its own value |
| Rust ledger against the JavaScript one per surface, every rig's reach cases (`engine/lensed-core/tests/js_parity.rs`) | within 1e-9 |
| First read for one source at 12 degrees, double Gauss, direct path | 9 ms |
| The same with its 55 ghosts | 15 ms |
| Master Prime 50 with its 276 ghosts | 0.4 s |
| A 2x anamorphic 50 mm lens outside the public library, with its 378 ghosts | 0.8 s |
| A later read | under 1 ms |

Source: the critical and illuminated surfaces of stray light analysis, Gary L. Peterson, "Stray light calculation methods with optical ray trace software", SPIE Annual Meeting, Denver 1999.

### Cost labels

Tags a setting that slows the frame with `slow` next to its control, with the measured cost in its tooltip.

- The tag shows in the rig panel, the quick panel's layer rows, the Draft panel, and the sources pane.
- The numbers are in `COSTS` in `host/web/ui/costs.js`, keyed by rig path or draft setting.
- A setting is listed when it multiplies the settled frame by about 2 or more on a reference scene, or when the first frame after turning it on takes more than a second longer than a change that builds nothing.
- Reference scenes: `lenses/dgauss.50mm.json` and a 2x anamorphic 50 mm lens outside the public library with 378 ghosts, with their rigs as saved; one source of radiance 300 and radius 0.2 degrees at (12, 5) degrees, and 512 sources of radiance 4 on a spiral; the primary disks and the ghosts drawn and every other section off; browser engine, 1920 by 1280; the mean of 10 settled frames (one source) or 1 (512 sources).

| Setting | Value | Cost |
|---|---|---|
| `ghosts.minEnergy` | 0 | 6.7x the frame on the 2x anamorphic 50 mm lens, one source; 3.7x on the double Gauss |
| `ghosts.gridSize` | 256 (default 128) | 5.3x on the 2x anamorphic 50 mm lens, one source; 2.5x on the double Gauss |
| `sensor.cols`, `sensor.rows` | twice the default | 2.1x on the double Gauss, 512 sources; 2.0x on the 2x anamorphic 50 mm lens, one source |
| `render.wavelengths` | 17 (default 9) | 1.9x on the double Gauss, 512 sources; 1.5x at 13 |
| `render.ghostScale` | 1/2 (default 1/4) | 1.9x on the 2x anamorphic 50 mm lens, one source; 1.8x on the double Gauss, 512 sources |
| `starburst.fieldDependent` | on | first frame 1.24 s against 0.15 s on the 2x anamorphic 50 mm lens, one source; the settled frame 1.0x |
| `lensBlur.enabled` | on, plate relensed | first frame 6.4 s against 0.14 s on the 2x anamorphic 50 mm lens, one source (the PSF atlas); the settled frame 1.1x |
| `sources.maxEmitters` | more sources kept | the frame grows with the source count: 512 sources take 210x one source on the double Gauss, 150x on the 2x anamorphic 50 mm lens |
| `lens.edgeFinish` (also `surface.edgeFinish` and a wall's `finish`) | a finish on the rims or walls | first frame 30.5 s against 10.4 s on the double Gauss with the walls of `tools/walls.mjs`, 512 sources (the splats are built on the main thread at 40 to 100 ms per source whenever the rig or the emitters change); one source 0.08 to 1.05 s against 0.03 to 0.73 s; the settled frame 1.0x |
| `lens.barrel.grooveDepthUm` (and a wall's) | above 0, orders to 6, with a waviness of 0.03 rad | 9.0x on the Nikon E 135, one source at (9.45, 3.04) degrees, barrel at 0.3 mm, 70.5 against 7.8 ms (each wall gets 2 `grooveOrders` + 1 paths, every one at the facet cells' cost); 2.2x without waviness |
| Draft panel `quality` | `real` | 7.5x on the 2x anamorphic 50 mm lens, one source; 4.4x on the double Gauss |

Measured and not listed (factor on the settled frame, largest of the four scenes):

| Setting | Factor |
|---|---|
| `starburst.enabled`, `glare.enabled`, `sensor.bloom`, `sensor.halation`, `sensor.dust`, and the sensor response sections | 1.0x to 1.1x |
| `ghosts.maxReflections` 4 and 6 (the 2x anamorphic 50 mm lens, 512 sources) | 1.2x and 1.3x |
| `ghosts.culledGridSize` 16 | 1.3x |
| Each contamination component of either element | 1.0x to 1.1x settled; first frame 0.4 to 0.8 s |
| A two plate `sensor.stack` (the 2x anamorphic 50 mm lens, one source, ghosts only) | 1.3x |
| `sensor.activeArea` (the same scene) | 1.0x |
| `iris.faceReflectance` (the double Gauss at f/11, one source) | at most 1.15x |
| `lens.walls` (the 2x anamorphic 50 mm lens, one source) | at most 1.07x |
| `lens.barrel.wavinessRad` (and a wall's) above 0: Nikon E 135, one source at (9.45, 3.04) degrees, barrel at 0.3 mm and 0.08 rad (`lensed bench`) | 1.5x, 11.6 against 7.8 ms with the same barrel smooth |

### Draft quality

Draws the rig at reduced settings for interactive previews. Draft is a view setting of the viewport (`host/web/gpu/draft.js`, stored in `localStorage` under `lensed.draft`), not a rig field.

| Setting | Default | Does |
|---|---|---|
| `quality` | `normal` | Selects `fast` (every frame at the draft settings), `normal` (draft as `mode` says), or `real`. |
| `mode` | `interactive` | Selects `off`, `interactive`, or `always`, read in the `normal` quality. |
| `gridSize` | 16 | Caps `ghosts.gridSize` in draft. |
| `culledGridSize` | 4 | Caps `ghosts.culledGridSize` in draft. |
| `wavelengths` | 3 | Caps `render.wavelengths` of the ghost and direct path trace in draft. |
| `resolution` | 0.5 | Scales `sensor.cols` and `sensor.rows` in draft, in (0, 1]. |
| `patternScale` | 0.25 | Caps `render.patternScale` in draft. |
| `ghostScale` | 0.125 | Caps `render.ghostScale` in draft. |
| `idleMs` | 300 | Sets the time without a change after which `interactive` draws full quality. |
| `realWavelengths` | 13 | Sets the smallest `render.wavelengths` in the `real` quality. |

- `renderer.setDraft(settings)` applies the settings.
- `render.flareOutput` and `render.plateEffectsOutput` apply to the drafted rig: the ghost layer is drawn at `round(round(round(sensor.cols * resolution) * flareOutput) * min(ghostScale, draft ghostScale))` columns, the pattern layer likewise with `patternScale`, and the plate effects at `round(round(sensor.cols * resolution) * plateEffectsOutput)` (`render`, `flareOutput`).
- `resolution` also scales `sensor.bloom.radiusPx` and `sensor.halation.radiusPx` (halation at least 2 pixels). The starburst texture keeps the rig's wavelengths.
- `interactive` draws draft from the second of several rig or emitter changes arriving within `idleMs` of each other, as in a drag or scrub, and full quality `idleMs` after the last one. A single change draws at full quality.
- `real` draws every frame, and every export, with `ghosts.minEnergy` 0, `render.wavelengths` at least `realWavelengths`, and `starburst.fieldDependent` on (`real_rig` in `engine/lensed-pack/src/draft.rs`).
- `renderLayers` lifts the draft for the export and restores it.
- While a sequence is open, draft keeps the sensor resolution (Sequence playback).
- The culled pairs are drawn at the ghost layer resolution in every quality.
- The frame text reads full, draft, or real. `renderer.stats.quality` names the browser engine's quality.
- While the full quality frame after an interactive draft is drawn, the frame text is dimmed and reads `draft` before the work in progress (`docs/MODULES.md`, Frame progress).
- The playback cache ranks `real` above full (`QUALITY_REAL` in `host/web/play/keys.js`). A frame cached at `real` serves every request drawn at its layer sizes, and the fill renders at `real` while the viewport is at `real`.
- Both engines draft the rig with `lensed_pack::draft::drafted`: the browser engine's pack Worker from `setDraft`, and the native viewport's session from the settings the page sends with its scene (`docs/APP.md`, Native viewport).

512 sources on `lenses/dgauss.50mm.json` (a spiral, radiance 4):

| Case | Frame time |
|---|---|
| Ghosts only, full quality | 1629 ms |
| Ghosts only, `fast`, ghost layer at 0.25 | 96 ms |
| The same at 0.125 | 30 ms |
| The same at 0.0625 | 16 ms |
| The same with the culled pairs dropped (`culledGridSize` 0) | 3 ms |
| Every layer on, `fast`, at 0.25 | 100 ms |
| The same at 0.125 | 35 ms |

The ghost energy at 0.125 is within 0.2 percent of that at 0.25.

### Sequence playback

Draws every frame of an open frame sequence through the playback controller (`host/web/play/controller.js`).

- A frame sequence is an image sequence the sidecar reads, a video, several numbered browser images, or a USD stage with an authored time code range opened with no plate loaded.
- The transport bar sits above the viewport footer (`host/web/panes/transport.js`).
- Each frame's layers are kept in a per frame render cache. Post changes recomposite cached frames without a retrace.
- A background fill renders uncached frames in idle time and stops when the cache budget is full.

Transport:

- Controls: play and pause (space), step (left and right arrows, Shift for 10), in and out points (In, Out, Clear; Home and End go to them, or to the first and last frame), loop, and a scrub bar.
- The frame rate is the source's, overridden by the fps field: the EXR header attribute `framesPerSecond`, or `lensed:framesPerSecond`, which a video frame's info carries and the video import writes; a USD stage's `timeCodesPerSecond`; 24 when the source names none.
- The scrub bar shows each frame cached at full quality in green, at draft quality in dark green, cached under settings that have changed in brown, and a blue line under frames whose sources are loaded.
- The bar shows the effective frame rate over the last second and the cache memory in use.
- Playback advances to the next frame when it is cached. With the fill off it draws each frame as it comes.
- A USD stage's frame is the time code passed to `/api/usd/emitters`. `sources.usd.frame` is set to the playhead when playback stops.
- A plate sequence with a USD stage open over it reads the stage at the time code equal to each frame's number (`docs/INPUTS.md`, Rig fields); `sources.usd.frame` is left as it is.
- Stage reads go to the sidecar one at a time, the shown frame's and the source cache's alike. The shown frame is read next when it is waiting. A request for a frame that is already waiting or being read under the same settings joins that read.
- A waiting read that only the shown frame asked for is dropped when another frame is shown. A waiting read made under settings that have since changed is dropped too.
- The status line names the frame whose stage read the shown frame waits for, and the shown frame when its read starts.
- Tracked emitters (`sources.track`) are computed forward from the nearest tracked frame, as when stepping (`docs/TRACKING.md`).
- A hidden browser tab runs no animation frames, and playback stops there.

Source cache (`host/web/play/sourceCache.js`):

- It holds each frame's plate, its linear image (`plateImage` of `host/web/gpu/plate.js`), and its emitters, read through the sources pane's frame provider (`app.frameProvider`) without moving the current frame.
- A frame's emitters are the ones the app emits at that frame: the sources of the Sources choice (the frame's extracted or tracked plate sources, the open stage's lights at the frame, or both) when the input's sources are on, with the manual source when it is on.
- The frames after the playhead are read ahead (`prefetch`).
- Plate images count toward `sourceMB`. Frames outside the fill order are evicted first, least recently used first, then the latest in the fill order.
- Entries carry the sources pane's extraction signature (with the tracking settings when tracking is on). An entry read under another signature is read again. A frame whose emitters come back unchanged keeps its cached layers.
- The frame provider reads emitters one frame at a time; a read queued under a signature that changed before its turn returns no emitters without asking the sidecar.

Render cache (`host/web/play/frameCache.js`):

- It holds seven layers per frame in GPU textures, drawn by `renderer.capture`: the primary layer before the sensor stage, the ghost layer, the plate layer, and the post layers at the pattern layer size, each drawn with its section enabled at gain 1: the starburst, the glare (halos and veil), the lens contamination, and the edge scatter.
- `renderer.present` copies the primary, ghost, and plate layers into the renderer's layers, adds the post layers into the cleared pattern layer at the rig's gains (0 when their section is off), runs the sensor stage (bloom and halation) on the frame's emitters, and composites.
- The sensor response is recomputed from the cached layers after the sensor stage, with the frame number of the cached frame.
- Layers are stored as rgba32float or rgba16float (`precision`). A float16 copy of a float32 ghost layer or post layer is stored times 256 and clamped to the float16 range.
- The copies are drawn by `kernels/playback.wgsl`, texel for texel. A copy between textures of different sizes is an error (`Playback::blit` in `engine/lensed-gpu/src/playback.rs`).
- A capture sets the draft settings it draws at before the entry's textures are made, so they have the layer sizes of that quality (`renderer.layerSizes`). An entry of other sizes is made again.
- A present sets the draft settings of the request it serves, so the renderer's layers have the entry's sizes. A paused frame cached at a lower quality shows before the capture only when its layers have the renderer's current sizes.

Memory per cached frame at 1920 by 1080 with `render.ghostScale` 0.25 (ghost layer 480 by 270, post layers 1920 by 1080):

| Precision | With a plate | Without a plate (USD) |
|---|---|---|
| half (rgba16float) | 100.6 MB | 84.0 MB |
| float (rgba32float) | 201.1 MB | 168.0 MB |

Each stage's cache key (`host/web/play/keys.js`) lists the rig fields and frame data it reads. A change invalidates the stages whose key changed (x):

| Change | Primary | Ghosts | Starburst | Glare | Plate |
|---|---|---|---|---|---|
| `render.exposure`, view gains, `sensor.bloom`, `sensor.halation` | | | | | |
| `starburst.gain` and `enabled`, `glare.gain` and `enabled` (the disks drawn for emitters carry `drawnPrimaryGain`) | x | | | | |
| Coatings, `sensor.reflectance` (the renderer keeps the field probe geometry and retraces the probe throughput) | x | x | | | |
| Lens geometry (surfaces without coatings), sensor z and focus | x | x | x | x | |
| Sensor size or resolution | x | x | x | x | x |
| Iris, `render.wavelengths` | x | x | x | | |
| `ghosts.gridSize`, `ghosts.maxReflections` | x | x | | | |
| `render.ghostScale` | x | x | | | |
| `render.patternScale` | | | x | x | |
| `render.flareOutput` (the contamination and edge scatter layers as well), with `render.outputFilter` | | x | x | x | |
| `render.plateEffectsOutput` while a plate effect is on, with `render.outputFilter` | | | | | x |
| `ghosts.overrides`, `ghosts.minEnergy`, `ghosts.culledGridSize`, `ghosts.cellPixels`, `ghosts.edgeDiffraction`, `render.ghosts`, `lens.barrel.gain` (the layer panel's ghost and barrel rows fold into these) | | x | | | |
| `render.primarySource`; `render.primary` when bloom is off | x | | | | |
| `starburst.size`, `starburst.falloff` | | | x | | |
| `glare.fraction`, `veil` (through `drawnPrimaryGain` as well) | x | | | x | |
| `glare.exponent`, `thetaZero` | | | | x | |
| The frame's emitters | x | x | x | x | |
| `flicker`, while enabled (the frame number is the entry's) | x | x | x | x | |
| The frame's plate | x | x | | | x |

- The traced layers record their quality. A frame drawn at draft quality serves a draft request, and one drawn at full quality serves both.
- Every layer records the size it was drawn at. A layer drawn at another size than the request draws it at is drawn again (`stageValid` in `host/web/play/keys.js`): a draft's `render.patternScale` and `render.ghostScale` can make its pattern and ghost layers smaller than a full frame's.
- A frame drawn while a ghost was placed from a probe that had not arrived is drawn again.
- The cached ghost layer is culled as if the exposure were `cullHeadroom` stops higher (`renderer.setCullHeadroom`). It is drawn again when `render.exposure` rises above the exposure it was culled at. With `minEnergy` 0 no exposure invalidates it.

Background fill:

- In idle time the controller renders the first frame of the fill order that the cache lacks at the fill quality, after its field probes have arrived (`fillPlan` in `host/web/play/schedule.js`).
- The fill order is the playhead, then the frames after it to the out point, then with loop from the in point, else the frames before the playhead, nearest first.
- Walking the fill order, ready frames count their own bytes and the others the bytes of a frame at the fill quality's layer sizes (`renderer.layerSizes`). The fill stops at the first frame past the budget.
- A fill capture never evicts a frame before its own in the fill order. Frames are evicted outside the fill order first, then the latest in it.
- While paused, the fill waits for a viewport draw in progress, for the full quality frame that follows a draft one in the interactive draft mode, and for 500 ms (`FILL_QUIET_MS`) after the last draw. While playing it does not wait.
- A paused draft request is drawn at full quality when the frame's cache entry serves full quality.
- Every renderer call in a sequence goes through one queue.

Playback settings are view settings, saved in `localStorage` under `lensed.playback` (the `prefs` helper of `host/web/ui/dom.js`). In and out points are saved per sequence name under `lensed.playback.ranges`. The transport bar's Playback panel edits them, shows the memory in use, and has a Flush cache action.

| Setting | Default | Does |
|---|---|---|
| `fps` | null | Sets the playback frame rate. null uses the source's. |
| `loop` | true | Wraps from the out point to the in point. |
| `fill` | `full` | Selects the background fill: `off`, `draft` (the Draft panel's grid size and wavelengths at full resolution), or `full`. |
| `cacheMB` | 2048 | Sets the GPU memory for cached frames. |
| `precision` | `auto` | Selects `half`, `float`, or `auto`, which stores float when every frame of the range fits `cacheMB` at float, else half. |
| `sourceMB` | 1024 | Sets the browser memory for decoded plate frames. |
| `prefetch` | 12 | Sets the frames after the playhead whose sources are read ahead. |
| `cullHeadroom` | 2 | Sets the stops above `render.exposure` at which `ghosts.minEnergy` culls cached ghost layers. |

Measured with `lenses/dgauss.50mm.json` at 1920 by 1080 and the `twenty_lights` scene of `tests/fixtures/sequences/make_synthetic.py` at 1920 by 1080 and 48 frames (18 emitters a frame), half precision:

| Case | Result |
|---|---|
| Cached range, source rate 24 fps | 24.0 fps |
| Cached range, rate set to 240 | 72 fps (one frame per two display refreshes at 144 Hz) |
| Uncached, sources already read, fill off | about 5 fps: about 70 ms of GPU time per traced frame, and a second trace when its field probes arrive |
| First fill of the 48 frames | 36 to 42 s, limited by reading each plate as five sidecar previews (`plateImage`) |
| Coating change on the cached range | 11 s to retrace the primary and ghost layers of 48 frames |
| Starburst or glare shape change | 7 to 10 s, that layer only |
| Exposure, gain, bloom, or halation change | no retrace |
| USD fixture `tests/fixtures/usd/street_night.usda` (48 frames, no plate) | filled in under 8 s, plays at 24 fps |

## Stage order and the layer cache

A frame runs the stages of `STAGE_ORDER` (`engine/lensed-gpu/src/registry.rs`) in three groups, each into its own layers, and the composite sums the layers last.

| Group | Stages | Layers written | Light it models |
|---|---|---|---|
| Plate | `plate`, `depthOfField`, `lensBlur` | plate | The scene imaged through the lens: the plate stretched or relensed, the layered plate through the lens, or the field varying blur of the plate. |
| Flare | `primary`, `ghosts`, `starburst`, `glare`, `dust`, `edgeScatter` | primary, ghost, pattern | Each emitter's light along the paths through the lens: the direct path, the reflection ghosts and the wall paths (with the barrel and the hood as apertures), iris diffraction, veiling glare, scatter from contamination on the elements, and scatter from the rims and walls. |
| Finishing | `sensorDust`, `sensorStage`, `response` | the four layers in place, then the response image | What the sensor does to all the light that reaches it: shadows of dust on the filter stack, bloom and halation in the stack and the silicon, then the photosite response (noise, grain, mosaic, highlights). |

- The plate and flare groups are sums of independent light paths through the lens, so each stage adds into its layer and no stage reads another stage's layer.
- The finishing group acts on the sum of every path, after it reaches the sensor, so it runs after every stage of the other two groups and in the order the light meets the sensor: the filter stack, the silicon, the readout.
- The composite applies the view's exposure and gains and the display transform (Highlight rolloff); it changes no layer.

The layer cache (`LayerCache` in `engine/lensed-gpu/src/engine.rs`) keeps the layers of the last drawn frame as the plate and flare groups left them, in four parts, each drawn by its own stages:

| Part | Layer | Stages | Kept while the scene set next agrees in |
|---|---|---|---|
| Plate | plate | `plate`, `depthOfField`, `lensBlur` | the plate, the layered plate, and the lens blur and depth of field sections and switches |
| Primary | primary | `primary` | the trace inputs below, `render.primary`, the direct path's meshes and its entry of the path table, and the wave images |
| Ghosts | ghost | `ghosts` | the trace inputs below, `render.ghosts`, the meshes after the direct path's with their ranges, and the paths |
| Pattern | pattern | `starburst`, `glare`, `dust`, `edgeScatter` | the starburst, glare, contamination, and edge scatter sections and switches |

- Every part also needs the scene to agree in the layer sizes and format and the render section other than the exposure, the flare tint, and the primary and ghost switches, and in the switches of the bloom and the halation (`same_frame`).
- The trace inputs are the lens tables, grid, emitters, and uniforms, the paraxial values, the iris and the contamination screen of the iris mask, the wavelengths, the plate the footprint kernels bind, and the number of meshes the trace's buffers are sized for.
- `kept_groups` compares two packed scenes part by part; `same_upstream` is true when every part is kept.
- A drawn frame clears and draws again the layers of the parts the scene changed, keeps the others, and then runs the finishing group. A frame whose every part is kept runs the finishing group alone.
- The isolated ghost and the radiance cap of the view are part of the key of every part.
- While the sensor dust, the bloom, or the halation is on, the finishing group changes the layers in place, so the cache keeps a copy of them (`cachedPrimary`, `cachedGhosts`, `cachedPlate`, `cachedPatterns`) and copies the kept parts back before a frame draws; without the copies (Cuts, `cache` off) such a frame runs every stage.
- The layers in place hold the cached layers with the sensor dust and the sensor stage applied after a frame. While the scene set next agrees in the sensor dust and sensor stage sections, the sensor dust display and switch, the flare tint, and `render.primary`, a frame runs the response alone on them.
- An export without per ghost textures keeps its layers as a drawn frame does, with the snapshot textures it drew (`Exports::snapshots`) in the key: an export clears and draws again the parts the scene changed with their snapshot textures, and reads the snapshot textures of the kept parts as the export before it drew them. In relensed mode an export draws the plate effects into the primary layer, so it keeps the plate and primary parts only together. A drawn frame and an export do not take each other's layers.
- Releasing or making again an export texture (the cuts without the cache, `Engine::trim`, a new layer size) drops the layers an export kept.
- A playback cache capture, a present, and an export with per ghost textures draw other content into the layers, so the frame after one runs every stage.
- `Engine::stage_runs` counts the times each stage was encoded.

| Edit | Stages run |
|---|---|
| `render.exposure` in the view, layer gains, display size, `sensor.grain`, `sensor.noise`, and the other response sections, the frame number | `response` |
| `sensor.bloom`, `sensor.halation`, `sensor.dust` values, `render.flareTint` | finishing |
| `starburst.size`, `falloff`, the glare and contamination sections, an edge finish's scatter settings | pattern, finishing |
| `lensBlur`, `depthOfField` | plate, finishing |
| `render.ghosts`, a ghost's gain or switch, `ghosts.edgeDiffraction` | ghosts, finishing, and the primary when the direct path's entry changes |
| `render.exposure` in the rig, through `ghosts.minEnergy` | ghosts, pattern, finishing |
| `starburst.gain`, `glare.gain` and `veil` (through `drawnPrimaryGain`) | primary, pattern, finishing, and the ghosts when their meshes change |
| An emitter | primary, ghosts, pattern, finishing |
| A switch of the bloom or the halation, the sensor size or resolution, the lens, a focus distance that moves the sensor plane | every stage |

Measured on 2026-12-03 in the desktop app's viewport path (`app/src-tauri/tests/edit_timing.rs`) on a GeForce RTX 4080 SUPER on Vulkan, at 1920 by 1080 with every stage on (attic plate with its depth layer, depth of field at `low`, lens blur, barrel, hood, inked edge finish, starburst, glare, contamination, bloom, halation, sensor dust, response with noise and grain), 64 emitters, `LENSED_GPU_BUDGET` 4G: the median of 6 edits, each to a new value, from the scene change to the display frame read back.

| Edit | Double Gauss 50 | 35 mm lookalike outside the public library |
|---|---|---|
| Grain preset (`sensor.grain.radiusUm`) | 17 ms | 38 ms |
| Grain gain | 14 ms | 36 ms |
| Exposure in the view | 2 ms | 2 ms |
| Bloom gain | 80 ms | 118 ms |
| Halation gain | 86 ms | 206 ms |
| Flare tint | 80 ms | 118 ms |
| Lens blur mix | 80 ms | 120 ms |
| Ghost edge diffraction | 273 ms | 910 ms |
| Starburst size | 516 ms | 493 ms |
| Exposure in the rig | 521 ms | 1053 ms |
| Starburst gain | 766 ms | 267 ms |
| Glare gain | 771 ms | 268 ms |
| Focus distance (the lens state, every stage, and the depth of field rendered again) | 3378 ms | 5981 ms |

- The depth of field stage renders its frame when the scene is set, and keeps the frame's values in system memory while its section, plate, and output size hold, so an edit of another stage does not render it again.
- The upload of a scene keeps each stage's tables while its section holds (`Engine::set_scene_async`), and the packer keeps its parts (`docs/APP.md`, Incremental packing).

## GPU memory

The engine keeps its GPU memory under a budget (`engine/lensed-gpu/src/budget.rs`), predicts each scene's bytes stage by stage before it uploads anything, and cuts the work to fit.
Cuts change how the work is divided, never the picture.

### Budget

The budget is a share of the memory the adapter reports.

| Backend | Memory read |
|---|---|
| DirectX 12 | The DXGI budget of the local segment (`QueryVideoMemoryInfo`), which the operating system lowers by what other processes use. |
| Vulkan | The largest device local heap (`vkGetPhysicalDeviceMemoryProperties`). |
| Metal, OpenGL, the browser | None: 4 GiB when the device takes buffers of 4 GiB, else 2 GiB (`tier_of_limits`). |

| Host | Share (`HostKind`) |
|---|---|
| Desktop app | 0.7 |
| `lensed-cli` | 0.8 |
| Plugins through the C ABI (Nuke, OpenFX, After Effects) | 0.7, or the plugin's GPU memory share (`lensed_engine_set_memory_share`), split between the engines of a pool |
| Integrated or shared memory adapter | 0.25 of the reported memory, at most 2 GiB |

- `LENSED_GPU_BUDGET` sets the budget: bytes with a K, M, or G suffix (`6G`), or a share of the adapter's memory (`0.5`). `EngineOptions::budget` and `Session::set_budget` set it from a host.
- `LENSED_GPU_BUDGET_STRICT=1` makes every texture and buffer creation compare the device allocator's bytes (`Gpu::allocated_bytes`) with the budget and panic past it.
- The instance asks wgpu to fail a creation that would take the process past 95 percent of the operating system's budget for it (`MemoryBudgetThresholds`, DirectX 12 and Vulkan).

### Memory model

`budget::predict(footprint, cuts)` lists every texture and buffer a scene makes, from the sizes the stages allocate; the depth of field buffers (`dof_buffers`) and the trace's chunk buffers (`trace_buffers`) are allocated from the same functions.

| Lifetime | Held | Items |
|---|---|---|
| Scene | while the scene is set | the layers, the trace's chunk buffers and scratch targets (and its second set of chunk buffers when a grid size puts a chunk at an offset a binding cannot take), the plate texture, the relensing maps, the stage tables, the depth of field frame texture, the drop light texture, the sensor dust gain map, the response's seven images and its demosaic textures |
| Cache | between frames, while the cuts keep the cache | the layer cache's copies, the readback texture |
| Render | while the depth of field stage renders, and between renders while the cuts keep the cache | the depth of field buffers, the frame read back |
| Stage | lent by the scratch pool for one stage | the lens blur scratch, the glare layer, the bloom source and tail |
| Frame | for one frame | the bloom and halation layers |
| Export | for one export | the export textures, the per ghost textures of one pass, the pack and staging buffers |

- The device asks wgpu for memory blocks of 8 to 64 MB (`MemoryHints::MemoryUsage`); an allocation below the block size shares blocks with others, and the model adds the block space it leaves free (`block_space`). The allocator keeps the last block of each memory type when it empties.
- The scratch pool makes one texture of each size its stages lend (`gpu::SCRATCH_USAGE` is the usage of every pooled texture), so its bytes are the sum of the distinct sizes.
- The peak is the scene's items, the export's, and one frame's working set (its frame items and the pool's textures), plus the depth of field render's: both while the cache is kept, else the larger of the two.
- `Engine::memory` returns the budget, the cuts, the model's peak and held bytes and its bytes per stage, the allocator's bytes, the textures and buffers the engine made, and the scratch pool's bytes.

### Cuts

`budget::plan` takes the first rung of `Cuts::ladder` whose peak fits the budget.

| Rung | Cut |
|---|---|
| 1 | Nothing. |
| 2 | The cache: no layer cache copies, no readback texture or export textures between calls, and the depth of field buffers released after each render. |
| 3 | The scratch pool keeps no free texture between frames. |
| 4 to 7 | The trace's chunk buffers and the export's per ghost pass halve each rung (512 MB and 1 GB at rung 1). |
| 8 to 12 | The depth of field kernel batch halves each rung (32 kernels at rung 1). |

- A scene that does not fit at the last rung is refused before anything is uploaded, with the message `GPU memory: this frame needs <peak> at least, over the budget of <budget>; the <stage> stage needs <bytes>: lower <settings>`, naming the stage with the most bytes; a frame with a depth of field section adds `or set depthOfField.quality to preview`.
- `read_layers` checks the export's textures the same way: it takes the first rung that fits (no cache, then smaller per ghost passes) and refuses the export when none does.
- Under a budget taken from a tier of the device limits (the browser, Metal, OpenGL), a scene or export that fits no rung is drawn at the last rung instead of refused (`Budget::known`).

Modeled peak with every stage on (a 35 mm lookalike lens outside the public library, barrel, hood, edge finish, lens blur, depth of field at `low` with one depth layer of the output size, 64 emitters, rgba32float layers), from `engine/lensed-gpu/tests/memory_model.rs`:

| Adapter | 1280 by 720 | 1920 by 1080 | 3840 by 2160 |
|---|---|---|---|
| 2 GB integrated | 2.0 GB without the cache | 1.8 GB without the cache, 256 MB trace chunks | refused, 3.2 GB at least |
| 4 GB | 2.2 GB | 2.7 GB | refused, 3.2 GB at least |
| 6 GB | 2.2 GB | 2.7 GB | 4.1 GB without the cache, 256 MB trace chunks |
| 8 GB and above | 2.2 GB | 2.7 GB | 5.9 GB |

### Resident set

- A stage that is switched off releases its textures and buffers when the scene is set: the depth of field buffers, frame, and converted plate; the bloom and halation layers and tiles; the sensor dust gain map; the response targets; the drop light textures.
- The plate held is released before a new plate is uploaded, and the depth of field buffers of one set of sizes before those of another; a buffer whose label and size the new set shares is kept.
- The readback texture is made by the first readback.
- The scratch pool (`engine/lensed-gpu/src/pool.rs`) lends textures by size, format, and usage to stages that write them in full before reading them; a stage gives its texture back once its use is encoded, so the next stage of the frame may take it, and the pool keeps its free textures between frames up to the cuts' cap, the ones given back last first.
- `Engine::trim(Trim::Scratch)` releases the pool's free textures, the readback texture, the export textures and readback buffers, the trace's tables, chunk buffers, and scratch targets, and the depth of field buffers and frame texture, whose values stay in system memory; the layers and the layer cache stay, so a view change draws at once, and the next frame that traces makes the trace's buffers again.
- `Engine::trim(Trim::Scene)` releases the layer cache and the scene's layers and tables as well; the next draw sets the scene again from the packed scene the engine keeps in system memory.

### Pacing

- `Gpu::part` submits the work encoded so far and, natively, waits for the oldest part while more than `PARTS_IN_FLIGHT` (2, or 1 under a 3 GiB budget) are unfinished.
- A frame is submitted in parts: each stage, each batch of the trace's compute passes, each chunk of a trace path's draw, and each `INSTANCES_PER_PART` (64) instances of the contamination halos and scatter, the glare halos, the edge scatter splats, and the halation splats. The depth of field stage holds at most 2 kernel batches or one exact chunk on the GPU.
- After each stage and each trace part the engine asks the progress handle whether the frame is canceled (`docs/ENGINE.md`, Cancel).
- The queue runs the parts in the order they were submitted, so the cut changes no pixel.
- A profiled frame (`lensed_core::profile`) keeps its stages in one encoder, so the timer's queries stay in order.

## Highlight rolloff

The viewport's view transform `rolloff` (`kernels/composite.wgsl` and `kernels/response.wgsl`, the browser canvas and the native viewport) acts on the linear Rec. 709 sum before the sRGB transfer function. Renders and exports keep the linear values.

| Step | Rule |
|---|---|
| Out of gamut | A color with a negative channel moves toward its luminance (BT.709 weights) until no channel is negative; luminance at or below 0 gives black. |
| Below the shoulder | A largest channel m at most s = 0.8 is unchanged. |
| Compression | m becomes s + (1 - s)(1 - exp(-(m - s) / (1 - s))), with the channel ratios kept. |
| Path to white | The color mixes toward white of that level by 1 - s / m. |

The rendered layers hold no negative values (`render`, Negative values), and the out of gamut step acts on a plate that carries them.

## STMaps

`core/stmap.js` (CPU) and `kernels/stmap.wgsl` (GPU, driven by `host/web/gpu/stmap.js`) map between the lensed sensor image and an ideal pinhole image. `tests/stmap.test.js` checks that they agree within 1e-4 on a 64 by 64 grid.

- The ideal image is a pinhole at distance `efl` in front of the same sensor, with `efl` the paraxial focal length at 550 nm. A direction d toward the scene lands at `(efl d.x / d.z, efl d.y / d.z)`.
- The lensed image of a direction is where its chief ray (the direct path ray through the center of the stop) crosses the sensor plane. The chief ray is found by Newton iteration on the stop hit. Semi diameters do not clip it.
- A ray that misses a surface or is totally internally reflected marks its pixel invalid, and the pixel holds u = v = -1.
- The distort map holds, for each lensed pixel, the ideal pixel its chief ray came from (traced backward from the sensor). Applied to an ideal render it adds the lens.
- The undistort map holds, for each ideal pixel, the lensed pixel showing the same direction (traced forward from the scene). Applied to a plate it removes the lens.
- Values follow the Nuke STMap convention: R = u, G = v, B = 0, with u = 0 at the left edge and 1 at the right, and v = 0 at the bottom edge and 1 at the top. For a sensor point (x, y) in mm, `u = 0.5 - x / sensor.width` and `v = 0.5 - y / sensor.height`, which is `col / cols` and `1 - row / rows` from the sensor to pixel mapping. Rows are stored top first.
- Mono maps use 550 nm. Chromatic maps hold three maps as layers `red` (650 nm), `green` (550 nm), and `blue` (450 nm), all against the same 550 nm pinhole.

## Exports

The designer's Render button in the top bar opens the export dialog (`host/web/export/menu.js`, `host/web/export/renderPanel.js`).

- The dialog has an output folder and file name pattern, a frame range (the current frame or a loaded sequence's range), file type, layer and STMap checkboxes, a ghost resolution override, and a progress bar with a Cancel button wired to an `AbortSignal`.
- Quick preset buttons (Beauty, Ghost layers, STMaps, Sequence) set the dialog's options.
- Dialog settings persist per browser in `localStorage`, guarded by try and catch, and never in the rig.
- The dialog calls `runRender` of `host/web/export/jobs.js`. `runRenderFallback` in `renderPanel.js` drives `exportStmaps`, `exportGhostLayers`, `exportBeauty`, and `exportSequence` under the same options shape when `jobs.js` exports no `runRender`.
- Exports write EXRs through `/api/exr/write`, into a folder resolved against the repository root (default `out/`).
- Every file carries `lensed:rigName` and `lensed:rig` (the rig document as JSON, with `meta.writtenBy`) as string attributes.
- Values are linear Rec. 709 before exposure.

| Export | File | Holds |
|---|---|---|
| STMap (mono) | `<rig>_stmap_distort.exr`, `<rig>_stmap_undistort.exr` | Channels R, G, B, 32 bit float. |
| STMap (chromatic) | `<rig>_stmap_chromatic_distort.exr`, `<rig>_stmap_chromatic_undistort.exr` | Layers `red`, `green`, `blue`, 32 bit float. |
| Ghost layers | `<rig>_ghosts.exr` | The layers below, each R, G, B at sensor resolution, 32 bit float. |
| Beauty | `<rig>_beauty.exr` | The primary image, ghosts, starburst, glare, bloom, and halation summed, channels R, G, B, 32 bit float. |
| Render (`runRender`) | one EXR per frame, named by an output pattern in which `{rig}` is the rig name and `%04d` the frame number | The beauty frame as R, G, B and the requested layers, as 16 bit half (`exr-half`) or 32 bit float (`exr-float`). |

Layers of the ghost layers export:

| Layer | Written when | Holds |
|---|---|---|
| `primary` | always | The primary layer of `render.primarySource`. |
| `ghosts` | always | The reflection ghosts. |
| `barrel` | the lens has walls | The wall paths. |
| `starburst` | enabled | The starburst. |
| `glare` | enabled | The halos plus the veil. |
| `contamination` | a component is on | The lens contamination patterns. |
| `edgeScatter` | a rim or wall has a finish | The edge scatter. |
| `bloom` | enabled | The bloom layer. |
| `halation` | enabled | The halation layer. |
| `dust` | `sensor.dust` is enabled | The sensor dust gain map in R, G, B. |
| `plate` | a plate is loaded | The loaded plate stretched over the sensor, unlensed. |
| `response`, `noise`, `grain` | a sensor response section is on | The difference layers of `core/response.js`. |
| `ghost_<i>_<j>`, `ghost_s_<i>` | per enabled ghost | One ghost. The id's hyphen is written as an underscore: ghost `3-7` is layer `ghost_3_7`. |

- The layers other than `plate` sum to the beauty frame. With the sensor response on, the sum includes `plate`.
- `ghosts` and `barrel` together are the sum of the `ghost_` layers.
- Layers that are black for the current emitters are left out, and black ghosts are listed in `lensed:emptyGhosts`.
- With sensor dust on, the layers other than `plate` and `dust` sum to the beauty frame divided by the gain map. The exported layers carry no dust shadows.

`runRender`:

- Every requested ghost the rig enables gets a layer on every frame, black when it draws nothing.
- Optionally an 8 bit sRGB PNG of the beauty frame at `render.exposure` is written beside each EXR, and STMaps are written once per run.
- A frame range steps the loaded sequence through `app.setFrame`, awaiting it when it returns a promise and otherwise waiting for the emitters to settle.
- With every layer off and STMaps requested, only the STMaps are written.
- The rig drawn is the session's rig with the Mix gains folded in (`mixRig` and `mixDoc` in `host/web/export/jobs.js`, `renderRig` and `renderDoc` in `host/web/panes/layers.js`): each row's `gainPath` and, for the ghosts row, `ghosts.overrides`. The Mix solo and the plate row are not read, and the primary row's gain has no rig field and is not carried.

Drawing:

- The ghost layers export and `runRender` draw each frame once with `render.primary` and `render.ghosts` switched on. The beauty export uses the rig as is.
- `renderLayers(request)` of the engine (`Engine::read_layers` in `engine/lensed-gpu/src/engine.rs`) draws the primary layer, the ghost layer, and the starburst, glare, bloom, and halation layers, with each requested ghost drawn into its own texture at the ghost layer size and then added to the ghost layer.
- The primary layer is copied before bloom and halation are added to it, and the ghost layer once every ghost is drawn. The starburst and glare draw into their own textures at the sensor size, which are then added to the pattern layer.
- The beauty frame is the composite's linear sum (`fsLinear` in `kernels/composite.wgsl`).
- `kernels/export.wgsl` packs every requested layer as RGB float16 or float32 into storage buffers that are copied to staging buffers and mapped together. Float16 values are clamped to plus or minus 65504.
- Per ghost textures beyond 1 GiB are drawn in further passes that draw only those ghosts.

Transfer:

- Layers travel at their own size: the `ghosts` and `ghost_` layers at `render.ghostScale` times the sensor size, every other layer at the sensor size.
- At `render.flareOutput` below 1 the `ghosts`, `barrel`, `ghost_`, `starburst`, `glare`, `contamination`, and `edgeScatter` layers are drawn at the reduced size and upsampled to their own size before they are read back, and sum to the beauty frame as at 1. The `primary`, `plate`, `bloom`, `halation`, `dust`, and response layers are at the sensor size at any setting.
- STMaps are traced for every pixel of the sensor resolution at any setting.
- The request body is framed (Content-Type `application/x-lensed-layers`): the bytes `VGLY`, the length of a UTF-8 JSON header as a little endian uint32, the header zero padded to a multiple of 4 bytes, then the pixel data of each layer in header order.
- The header is `{width, height, dtype, layers: [{name, width, height, bytes}], metadata, png}`, with `dtype` `half` or `float`, `bytes` 0 for a black layer that carries no data, and `png` null or `{path, exposure}`.
- The sidecar (`exr.parse_layers_body`, `exr.write_layers`) upsamples smaller layers to the sensor size bilinearly with texel centers at `(i + 0.5) / size` and clamp to edge, as the composite does (OpenImageIO `resample`), and writes one single part EXR with `zips` compression (lossless zip, one scanline per block).
- A raw `Float32Array` body with `X-Width`, `X-Height`, and `X-Channels` headers is also accepted.
