# lensed-gpu

Runs the WGSL kernels of `kernels/` on wgpu and draws a frame stage by stage.

The contract is `docs/ENGINE.md`. A scene reaches the engine as a `PackedScene`, which `engine/lensed-pack` builds from a scene document, a rig, emitters, and a plate (Packing below).

## Engine

| Call | Does |
|---|---|
| `Engine::new(options)` | Takes the GPU device engines of the process share for its options, creating it when none is held, and compiles the kernels. |
| `Engine::on_backends(options, backends)` | Creates the engine on the backends given in code. |
| `set_scene(scene)` | Uploads a packed scene. |
| `render(view)` | Draws the scene. |
| `set_view(view)` | Sets the view of the next draw. |
| `display(view, size)` | Draws the frame and returns it as 8 bit RGBA at the display size. |
| `readback(exposure)` | Returns the composited linear frame at the sensor resolution. |
| `read_layers(request)` | Returns named float layers at their own resolution, in layered EXR order. |
| `capture(slots, wanted, post)` | Draws the named stages into the textures of a playback cache entry (`playback.rs`). |
| `present(view, target, slots, frame)` | Rebuilds the layers from a playback cache entry, runs the sensor stages, and composites into `target`. |
| `wait()` | Waits for the GPU to finish the submitted work. |
| `stats()` | Returns the adapter, backend, and layer format. |

The kernels are read at run time from the first of these folders that is set or found:

1. `EngineOptions::kernels`.
2. `LENSED_KERNELS`.
3. A `kernels/` holding `trace.wgsl` beside the running executable.
4. The first `kernels/` holding `trace.wgsl` found from the working directory upward.
5. The repository's `kernels/` next to this crate.

## Stages

Each stage is a module under `src/stages/` (the trace stages are in `src/trace.rs`), encoded in the order of `registry::STAGE_ORDER`, which is `STAGE_ORDER` of `host/web/gpu/artifacts/registry.js`.

| Stage | Module | Kernels | Ported |
|---|---|---|---|
| `plate` | `stages/plate.rs` | `plate.wgsl`, `stmap.wgsl` | plate and relensed modes; the distort maps are computed when a scene with other map inputs is set |
| `lensBlur` | `stages/lens_blur.rs` | `psf.wgsl` | the PSF atlas comes from the packed scene |
| `primary` | `trace.rs` | `trace.wgsl`, `ghost_grid.wgsl`, `ghost_quads.wgsl` | grid, Jacobian, density, cull, quads with the extended footprint, radiance cap resolve |
| `primary` (wave images) | `stages/wave.rs`, `wave.rs` | `wave.wgsl`, `wave_render.wgsl` | each emitter's wave image rendered on the GPU from its plan in the packed scene when the scene is set (pupil drawn by the rasterizer, Stockham transform, transfer function, readout), then one quad per emitter into the primary layer after the meshes; `tests/wave_render.rs` compares the render with `lensed_core::wave::render_plan` |
| `ghosts` | `trace.rs` | as `primary` | per ghost layers and the ghost layer scale |
| `starburst` | `stages/starburst.rs` | `starburst.wgsl` | the pattern texture and billboards come from the packed scene |
| `glare` | `stages/glare.rs` | `glare.wgsl` | all |
| `dust` | `stages/dust.rs` | `contamination.wgsl` | iris screen, diffraction halos, scratch streaks, smudge and haze scatter, defocused disks of drops and diffuse dust |
| `edgeScatter` | `stages/edge_scatter.rs` | `edgescatter.wgsl` | the splats come from the packed scene (lensed-pack `stages/edge_scatter.rs`) |
| `sensorDust` | `stages/sensor_dust.rs` | `sensordust.wgsl` | display "apply" and "map" |
| `sensorStage` | `stages/sensor_stage.rs` | `sensor.wgsl` | bloom tiles, core and tail, halation |
| `response` | `stages/response.rs` | `response.wgsl` | ResponseParams come from the packed scene with the frame, plate flag, ghost unscale, and gains set per draw |

| Output | Kernel entry |
|---|---|
| Readback and the beauty frame | `fsLinear` of `composite.wgsl` |
| Display frame | `fsDisplay` of `composite.wgsl`, or `fsDisplay` of `response.wgsl` for the sensor response image |
| Layer readback | `packFloat` and `packHalf` of `export.wgsl` |

Not ported: draft quality, the playback cache (`capture`, `present`), and the field probe workers, whose results reach the engine through the packed scene.

| Layer (`stages::Layers`) | Size | Drawn by |
|---|---|---|
| primary | sensor | the trace, bloom and halation |
| plate | sensor | the plate stage |
| pattern | `render.patternScale` times the sensor | starburst, glare, lens contamination, edge scatter |
| ghost | `render.ghostScale` times the sensor | the ghost trace |

- At `render.flareOutput` below 1 the ghost trace and the starburst, glare, lens contamination, and edge scatter stages draw into textures at `flareDrawn`, which `stages/resample.rs` upsamples into the ghost and pattern layers after the edge scatter stage; the export textures of those layers are upsampled into twins of the layers' sizes.
- At `render.plateEffectsOutput` below 1, with a plate effect on, the plate, depth of field, and lens blur stages draw into a texture at `plateDrawn` that is upsampled into the plate layer (the primary layer for an export in relensed mode) after the lens blur.
- In an export the wall paths draw into the barrel export texture, which the ghost layer takes after its snapshot.
- In an export the starburst, glare, lens contamination, and edge scatter stages also draw into their export textures at the pattern layer size.
- The composite (`fsLinear`, `fsDisplay`), the sensor response (`csSum`), and the sensor dust give the pattern layer the pre-scale and the view gain of the ghost layer.
- Bloom and halation read the primary and plate layers.

| Adapter | Layer format | Ghost and pattern pre-scale |
|---|---|---|
| has `float32-blendable` | `rgba32float` | 1 |
| lacks it, or `DeviceOptions::force_f16` | `rgba16float` | 256 |

An export divides the pre-scale out of every layer the registry marks `pre_scaled` (`ghosts`, `barrel`, `ghost`, `starburst`, `glare`, `contamination`, `edgeScatter`).

## Backend

The engine takes the first high performance adapter in wgpu's order (Vulkan before DirectX 12 where both exist) among the allowed backends.

| Variable | Does |
|---|---|
| `LENSED_BACKEND` | Lists the allowed backends, comma separated: `vulkan`, `dx12`, `metal`, `gl`. |
| `WGPU_BACKEND` | Lists the allowed backends when `LENSED_BACKEND` is unset. With both unset every backend is allowed, except in the app, the plugins, and `lensed render` (lensed-session), which open Vulkan (Metal on macOS) alone, and DirectX 12 where no adapter has Vulkan. |
| `LENSED_DXC` | Names the `dxcompiler.dll` DirectX 12 compiles shaders with. Without it the `PATH` and then the newest Windows SDK are searched. |
| `WGPU_DX12_COMPILER` | Chooses the DirectX 12 shader compiler in place of the DXC search. |

FXC cannot compile `response.wgsl`.

The ghost trace does three float16 and derivative operations in its own code, where the backends differ:

| Kernel function | Does | Difference between backends without it |
|---|---|---|
| `halfToFloat`, `unpackStopUV` in `ghost_quads.wgsl` | Decode float16 values with integer operations. | `unpack2x16float` returned wrong high halves (the v of stop UV) in `vsQuadExtended` on the NVIDIA Vulkan driver (wgpu 30, GeForce RTX 4080 SUPER); the Double Gauss test emitter's primary layer summed to 0.66 of the browser's. |
| `irisLod` in `ghost_quads.wgsl` | Takes `dpdxFine` and `dpdyFine`. | With `dpdx` and `dpdy`, Vulkan took fine and DirectX 12 coarse derivatives; the emitter scene's ghost and primary peaks differed by up to 5.3e-4. With the fine derivatives the backends agree within 1.4e-5. |
| `halfBits` in `ghost_grid.wgsl` | Rounds toward zero when packing float16. | `pack2x16float` rounds toward zero on Direct3D and to nearest on the Vulkan driver; stop UV moved by half a float16 step on average and the layer sums by about 1e-4. |

## Packed scene

The packed scene holds the CPU side of a frame: the normalized rig, lens tables, grid placement, culling, footprint kernels, and the stage tables. Its types are in `engine/lensed-pack/src/scene.rs` (re-exported as `lensed_gpu::scene`).

`lensed_pack::pack_scene` packs a scene, and `lensed pack` writes the packed scene as a file.

`lensed_pack::uniforms` derives `GridParams` and `IrisParams` from the paraxial numbers and settings, and `src/pack.rs` applies the float16 ghost pre-scale. The gate checks the derived uniforms against the packed ones.

The export frame is `renderLayers` with every layer and every ghost. The file is JSON. Binary tables are base64 of little endian bytes in the layout of the WGSL struct named.

| Field | Content |
|---|---|
| `format`, `version` | `lensed-packed-scene`, 5 |
| `source` | scene name, rig file, rig name, enabled sections, generator |
| `frame` | frame number of the sensor response noise and grain |
| `layerFormat`, `ghostPreScale` | `rgba32float` and 1: the tables are packed for float32 layers |
| `sensor` | `cols`, `rows`, `widthMm`, `heightMm`, `z` |
| `ghostLayer` | `cols`, `rows` (`render.ghostScale` times the sensor) |
| `patternLayer` | `cols`, `rows` (`render.patternScale` times the sensor) |
| `flareDrawn` | `ghost` and `pattern`, each `cols`, `rows`: the sizes the ghost and pattern layers are drawn at (`render.flareOutput`); absent when they are drawn at their own sizes |
| `plateDrawn` | `cols`, `rows`: the size the plate effects are drawn at (`render.plateEffectsOutput`); absent at the sensor size |
| `render` | `primary`, `ghosts`, `primarySource`, `exposure`, `ghostScale`, `wavelengths`, `flareTint`, and `flareOutput`, `plateEffectsOutput`, and `outputFilter` when they are not 1, 1, and `hermite` |
| `enabled` | whether starburst, glare, lensBlur, contamination, bloom, halation, sensorDust, response, and edgeScatter are on |
| `sensorDustDisplay` | `apply` or `map` |
| `paraxial` | `efl`, `entrancePupilZ`, `entrancePupilRadius`, `startZ`, `irisScale` (`core/iris.js`), `pupilArea` |
| `iris` | `blades`, `rotation`, `roundness`, `fNumber` |
| `wavelengths` | the spectral samples in nm |
| `trace` | `surfaces` (Surface), `media` (indices per wavelength and the coatings table), `encounters`, `waves`, `lensInfo` (LensInfo), `surfaceCount` |
| `paths` | `table` (PathInfo) and `ghosts`: `{id, path, enabled}` in rig order |
| `grid` | `gridSize`, `culledGridSize` (`ghosts.culledGridSize` capped at `gridSize`, 0 when the culled meshes are dropped) |
| `emitters` | `count`, `table` (Emitter, with the tilts of extended sources), `kernels` (SourceKernel) |
| `meshes` | `count`, `primary` (direct path meshes first), `coarse` (the range of the culled meshes at the end of the table), `table` (Mesh: emitter, path, wave, footprint, color with the cap, grid rectangle from `lensed_pack::bounds`), `ranges`: `{id, start, end, coarseStart, coarseEnd, spans}` per drawn ghost, `spans` the kept meshes as `[start, end, gridSize]` runs; `expected` (optional): the meshes a scene still waiting for field probes may come to hold, which the engine sizes its buffers for |
| `uniforms` | `gridParams`, `irisParams` as uploaded, for the check |
| `plate` | null, or `width`, `height`, `rgba` (rgba32float), `invalidUv`, and in relensed mode `maps`: `cols`, `rows`, and `runs`, one per channel, each with `lambdaNm` and the `stmap.wgsl` inputs `surfaces`, `media`, `encounters`, `waves`, `lensInfo`, `params` |
| `stages.starburst` | `params` (with the mip level of one sensor pixel), `billboards` (64 bytes each: center, half extent, core radius, color, the field transform, and the core fill with the quad's reach), `count`, `texture`: `size` and the rgba16float mip `levels`; `fields`, every other texture drawn (the iris pattern of a lamp spectrum, the field patterns of `starburst.fieldDependent`), each as `texture`, and `draws` (`texture`, `first`, `count`: texture 0 is `texture`, texture i is `fields[i - 1]`), one draw per texture |
| `stages.glare` | `params` (with the veil), `halos`, `count`, `kernel` (r32float, built for the sensor resolution) |
| `stages.dust` | `screen`: `params`, `discs`, `segs`, `cells`, `composed`; `lens`: `haloParams`, `halos`, `haloCount`, `kernel` (rgba32float, one row per halo, built for the sensor resolution), `scatterParams` (with the pixel filter of a sensor pixel), `scatter`, `waves`, `fractions`, `glareScatter`, `streaks` |
| `stages.edgeScatter` | `params` (sensor size, the mass of the cut Gaussian, and the cut), `splats` (center, footprint sigma, color), `count` |
| `stages.wave` | `params` (sensor size), `quads` (center, half width, image side, color scale), `images`: one plan per quad (`out`, `grid`, `method`, `spread`, and per wavelength `params`, the Pass of `wave_render.wgsl`, and `vertices`, the pupil's triangles); present while `PackOptions::wave` is set |
| `stages.sensorStage` | `bloom`: `core` and `tail` BloomParams; `halation`: `params`, `splats`, `count` |
| `stages.sensorDust` | `params`, `particles`, `count`, `image` |
| `stages.lensBlur` | `cols`, `rows`, `mix`, `taps`, `atlas`: `fieldCols`, `fieldRows`, `tapCount`, rgba16float `data` |
| `stages.response` | `params` (ResponseParams), `grainTable` |
| `variants` | optional `{name: path}` of other packed scenes, relative to this file, that `lensed bench` also times |

A stage section is absent when its rig section is off.

The gate scenes of `lensed_pack::gate` and `tools/gatescenes.mjs`:

| Scene | Holds |
|---|---|
| `emitter` | one test emitter at (6, 4) degrees |
| `plate`, `relensed` | the synthetic window plate with its extracted emitters |
| `many` | emitters on a spiral |

`tools/gatescenes.mjs` builds the scenes for the page and `lensed_pack::gate` builds the same scenes in Rust.

## Packing (engine/lensed-pack)

`engine/lensed-pack` builds the packed scene on the physics of `lensed-core`.

| Call | Does |
|---|---|
| `pack_scene(&SceneInput)` | Packs a normalized `Rig`, the emitters (`lensed_core::Emitter`), the plate (`PlateImage`, linear RGB float32, rows top first, in the working space), and the frame number. |
| `pack_trace` | Builds the scene without its stage tables. |
| `pack_stages` | Builds the stage tables alone. |
| `pack_incremental(cache, scene)` | Returns the bytes of `pack_scene` and rebuilds only the parts whose inputs changed. |
| `PackCache::defer_probes(on)` | Leaves the ghost paths' field probes, the starburst patterns, the glare kernel, the lens contamination model, and the lens blur atlas to jobs of the host, and packs from stand-ins until they arrive. |
| `PackedScene::to_delta(sent)`, `from_delta(bytes, held)` | Carry a stream of scenes from one packer to one engine, each without the tables the one before carried. |

| Module | JavaScript counterpart | Contents |
|---|---|---|
| `scene` | | `PackedScene` and its sections, JSON load and save |
| `lens` | `host/web/gpu/lensBuffers.js` | Surface table, medium indices per wavelength with the coatings table, LensInfo, encounter codes |
| `bounds` | | `GridPlacer`: per path rectangles from the field table of `lensed_core::cutoff`, and the field reach |
| `meshes` | | path table, emitter table, footprint kernels (point, disc, and plate with its texel fields), ghost culling with `ghosts.minEnergy`, mesh table and ghost ranges |
| `uniforms` | | GridParams, IrisParams |
| `optics` | `core/starburst.js`, `core/glare.js` | chief ray image, iris scale, starburst texel pitch, emitter energy, halo center |
| `stmap` | `core/stmap.js` | STMap setup, solver settings, chief ray from a sensor point, forward trace |
| `stages::starburst` | `core/starburst.js` | diffraction texture and its float16 mip levels, billboards, params |
| `stages::glare` | `core/glare.js` | radial kernel, halos, params with the veil |
| `stages::contamination` | `core/contamination.js` | model, pupil screen (discs, segments, cells), halo kernel, halos, scatter |
| `stages::edge_scatter` | `core/edgescatter.js` | splats and params |
| `stages::wave` | | the wave plan of each emitter (`lensed_core::wave::wave_plan`) packed for `wave_render.wgsl`, its frame on the pixel grid, and its quad |
| `stages::sensor_stage` | `core/sensorstage.js` | bloom core and tail params, halation splats |
| `stages::sensor_dust` | | sensor dust particles and params, and the CPU reference of the gain map |
| `stages::lens_blur` | `core/psf.js` | PSF atlas (float16) and taps |
| `stages::response` | `core/response.js` | ResponseParams of the export draw, grain table |
| `incremental` | | `PackCache`, `pack_incremental` |
| `probes` | | probe jobs of a deferred `PackCache` (`next_probe_job`, `insert_probes`, `provisional`), `ProbeTracer` |
| `plate` | `host/web/io/image.js`, `host/py/lensed_host/exr.py` | plate files to the working space |
| `document` | `host/web/panes/sourcesInput.js` | scene documents to a `SceneInput` |
| `gate` | `tools/gatescenes.mjs` | the gate scenes |

### Plate input

`plate::read_plate` reads a plate file into the working space.

| Format | Reader | Read as |
|---|---|---|
| EXR | the `exr` crate | half, float, and uint channels; scanline and tiled blocks; single and multi part files; compressions none, rle, zip, zips, piz, pxr24, b44, b44a, dwaa, dwab |
| PNG, JPEG | the `image` crate | sRGB (IEC 61966-2-1), linearized and multiplied by straight alpha |

- The EXR channels are the unnamed R, G, B (or Y) of the first part that has them, or a part or layer chosen by name. The data window is placed in the display window.
- A DWA file the `exr` crate fails on reports the sidecar as the fallback.
- The input space is an explicit id (`linear_rec709`, `srgb`, `acescg`, `aces2065_1`), else the EXR header hint (`acesImageContainerFlag`, `chromaticities`, a string attribute ending in `colorspace`), else linear Rec. 709 for EXR and sRGB for PNG and JPEG.
- Primaries are converted to `render.colorspace` with a Bradford adaptation, as `host/py/lensed_host/sources.py` does.
- A space with a log or display transfer is refused with a message naming the sidecar.

### Scene documents

`document::load_scene_document` reads a scene document (`docs/SCENE.md`).

| Field | Read as |
|---|---|
| `rig` | inline, or `{path}` |
| `inputs.plate` | the plate; the entry may name a `layer` |
| `inputs.sequence` | the frame of a `%0Nd`, `%d`, or `#` pattern |
| `emitters` | the plate's sources (`lensed_core::sources::emitters_from_luminance` on the plate in the working space) when `emitters.plate` is on, then the manual sources that are on, at `sources.assumedDistanceMm` (`docs/SCENE.md`, Emitters on the command line) |
| `emitters.mode` `extracted` | the plate's sources alone |
| `frame` | the seed of the sensor noise and grain |

Relative paths are taken from the scene file's folder.

`lensed_session::Session::load_scene_document` loads a scene document into a session, with the options of `engine/lensed-session/README.md`.

`lensed_pack::textures` holds the texture images a rig names (`sensor.dust.texture` and the contamination textures) as `SceneInput::images`; a component whose image is missing is left out. The page decodes them in its pack Worker. `lensed_session::Session` reads them from the folder `set_texture_root` names (the desktop app sets the folder of its files) and, without one, refuses a rig that names one.

Not ported: position and USD sources, tracking (`emitters.track`), draft quality, and the playback cache.

### Tests

`cargo test -p lensed-pack` reads the repository at `LENSED_REPO` or two folders up.

| Test | Compares |
|---|---|
| `stage_contamination` | the contamination model with texture images against frozen values of the JavaScript model (`tests/fixtures/contamination_textures.json`): its parts, the composed screen, the complex screen and transmission, the scattered fractions, and a starburst texture against the rig without its procedural dust and scratches |
| `sensor_dust` | the sensor dust gain model against frozen values of the JavaScript model (`tests/fixtures/sensor_dust.json`) |
| `packed_tables` | every table of the packed gate scenes against `tests/fixtures/packed_tables.json` (length and checksum, and the sum and largest value of a float table) |
| `placer` | the grid placer on the Double Gauss: nothing placed past the cutoff, ghosts placed while the direct path is vignetted, rectangles continuous across a probed field angle, and the surviving pupil covered with at least 35 percent of the grid live |
| `carried`, `chief_image` | a carried emitter over a plate draws no direct path disk, and the chief ray images match those of `core/starburst.js` |
| `plate_input` | EXR, PNG, and JPEG plates written and read back, and every EXR in `LENSED_PLATE_SAMPLES` against the 96 by 64 test gradient |
| `incremental` | `pack_incremental` over sequences of edits with `pack_scene`, a deferred cache settled through its jobs with `pack_scene`, and a stream of scenes read back |

## Command line

```
lensed render <scene.lensedscene.json> --out <dir> [--frame n] [--layers a,b,...] [--half] [--stats <file.json>] [--kernels dir]
lensed render --rig <rig.json> --emitter "x,y,radiance,radius" [--emitter ...] [--emitters <emitters.json>] [--scene-lights <lights.json>] [--plate <file>] [--plate-layer name] [--plate-colorspace id] [--depth-layer <file.exr> ...] [--depth-channel name] [--depth d] [--depth-unit mm|cm|m|in|ft] [--depth-inverse] --out <dir> [options]
lensed render --packed <packed-scene.json> --out <dir> [options]
lensed pack <scene.lensedscene.json> | --rig <rig.json> --emitter ... --out <packed-scene.json> [--frame n]
lensed bench <scene.lensedscene.json> | --rig ... | --packed <packed-scene.json> [--frames n] [--kernels dir]
lensed rimloss --rig <rig.json> [--fields 0,10,20,30] [--fnumber f] [--json]
```

| Command | Does |
|---|---|
| `render` | Draws one export frame of a scene document, a rig, or a packed scene and writes its EXR files. |
| `pack` | Writes the packed scene of a scene document or a rig as JSON. |
| `bench` | Prints the frame time of the scene and of each variant a packed scene names. |
| `rimloss` | Prints the rim loss per surface of a rig at a list of field angles (`cutoff::rim_loss_at`). It uses no GPU. |

| Option | Default | Does |
|---|---|---|
| `--out` | | Names the output folder (`render`) or the packed scene file (`pack`). |
| `--rig` | | Names a rig file to render with the emitters and plate given on the command line. |
| `--packed` | | Names a packed scene file written by `lensed pack`. |
| `--emitter "x,y,radiance,radius"` | | Adds an emitter at field angles x and y in degrees, with a linear gray radiance and an angular radius in degrees. |
| `--emitters` | | Reads a JSON array of emitters (`{dir, distanceMm, radiance, angularRadius}`), added after the `--emitter` ones. |
| `--scene-lights` | | Reads a scene lights document (`docs/INPUTS.md`) and maps it to emitters through the rig. |
| `--plate` | | Names the plate file. With no emitters given, the plate's sources are extracted at the rig's threshold. |
| `--plate-layer` | | Names the EXR part or layer of the plate. |
| `--plate-colorspace` | | Names the plate's input space. |
| `--depth-layer` | | Names a layer of the depth of field plate (`docs/schema/depthoffield.md`), nearest first, up to three: an EXR with RGBA and a depth channel, its path taking `--frame` for a frame token. Without `--plate` the layers composited front over back are the plate. |
| `--depth-channel` | the first of `<layer>.Z`, `Z`, `depth.Z`, `depth` | Names the depth channel of the layers. |
| `--depth` | | Gives every pixel of every layer this depth in place of a depth channel. |
| `--depth-unit` | `m` | Sets the unit of the depth channel and of `--depth`: `mm`, `cm`, `m`, `in`, or `ft`. |
| `--depth-inverse` | off | Reads the depth channel as 1 / depth. |
| `--frame` | the scene's frame, else 0 | Sets the frame number. |
| `--layers` | every layer and every ghost | Lists the layers to write; `ghost` breaks out every ghost and `ghost:<id>` one. |
| `--half` | off | Writes float16 layers. |
| `--stats` | | Writes the sum and peak of every layer at its own resolution, keyed as `referenceStats` in `tools/gatescenes.mjs`. |
| `--kernels` | the search above | Names the `kernels/` folder. |
| `--frames` | 50 | Sets the number of frames `bench` times. |
| `--fields` | 0,10,20,30 | Lists the field angles of `rimloss` in degrees. |
| `--fnumber` | the rig's | Sets the f-number of `rimloss`. |
| `--json` | off | Prints the `rimloss` result as JSON. |

| File `render` writes | Holds |
|---|---|
| `<rig>_ghosts.exr` | every requested layer at the sensor size, with the layer and channel names of the browser export (`primary.R`, `ghost_1_9.R`, ...), zip compression with one scanline per block |
| `<rig>_beauty.exr` | bare R, G, B |

Smaller layers are upsampled bilinearly, as `host/py/lensed_host/exr.py` does.

## Equivalence gate

| Test | Does |
|---|---|
| `tests/equivalence.rs` | Renders `bare`, `emitter`, `plate`, `relensed`, and `textured` with `read_layers` and compares each layer's sum and peak with the browser's numbers. |
| `tests/sensor_dust.rs` | Draws the sensor dust gain map of the emitter and textured scenes at 480 by 320 and compares every pixel with the CPU reference of `lensed_pack::stages::sensor_dust` (particles and texture). |
| `tests/glare_energy.rs` | Draws the `emitter` scene at 480 by 320 on the Double Gauss and the default Singlet with the veil off at glare gains 1 and 20 and checks that the beauty sum stays within 1 + 1e-4 and 1 - gain fraction of the sum with the glare off. |
| `tests/halation_share.rs` | Draws the `emitter` scene with halation at 480 by 320 with and without level 2000 front dust and checks that the halation layer's ratio equals the contamination's transmitted share within 1e-4. |
| `tests/sensor_dust_order.rs` | Draws the `emitter` scene with the bloom and dense sensor dust at 480 by 320 and checks that the bloom layer sums to `sensor.bloom.gain` times the excess of the primary layer times the dust gain map within 5 percent. |
| `tests/starburst_energy.rs` | Draws the `emitter` scene at 480 by 320 on the Double Gauss and the default Singlet at starburst gains 0.1, 0.5, and 1 and checks that the beauty sum stays within 1 + 1e-4 and 1 - 0.05 gain of the sum with the starburst off. |
| `tests/backends.rs` | Renders the `bare` and `emitter` scenes on every backend, compares the layers between backends at the same tolerance and the traced grid vertices bit for bit, and checks the parsing of `LENSED_BACKEND`. |
| `tests/display.rs` | Compares `Engine::display` at three sizes with `Engine::readback` sampled and encoded on the CPU. |
| `tests/playback.rs` | Captures the `emitter` and `plate` scenes into playback cache textures, presents them, and compares the presented frame's sum and peak with the rendered frame's. |
| `tests/plate_maps.rs` | Sets edits of the `relensed` scene at 480 by 320 on one engine and checks that the distort maps are computed only for new map inputs, with the same plate layer. |
| `tests/kept_tables.rs` | Sets 8 edits of the `plate` scene with lens contamination, lens blur, and starburst at 480 by 320 on one engine and compares its layers with a new engine's for each scene: contamination and plate bit for bit, beauty and ghosts within 1e-5 of the peak. |
| `tests/bloom_source.rs` | Draws the `emitter` scene with starburst and bloom at 480 by 320 at starburst gains 0.1 and 0.6 and checks that the bloom layer sums to `sensor.bloom.gain` times the excess of the primary plus starburst layers within 5 percent. |
| `tests/contamination_energy.rs` | Draws the `emitter` scene at 480 by 320 on the Double Gauss and the default Singlet with each contamination component alone on the front, the rear, and both elements, and checks that the beauty sum stays within the share the screen lets through and above its specular share. |
| `tests/stage_tables.rs` | Checks which lens contamination and lens blur tables a new scene uploads (`changed_tables`), on scenes packed on the CPU. |
| `engine/lensed-cli/tests/render_scene.rs` | Runs `lensed` on the window plate scene document and on the emitter scene's rig, and compares the `--stats` with the browser's numbers. |

- `bare` is the test emitter with every artifact section off. The other scenes have every section on.
- `textured` is the emitter scene without the sensor response, with `tests/fixtures/dust/spots.png` in `sensor.dust.texture` and in the front dust and smudge and the rear scratches and haze textures; the test reads the image from the repository.
- The dust, scratch, and sensor dust parameters of the gate scenes are `GATE_DUST`, `GATE_SCRATCHES`, and `GATE_SENSOR_DUST` of `tools/gatescenes.mjs`.
- `layers_match_the_browser_export` and the float16 check pack the scenes in Rust (`lensed_pack::gate`, `lensed_pack::pack_scene`).
- The browser numbers are the tracked files `tests/equiv/<scene>.js.json` and `<scene>.f16.js.json`. Each holds `referenceStats` of `tools/gatescenes.mjs` for one scene, drawn by the engine compiled to WebAssembly in the browser, and records the browser and adapter that drew it.
- Each file of `tests/equiv/` records as `inputs` a hash of what it was drawn from: `kernels/`, `host/web/gpu/`, `host/web/engine/`, `host/web/wasm/`, the modules those import, the Double Gauss rig, the texture image of `textured`, and the gate constants of `tools/gatescenes.mjs` (`node tools/refinputs.mjs --list`). `tests/equivrefs.test.js` fails when the hash of the tree differs.
- Each test runs on every one of Vulkan, DirectX 12, and Metal that has an adapter on the machine, or on those `LENSED_BACKEND` names.

| Command | Does |
|---|---|
| `node tools/refs.mjs` | Draws the five scenes in headless Chrome on a float32 device and on a device without `float32-blendable`, and writes the browser numbers to `tests/equiv/`. |
| `node tools/refs.mjs --out <folder>` | Writes the numbers to another folder. |
| `node tools/refs.mjs --compare <folder>` | Prints the largest relative difference between the files of the folder and those of `tests/equiv/`. |
| `cargo test -p lensed-gpu --release --test equivalence -- --nocapture` | Prints every comparison. |

| Comparison | Tolerance (relative) | Measured |
|---|---|---|
| Every sum and peak, the noise layer excepted | 1e-4 | largest: 4.4e-5 on Vulkan (the dust layer's peak), 3.8e-5 on DirectX 12 (the response layer's sum) |
| Sum and peak of a single ghost layer | 1e-4 | 1.1e-5 at most on either backend |
| `lensed render` of the emitter scene | 1e-4 | passes |
| `lensed render` of the window plate scene | 1e-4 | passes |
| Peak of the emitter scene's response layer | 5e-4 | within 1e-4, allowance not used |
| Sum of the emitter scene's grain layer | 2e-4 | within 1e-4, allowance not used |
| Sum of the response layer of the plate and relensed scenes, and of the plate scene of `lensed render` | 3e-2 | within 1e-4, allowance not used |
| Float16 check against the browser's float16 path | 5e-2 | passes; the browser's repeats differ by 1 to 3 percent |
| Vulkan against DirectX 12 (`tests/backends.rs`), every sum and peak | 1e-4 | ghost layers 1.1e-5 on a peak and 2.4e-6 on a sum; largest of all 5.7e-5 (the sensor dust layer's peak) |
| Vulkan against DirectX 12, traced grid vertices | bit for bit | position, stop UV, relRadius, alive, density, and Jacobian equal on `bare` and `emitter`; throughput within 45 float32 steps |

- The equivalence rows were measured on 2026-11-20 on one NVIDIA adapter against a browser draw of the same tree, the backend rows on 2026-11-19 and again on 2026-11-20 for the traced vertices.
- The browser fuses no multiply-add that is not written as `fma` and keeps the order of every sum; the native backends fuse and may reorder. The trace, the grid points, and the ghost quads are written so that every backend computes the same (`kernels/trace.wgsl`, `kernels/ghost_grid.wgsl`, `kernels/ghost_quads.wgsl`): the traced vertices of the plate scene are bit equal between Vulkan and the browser.
- The test prints an allowance when it is used.
