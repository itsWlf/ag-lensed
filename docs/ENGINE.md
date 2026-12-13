# Engine API

Draws one frame of a lens rig over a list of emitters, optionally over a plate, and reads back its layers.

`engine/lensed-gpu` implements it on wgpu: natively for the desktop app, the command line, and the compositor plugins, and compiled to WebAssembly for the page (`host/web/gpu/wasmEngine.js`). Conventions (units, frames, signs, pixel values) are those of `docs/ARCHITECTURE.md`.

## Entry point

`createEngine(device)` returns:

| Member | Does |
|---|---|
| `setScene(scene)` | Sets the scene. Fields left out keep their value. |
| `render(view)` | Draws the scene and, when the engine has an output surface, composites it there. |
| `readback(opts)` | Resolves to the composited linear frame. |
| `renderLayers(request)` | Draws the scene once and resolves to the requested layers. |
| `dispose()` | Releases GPU resources and stops background workers. |

The browser implementation takes a second argument `{context}`, an unconfigured canvas context to composite to. Without it `render` only draws the layers.

## Scene

`scene` is plain data with no reference to host state.

| Field | Value |
|---|---|
| `rig` | A rig document (`docs/ARCHITECTURE.md`, Rig schema). The engine normalizes it. |
| `emitters` | A list of `{dir, distanceMm, radiance, angularRadius}`. |
| `plate` | `{width, height, data}` with `data` a `Float32Array` of linear Rec. 709 RGB, rows top first, or `null` for no plate. |
| `frame` | The frame number that seeds the sensor noise and grain and sets each source's flicker gain (`docs/schema/flicker.md`). |

| Emitter field | Value | Unit |
|---|---|---|
| `dir` | A direction toward the scene in the camera frame; scene points have negative z. | |
| `distanceMm` | The distance; Infinity or absent for a parallel bundle. | mm |
| `radiance` | Linear Rec. 709 `[r, g, b]`. | pixel value units |
| `angularRadius` | The angular radius; 0 takes the solid angle of one sensor pixel. | radians |

Emitters extracted from a plate may also carry `pixelCount`, `bbox`, `edge`, and `carried` (`core/sources.js`, `core/track.js`).

## View

`view` holds the settings that change the composite and not the scene.

| Field | Value | Default |
|---|---|---|
| `exposure` | Stops applied to the primary, ghost, and pattern layers in the composite. | `render.exposure` |
| `layerGains` | `{primary, ghost, plate: {on, gain}}`, linear multipliers on top of the exposure. Fields left out keep their value. | |
| `isolate` | A ghost id: draws only that ghost, with no plate, primary layer, or later stage. | none |

- Ghost culling (`ghosts.minEnergy`) uses `render.exposure`, whatever `exposure` is.
- `layerGains.ghost` multiplies the ghost and pattern layers.
- The plate gain does not carry the exposure.

## Readback

`readback({exposure})` resolves to `{width, height, data}` with `data` a `Float32Array` of linear RGB at the sensor resolution.
`readback({exposure, presented: true})` reads the layers as the last `render` or `present` left them, without drawing them again.

- The frame is the plate, primary, ghost, and pattern layers summed at the view gains, with `exposure` (stops, default 0) on the primary, ghost, and pattern layers.
- When a sensor response section is on, the frame is the response image.
- The call waits for every asynchronous input the frame needs (field probes, the lens blur atlas, the relensing maps).

## Layers

`renderLayers(request)` draws the frame once at full quality and reads back the layers asked for.

| Request field | Value |
|---|---|
| a request key of the table below | boolean |
| `beauty` | boolean |
| `perGhost` | `"all"`, a list of ghost ids, or null |
| `half` | float16 in place of float32 |
| `frame` | the frame number |

It resolves to `{width, height, ghostWidth, ghostHeight, half, layers, passes, ms}` with `layers` a list of `{key, id, width, height, data, empty}` in layered EXR order, `data` the RGB values row by row, top first.

`beauty` is the primary, ghost, and pattern layers summed at unit gain, without the plate, or the sensor response image when a response section is on. The other layers, in layered EXR order:

| Layer | Resolution | Role | Request key | Stage | Present when |
|---|---|---|---|---|---|
| `primary` | sensor | sum | `primary` | primary | always |
| `ghosts` | ghost | sum | `ghosts` | ghosts | always |
| `barrel` | ghost | sum | `barrel` | ghosts | the lens has walls (`lens.barrel` or `lens.walls`) |
| `starburst` | pattern | sum | `starburst` | starburst | `starburst.enabled` |
| `glare` | pattern | sum | `glare` | glare | `glare.enabled` |
| `contamination` | pattern | sum | `contamination` | dust | a contamination component is on |
| `edgeScatter` | pattern | sum | `edgeScatter` | edgeScatter | a rim or wall has a finish and `edgeScatter.enabled` |
| `bloom` | sensor | sum | `bloom` | sensor stage | `sensor.bloom.enabled` |
| `halation` | sensor | sum | `halation` | sensor stage | `sensor.halation.enabled` |
| `dust` | sensor | gain | `dust` | sensor dust | `sensor.dust.enabled` |
| `plate` | sensor | reference | `plate` | plate | a plate is set |
| `response`, `noise`, `grain` | sensor | difference | `response` | sensor response | a response section is on |
| `ghost` (one per ghost, with `id`) | ghost | ghost | `perGhost` | ghosts | the ghost is enabled; `data` is null when it draws nothing |

| Resolution | Size |
|---|---|
| sensor | `sensor.cols` by `sensor.rows` |
| ghost | `render.ghostScale` times the sensor on each axis |
| pattern | `render.patternScale` times the sensor on each axis |

- A host upsamples the ghost resolution bilinearly.
- The layers are read back at these sizes at any `render.flareOutput` and `render.plateEffectsOutput`: a layer drawn at a reduced size is upsampled to its size first (`render`, `flareOutput`).
- Pixel values are irradiance in pixel value units, independent of the layer resolution.
- The `ghosts`, `barrel`, `ghost`, `starburst`, `glare`, `contamination`, and `edgeScatter` layers are drawn with the ghost pre-scale on the float16 path (`preScale` "ghost" in the registry), which the readback divides out.
- The sum layers add to the beauty frame, and the dust layer multiplies that sum.
- With a response section on, the sum times the dust gain plus the plate, plus the three difference layers, gives the response image (in relensed mode without the plate).
- The table follows `host/web/gpu/artifacts/registry.js`, which the page reads, and `engine/lensed-gpu/src/registry.rs`.

## Stages

A frame is drawn in the order of `STAGE_ORDER` (`registry.js`, `registry.rs`):

| Stage | Draws |
|---|---|
| `plate` | The plate into the plate layer, stretched over the sensor or, in relensed mode, warped through the distort maps; for an export in relensed mode also into the primary layer. |
| `depthOfField` | The scene's layered plate through the lens into the plate layer, in place of the plate draw and the lens blur (`rig.depthOfField`, native engine only). |
| `lensBlur` | The field varying PSF applied to the layer the plate stage drew (`rig.lensBlur`). |
| `primary` | The direct path of every emitter into the primary layer. |
| `ghosts` | Every enabled reflection ghost into the ghost layer while `render.ghosts` is on, and every enabled wall path at `lens.barrel.gain` when the lens has walls. |
| `starburst` | Iris diffraction per emitter into the pattern layer. |
| `glare` | Veiling glare halos and veil into the pattern layer. |
| `dust` | Lens contamination patterns and the defocused disks of drops and diffuse dust into the pattern layer and the contamination layer, at `contamination.gain`; it also screens the iris mask. |
| `edgeScatter` | The diffuse scatter of the rims and walls (`lens.edgeFinish`) into the pattern layer and the edgeScatter layer, at `edgeScatter.gain`. |
| `sensorDust` | The sensor dust gain map multiplied into the primary, ghost, pattern, and plate layers before the sensor stage, or written over the primary layer after it (display `map`). |
| `sensorStage` | Bloom and halation into the primary layer. |
| `response` | The sensor response, which replaces the composite with its image. |

- An export draws the wall paths into the barrel export texture, which the ghost layer takes after its snapshot: the `ghosts` layer holds the reflection ghosts and the `barrel` layer the wall paths.
- The contamination and edgeScatter layers are each an export texture and a playback cache layer.
- The iris opening every stage uses is `irisScale` of `core/iris.js`.

Each stage is a module of `engine/lensed-gpu/src/stages/` (the primary and ghost stages are in `src/trace.rs`), and `engine/lensed-pack/src/stages/` packs its tables.

## Progress

Reports the progress of the frame a native host draws, for another thread to read while the frame is drawn (`engine/lensed-core/src/progress.rs`).

- A `Progress` handle holds one `Report`. Clones share it. A write takes an uncontended lock and copies a few words; nothing waits on the GPU or reads it back.
- `Engine::set_progress(handle)` sets the handle the engine reports to. A `Session` of `engine/lensed-session` holds its own handle (`Session::progress`) and sets it on the engine before each upload and draw.
- The host calls `begin(seq)` before a frame and `end()` after it.

| Report field | Value |
|---|---|
| `frame` | The frames begun on the handle. |
| `seq` | The host's number of the frame, or none. |
| `phase` | `""` between frames, then `loading`, `packing`, `uploading`, `rendering`, `finishing`. |
| `stage` | The stage being encoded (`Stage::id`); in the loading phase, what is read (`depth`). |
| `step` | The step of the depth of field stage, or `""`. |
| `done`, `planned` | Parts of the stage or step done and planned; `planned` 0 when it counts none. |
| `finished` | True when `done` counts parts the GPU has finished, false when it counts parts submitted. |

| Phase or stage | Written by | Parts |
|---|---|---|
| `loading` | the desktop app's viewport, when it reads new depth layer files | none |
| `packing` | `Session::pack` | none |
| `uploading` | `Session::set_scene` and the uploads of a draw | none |
| `rendering`, `depthOfField` (inside the upload) | `stages/depth_of_field.rs` | step `compile` counts the stage's pipelines compiled, at its first render on an engine; steps `setup`, `resolve` count none; `bands` counts kernel batches finished (the stage holds at most 2 batches on the GPU and waits for the oldest beyond that); `exact` counts pixel chunks finished (the stage waits for the GPU after each) |
| `rendering`, `primary` and `ghosts` | `Engine::encode_layers` with `Trace::encode` | each submission: one per batch of compute passes, one per chunk drawn (`Plan::parts`) |
| `rendering`, every other stage | `Engine::encode_layers` | none; each stage is submitted as a part of its own (`docs/RENDERING.md`, Pacing) |
| `finishing` | `Engine::encode_layers` after the last stage | none: the last submission, the GPU finishing the work submitted, and the read back |

- The trace stages hold at most `PARTS_IN_FLIGHT` parts on the GPU (`Gpu::part`), so their count runs at most that many parts ahead of the GPU.
- The C ABI does not expose the handle.

### Cancel

A frame stops at its next unit of GPU work once a change of what the host draws has waited `CANCEL_GRACE_MS` (200 ms), or once the host's own cancel check says so.

- `supersede()` records a change of what the host draws and returns its ticket. `begin_showing(seq, ticket)` begins a frame that shows the changes up to the ticket; `begin(seq)` begins one that shows every change made so far.
- `canceled()` is true when a change the frame does not show has waited the grace, or when the check of `with_cancel_check` returns true on the calling thread.
- The depth of field stage asks `canceled()` after each wait for the GPU: the setup, each kernel batch of the band passes, and each chunk of 64 exact pixels. A canceled frame returns an error with the message `frame canceled` (`CANCELED`), and a session uploads its scene again on its next draw.
- `Engine::encode_layers` asks `canceled()` after each stage, and `Trace::encode` after each of its parts; a draw canceled there returns the same error, and the next draw encodes the frame again.
- `Session::render` runs with its `cancelled` callback as the cancel check, so the C ABI's `cancel` callback is also asked between those units. A session's draws return the `CANCELED` error at once when the frame is canceled before its scene is packed.
- Work already submitted when a frame stops still runs on the GPU: at most 2 kernel batches or one exact chunk of the depth of field stage, or `PARTS_IN_FLIGHT` parts of the other stages.

## Memory

Keeps the engine's GPU memory under a budget (`docs/RENDERING.md`, GPU memory).

| Member | Does |
|---|---|
| `EngineOptions::budget`, `set_budget(setting)` | Set the budget's setting (`BudgetSetting`: bytes, a share, and the host kind); `LENSED_GPU_BUDGET` overrides it. |
| `budget()` | Returns the budget and where it came from. |
| `footprint(scene)` | Returns what the memory model needs of a packed scene. |
| `memory()` | Returns a `MemoryReport`: the budget, the cuts, the model's peak, held, and per stage bytes, the allocator's bytes, the textures and buffers made, the scratch pool's bytes, and the depth of field stage's bytes. |
| `trim(Trim::Scratch)`, `trim(Trim::Scene)` | Release what an idle frame does not need, or the scene's layers and tables as well; the next draw makes again what it uses. |
| `stage_runs()` | Returns the times each stage was encoded, in `STAGE_ORDER`. |
| `layers_cached()` | Returns whether the next drawn frame takes its layers before the finishing stages from the layer cache. |

- `set_scene` returns an error that starts `GPU memory:` when the scene does not fit the budget at any cut, before it uploads anything; `read_layers` does the same for an export.
- `Session::set_budget`, `Session::trim`, `Session::memory`, and `Session::stage_runs` of `engine/lensed-session` reach the engine of a session; a pool's engines take the plugin share split between them.
- The C ABI keeps its functions; its engines take the plugin share.

## Browser host extensions

| Member | Does |
|---|---|
| `ready` | Resolves when the kernels are compiled. |
| `settled()` | Resolves when the asynchronous inputs of the frame have arrived. |
| `setView(view)` | Sets the view gains and the display transform (`clip`, `rolloff`, or `host`). |
| `setDraft(settings)` | Sets the draft quality (`docs/RENDERING.md`, Draft quality). |
| `layerSizes(settings)` | Returns the sensor, ghost, and pattern layer sizes the rig as set is drawn at with those draft settings (null for full quality). |
| `capture(slots, stages, frame)` | Draws the stages a playback cache entry lacks into its textures (Sequence playback). |
| `present(slots, frame)` | Rebuilds the layers from a playback cache entry and composites to the canvas. |
| `setCullHeadroom(stops)` | Culls ghosts as if `render.exposure` were that many stops higher. |
| `stats` | Returns the counts of the last mesh build and render, and each ghost's on axis energy and enable state. |
| `onChange` | Is called when asynchronous work finishes and the frame should be drawn again. |

## Engine in the page

`host/web/gpu/wasmEngine.js` gives `createEngine(device, {context})` over `engine/lensed-gpu` compiled to WebAssembly (`engine/lensed-gpu-web`, built into `host/web/engine/`), and `createRenderer` makes it.

- The module makes its own `GPUDevice`, shared by every engine of the page with the same layer format. `engineDevice({float16})` resolves to it, and `engine.device` returns it.
- `createEngine` draws on the `device` argument when `engineDevice` resolved to it; any other device only chooses float32 blending.
- `requestRendererDevice()` of `host/web/gpu/renderer.js` resolves to the device a renderer takes, the module's device. The STMap generator, the playback cache, the frame timing of the viewport, and the test pages run on it.
- The first engine on a device compiles the pipelines of the kernels through `createRenderPipelineAsync` and `createComputePipelineAsync`: an engine without a canvas is built once with the device's two pipeline calls replaced during the build (`buildPipelines` of the module), and the engines made afterwards take the compiled pipelines from the browser's cache. `warmUp()` starts this before any engine exists, and `host/web/start.js` calls it when the page loads.
- `setScene` hands the scene to a Worker (`host/web/gpu/wasmPackWorker.js`) that packs it with the same module, and `onChange` is called when the packed scene is set on the engine.
- The pack Worker starts a pool of Workers (`host/web/gpu/wasmProbeWorker.js`: the cores of the machine minus 2, at least 1 and at most 6) that trace the field probes of the ghost paths and build the starburst patterns (the iris pattern, the iris patterns of lamp spectra, and the field buckets), the glare kernel, the lens contamination model, and the lens blur atlas.
- A scene packed before one of these has arrived is drawn from stand-ins: a ghost is placed from the nearest probed field angle and the previous coatings' throughput, the starburst draws the last iris pattern, a lamp emitter draws the smooth iris pattern, a field bucket draws as the iris pattern, the glare draws with the last kernel, the lens contamination draws the section of the last pack (none before the first), and the plate draws without the lens blur.
- The Worker packs the scene again as they land, at most every 50 ms and once when the last has landed; `onChange` is called for each, and `settled()` resolves after the last.
- The pack Worker fetches each texture image the rig names (`sensor.dust.texture` and the contamination textures) once, by its path from the repository root, decodes it, and hands it to the packer and the pool. A scene packed while an image loads leaves its component out and is provisional; a failed load goes to `engine.onError` as an error of a pack and leaves the component out.
- `applied()` resolves when the engine holds every scene change made so far, from stand-ins or not.
- A packed scene carries each table once: the bytes of a pack leave out the tables the pack before carried, and a stage keeps what it uploaded for a table that did not change.
- The packer keeps the field tables of the last 4 lens geometries, each with the throughput of its last 4 sets of coatings, the last 4 starburst patterns and glare kernels, and the last 2 lens contamination models, each with the own scattered fractions of every source it drew.
- `render` draws the last scene set on the engine, and nothing before the first.
- A GPU error of an engine call's own GPU work, or a lost device, rejects the call that met it (`readback`, `renderLayers`, `settled`); an error of a drawn frame or of a pack goes to `engine.onError` and the console.
- Each awaited call keeps its GPU work in error scopes of its own, which it lifts while it waits on the GPU. A GPU error on the device that no engine call caught (the page's own GPU work on the device) is a device error: it goes to the listeners of `onDeviceError(listener)` and the console, and fails no engine call.
- An engine that fails to start (the module does not load, the pipelines do not compile, or the engine is not created) rejects `ready` with an error that starts "the engine did not start", sends it to `engine.onError` and the console, throws it from `render`, and holds its message in `stats.error`; `host/web/panes/viewport.js` then shows it in the viewport as a renderer that did not start.
- A failed job of the pack Worker (the rim loss ledger, a probe or stage job of its pool) goes to `engine.onError` and the console, and the pack goes on without it.
- A panic of the packer rejects `settled` with its error; the Worker makes a new instance of the module and a new packer, and the engine sends it the whole scene, with the draft settings and the cull headroom, with the next pack.
- A pack that fails after the packer made its bytes makes the packer forget which tables the engine holds, so the next packed scene carries every table.
- A refined pack that fails rejects `settled` until the next scene change is sent.
- A pack Worker that is silent for 120 s while a pack or an answer is due counts as dead, as one that fails to start does (the engine module did not load): `settled` and `applied` reject, and the next scene change starts a new Worker with the whole scene. A job of the pool that has not landed after 60 s stops the pool, and the pack Worker traces and builds the rest itself.
- After `dispose`, `settled` and `applied` resolve, and a question still due from the Worker rejects.
- A new engine made after a device was lost takes a new device.
- An engine destroys a texture or buffer it replaces (new layer sizes, a new scene's tables) once no open command encoder reads it, and `dispose` destroys every texture and buffer it made (`Engine::release_resources`); dropping a wgpu resource frees nothing in a browser.

| Member | Does |
|---|---|
| `setDraft`, `setCullHeadroom` | Pack the scene again at the draft settings (`lensed_pack::draft`) or with the cull headroom. |
| `setScene` with a frame alone | Sets the noise and grain frame without a pack while `flicker.enabled` is off and no rig change is being packed, and packs the emitter tables again otherwise. |
| `setHostView`, display `host` | Draws the composite through the LUT (`Engine::set_host_view`). |
| `capture` | Waits for the settled scene, asks the Worker for the tables of the post layers at gain 1 (`lensed_pack::pack::capture_stages`), and draws into the entry's textures, which the page makes on `ownDevice()` (`Engine::capture`). Resolves with `provisional` false, `blurPending` null, and `starburstPending` false. |
| `present` | Waits for a rig, draft, or cull headroom that is still being packed and composites the entry with the rig set last (`Engine::present`). With `sensor.halation` on and emitters that are not the scene's, the Worker packs the entry's halation splats (`lensed_pack::pack::present_stages`) outside the queue of the module's GPU calls, and the entry is drawn only with splats packed for the scene the engine holds. |
| `capture` and `renderLayers` with a frame number, `flicker.enabled` on | Pack the scene at that frame for the call and at the scene's frame again after it; such calls on one engine run one at a time. |
| `stats` | The mesh, chunk, and layer counts, `gridSizes` (the kept ghost meshes by grid size), `edgeScatter` (the splat count and the energy accounting of `core/edgescatter.js`), and each ghost's `energy`, `enabled`, `range`, and `spans`; `provisional` is true while a scene is being packed or drawn from stand-ins, `probeJobs` counts the probe jobs running, and `layerSize`, `ghostLayerSize`, and `patternLayerSize` are those of the scene as set while it is being packed; `error` is the message of a failed start, else null. |
| `stats.rimLoss` | Returns the ledger the Worker traces 150 ms after the last settled pack, 8 paths per task. A read before it has arrived returns an empty list and starts the trace. |
| `stats.packMs` | The Worker's times in ms for the last pack, its ghost energies, and the last rim loss ledger. |
| `stats.packedHeadroom` | The cull headroom the Worker's packer held for the last pack. |
| `ownDevice()` | Resolves to the `GPUDevice` the engine draws with; `host/web/panes/viewport.js` times its frames and makes the playback cache on it. |

`host/web/gpu/renderer.js` wraps the engine in the `createRenderer(device, context)` API:

| Renderer member | Engine call |
|---|---|
| `setRig`, `setEmitters`, `setPlate`, `setFrame` | `setScene` with one field |
| `setViewGains(patch)` | `setView({layerGains: patch})` |
| `render(options)` | `render(view)` |
| `destroy()` | `dispose()` |
| `applied()` | `applied()` |
