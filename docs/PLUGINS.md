# Compositor plugins

Draw the engine of `docs/ENGINE.md` inside a host application through one C ABI, `engine/lensed-ffi`.

The ABI takes a rig document, a plate, and emitters, and returns named float layers. Each engine handle holds a `Session` of `engine/lensed-session`. The OpenFX plugin in `plugins/ofx` is built on it. The Nuke panel around the plugin is in `docs/NUKE.md`.

## C ABI

| Build output of `engine/lensed-ffi` | File |
|---|---|
| Dynamic library | `lensed_ffi.dll`, `liblensed_ffi.dylib`, `liblensed_ffi.so` |
| Static library | `lensed_ffi.lib`, `liblensed_ffi.a` |
| Rust library | `lensed_ffi` |

The declarations are in `engine/lensed-ffi/include/lensed.h`. `engine/lensed-ffi/tests/header.rs` checks every function, parameter name, struct field, and constant in it against `src/lib.rs`.

The library holds the native engine (`engine/lensed-gpu`) and packs the scene with `engine/lensed-pack` from the rig, the emitters, and the plate. No JavaScript runs. The engines of one process share one wgpu device per set of device options (`Gpu::shared` in `engine/lensed-gpu/src/gpu.rs`).

### Calls

| Call | Does |
|---|---|
| `lensed_version()`, `lensed_abi_version()` | Return the version string and `LENSED_ABI_VERSION` of the library. |
| `lensed_abi_check(options, emitter, layer_gain, view)` | Returns `LENSED_OK` when the struct sizes the caller was compiled with match the library. |
| `lensed_last_error()` | Returns the message of the last failed call on this thread, "" after a success. |
| `lensed_registry_layer_count()`, `lensed_registry_layer_name(i)` | List the registry layers in layered EXR order, the per ghost layers excepted. |
| `lensed_registry_layer_mix(i)` | Returns how the composite takes layer `i`: `light`, `difference`, `plate`, `mask`, or `none`. |
| `lensed_view_row_count()`, `lensed_view_row_name(i)` | List the view rows: the layer switches of the app's quick panel and the section switches of a host panel. |
| `lensed_engine_create(options)` | Creates an engine with a GPU engine of its own: the shared device and every kernel. |
| `lensed_engine_create_pooled(options)` | Creates an engine that renders on the process's engine pool (Engine pool); makes no GPU engine. |
| `lensed_engine_destroy(engine)` | Releases the engine. |
| `lensed_engine_set_memory_policy(engine, flags)` | Sets what a render keeps after it returns (Memory). |
| `lensed_engine_set_memory_share(engine, share)` | Sets the share of the adapter's memory the engine may use (Memory). |
| `lensed_engine_release_gpu(engine)` | Releases the GPU side and the last render's layers, keeping the inputs, pack cache, and tracker history. |
| `lensed_engine_info(engine)` | Returns the adapter, backend, and layer format. |
| `lensed_scene_set_rig_json(engine, json)` | Sets the rig document from JSON text, migrated and normalized. |
| `lensed_scene_set_rig_overrides(engine, json)` | Sets a JSON merge patch of rig fields a host's user set, on top of the rig document and under the patch. |
| `lensed_scene_patch_rig(engine, patch)` | Sets a JSON merge patch (RFC 7386) on top of the rig, kept when the rig is set again. |
| `lensed_scene_set_sensor_size(engine, cols, rows)` | Overrides `sensor.cols` and `sensor.rows`, and sets `sensor.height` from them (Sensor size); 0 and 0 go back to the rig's. |
| `lensed_scene_set_view_rows(engine, rows_json)` | Folds `{key: shown}` over the view rows into the rig after the patch, as `applyToRig` of `host/web/panes/layers.js` does. |
| `lensed_scene_set_plate(engine, width, height, channels, data, colorspace)` | Sets the plate: 3 or 4 floats per pixel (alpha ignored), rows top first, linear in `colorspace`. |
| `lensed_scene_set_depth_plate(engine, width, height, layers, rgba, depth_mm, colorspace)` | Sets the depth layers of the depth of field stage: premultiplied RGBA and depth in mm per pixel, nearest layer first. |
| `lensed_scene_set_emitters(engine, emitters, count)` | Sets the emitters from `LensedEmitter` structs. |
| `lensed_scene_add_manual_source(engine, x, y, radius_px, r, g, b, index)` | Appends a disk source around a plate pixel to the emitters already set. |
| `lensed_scene_extract_emitters(engine, threshold, track, out, capacity, out_count)` | Extracts the plate's sources, makes them the scene's emitters, and copies them to `out`. |
| `lensed_scene_track_latest_before(engine, threshold, frame, out_frame)` | Returns the latest tracked frame before `frame` that the engine holds. |
| `lensed_scene_track_backward(engine, threshold, last_frame)` | Steps the backward tracking pass on the frame and plate set. |
| `lensed_scene_track_backward_earliest_after(engine, threshold, frame, last_frame, out_frame)` | Returns the earliest frame after `frame` that the backward pass holds. |
| `lensed_scene_track_clear(engine)` | Forgets the tracked frames. |
| `lensed_scene_tracked_sources(engine, struct_size, out, capacity, out_count)` | Returns each tracked source as a `LensedTrackedSource`. |
| `lensed_scene_set_scene_lights(engine, scene_lights_json, out_count)` | Maps a scene lights document to emitters against the rig and makes them the scene's emitters. |
| `lensed_scene_add_scene_lights(engine, scene_lights_json, out_count)` | Maps a scene lights document and adds its emitters to those already set. |
| `lensed_scene_camera_sensor_width(engine, aperture_mm, focal_mm, out_width_mm)` | Returns the sensor width that sees a camera's field through the rig's lens. |
| `lensed_scene_lights_camera(scene_lights_json, out_aperture_mm, out_focal_mm)` | Returns the horizontal aperture and focal length in mm of the camera of a scene lights document. |
| `lensed_rig_field_values(rig_json, overrides_json, paths, dst, capacity, out_len)` | Returns, one line per rig path, the value it renders with as JSON: the override, else the rig file's, else the section default. |
| `lensed_rig_overrides_merge(rig_json, overrides_json, patch_json, dst, capacity, out_len)` | Returns the rig overrides with a merge patch of rig fields merged in, by the rules of `plugins/nuke/lensed_rig.py`. |
| `lensed_rig_rows_on(rig_json, overrides_json, rows, dst, capacity, out_len)` | Returns, one line per row of `rows`, whether the rig under the overrides has that effect on (`rowOn` of `core/switches.js`). |
| `lensed_focus_for_depth(rig_json, depth_mm, out_focus_mm)` | Returns the focus distance from the first surface vertex that focuses a rig on a depth measured from the plate camera center. |
| `lensed_frame_focal(rig_json, out_efl_mm, out_focus_mm, out_plate_mm)` | Returns the lens's x z section efl focused at infinity, its focus focal length, and the plate camera's horizontal focal length. |
| `lensed_frame_sensor_height(rig_json, cols, rows, out_height_mm)` | Returns the sensor height a host's frame of cols by rows pixels sets on a rig document (Sensor size). |
| `lensed_lens_squeeze(rig_json, out_squeeze)` | Returns the nominal squeeze of a rig document's lens (Sensor size). |
| `lensed_lens_library(dir, dst, capacity, out_len)` | Lists the rigs of a lens folder, one line per rig, path and label separated by a tab, in the order of the Nuke node's Lens menu. |
| `lensed_lens_menu(builtin_dir, dst, capacity, out_len)` | Lists the lenses of the installed lens packs and the user lens folder, one line per lens: reference, label, and file separated by tabs (`docs/PACKS.md`). |
| `lensed_lens_resolve(builtin_dir, reference, dst, capacity, out_len)` | Returns the file a lens reference names; a pack that is not installed is `LENSED_NOT_FOUND` with the message of `docs/PACKS.md`. |
| `lensed_scene_set_frame(engine, frame)` | Sets the frame number that seeds the sensor noise and grain, sets each source's flicker gain, and evaluates the rig's animated values (`docs/schema/animation.md`). |
| `lensed_scene_set_inputs(engine, json)` | Sets the host's inputs by name, such as `{"focalLength": 50, "focusDistance": 2000, "fNumber": 2.8}`, which the rig's input channels read. |
| `lensed_scene_load_packed(engine, path)` | Draws a packed scene file in place of the built scene until a scene input changes. |
| `lensed_render(engine, view)` | Packs the scene when an input changed, draws it once, and reads back the view's layers; returns the last render's layers when nothing changed (Render cache). |
| `lensed_scene_focus_for_depth(engine, depth_mm, out_focus_mm)` | Returns the focus distance from the first surface vertex that focuses the engine's rig on a depth from the plate camera center. |
| `lensed_scene_rig_warnings(engine, dst, capacity, out_len)` | Returns the rig warnings of the rig the engine renders with, one per line: unknown fields and a focus clamped to the closest focus (`docs/schema/motion.md`). |
| `lensed_layer_names(engine, dst, capacity, out_len)` | Returns the names of the layers of the last render, one per line. |
| `lensed_layer_get(engine, name, out_width, out_height, out_channels, dst, capacity)` | Returns one layer as RGB floats, rows top first; null `dst` asks for the size. |
| `lensed_layers_release(engine)` | Drops the layers of the last render. |

`LENSED_ABI_VERSION` is 13.

| Status | Value |
|---|---|
| `LENSED_OK` | 0 |
| `LENSED_ERROR` | 1 |
| `LENSED_INVALID_ARGUMENT` | 2 |
| `LENSED_NO_SCENE` | 3 |
| `LENSED_NOT_FOUND` | 4 |
| `LENSED_BUFFER_TOO_SMALL` | 5 |
| `LENSED_PANIC` | 6 |
| `LENSED_CANCELLED` | 7 |

### Registry layers and view rows

| List | Names, in order |
|---|---|
| Registry layers | `primary`, `ghosts`, `barrel`, `starburst`, `glare`, `contamination`, `edgeScatter`, `bloom`, `halation`, `dust`, `plate`, `response`, `noise`, `grain` |
| View rows, layer switches | `lensBlur`, `primary`, `ghosts`, `barrel`, `starburst`, `glare`, `contamination`, `edgeScatter`, `bloom`, `halation`, `dust`, `noise`, `grain` |
| View rows, section switches | `hood`, `sensorResponse` |

| Layer mix | The composite takes the layer |
|---|---|
| `light` | times its gain and 2^exposure |
| `difference` | times its gain |
| `plate` | times its gain |
| `mask` | as a multiplier of the rest |
| `none` | not at all |

- A view row that can switch its sections on sets them to whether it is shown, and makes a section the rig document leaves to its defaults.
- `contamination`, `edgeScatter`, `noise`, `grain`, and `sensorResponse` only switch off what the rig has on.
- `lensed_scene_set_view_rows` with `null` clears the rows.

### Engine and rig

- `LensedEngineOptions.kernels_dir` names the `kernels/` folder; null takes the search of `engine/lensed-gpu/README.md`.
- `LensedEngineOptions.force_f16` nonzero accumulates in float16 layers.
- `lensed_scene_patch_rig` with `"null"` removes the patch.
- `lensed_scene_set_rig_overrides` with `null` or `{}` removes the overrides.
- Overrides the rig cannot read (a field of the wrong type) are an error that keeps the overrides set before.
- Ranges of overrides are not checked, as for a rig document.
- `lensed_scene_set_plate` with null data clears the plate.
- `lensed_scene_set_depth_plate` with null `rgba` clears the depth layers. Their RGB is converted from `colorspace` to the working space, and the edge depths are filled as for a scene's `inputs.depth`.

### Emitters

| `LensedEmitter` field | Value |
|---|---|
| `dir` | unit direction toward the source in the camera frame |
| `distance_mm` | distance in mm; 0, negative, or infinite for a parallel bundle |
| `radiance` | linear radiance in the rig's working space |
| `angular_radius` | radians; 0 takes the solid angle of one sensor pixel |

- `lensed_scene_add_manual_source` adds a disk of `radius_px` pixels around continuous pixel (x, y) of the frame, x right and y down, of linear plate value (r, g, b) in the rig's working space (`lensed_core::sources::plate_pixel_emitter`). Its direction is the one whose direct path image lands on the pixel (`lensed_pack::optics::image_direction`, `imageDirection` in `core/starburst.js`). It keeps the tracked emitters and names the source `manual:<index>` for its flicker.
- `lensed_scene_extract_emitters` runs `emittersFromLuminance` of `core/sources.js`, ported in `lensed-core`. `threshold >= 0` replaces `sources.threshold`. Nonzero `track` runs the tracker (Tracking below).

### Scene lights

A scene lights document is the dict of `lights_and_camera` in `host/py/lensed_host/usd.py` as JSON (`docs/INPUTS.md`, USD scenes).

- `lensed_scene_set_scene_lights` maps the lights with `lensed_core::scene_lights` against the engine's rig, as `POST /api/usd/emitters` does.
- The pack moves each scene light so its direct path image lands where the scene's camera puts it while the plate keeps the frame's geometry (`docs/schema/sources.md`, Placement on the plate).
- `sources.usd.lights` selects and scales the lights, and `sources.usd.includeDome` includes dome lights.
- An authored `metersPerUnit` replaces `camera.sceneUnitToMm`.
- `out_count` receives the number of emitters set or added.
- Invalid JSON, a scene without a camera, or a light missing a field its type needs is `LENSED_INVALID_ARGUMENT`. No rig set is `LENSED_ERROR`.
- `lensed_scene_add_scene_lights` drops an emitter already set that lies within `sources.track.matchRadiusDeg` beyond the disk of a scene light (`mergeSceneSources` in `core/sources.js`, `merge_scene_sources` in lensed-core).
- `lensed_scene_lights_camera` returns a focal length of 0 for a camera without one, and `LENSED_NOT_FOUND` without a camera or aperture.
- `lensed_focus_for_depth` takes the rig document before normalization, so a `sensor.z` of `"auto"` moves with the focus; the plate camera keeps its distance in front of the sensor plane (`docs/schema/depthoffield.md`, Plate). A depth that is not finite or not positive gives 1e9.
- `lensed_frame_focal` takes the rig document before normalization, at 550 nm in the horizontal section. The focus focal length is the lateral magnification at the focus distance times that distance from the plate camera center. A frame point x mm from the center sees an object on the plane in focus at the direction of slope x over the focus focal length. A focus at or past 1e8 mm gives the efl at that focus. The efl is the x z section's. The plate focal length is the plate camera's horizontal one, `depthOfField.plateFocalMm`, else the efl (`frame_focal` in `engine/lensed-pack/src/stages/depth_of_field.rs`).
- The OpenFX bundle exports these, `lensed_frame_sensor_height`, and `lensed_lens_squeeze` as `LensedFocusForDepth`, `LensedFrameFocal`, `LensedFrameSensorHeight`, and `LensedLensSqueeze` for the Nuke node, which calls them through ctypes.

| `camera.fit`, `focal_mm` | `lensed_scene_camera_sensor_width` returns |
|---|---|
| `camera`, above 0 | the aperture times the rig's across image scale for a source at `sources.assumedDistanceMm` (`lensed_core::sensor::image_scale`, the across efl at infinity focus with `sensor.focusPlane` `"paraxial"`) over `focal_mm` |
| `physical`, or `focal_mm` 0 | the aperture over the lens's nominal squeeze |

The function is `cameraSensorWidth` of `core/sensor.js`.

### Sensor size

`lensed_scene_set_sensor_size` sets `sensor.height` from `sensor.width` and the frame (`frame_sensor_height` in lensed-core, `frameSensorHeight` in `core/sensor.js`, as the app does for a loaded plate):

| `sources.plateSqueeze` | `sensor.height` |
|---|---|
| `desqueezed` | `sensor.width * rows / cols * squeeze` |
| `squeezed` | `sensor.width * rows / cols` |

- The squeeze is the lens's nominal squeeze (`nominal_squeeze`): `lens.squeeze`, the squeeze the lens is sold and desqueezed at, else the squeeze of its prescription at its zoom position without focus travel (`docs/schema/sensor.md`, lens.squeeze), and 1 for a spherical lens.
- The sensor height does not change with the focus distance.
- A rig file whose `sensor.height` holds that value renders the same frame in a plugin and in `lensed render`.
- A rig with `lens.squeeze` 2 gets `sensor.width * rows / cols * 2` whatever its prescription traces to (1.946 for one 2x lens).

### Render and layers

| `LensedView` field | Value |
|---|---|
| `exposure` | stops on the light layers of the composite |
| `use_rig_exposure` | nonzero takes `render.exposure` of the rig |
| `per_ghost` | nonzero also reads back one `ghost_<id>` layer per enabled ghost |
| `gains`, `gain_count` | gains of named layers in the composite; a layer not listed has gain 1 |
| `cancel`, `cancel_user` | a callback polled between steps and between the depth of field stage's units of GPU work (`docs/ENGINE.md`, Cancel); nonzero cancels with `LENSED_CANCELLED`, and the render stops asking |
| `layers`, `layer_count` | names of the layers to read back: `beauty`, `composite`, or registry layers |

- With no names every layer is read back.
- `composite` reads the registry layers whose gain is not 0.
- A layer not read back is `LENSED_NOT_FOUND` to `lensed_layer_get`.
- `lensed_layer_get` returns `beauty` (the engine's beauty frame), `composite`, every registry layer the scene produces, and `ghost_<id>` per enabled ghost when the view asks for them.
- Every layer comes back at the sensor resolution. Layers at the ghost resolution are upsampled bilinearly with texel centers at (i + 0.5) / size and clamp to edge, as the EXR export of `lensed render` and `host/py/lensed_host/exr.py` do.
- Pixel values are those of `docs/ENGINE.md`.

`composite` is built from the layers with the view's gains `g` (1 for a layer not listed) and `e` the exposure in stops:

composite = (2^e (g_primary primary + g_ghosts ghosts + g_barrel barrel + g_starburst starburst + g_glare glare + g_contamination contamination + g_edgeScatter edgeScatter + g_bloom bloom + g_halation halation) + g_plate plate) (1 + g_dust (dust - 1)) + g_response response + g_noise noise + g_grain grain

- This is the sum of `docs/ENGINE.md` (Layers).
- With unit gains and no plate it equals the beauty frame.
- `response`, `noise`, and `grain` come from the sensor response of the sum the composite adds them to: the plate at `g_plate`, and the primary, ghost, and pattern layers at `2^e`. With the light layer gains at 1 the composite equals the response image at every exposure.
- The response sum does not take the light layer gains: a `g` other than 1 on a light layer changes the composite but not the response.
- In relensed mode (`render.primarySource` "relensed") the plate is in the primary layer, and the plate term is left out.

### Color

The plate is linear in one of `LENSED_COLORSPACE_LINEAR_REC709` (0), `LENSED_COLORSPACE_ACESCG` (1), and `LENSED_COLORSPACE_ACES2065_1` (2).

- The plate is converted to the rig's working space (`render.colorspace`) with the matrices of the plate reader (`lensed_pack::plate::conversion_matrix`: primaries to primaries with a Bradford adaptation between white points, Lam 1985).
- Every layer but the dust gain comes back converted to the plate's space.
- Without a plate, layers come back in linear Rec. 709.

### Tracking

The tracker is `core/track.js` (`docs/TRACKING.md`), ported to `lensed-core::track` and replayed against its fixtures: motion prediction, the shared camera motion search, merging, re-entry, the fade, and the field reach cutoff.

- With `track` nonzero, `lensed_scene_extract_emitters` matches the new detections to the tracked sources of the frame before (`lensed_scene_set_frame`) by the smallest angle within `sources.track.matchRadiusDeg`.
- A source that found no match is carried along its motion for up to `sources.track.maxCarryFrames` frames and dims after `sources.track.fadeStartFrames`.
- The engine keeps the tracker's state for every frame it tracked, keyed by the plate it was tracked on.
- A frame tracked again on the same plate gives the same sources. A frame tracked on a different plate drops the frames after it.
- A change of the rig's sources section, the threshold, or the frame size clears every tracked frame.
- A host that renders a frame with frames missing before it tracks each of them first (`lensed_scene_track_latest_before`); every frame then gives the same sources in any render order.
- With `sources.track.backward`, the backward pass of `trackSequence` (`core/track.js`, `lensed_core::track::track_sequence`) runs from the last frame of the source down. `lensed_scene_track_backward` steps it, and a tracked extraction adds the sources it carries back to that frame (`backward_extras`).
- `lensed_scene_track_clear` is for a change of earlier frames of the source: a frame's key covers its own plate only.
- `lensed_scene_tracked_sources` gives each source's plate pixel position (also off the plate), image radius, pixel motion per frame, carried frames, and fade.
- Only the emitter driven layers are carried. Light the engine draws from the plate's own pixels (bloom of the plate, the plate layer) follows the plate.

### Rig fields

The rig field calls are the model of the Nuke node's tabs (`plugins/nuke/lensed_rig.py`), for a host panel that edits rig fields as rig overrides. They take no engine.

- `rig_json` is the raw rig file and `overrides_json` the rig overrides. Null or empty text is an empty document.
- `lensed_rig_field_values` writes `null` for a path with no value. A null override counts as none. The section defaults are those of `defaults` in `plugins/nuke/lensed_rig_data.json`: the barrel, its throat, the hood, and the default rig's sections.
- `lensed_rig_overrides_merge` writes compact JSON with sorted keys, or "" when no override is left.
- A line of `rows` for `lensed_rig_rows_on` is `key`, kind, switches, and components, separated by tabs, the paths separated by spaces; the answer is `true` or `false`.

| Kind of `lensed_rig_rows_on` | On when the normalized rig |
|---|---|
| `any` | has a switch on |
| `walls` | draws walls |
| `edgeScatter` | scatters at a rim or a wall (`edgeScatterActive` of `core/edgescatter.js`) |
| `components` | has no switch off and a component on |
| `finish` | names an edge finish other than `none` on the lens, a surface, the barrel, or a wall, read before normalization |

| Patch to `lensed_rig_overrides_merge` | Overrides |
|---|---|
| a field | set to the patch's value; an array is one field |
| a null field | removed, with every object it leaves empty |
| a field under `lens.barrel`, with a rig file that lists `lens.walls` | also `lens.walls` null |
| `lens.barrel.throat.enabled` true | also each throat field that neither the overrides nor the rig file set, at the barrel's value |
| `sensor.focusDistanceMm`, with a `sensor.z` that is a number | also `sensor.z` `"auto"` |

- `lensed_lens_library` lists every JSON file under the folder that parses as an object with a `lens` key.
- A rig under `p2p/` or `anamorphic-patents/` is left out when a file of the same name is in `patents/anamorphic/` or `patents/photo/`, or when a rig elsewhere has the same `meta.source` and `name`.
- Rigs are sorted by category (Spherical, Zoom, Fisheye, Anamorphic), focal length, and name. A label is `<category>  |  <name>` without brackets, braces, or backslashes, as `library()` of `plugins/nuke/lensed_nuke.py` gives it.

### Packing and readback

- An engine keeps a `lensed_pack::PackCache` (`engine/lensed-pack/src/incremental.rs`) across renders. A new plate, new emitters, or a new frame number repack only what they change.
- The field table, the starburst texture, the glare kernel, the contamination model, and the lens blur atlas are reused while the rig holds.
- `pack_incremental` returns the bytes `pack_scene` returns for the same scene.
- Layers at the ghost resolution are upsampled on the CPU, with the rows split across the available cores.
- Two draws of one scene differ in the last bits, on one engine as on two: the live cells of the trace (`cullCells` in `kernels/ghost_quads.wgsl`) and the bloom tiles (`kernels/sensor.wgsl`) are listed through atomic counters, so the order of the additive blends that sum them varies. In rare pixels this moves a sensor noise or grain sample to the next quantum (5e-4 in the gate scene).
- A draw after the first on an engine leaves out the meshes that drew nothing in the draw before (the mesh skip of `engine/lensed-gpu/src/trace.rs`), which also moves its sums in the last bits.

| Two composites of the gate scene `many` (12 emitters, noise and grain off), RTX 4080 SUPER, 2026-12-01 | Largest difference over the peak |
|---|---|
| Engines of their own, first and second draws, median of 120 pairs | 5.3e-5 |
| Engines of their own, first and second draws, largest of 120 pairs | 8.6e-5 |
| Pool of two engines shared with five other sessions from threads, against the nearest of 16 own draws, largest of 16 | 3.8e-5 |

`cargo run --release -p lensed-ffi --example bench -- [rig] [width] [height] [frames] [layer]` times one plugin frame by stage through the ABI, with a plate whose second disc moves every frame. `LENSED_BENCH_ALL=1` reads back every layer.

Medians over 11 frames on an Apple M5 Max (Metal) at 1920 by 1080 with `lenses/dgauss.50mm.json`:

| | composite | beauty |
|---|---|---|
| plate, extraction | 4.4 ms | 4.4 ms |
| `lensed_render` | 39.0 ms | 17.1 ms |
| frame | 43.9 ms | 21.6 ms |

### Render cache

- A render whose scene inputs, plate color space, and view equal those of the engine's last render returns at once with that render's layers, which are bit for bit those of the last draw.
- The scene inputs compared are the rig after the host's sensor size, the emitters, the plate's values (through a count that changes with any value or the size), the depth plate's values after its unit, inverse flag, and color space are applied (with its size and layer count), the frame number, the texture folder, the draft setting (`Session::set_draft`), and the packed scene's source record.
- Inputs set again to the values of the scene the engine holds (a host that sets every input before each render) do not repack or upload the scene.
- A packed scene file (`lensed_scene_load_packed`) always draws again. Released layers, a new memory policy, and a failed render draw again.

### Memory

| Flag of `lensed_engine_set_memory_policy` | Value | Does |
|---|---|---|
| `LENSED_MEMORY_KEEP_REQUESTED_LAYERS` | 1 | Keeps only the layers the view names (and the per ghost layers it asks for), not the layers a composite was summed from. |
| `LENSED_MEMORY_RELEASE_READBACK` | 2 | Destroys the engine's readback pack and staging buffers after each render. |

- The default, 0, keeps every layer read back and the readback buffers until the next render.
- `lensed_layer_names` and `lensed_layer_get` see only the layers the policy keeps.

`lensed_engine_set_memory_share` sets the GPU memory budget of the engine (`docs/RENDERING.md`, Budget) as a share of the adapter's memory.

| Item | Value |
|---|---|
| Default | 0.7 (`HostKind::Plugin`) |
| Range | `LENSED_MEMORY_SHARE_MIN` 0.05 to `LENSED_MEMORY_SHARE_MAX` 1; the plugins' GPU memory share parameter 0.2 to 0.9 |
| Pooled engine | each GPU engine of the pool takes the share over the pool's number of engines, of the engine it renders for |
| Override | `LENSED_GPU_BUDGET` |

- A new share plans the scene the GPU engine holds again at the next render: the cuts, and with them the cached layers, follow the new plan, and nothing is drawn again for it.
- A scene that no longer fits is refused at that render with the budget's message, and a refused frame renders once a share fits it.
- The share changes no picture.

### Engine pool

`lensed_engine_create_pooled` makes an engine whose inputs, pack cache, tracker, and layers are its own, and which renders on one of the GPU engines of its process's pool, one pool per kernels folder and float16 choice (`engine/lensed-session/src/pool.rs`).

| Item | Value |
|---|---|
| GPU engines per pool | `LENSED_ENGINES`, 1 to 64; 2 when unset or out of range |
| Slot a render takes | the free slot this engine rendered on last, else a new slot while the pool has fewer than its engines, else the free slot returned longest ago |
| All slots in use | the render waits for one |
| Scene on a slot another engine used | packed (incrementally) and uploaded again |
| Render whose answer is held (Render cache) | takes no slot |

- wgpu reports no adapter memory, so the default number of engines is fixed.
- A render runs inside out of memory and validation error scopes. When the GPU runs out of memory, the slot's engine and the engines of the free slots are dropped and the render runs once more; a second failure returns `LENSED_ERROR` with a message naming `LENSED_ENGINES`. A validation error without one panics, as on an engine of its own.
- A render that panics drops its slot's GPU engine.
- `lensed_engine_release_gpu` on a pooled engine drops every GPU engine of the pool that no render holds.
- A grid, cell, density, or Jacobian buffer of the trace is made again at the size a scene needs when it holds more than 4 times that size and more than 64 MiB (`SHRINK_FACTOR` and `SHRINK_BYTES` in `engine/lensed-gpu/src/trace.rs`).

`lensed_ofx_testhost --many <bundle> <instances> <width> <height> <rig files> <out dir>` renders that many instances of the OpenFX plugin in one process, one at a time, each on its own plate of three discs and one of eight library lenses in turn, three times each.

1280 by 720 plates, one process rendering one instance at a time, RTX 4080 SUPER, 2026-12-01; with one engine per instance the plugin stops at 10 instances under an 11 GB limit on dedicated GPU memory, and with the pool it renders 50:

| Instances | Engines | Cold render | Unchanged render | Render with a new exposure | Peak dedicated GPU memory | Peak private memory |
|---|---|---|---|---|---|---|
| 10 | one per instance | 5.7 s | 1.05 s | 1.00 s | 10.2 GB | 13.7 GB |
| 10 | pool of 2 | 5.1 s | 0.16 s | 1.11 s | 3.2 GB | 5.0 GB |
| 50 | pool of 1 | 21.2 s | 0.79 s | 5.19 s | 2.4 GB | 9.4 GB |
| 50 | pool of 2 | 22.1 s | 0.82 s | 5.52 s | 3.2 GB | 10.4 GB |
| 50 | pool of 4 | 21.5 s | 0.76 s | 5.23 s | 5.1 GB | 12.2 GB |

- Pooled renders match renders on engines of their own in all but the last bits: the outputs of 10 instances differ from those of 10 instances with one engine each by at most 5.7e-8 of their peak.
- With one instance rendering at a time, the number of engines changes no render time; more engines serve hosts that render instances at the same time.

Locks, in the order a thread takes them: the host's lock of an instance, the engine's session lock (`LensedEngine`), the pool's state, an engine slot's lock. The pool's state is held only to pick or return a slot and to drop the engines of free slots, never during a render or a wait for a slot.

### Threads and failures

- One engine is used by one thread at a time. Separate engines may render at the same time on the shared device.
- A wait for the GPU waits for the engine's own submissions (`Gpu::wait_own`), not for other engines' work on the device.
- Engines on one device share their shader modules, bind group layouts, pipeline layouts, and pipelines, each keyed by everything its descriptor holds (`Made` in `engine/lensed-gpu/src/gpu.rs`). A device with other options (float16 layers) has its own.
- A device whose lost callback fired is not handed to a new engine. A session whose engine is on a lost device makes a new engine at its next render and uploads its scene.
- Every call catches panics. After `LENSED_PANIC` the engine refuses further calls and must be destroyed.

### Tests

`cargo test -p lensed-ffi` checks:

- The beauty sum of the Double Gauss with the gate's test emitter against the engine's draw of the gate scene `lensed_pack::pack_scene` packs (the `lensed render --packed` path) and, when `lensed` is built, against `lensed render --packed --stats`, within 1e-4 relative.
- The composite against the beauty frame, the gains, extraction from the gate's window plate, errors, and cancellation.
- That `lensed_scene_set_scene_lights` sets the emitters `lensed_core::scene_lights` maps from the `every-type` case of `engine/lensed-core/tests/fixtures/scene_lights.json`, and draws as the same emitters set with `lensed_scene_set_emitters`.
- That reads of layer subsets match a read of every layer.
- That an engine that packed earlier frames draws a frame as an engine that draws it first does.
- That tracking gives each frame the same sources in any render order, forward and backward.

`cargo test -p lensed-ffi --test rig_fields` checks the rig field calls: that the section defaults equal `defaults` of `plugins/nuke/lensed_rig_data.json` for every path of the field table and the presets, the order of override, rig file, and default, the merge rules, the depth of field quality (the panel data's rungs against `DEPTH_OF_FIELD_RUNGS` of lensed-core, the values shown against `normalize_rig_value` of the merged rig, a rung chosen, custom chosen, and a field edited by hand), and the lens library's order and labels.

`cargo test -p lensed-ffi --test lens_refs` checks `lensed_lens_menu` and `lensed_lens_resolve` on the fixture pack in a temporary user folder: the menu line, a reference, an alias, a refused reference, and the missing pack message.

`host/py/tests/test_nuke_dof_quality.py` checks the same quality rules in the Nuke node's `lensed_rig.py`, with the values shown against `normalizeRig` of `core/rig.js`.

`engine/lensed-ffi/tests/c/lensed_test.c` is the same render in C against `lensed.h`, linked to the dynamic library, compared with `lensed render --rig --emitter --stats` of the same rig and emitter.

## OpenFX plugin

`plugins/ofx/src/lensed_ofx.cpp`, with `lensed_ofx_params.cpp`, `lensed_ofx_render.cpp`, and `lensed_ofx_overlay.cpp` beside it, implements one image effect, "Lensed", in the Filter context, on the OpenFX C API.

| Item | Value |
|---|---|
| Identifier | `org.lensed.lens` |
| Version | 0.1 |
| Grouping | Filter |
| Headers | vendored in `plugins/ofx/third_party/openfx` (BSD 3-Clause), from the `include/` folder of the AcademySoftwareFoundation/openfx repository |
| Engine | the static library of `lensed-ffi` |

`ofxGPURender.h` is not vendored, and the plugin spells its GPU render property names itself.

### Render

For each frame the plugin:

1. Fetches the whole source image, decoded to linear when Colorspace is a display encoding.
2. Sets the rig overrides, the rig file, and the rig patch; a Rig file that cannot be read is replaced by the file Lens reference resolves to (`lensed_lens_resolve`), and a pack that is not installed fails the render with "Lensed: " and the message of `docs/PACKS.md`.
3. Sets the view rows from the Layers rows (Layers rows below).
4. Sets the sensor size to the source size, and the frame number to the render time rounded.
5. Tracks the frames the tracker is missing, when Track sources is on.
6. Sets the plate, with rows flipped from the OpenFX bottom first order.
7. Sets the emitters of the Sources choice and adds the manual source.
8. Renders with `LensedView.layers` naming only the chosen output.
9. Writes that output into the render window, encoded back when Colorspace is a display encoding.

- The plate copy, of the rendered frame and of every frame the tracker reads, takes NaN and negative infinity as 0 and positive infinity as 65504, the largest finite half float, before any decode.
- The rig file is read on every render and sent to the engine when its path or text changes.
- The instance frees its copies of the plate and the output once the engine holds its own; the engine keeps only the output layer and releases its readback buffers after each render (`LENSED_MEMORY_KEEP_REQUESTED_LAYERS` and `LENSED_MEMORY_RELEASE_READBACK`).
- The output's alpha is the source alpha in the composite and 1 for the other outputs.

| Property | Declared |
|---|---|
| Pixel depth | float only; a byte or short image posts an error and returns `kOfxStatErrUnsupported` |
| Components | RGBA and RGB |
| OpenGL, CUDA, OpenCL, Metal render | unsupported; the host hands the plugin CPU images and the engine draws on its own wgpu device |
| Render thread safety | `kOfxImageEffectRenderInstanceSafe` |
| Host frame threading | off |
| Tiles | 0, on the descriptor and on the instance |
| Multiple resolutions | 0 |
| Temporal clip access | 1, on the effect and the source clip |
| Sequential render | 0 |
| Frame varying | 1 (`kOfxImageEffectFrameVarying`) |
| Overlay | `kOfxImageEffectPluginPropOverlayInteractV1` |

- Each instance holds one pooled engine behind a mutex, created at its first render (Engine pool); the GPU engines of the process are the pool's, `LENSED_ENGINES` of them.
- Purge caches (`kOfxActionPurgeCaches`) calls `lensed_engine_release_gpu` and frees the instance's buffers; the engine keeps its inputs, pack cache, and tracker history.
- The region of interest of the source is its whole region of definition, and so is that of each depth layer clip.
- The optional clips FG, MG, and BG take the RGBA of the depth layers, and FGDepth, MGDepth, and BGDepth (labeled FG depth, MG depth, BG depth) their depth in the first channel; a layer is read when both its clips are connected, all at the size of the nearest one, and handed over with `lensed_scene_set_depth_plate` when they differ from the layers the engine holds. With Use depth off and no layer read, the stage images the Source clip at Flat depth (mm) (`docs/schema/depthoffield.md`, Flat plate).
- OpenFX 1.4 carries tile support on the instance, and the reference host library (HostSupport) defaults the instance's value to 1. Alchemist's host reads the instance.
- The host's `abort` is polled before the render, between the engine's steps (through the view's cancel callback), and before the output is written. An aborted render returns `kOfxStatFailed` with no message.
- An error posts a persistent message (message suite V2, else V1) and returns a failure status. A successful render clears it.
- A successful render posts its warnings as one persistent warning in place of clearing the message, and writes each to the log: a plate that gives 64 sources or more (`kManySources`), with the count and the threshold; Depth of field Enabled with Use depth on and no depth layer connected; Focus point without a depth layer or over a point no layer covers; and each rig warning of `lensed_scene_rig_warnings` (unknown fields, a focus clamped to the closest focus, `docs/schema/motion.md`).
- The focus of a frame follows Focus from: the rig's Focus distance (mm), Focus (mm), the distance `lensed_scene_focus_for_depth` gives for Focus depth (mm), or for the depth under Focus point read as the app's focus picker reads it (`docs/schema/depthoffield.md`, Focus picker). It is patched as `sensor.focusDistanceMm` with `sensor.z` `"auto"`.
- The frame f-number above 0 is patched as `iris.fNumber`, and the frame zoom at 0 and above as `lens.zoom.position` for a rig file with `lens.zoom`, each kept to its field's valid range, at the render's frame.
- Frames may come in any order. Calls to one instance are serialized by its lock.
- The overlay draws the tracked sources of the last tracked render at the viewer's time in OpenGL: amber on the plate, blue past its edge, violet carried with its motion over 8 frames and its carried frame count, dimmer as it fades.

Frames read while tracking:

- The plugin asks for the frames before the one rendered, and with Backward those after it (`kOfxImageEffectActionGetFramesNeeded`), and reads only those the tracker is missing.
- It reads at most Carry frames and 10 more before the rendered frame. With Backward it reads at least as many after it and fewer than twice as many. Both stop at the ends of the source.
- A frame with the same pixels as the one read before it, such as each frame of a still, is not extracted again.
- On a source longer than that, a frame rendered out of order numbers its tracks from the first frame read, so the flicker of a source can differ from a render in order.
- Rendered in order, each frame reads only itself.
- The first frame rendered out of order reads the frames before it once, and every frame after that reads none.
- With Backward, the plugin reads and steps the frames from the one before the earliest the pass holds, or from the last frame read, down to the frame rendered.

| Frame of a 48 frame 1080p plate in Nuke | Time |
|---|---|
| Frame 30, rendered first | 18 s |
| A frame in order | 1.5 s |

### Parameters

The parameters are arranged as the Lensed node's panel in Nuke (`docs/NUKE.md`). Lens and Reset to lens come first, then a group per tab of the node with a group per section.

| Group | Name | Holds | Open |
|---|---|---|---|
| Lensed | `tab_lensed` | Lens, Focus, Look, Sources, Layers | yes |
| Lens | `section_lens` | Rig file, Hood, Sensor response, f-number, Zoom, Squeeze | yes |
| Focus | `section_focus` | Focus from, Focus (mm), Focus depth (mm), Focus point | yes |
| Look | `section_look` | Exposure, Output, Ghost resolution, GPU memory share | yes |
| Sources | `section_sources` | Sources, Threshold, Gain, Add manual source, Track sources, Show tracks, Position, Brightness, Size | yes |
| Layers | `layersGroup` | the layer rows in the Nuke node's order, then the hidden Switch sections, Rows version, and Fractions placed | yes |
| Sources | `tab_sources` | Input, Depth layers, 3D scene, Tracking, Detection, Scene lights | no |
| Input | `section_input` | Plate, Colorspace | no |
| Depth layers | `section_depth` | Depth unit, Inverse depth | no |
| 3D scene | `section_3d_scene` | Scene lights, Camera aperture, Camera focal length, Scene unit, Lens fit | no |
| Tracking | `trackGroup` | Retrack and the tracking parameters | no |
| Barrel and hood | `tab_lens` | Barrel preset, then the Barrel, Mount throat, Hood, Rims, and Edge scatter sections | no |
| Flare | `tab_flare` | Flare tint and Flare tint color, then the Iris, Ghosts, Starburst, Glare, Lens blur, Focus, Depth of field, and Render sections | no |
| Contamination | `tab_contamination` | Preset, then Contamination settings | no |
| Sensor | `tab_sensor` | the Sensor, Active area, Reflection, Bloom, Halation, Noise, Grain, Highlights, Filter and mosaic, and Sensor dust sections | no |
| Flicker | `flickerGroup` | the flicker parameters | no |

f-number (`rig_iris_fNumber`) and Zoom (`rig_lens_zoom_position`, 0 to 1) are the rig fields of the Lensed tab, in the Lens group. Zoom is enabled only while the rig file has `lens.zoom`, an edit of it on another lens changes nothing, and the render leaves out a zoom position from the rig overrides for a rig file without `lens.zoom` (`merge_rig` of `engine/lensed-session/src/session.rs`).

Squeeze (`lensSqueeze`) under them shows the nominal squeeze of the rig file's lens (`lensed_lens_squeeze`, Sensor size), which sets the sensor height of a desqueezed plate; it does not edit, is not saved, and its label and tooltip are those of the Nuke node's Squeeze.

A rig field section's group is `section_<tab>_<section>`, lower case with spaces as underscores, such as `section_barrel_and_hood_mount_throat`, and starts closed. Every label is 22 characters or fewer.

| Label | Name | Type | Default | Range | Does |
|---|---|---|---|---|---|
| Lens | `lens` | choice | the default rig's entry | the bundle's lens library (`lensed_lens_library`), the lenses of the installed lens packs and the user lens folder (`lensed_lens_menu`), then Custom rig file... | Sets Rig file to a lens of the library. |
| Reset to lens | `resetToLens` | button | | | Clears the rig overrides. |
| Rig file | `rigFile` | string, file path | `Contents/Resources/lenses/dgauss.50mm.json` of the bundle | | Names the rig document; a new instance opens the lens of the first look (First look of a new instance). |
| Rig overrides | `rigOverrides` | string, hidden | empty | | Holds a JSON merge patch of rig fields on top of the rig file. |
| Lens reference | `lensRef` | string, hidden | empty | | Holds the lens reference of Rig file (`docs/PACKS.md`, References): the path under the lens library, or a pack or user reference. |
| Colorspace | `colorspace` | choice | Linear Rec. 709 | Linear Rec. 709, ACEScg, ACES2065-1, sRGB, Rec. 709 (BT.1886) | Sets the color space of the source clip and of the output. |
| Focus from | `focusFrom` | choice | Rig | Rig, Distance, Depth, Point | Sets the focus source. Rig: Focus distance (mm) of the rig. Distance: Focus (mm). Depth: Focus depth (mm). Point: the depth under Focus point. |
| Focus (mm) | `focusDistance` | double, animates | 3000 | 0.000001 to 1e9, slider 100 to 100000 | Sets the focus distance from the first surface vertex while Focus from is Distance. |
| Focus depth (mm) | `focusDepth` | double, animates | 3000 | 0.000001 to 1e9, slider 100 to 100000 | Focuses on this depth from the plate camera center while Focus from is Depth. |
| Focus point | `focusPoint` | 2D double, animates | the frame center, a normalized default | | Sets Focus distance (mm) to the depth under the point; drag it in the Viewer. |
| Depth unit | `depthUnit` | choice | m | mm, cm, m, in, ft | Sets the unit of the depth clips. |
| Inverse depth | `depthInverse` | boolean | off | | Reads the depth clips as 1 / depth. |
| Threshold | `threshold` | double | 1 | 0 to 1e9, slider 0 to 20 | Replaces `sources.threshold` for extraction. |
| Gain | `sourceGain` | double | 1 | 0 to 1e9, slider 0 to 100 | Multiplies the radiance of the plate's sources (`sources.gain`). |
| Track sources | `track` | boolean | off | | Tracks the plate's sources from frame to frame and carries a source that leaves the plate. |
| Show tracks | `showTracks` | boolean | on | | Draws the tracked sources in the viewer. |
| Retrack | `retrack` | button | | | Forgets the tracked frames. |
| Track epoch | `trackEpoch` | integer, hidden | 0 | | Counts Retrack presses. |
| Tracked sources file | `trackFile` | string, file path, hidden | empty | | Names a JSON file each tracked render writes the carried sources of its frame to. |
| Sources | `sources` | choice | Manual | Plate, 3D, Manual, Plate + 3D | Chooses where the emitters come from; Manual set by the user also switches Add manual source on. |
| Scene lights | `sceneLights` | string, file path mode | empty | | Holds a 3D scene's camera and lights at the render frame as JSON. |
| Scene light selection | `sceneLightSelection` | string, hidden | empty | | Holds JSON `{lightPath: {enabled, gain}}` patched into `sources.usd.lights`. |
| Camera aperture | `cameraAperture` | double | 0 | 0 to 1000, slider 0 to 100, mm | Sets the horizontal aperture of a 3D camera when the scene lights have no camera. |
| Camera focal length | `cameraFocal` | double | 0 | 0 to 100000, slider 0 to 300, mm | Sets the focal length of a 3D camera when the scene lights have no camera. |
| Plate | `plateSqueeze` | choice | Auto | Auto, Spherical or desqueezed, Squeezed anamorphic | Sets `sources.plateSqueeze`. |
| Scene unit | `sceneUnit` | double | 0 | 0 to 1e6, slider 0 to 1000, mm per unit | Sets `camera.sceneUnitToMm` for a stage that does not author `metersPerUnit`. |
| Lens fit | `cameraFit` | choice | Fit to camera | Fit to camera, Physical | Sets `camera.fit` when the camera aperture is above 0. |
| Add manual source | `light` | boolean | on | | Adds the manual source to the sources of any Sources choice. |
| Position | `lightPosition` | 2D double | 0.68, 0.62 of the frame, a normalized default | | Sets the center of the manual source's disk in canonical coordinates, pixels from the bottom left. |
| Brightness | `lightBrightness` | double | 200000 | 0 to 1e9, slider 0 to 400000 | Sets the radiance of the manual source, the pixel value of its disk, linear, in the rig's working space. |
| Size | `lightSize` | double | 3 | 0.5 to 1000, slider 0.5 to 50, pixels | Sets the radius of the manual source's disk. |
| Exposure | `exposure` | double | 0 | -20 to 20, slider -5 to 5, stops | Sets the stops on the light layers of the composite. |
| Flare tint | `flareTint` | boolean | off | | Multiplies the ghosts, barrel, starburst, glare, contamination, and edge scatter layers by the color (`render.flareTint`). |
| Flare tint color | `flareTintColor` | RGB | 1, 1, 1 | | Sets the color of the flare tint. |
| Ghost resolution | `ghostScale` | double | 0 | 0 to 1 | Sets `render.ghostScale`. |
| GPU memory share | `memoryShare` | double | 0.7 | 0.2 to 0.9, does not animate | Sets the share of GPU memory the Lensed engines may use; a higher value keeps more cached between edits and leaves less for the host. |
| Output | `output` | choice | Composite | Composite, Beauty, each registry layer | Chooses what the effect outputs. |
| `<Row>` | `<row>Enable` | boolean | on | | Switches the effect on or off in the rig (Layers rows below). |
| Plate, Response | `plateEnable`, `responseEnable` | boolean | on | | Includes the layer in the composite. |
| `<Layer>` gain | `<layer>Gain` | double | 1 | 0 to 1e6, slider 0 to 4 | Multiplies the registry layer in the composite. |
| Lens blur, Hood | `lensBlurEnable`, `hoodEnable` | boolean | off | | Switches the effect on or off in the rig. |
| Sensor response | `sensorResponseEnable` | boolean | on | | Switches the sensor response (OLPF, mosaic, highlights) on or off in the rig. |
| Switch sections | `viewRows` | boolean, hidden | off | | Holds the value of a saved project, read once by the conversion of its rows. |
| Rows version | `rowsVersion` | integer, hidden | 0 | | Holds 1 once the rows are converted. |
| Fractions placed | `fractionsPlaced` | boolean, hidden | off | | Holds on once Position and Focus point are placed in canonical pixels or kept. |
| Frame f-number | `frameFNumber` | double, hidden, animates | 0 | 0 to 1e6 | Sets the f-number at each frame over the rig's `iris.fNumber`; 0 keeps the rig's. |
| Frame zoom | `frameZoom` | double, hidden, animates | -1 | -1 to 1 | Sets the zoom position at each frame over the rig's `lens.zoom.position`; below 0 keeps the rig's. |
| Barrel preset | `barrelPreset` | choice | the default rig's match | the barrel presets of `core/barrels.js`, then custom | Sets the barrel's fields and the Barrel row to a preset. |
| Preset | `contaminationPreset` | choice | the default rig's match | the presets of `core/contaminationpresets.js`, then custom | Sets the contamination fields of both elements and the Contamination row to a preset. |

| Colorspace | Plate to the engine | Output |
|---|---|---|
| Linear Rec. 709, ACEScg, ACES2065-1 | as it is, in that space | in that space |
| sRGB | decoded with the sRGB curve (IEC 61966-2-1) to linear Rec. 709 | encoded with the inverse curve |
| Rec. 709 (BT.1886) | decoded with a 2.4 power (ITU-R BT.1886, black level 0) to linear Rec. 709 | encoded with the inverse power |

- Position and Focus point have a default in fractions of the frame (`kOfxParamCoordinatesNormalised`). While Fractions placed is off, create instance, instance changed, and sync private data set a position that holds its fraction (within 1e-6, so a host that keeps the default as a float matches) to canonical pixels of the project size and offset, else of the source clip's region of definition at its first frame.
- A position with keys, or with any value but its fraction (a host that converts the default, such as Nuke, or a user's value), keeps its value. Fractions placed turns on once each position is placed or kept; with no project size and no source region, or a set the host refuses, it stays off and the next of those actions tries again. A position at its fraction after that is a user's value and stays.
- The debug log names each position placed or kept with the values read, at 17 significant digits.
- The curves continue above 1 with the same formula, and negative values pass through, so nothing is clamped.
- Extraction, the tracker's earlier and later frames, and the composite read the decoded plate. Threshold and the manual source's brightness are linear values.

#### Rig fields

Each rig field of the Nuke node's tabs is a parameter named as the node's knob (`rig_<rig path, dots as underscores>`, such as `rig_iris_fNumber`), with the knob's label and tooltip. `plugins/ofx/src/lensed_fields.inc` holds them, written by `tools/nuke_panel_data.mjs` from `panel` of `plugins/nuke/lensed_rig_data.json`. `tests/nukepanel.test.js` fails when the file is out of date.

| Field kind | Parameter |
|---|---|
| float | double, slider the knob's range, hard range the rig schema's `limits` times the unit factor |
| integer | integer, ranges as for float |
| boolean | boolean |
| choice | choice of the knob's options, labeled as on the node (Flare output and Plate effects output show Full, 1/2, 1/4, and 1/8) |
| `sensor.halation.tint` | RGB |
| `sensor.grain.radiusUm` | 3D double |

- The fields that are a number or automatic (Barrel radius (mm), Opening (mm), Sensor z (mm), and the active area's Width (mm) and Height (mm)) and Field samples (two integers) have no parameter and are edited on the Nuke node or in the app (`docs/NUKE.md`, Rig overrides).
- The fields do not animate. A field's default is its value in the bundle's default rig.
- Focus (mm) with Focus from on Distance, Frame f-number, and Frame zoom are the parameters that render a focus distance, an f-number, and a zoom position per frame.
- The parameters are a view of the rig file under the rig overrides, as the node's tabs are. The render reads only Rig file and Rig overrides.

| Change | The plugin |
|---|---|
| a field, by the user | merges the field into Rig overrides (`lensed_rig_overrides_merge`), unless it is the value the rig renders with |
| a contamination component switched on, by the user | also sets `contamination.enabled` and Contamination on |
| Quality set to a rung, by the user | removes the overrides of the fields the rung sets, so they show and render the rung's values |
| Quality set to custom, by the user | sets the fields a rung sets to the values they showed, as overrides |
| a field a rung sets, by the user, while Quality names a rung | also sets Quality to custom and the other fields the rung sets to the rung's values |
| a Depth of field field, by the user, on a rig file without a `depthOfField` section | also sets Quality to the quality shown, unless the overrides name one |
| Rig file, Rig overrides, or Lens | sets every field, Lens, Lens reference, and the two preset choices to the rig (`lensed_rig_field_values`); a Rig file that cannot be read is first set to the file Lens reference resolves to |
| Lens, by the user | sets Rig file to that lens; Custom rig file... keeps it |
| Reset to lens | clears Rig overrides |
| sync private data (`kOfxActionSyncPrivateData`) | sets every field, Lens, and the two preset choices to the rig |
| Barrel preset, by the user | merges the preset's barrel fields and `lens.barrel.enabled`, and sets Barrel to its switch |
| Depth of field Enabled switched on, by the user | also merges `depthOfField.fill` and `depthOfField.compensateVignetting` true, and leaves `depthOfField.compensateDistortion` as it is |
| a Layers row, by the user | writes its effect's switches (Layers rows below) |
| Preset, by the user | merges the preset's fields of both elements and `contamination.enabled`, and sets Contamination to whether the preset draws anything |

- "By the user" is an instance changed action with the reason `kOfxChangeUserEdited`. The plugin ignores the actions its own sets raise.
- After a sync, Sensor response shows on while OLPF, Mosaic, or Highlight rolloff is on, and Contamination while `contamination.enabled` and a component are on.
- A preset choice shows custom when the rig matches no preset.
- The fields a rung sets are Mode, Band (px), Node spacing (px), Pupil samples, Max conv radius (px), Exact threshold, and Exact blur (px) (`docs/schema/depthoffield.md`, Quality). While Quality names a rung they show its values (`lensed_rig_field_values`).
- The Quality rules are those of `lensed_rig_overrides_merge`, which the Nuke node's `lensed_rig.py` follows.

#### Layers rows

Each row of Layers but Plate and Response is its effect's switch in the rig, the rows of `ROW_SWITCHES` in `core/switches.js`. The render sends every row as a view row (`lensed_scene_set_view_rows`), and a row that is off also sends its layer's gain as 0.

| Row switched by the user | Rig overrides it merges |
|---|---|
| on, over a rig that has the effect off (`lensed_rig_rows_on`) | the row's switches true, its `ROW_ON` fields, `lens.edgeFinish` `inked` for Edge scatter while the rig names no edge finish, and the wear level `used` for Contamination while no component is on |
| off | each of the row's switches that is on, set false |

- The tables come from `core/switches.js` through `tools/nuke_panel_data.mjs`: `kRowSwitches`, `kRowsOnQuery`, `kRowOnFields`, `kEdgeScatterFinish`, and `kContaminationWearPatch` (the wear level `used` at condition seed 0, `applyWear` of `core/conditionpresets.js`).
- Sensor response switches `sensor.olpf.enabled`, `sensor.mosaic.enabled`, and `sensor.highlights.enabled` together; Contamination switches `contamination.enabled`.

An instance whose Rows version is 0 has its rows converted once, on create instance, else at its next instance changed or sync private data action; a user's own edit in that action keeps its value. Until then the render sends the rows as the conversion sets them.

| Switch sections | Row | Converted Enable |
|---|---|---|
| off | a row with a layer | Enable and the rig's own |
| off | Lens blur, Hood, Sensor response | the rig's own |
| on | Contamination, Edge scatter, Noise, Grain, Sensor response | Enable and the rig's own |
| on | any other row | Enable |

- "The rig's own" is `lensed_rig_rows_on` of the rig file under the rig overrides.
- Sensor response or Contamination converted off over a rig that has it on writes its switches off.
- The conversion sets Rows version to 1. An instance whose Switch sections is off, with no rig overrides, Sources on Manual, and Add manual source on then gets the first look: each row of `FIRST_LOOK.rowsOn` (Sensor response) is switched on as by the user.

| First look of a new instance | Value |
|---|---|
| Rig file | `FIRST_LOOK.lens` under the lens library (`kFirstLookLens`, the Canon FD50mm f/1.2L), set before the rows are converted while Rig file holds its default and the file exists; Rig file's default (`kDefaultRig`, `dgauss.50mm.json`) otherwise |
| Rows | the rig's own, then Sensor response on |
| Sources | Manual, Add manual source on |
| Position | `FIRST_LOOK.manualFrame` of the frame from its bottom left (0.68, 0.62) |
| Size | `FIRST_LOOK.manualSizePx` (3 pixels) |
| Brightness | the scene schema's manual intensity (200000) |
| Threshold, Max sources | unchanged |

The tracking and flicker parameters are `kTrackParams` and `kFlickerParams` of `plugins/ofx/src/lensed_fields.inc` (`TRACK_PARAMS` and `FLICKER_PARAMS` of `plugins/ae/src/fields.rs`), written by `tools/nuke_panel_data.mjs` from `panel.trackParams` and `panel.flickerParams` of `plugins/nuke/lensed_rig_data.json`, the table the Nuke node's knobs read.

- A default is the default rig's value.
- A valid range is the rig schema's (`limits` of `lensed_rig_data.json`), the same in every host. A bound the schema leaves open is 1e10 for a double and 2147483647 for an integer, and a double the schema requires above 0 starts at 0.000001.
- The slider range lies inside the valid range.

Tracking group (`trackGroup`), patched into `sources.track`:

| Label | Name | Rig field | Type | Default | Valid range | Slider |
|---|---|---|---|---|---|---|
| Carry frames | `trackCarryFrames` | `maxCarryFrames` | integer | 240 | 0 to 2147483647 | 0 to 480 |
| Fade after | `trackFadeStart` | `fadeStartFrames` | integer | 240 | 0 to 2147483647 | 0 to 480 |
| Match radius | `trackMatchRadius` | `matchRadiusDeg` | double | 1 | 0.000001 to 1e10 | 0.1 to 10 |
| Damping | `trackDamping` | `damping` | double | 0 | 0 to 1 | 0 to 1 |
| Backward | `trackBackward` | `backward` | boolean | on | | |
| Camera motion | `trackCameraMotion` | `cameraMotion` | boolean | on | | |
| Motion search | `trackMotionSearch` | `motionSearchDeg` | double | 15 | 0.000001 to 90 | 1 to 45 |

Flicker group (`flickerGroup`), patched into the rig's `flicker` section on every render:

| Label | Name | Rig field | Type | Default | Valid range | Slider |
|---|---|---|---|---|---|---|
| Flicker | `flickerEnabled` | `enabled` | boolean | off | | |
| Frame rate | `flickerFps` | `fps` | double | 24 | 0.000001 to 1e10 | 1 to 120 |
| Shutter angle | `flickerShutter` | `shutterAngle` | double | 180 | 0.000001 to 360 | 1 to 360 |
| Mains | `flickerMains` | `mains.amount` | double | 0 | 0 to 1 | 0 to 1 |
| Line frequency | `flickerLineHz` | `mains.lineHz` | choice | 60 Hz | 50 Hz, 60 Hz | |
| Organic | `flickerOrganic` | `organic.amount` | double | 0 | 0 to 1 | 0 to 1 |
| Organic speed | `flickerOrganicSpeed` | `organic.speedHz` | double | 2 | 0.000001 to 1e10 | 0.1 to 20 |
| Twinkle | `flickerTwinkle` | `twinkle.amount` | double | 0 | 0 to 1 | 0 to 1 |
| Twinkle speed | `flickerTwinkleSpeed` | `twinkle.speedHz` | double | 10 | 0.000001 to 1e10 | 1 to 50 |
| Variation | `flickerVariation` | `variation` | double | 1 | 0 to 1 | 0 to 1 |
| Seed | `flickerSeed` | `seed` | integer | 0 | 0 to 2147483647 | 0 to 1000 |

Hidden parameters that take no part in a render: `plateSources`, `moreLightsGroup`, `light2` to `light16` with their position, brightness, and size, and `rig_depthOfField_gatherSamples` (Gather samples, integer, default 32), which a saved project may set.

| Sources | Emitters |
|---|---|
| Plate | extracted from the plate, tracked when Track sources is on |
| 3D | the lights in Scene lights, mapped by `lensed_scene_set_scene_lights`; empty gives no emitters |
| Manual | the manual source alone |
| Plate + 3D | the plate's emitters and the lights in Scene lights, added by `lensed_scene_add_scene_lights` |

| Output | Holds |
|---|---|
| Composite | the enabled layers at their gains over the plate |
| Beauty | the composite without the plate |
| A registry layer | that layer alone at its gain and the exposure, as it adds to the composite, whether or not it is enabled; Response, Noise, and Grain come from the sum the composite adds them to, plate included |

- The dust map is output as it is.
- A layer whose section is off is output as the composite takes it: black, or 1 for the dust map.
- A disabled layer has gain 0 in the composite.

Rig patch (`lensed_scene_patch_rig`):

- Ghost scale 0 keeps the rig's value. Other values are clamped to [1/16, 1].
- Scene unit 0 keeps the rig's value.
- A camera aperture of 0 keeps the rig's `sensor.width`. Above 0, `sensor.width` is the result of `lensed_scene_camera_sensor_width`.
- The plugin reads the camera of the scene lights at each frame (`lensed_scene_lights_camera`). Camera aperture and Camera focal length apply only when the scene lights have no camera.
- The plugin patches `camera.fit` into the rig before it asks for the sensor width.
- Plate on Auto takes a source clip of pixel aspect above 1.01 as squeezed, and any other as desqueezed.
- A negative flare tint channel is taken as 0.

Manual source:

- It is a disk of its size around its position at its brightness (`lensed_scene_add_manual_source`, `platePixelEmitter` in `core/sources.js`), added after the plate's tracked sources.
- It draws its flares and not a disk of its own, and the composite uses the plate.

Host behavior the parameters depend on:

- Nuke evaluates a TCL expression in a file path mode string at each render frame and passes other strings as they are. Scene lights is a file path mode string, and Scene light selection is a plain string.
- Retrack counts its press in `trackEpoch`, and the host renders again.

### Bundle

```
lensed.ofx.bundle/
  Contents/
    Info.plist                (macOS)
    _CodeSignature/           (macOS)
    Win64/lensed.ofx          (Windows)
    MacOS/lensed.ofx          (macOS, arm64)
    Linux-x86-64/lensed.ofx   (Linux)
    Resources/kernels/*.wgsl
    Resources/lenses/
    Resources/python/usd.py
    Resources/python/lenslib.py
    Resources/org.lensed.lens.png, .svg
    Resources/OpenFX-LICENSE.txt
```

- The architecture folders are those of the OpenFX Programming Reference (Installation Location). One build writes the folder of its platform.
- `Resources/lenses` holds the lens files of the repository, without the stored gallery previews, which no host reads, and without the collection folders a working copy links (`plugins/ofx/cmake/copy_lenses.cmake`). `plugins/ofx/test.ps1` and `test.sh` fail when the bundle holds a lens file the repository does not track.
- The plugin finds `Resources` from the path of its own binary (`GetModuleFileNameW` on Windows, `dladdr` elsewhere) and passes `Resources/kernels` to the engine.
- The binary exports these symbols, and the symbols of the Rust static library and of the C++ runtime stay inside it:

| Platform | Exported |
|---|---|
| Windows | `OfxGetPlugin`, `OfxGetNumberOfPlugins`, `LensedFocusForDepth`, `LensedFrameFocal`, `LensedFrameSensorHeight`, `LensedLensSqueeze`, `LensedLastError` |
| Linux | the same seven, listed in `plugins/ofx/cmake/lensed_ofx.map` |
| macOS | `OfxGetPlugin`, `OfxGetNumberOfPlugins` |

- On Linux the binary links the C++ and GCC runtimes statically and needs only the libraries of glibc, 2.28 or later in the release files; the overlay finds its OpenGL functions at run time in the OpenGL library the host has loaded, and draws nothing without one.
- On macOS the engine draws on Metal.
- The macOS bundle is signed ad hoc and not notarized. macOS does not load a bundle that carries the quarantine attribute a browser gives a download.
- The engine compiles WGSL for DirectX 12 with DXC (`engine/lensed-gpu/README.md`, Backend). When `LENSED_DXC` is unset and `Contents/Win64/dxcompiler.dll` exists, the plugin sets `LENSED_DXC` to it at load.
- The plugin hands the host forward slash paths.
- `Resources/python/lenslib.py` is `host/py/lensed_host/lenslib.py`, which the Nuke panel lists lens packs with (`docs/NUKE.md`).
- The Lens choice lists the lens packs installed when the host loaded the plugin.

### Plugin folders

| Platform | Folder OpenFX hosts search for `*.ofx.bundle` (OpenFX Programming Reference, Installation Location) |
|---|---|
| Windows | `C:\Program Files\Common Files\OFX\Plugins` |
| macOS | `/Library/OFX/Plugins` |
| Linux | `/usr/OFX/Plugins` |

| Host | Also searches |
|---|---|
| Nuke | every folder listed in `OFX_PLUGIN_PATH` |
| DaVinci Resolve | every folder listed in `OFX_PLUGIN_PATH` |
| Natron | `OFX_PLUGIN_PATH`, and the extra OpenFX plugin folders listed in its preferences (Plug-ins) |

### Building and testing

`plugins/ofx/CMakeLists.txt` builds the bundle and the test host from the static library of `lensed-ffi`, with the system libraries `cargo rustc -p lensed-ffi --release --lib -- --print native-static-libs` names for the platform.

`plugins/ofx/test.ps1` (Windows) and `plugins/ofx/test.sh` (macOS and Linux) run the whole check:

1. `cargo build --release -p lensed-ffi -p lensed-cli` and the `reference` example of `lensed-ffi`.
2. The C test, built with `cl.exe` or `cc`, against `lensed render --rig --emitter --stats` of the gate rig with its test emitter.
3. The bundle and the test host, built with CMake.
4. The test host (`plugins/ofx/testhost/testhost.cpp`).

The test host is a minimal OpenFX host:

- It loads the bundle, calls `OfxGetPlugin`, and drives load, describe, describe in context, create instance, regions of interest, and render on a 960 by 640 float frame with two bright discs.
- The `reference` example writes the frame and the scene document that renders it.
- It compares the beauty output with `lensed render` of that scene document within 1e-4 relative.
- It checks the composite against the beauty frame plus the plate, layer outputs and the layer enables, tracking of a disc that disappears, rejection of byte and short images, cancellation, and that every fetched image is released.
- It checks that Focus (mm) keyed at two frames with Focus from on Distance, and Frame f-number keyed at two frames, render a different picture at each key and write each frame's value to the log, and that Frame zoom keyed on a rig file without `lens.zoom` changes nothing.
- It checks that a fresh instance of a host that hands the normalized defaults over unconverted starts its manual source at 0.68, 0.62 and Focus point at 0.5, 0.5 of the frame in pixels, rendering as the same position typed in pixels, and that a converted default and a saved project with Fractions placed on keep their positions.
- It checks the placement of the defaults without rendering (`--placement <bundle dir>` runs these checks alone): a host that holds them as floats, a host with no frame size at create instance that reports a project at a later instance changed or sync private data, the source clip's region of definition with no project size, a position other than its fraction, and a position set to its fraction after the placement.
- It checks the rig field parameters: each field of `lensed_fields.inc` with its label, tooltip, and section; a fresh instance showing its default rig; a user edit of the f-number becoming an override that changes the render; a new rig file moving the fields not edited; Reset to lens; the barrel and contamination presets and custom; and the Lens choice setting Rig file.
- It checks that a lens reference whose pack is not installed and a lens the library lacks fail the render with their messages and write their log lines.
- It checks that a plate encoded with sRGB and with BT.1886 gives, decoded, the beauty and ghosts sums of its linear original within 1e-4 relative, that a plate with infinite and NaN pixels renders with the infinite pixels as a source of 65504, and that every label is 22 characters or fewer.

`lensed_ofx_testhost --job <bundle> <job file>` runs the directives of a job file on one instance, one per line: the Source clip and the depth layer clips from raw float files, parameters and choices, the render scale, and renders whose outputs it writes as raw float files, or which it expects to fail with a message. The directives are listed at `job` in `plugins/ofx/testhost/testhost.cpp`.

With the `LENSED_OFX_LOG` environment variable naming a file, the plugin appends one line to it per render (time, frame, source size, threshold, the tracked and carried sources with the three largest, the frames read for tracking, the sum of the output, and the time taken), one per render with depth layers (their number and size, the source size, the depth unit, and Inverse depth), one per render with a focus not the rig's (`focus frame <frame>: from <Focus from>, depth <mm> mm, focus <mm> mm`), one per render with a frame f-number or zoom (`animated frame <frame>: f-number <n>, zoom <z>`), one per position a new instance places (`placed <parameter> at <x> <y> of a project of <w> by <h>`), per overlay draw, and per changed parameter with its change reason.
A render whose rig file does not read writes one line per cause, worded as the After Effects Warnings rows:

| Cause | Line |
|---|---|
| a lens reference whose pack is not installed | `failed frame <frame>: No pack: <id>`, then `failed frame <frame>: Missing lens: <file>` |
| a rig file not on this machine, or a lens reference that does not resolve | `failed frame <frame>: Missing lens: <file>` |
| a rig file on this machine that cannot be read | `failed frame <frame>: Unreadable rig: <file>` |

`<file>` is the lens reference's file name, or the rig file's without a reference, without its folder and `.json`.
The test host's main run sets it to `ofx_log.txt` beside its synthetic frame when it is not set.

## Host checks

### Natron

Checked headless in Natron 2.5 on Windows (`NatronRenderer.exe`) and in Natron 2.5.0 on Linux x86-64 (`NatronRenderer` of the portable build from Natron's GitHub releases, under Xvfb, on Ubuntu 26.04 in WSL2). `plugins/ofx/natron/` holds the script and fixtures (`plugins/ofx/natron/README.md`).

With `OFX_PLUGIN_PATH` set to the parent of `lensed.ofx.bundle` (`plugins/ofx/build/cmake`), NatronRenderer finds the bundle at startup and logs:

```
OpenFX: loading org.lensed.lens v0.1
```

`plugins/ofx/natron/render_frame.py`, run with `NatronRenderer -t render_frame.py`, builds `Read (fr.inria.openfx.ReadOIIO) -> Lensed (org.lensed.lens) -> Write (fr.inria.openfx.WriteOIIO)`, sets every lensed parameter from an environment variable, and renders one frame per `app.render` call.

Beauty, with `fixtures/discs.exr` (two bright discs, 960 by 540), the rig `lenses/dgauss.50mm.json`, threshold 4, output "Beauty":

```
LENSED_RIG=lenses\dgauss.50mm.json LENSED_PLATE=fixtures\discs.exr LENSED_OUT=out\beauty.exr LENSED_THRESHOLD=4 LENSED_OUTPUT=1 ^
NatronRenderer.exe -t plugins\ofx\natron\render_frame.py
```

```
LENSED_RIG=lenses/dgauss.50mm.json LENSED_PLATE=plugins/ofx/natron/fixtures/discs.exr LENSED_OUT=out/beauty.exr \
LENSED_THRESHOLD=4 LENSED_OUTPUT=1 OFX_PLUGIN_PATH=plugins/ofx/build/cmake xvfb-run -a NatronRenderer -t plugins/ofx/natron/render_frame.py
```

compared with `lensed render fixtures/discs.lensedscene.json --stats` on the same adapter:

| Platform | Adapter | Natron sum | Natron peak | `lensed render` sum | `lensed render` peak | Relative difference, sum | Relative difference, peak |
|---|---|---|---|---|---|---|---|
| Windows (2026-10-10) | Vulkan | 631.1940307617188 | 0.6181640625 | 631.1942632560726 | 0.6183285713195801 | 3.7e-7 | 2.7e-4 |
| Linux (2026-11-13) | dozen | 808.9328571472629 | 2.516669988632202 | 808.9325371490536 | 2.5165977478027344 | 4.0e-7 | 2.9e-5 |
| Linux (2026-11-13) | lavapipe | 809.3426337668857 | 2.5291731357574463 | 809.3427271216747 | 2.529169797897339 | 1.2e-7 | 1.3e-6 |

- The scene document carries the sensor size the plugin sets from the source clip (36 by 20.25 mm at 960 by 540) and the threshold parameter.
- The Windows rows are of the rig, the engine, and the scene document of their date, and their Natron output is a half float EXR (WriteOIIO's bit depth on auto); the Linux rows write 32 bit float.
- The plate has no alpha channel, and Natron's `ReadOIIO` reports it opaque.
- Natron's project pixel aspect ratio defaults to 1.

Ghosts layer, same plate and rig, output "ghosts" (960 by 540 from Natron, 240 by 135 from `lensed render --layers ghosts`):

| Platform | Adapter | Natron sum | `lensed render` sum | `lensed render` sum times 16 | Relative difference |
|---|---|---|---|---|---|
| Windows (2026-10-10) | Vulkan | 5.145168781280518 | 0.3215736796362196 | 5.1451788741795136 | 2.0e-6 |
| Linux (2026-11-13) | dozen | 12.086481614850925 | 0.7554051019280337 | 12.086481630848539 | 1.3e-9 |
| Linux (2026-11-13) | lavapipe | 12.086127060677256 | 0.7553829424674063 | 12.086127079478501 | 1.6e-9 |

Bilinear upsampling with texel centers at `(i + 0.5) / size` preserves the average pixel value, and the two sums relate by the pixel count ratio, (960 × 540) / (240 × 135) = 16.

Tracking, with `plugins/ofx/natron/fixtures/discs_track/` (the discs plate with its second disc moving right 16 pixels per frame, frames 1007 to 1027; at 1027 it is past the right edge), ghosts layer, sums:

| Platform | Adapter | Rig | 1026 tracked | 1026 untracked | 1027 tracked | 1027 untracked |
|---|---|---|---|---|---|---|
| Windows (2026-10-10) | Vulkan | `lenses/dgauss.50mm.json` | 16.15592384338379 | 16.1988582611084 | 15.923644065856934 | 14.338235855102539 |
| Linux (2026-11-13) | dozen | `lenses/dgauss.50mm.json` | 9.194611546413967 | 9.220884898292269 | 9.05330503685201 | 8.093630443412152 |
| Linux (2026-11-13) | lavapipe | `lenses/dgauss.50mm.json` | 9.194362716025324 | 9.220653655509352 | 9.053102154551055 | 8.093424065418148 |
| Linux (2026-11-13) | dozen | `plugins/ofx/build/discs_rig.json` | 9.370051670698473 | | 9.222029415321117 | 8.236916343683191 |

- Tracked is `LENSED_TRACK=1`, untracked `LENSED_TRACK=0`.
- The tracked run draws the second disc's ghosts at frame 1027, carried at its last direction and radiance.
- `plugins/ofx/test.sh` writes `discs_rig.json`, the Double Gauss with `ghosts.minEnergy` 0, and on Linux with dozen `plugins/ofx/testhost/testhost.cpp` prints "last visible 9.370052, carried 9.222029, untracked 8.236916" for that rig, the same plate, and the same step.
- On Windows the test host printed "last visible 16.155863, carried 15.923628, untracked 14.338078" for the plate, step, and rig of that date.

On Linux:

| Vulkan adapter on WSL2 | Driver | Device |
|---|---|---|
| lavapipe | Mesa 26.0.8 llvmpipe (`libvulkan_lvp.so`, Ubuntu's `mesa-vulkan-drivers`) | the CPU |
| dozen | Mesa 26.0.8 Vulkan on Direct3D 12 (`libvulkan_dzn.so`, built from Mesa's source; Ubuntu's packages do not have it) | NVIDIA GeForce RTX 4080 SUPER, through WSL's `libd3d12.so` |

- wgpu hides a Vulkan adapter whose conformance version is 0, as dozen's is, unless `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1` is set.
- With dozen as the only Vulkan driver and that variable unset, wgpu falls back to its GL backend (llvmpipe), and the render fails: `In Device::create_render_pipeline, label = 'compositeLinear'`, `Format Rgba32Float is not renderable`.
- With Ubuntu's drivers and no variables set, the engine takes lavapipe.
- The bundle, built with GCC 15.2, loads in the portable Natron with the system `libstdc++.so.6`.
- The beauty sums of the two adapters differ by 5.1e-4, of which the starburst layer differs by 1.7e-3 and the ghosts layer by 2.9e-5.

| Render on Linux, measured while other builds ran on the machine (24 cores) | lavapipe | dozen |
|---|---|---|
| NatronRenderer, start to exit, beauty frame | 4.4 s | 7.4 s |
| First plugin render of a process (pack, kernels, render) | 3.8 to 4.1 s | 4.9 to 6.5 s |
| A later tracked frame, 960 by 640, ghosts layer | 2.7 to 4.8 s | 0.9 to 1.9 s |
| `lensed render fixtures/discs.lensedscene.json`, all layers | 4.0 s | 7.3 s |
| `plugins/ofx/test.sh --skip-build`, all checks passed | 1289 s | 505 s |

Natron behavior:

- A ranged `app.render(writer, 1007, 1027)` calls the plugin out of order (times arrived as 1007, 1009, 1008, 1011, 1010, ...), also with `--setting noRenderThreads=1` and `--setting useThreadPool=0`.
- `NatronRenderer -t script.py` drops to an interactive Python prompt after the script. With stdin closed the process crashes on exit (an access violation on Windows, SIGSEGV on Linux), also for a `Read -> Write` graph with no lensed node. The output file is written before that.
- `render_frame.py` calls `os._exit(0)` after rendering. A caller checks the output file, not NatronRenderer's exit code. On Linux the process then exits with 0.
- WriteOIIO's bit depth (`bitDepth`) defaults to auto, which writes a half float EXR; `render_frame.py` sets it to `32f`.
- Without `-t`, and without `-w` or `-o` on the command line, NatronRenderer renders every Write node again over the project's default frame range (1 to 250), which fails with `The process cannot access the file because it is being used by another process`.
- Natron's render time is in frames.
- On the Windows check machine Natron used the Vulkan adapter, and DXC was not exercised.

### Alchemist

Alchemist (github.com/alchemist-editor/native) loads OpenFX plugins through its own host process, `AlchemistOfxHost`, built on HostSupport, and installs them as extensions of kind `ofx_pack` from signed registries. The plugin has no code of its own for it.

| The host offers | |
|---|---|
| Contexts | Filter |
| Components | RGBA |
| Depths | byte and float |
| Images | a CPU image per render |
| GPU render suites | none |
| Overlays | none |

Checked with Alchemist's host on macOS (arm64):

- Discovery finds `org.lensed.lens`.
- An instance reports no tiles.
- Three float RGBA frames of a 512 by 288 plate with one bright disc render with lit pixels away from the source.
- The host reads `kOfxImageEffectInstancePropSequentialRender` and reports it, and was not seen to reorder frames.

`plugins/ofx/alchemist/extension.json` is the extension manifest: namespace `lensed`, slug `lens`, kind `ofx_pack`, the version, the capabilities shown in Alchemist's consent dialog, and the bundle folder.

`plugins/ofx/alchemist/package.py <bundle> <zip>` writes the archive Alchemist installs and prints its size and SHA-256:

```
extension.json
THIRD_PARTY_NOTICES.txt
lensed.ofx.bundle/...
```

- `THIRD_PARTY_NOTICES.txt` holds the OpenFX license and the license files of every crate `lensed-ffi` links on the target, from `cargo tree` and `cargo metadata`. The script names the crates that ship no license file.
- One archive holds one platform's binary.

Alchemist installs signed items only, from a registry the user adds or from its built in registry:

- The registry index is a JSON file at an HTTPS URL: the namespace, the SHA-256 of an Ed25519 public key, and one signed envelope per item.
- An item names the namespace, slug, kind, version, title, publisher, description, platform (`macos`, `windows`, `linux`), architecture (`aarch64`, `x86_64`), minimum Alchemist version, the archive's HTTPS URL, size, SHA-256, dependencies, and the capabilities of `extension.json`.
- The version of an item and of `extension.json` must be equal, and the capabilities must be the same set.
- Alchemist's repository has the tools that write items, sign indexes, and write the descriptor a user imports (`scripts/extension-kit.mjs release-item` and `registry-descriptor`, `scripts/extension-registry.mjs generate`), and the schemas (`docs/schemas/`).
- Alchemist's unsigned `@local` registry (developer mode) installs an archive with no signing: `node scripts/extension-kit.mjs deploy <zip> --local-registry <dir>` in Alchemist's repository.

### Nuke

Checked in Nuke 17.0v4 on Windows.

- Nuke evaluates a file parameter as TCL, where a backslash starts an escape. A backslash path in the rig file default crashes Nuke 17 on the first render.
- Nuke 17.0 loads its own `msvcp140.dll` 14.36. The plugin builds with `_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR`.
- Nuke stops rendering a node that holds an error message, and a change made from Python or by an expression sends no instance changed action. The plugin clears its error on instance changed and on is identity, which Nuke calls before each render it asks for, and the render posts the error again if it still fails.
- Nuke cancels a render when a knob changes, which fails the source fetch. The plugin then returns without posting an error, unless the input is not connected.
- Nuke delivers an earlier frame of the source only when the plugin reads it.
- The instance data holds a shared pointer, and a render that is running keeps the engine alive when the host destroys the effect during a knob change.
- An engine that reports a panic is destroyed and made again on the next render.

| On a 1024 by 1024 plate with 45 sources | Time |
|---|---|
| A view change (exposure, a layer gain, the output layer) on the same frame | 0.13 s |
| A new frame | about 0.6 s |

### Resolve

Checked in DaVinci Resolve 21.2 on Windows, on the Color, Edit and Fusion pages, with `LENSED_OFX_LOG` set.

- Resolve reads `OFX_PLUGIN_PATH` and lists the plugin under Filter in the effects library.
- On the Edit page it is under Open FX, Filters, and it is applied by dragging it onto a clip or by double clicking it with the clip selected; its parameters are in the Inspector's Open FX tab.
- On the Fusion page it is a node, found in the Select Tool dialog (Shift and Space), and its parameters are in the Inspector's Controls tab.
- The Fusion page reports a clip's frame range one frame past its last frame, and does not deliver that frame; the backward pass tracks without it.
- Reopening a project restores the rig fields and the rig overrides, and the Lens choice follows the rig file.
- It shows a parameter group as a collapsible section, nested groups included, and cuts a label off after about 22 characters.
- It shows a file path string parameter as a text field with no file browser, so Lens is the way to choose a lens there.
- It hands a 2D parameter's normalized default over as the fractions themselves, such as 0.68, 0.62 for Position, and shows typed values as pixels; the plugin places the fractions in pixels until Fractions placed is on (Parameters).
- It hands the plugin float images on the CPU, in the timeline's color space; Colorspace says which.
- A pixel above the largest half float arrives as infinity, which the plugin reads as 65504.
- A video clip reports its frame range, 0 to its last frame, and a render's time is the clip's frame. Before and after the clip Resolve delivers its first and last frame.
- A still reports 0 to 1440000, and a render's time is its place on the timeline. Every frame is the still.
- Resolve delivers every frame of a video clip the plugin reads, before and after the render frame, so tracking and its backward pass run as in Nuke.
- On an adjustment clip, and on the Edit page for a clip with a Fusion composition, Resolve delivers the rendered frame and black for most others, so sources are found but not carried.
- The overlay draws in the viewer's Open FX Overlay mode.
- A parameter edit arrives as `OfxChangeUserEdited` and a value the plugin sets as `OfxChangePluginEdited`.
- Resolve makes separate instances for the viewer and for its thumbnails (92 by 46 and 288 by 162 pixels), each with its own engine and its own tracker.
- Resolve does not cancel a render in progress, and renders every request it has queued.
- A render error shows as an Open FX Error dialog, and the plugin's message is in Resolve's log.

| Check | Clip | Result |
|---|---|---|
| Lens | 1920 by 1080 EXR sequence | choosing a lens sets Rig file and changes the render |
| A field edit (f-number 2 to 8) | 1920 by 1080 EXR sequence | `rigOverrides` changes and the render changes |
| Colorspace sRGB | sRGB encoded ProRes clip with a clipped sun | the sun is the largest source at threshold 0.9 |
| Tracking | 120 frames whose sun leaves the frame at frame 26 | seen through frame 24, carried at frames 28 and 30, the flare still drawn |
| The Edit page | 240 frame sRGB ProRes clip | applied, the Inspector's edits change the render, tracking gives 19 sources with 1 carried |
| Playback | the same clip on the Edit page | every frame renders in turn, at the render's own speed |
| A Deliver render | frames 0 to 5 of the same clip, QuickTime H.264 | 6 frames rendered in order, each tracked, written in 2 minutes 12 seconds |
| The Fusion page | the same clip | applied as a node, the Inspector's edits change the render, tracking gives 19 sources with 2 carried |

| Render | Time |
|---|---|
| The first tracked frame of a 240 frame clip of 1920 by 1080 EXRs, Backward on | 17 to 20 s |
| The first tracked frame of a 120 frame clip | 5 s |
| A later frame of a tracked clip | 0.4 to 1.4 s |
| A frame with 512 sources, measured with `lensed render` on the same plate | 89 s |

### Not checked

- A color managed Resolve project, and Resolve's Cut and Fairlight pages.
- Source images whose bounds do not start at the origin (overscan, crops) and proxy render scales, which change the sensor size.
- The persistent message display and the abort behavior of Natron. `plugins/ofx/testhost/testhost.cpp` covers both through its own host.
- The out of memory retry of the engine pool on a real out of memory, and device loss on a real device.
- Many instances in Nuke itself; the measurements below are of the test host.
- The DXC compiler on machines without the Windows SDK or a Vulkan adapter.
- The Linux bundle (`Linux-x86-64`) on a Linux machine with a native GPU driver, and in Nuke or Resolve on Linux. It passes `test.sh` and renders in Natron on WSL2 with lavapipe and dozen.
- The cause of the starburst layer's difference between lavapipe and dozen, 1.7e-3 of its sum, above the 1e-4 tolerance `engine/lensed-gpu/tests/backends.rs` holds between the backends of one machine.
- The macOS bundle in Nuke or Natron. It passes `test.sh` and renders in Alchemist's host and in DaVinci Resolve 21.2.

## After Effects plugin

`plugins/ae` implements one After Effects effect, "Lensed", that draws the engine over the layer it is applied to.

| Item | Value |
|---|---|
| Match name | `org.lensed.lens` |
| Version | 0.1 |
| Category | Lensed |
| Bindings | the `after-effects` crate (github.com/virtualritz/after-effects), with the bindings it ships pregenerated, and the PiPL resource written by its `pipl` crate |
| Engine | `lensed-ffi`, linked as a Rust library |
| Pixel depths | 8, 16, and 32 bit float (SmartFX) |
| Multi-frame rendering | not declared; After Effects renders the effect on one thread |

### Plugin folder

```
lensed/
  lensed.aex
  Resources/kernels/*.wgsl
  Resources/lenses/
```

- The plugin finds `Resources` next to its own binary (`GetModuleFileNameW`) and passes `Resources/kernels` to the engine.
- When `LENSED_DXC` is unset and `dxcompiler.dll` sits next to `lensed.aex`, the plugin sets `LENSED_DXC` to it at load.
- After Effects loads effects from `C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore` and its subfolders, and from its own `Support Files\Plug-ins` folder.

`plugins/ae/build.ps1 [-Out <folder>]` builds the plugin with cargo and writes the folder, `plugins/ae/build/lensed` by default.

### Render

For each frame the plugin:

1. Asks for the whole layer at the render time in the pre-render, and returns the whole layer.
2. Converts the layer to three floats per pixel, decoded to linear by Colorspace: 8 bit values over 255, 16 bit values over 32768.
3. Sets the rig overrides, the rig file, the rig patch, the view rows, the sensor size, and the frame number, as the OpenFX plugin does (OpenFX plugin, Render).
4. Reads and tracks the frames the tracker is missing, when Track sources is on.
5. Sets the plate, the emitters of the Sources choice, and the manual source.
6. Renders the chosen output and writes it encoded by Colorspace, clamped to 0 to 1 for 8 and 16 bit.

- The frame number is the layer time over the frame duration, rounded. Layer frames start at 0.
- The output's alpha is the layer's alpha in the composite and 1 for the other outputs.
- The rig file is resolved and read before the engine starts.
- The plate copy takes NaN and negative infinity as 0 and positive infinity as 65504.
- The pre-render asks for the layer at the downsampled size, and the sensor is that size.

| Colorspace | Plate to the engine | Output |
|---|---|---|
| Linear Rec. 709, ACEScg, ACES2065-1 | as it is, in that space | in that space |
| sRGB | decoded with the sRGB curve (IEC 61966-2-1) to linear Rec. 709 | encoded with the inverse curve |
| Rec. 709 (BT.1886), the default | decoded with a 2.4 power (ITU-R BT.1886, black level 0) to linear Rec. 709 | encoded with the inverse power |

An After Effects 2026 project without color management and without a linear working space (working space None, working gamma 2.4) hands an effect its pixels encoded with a 2.4 power.

### Parameters

The parameters are those of the OpenFX plugin, in its groups and with its labels, names, defaults, and ranges (OpenFX plugin, Parameters), with these differences:

| OpenFX parameter | After Effects |
|---|---|
| Rig file (string) | Rig file, a button that opens a file dialog |
| Rig overrides (hidden string) | the rig state (Rig state below) |
| Scene lights (string) | Scene lights, a button that opens a file dialog; the plugin reads the JSON file at each render |
| Position (canonical coordinates from the bottom left, default 0.68, 0.62 of the frame) | layer pixels from the top left, default 68, 38 percent of the layer from its top left |
| integer fields and parameters | float sliders shown without decimals |
| `sensor.grain.radiusUm` (3D double) | three sliders, `rig_sensor_grain_radiusUm_0` to `_2`, labeled red, green, and blue |
| `sensor.halation.tint`, Flare tint color (RGB) | color parameters |
| Colorspace default Linear Rec. 709 | Rec. 709 (BT.1886) |
| tooltips | none; After Effects shows no parameter tooltips |
| Show tracks, the overlay | none |
| Zoom, disabled for a lens without `lens.zoom` | always enabled; an edit of it on such a lens changes nothing |
| Tracked sources file, Track epoch, Scene light selection, Sources from the plate, More lights | none |
| none | Open in Lensed, a button under Reset to lens (App link below) |
| Switch sections (hidden) | Switch sections, invisible |
| Rows version (hidden integer) | `rows` of the rig state (Rig state below) |
| a Layers row's default, on | the default rig's own, Sensor response on |
| none | Warnings, a group under Open in Lensed whose three rows that cannot be edited are named after the warnings of the last render (Warnings below) |
| FG, MG, BG and their depth clips | Depth layer, a layer of the comp, and Depth channel (Red, Green, Blue, Alpha, Luminance; default Red), in the Depth layers group with Depth unit and Inverse depth (Depth layer below) |
| Focus point (canonical coordinates) | layer pixels from the top left, default the layer's center |
| GPU memory share in Look | after Flicker |
| none | Raw depth, the last parameter: a checkbox, off by default (Depth layer below) |

- A lens label of the library shows its category and name separated by a colon.
- Rig fields, Lens, the preset choices, Output, Sources, Track sources, Plate, Colorspace, Lens fit, Focus from, Depth channel, Depth unit, Inverse depth, Raw depth, and the tracking parameters do not animate. Focus (mm), Focus depth (mm), and Focus point animate; they are parameters of the effect, not rig fields, and the rig state does not hold them.

#### Depth layer

- The depth plate has one layer: this layer's pixels, decoded by Colorspace, with the Depth channel of the Depth layer as each pixel's depth, in Depth unit, or its inverse with Inverse depth.
- The Depth layer is read at the render time and stretched to this layer's size, nearest pixel, as Displacement Map stretches its map; at half or quarter resolution both arrive downsampled.
- The red, green, and blue of the Depth layer are decoded by Colorspace as this layer's are, and its alpha is read as stored. Luminance is the Rec. 709 luminance of the decoded red, green, and blue (ITU-R BT.709).
- Raw depth reads the Depth layer as After Effects hands it over, for a depth that arrives without the curve.
- In a project with a working space, After Effects converts the colors of footage to it, which changes a depth pass; Preserve RGB in the footage's Interpret Footage keeps its values.
- A layer parameter reads the chosen layer's source before its effects and masks unless it is precomposed, with the project's transfer and, at 8 and 16 bpc, its quantization (8 bit values over 255, 16 bit values over 32768); depth is supplied at 32 bpc.
- A plate equal to the one the engine holds is not set again. Without a Depth layer the stage images this layer at Flat depth (mm) while Use depth is off.

#### Frames not drawn

A frame the effect cannot draw for a reason the user can fix passes the layer through unchanged, returns success, and names the reason in the Warnings rows.

| Reason | Warnings row |
|---|---|
| a pack reference whose pack is not installed | Missing pack: <id>, or No pack: <id> when that is longer than a name, then Missing lens: <file> |
| a lens the library, the pack, or the user lens folder lacks | Missing lens: <file> |
| a rig file that cannot be read | Unreadable rig: <file> |
| a rig file or rig overrides the engine refuses | Rig does not read, Overrides do not read |
| a frame over the GPU memory budget | Over GPU memory budget |
| a layer or depth layer that is not 8, 16, or 32 bit | Layer format, Depth layer format |

- The first frame an instance does not draw for a reason shows "Lensed: " and the full message in an error dialog once per After Effects session; the frames after it show no dialog.
- The debug log has the full message of every frame not drawn.
- Any other failure returns `A_Err_GENERIC` with the message "EffectMain returned error: Generic. Lensed: " and the failure, in an error dialog.
- A cancel returns `PF_Interrupt_CANCEL` with no message.
- A message is cut on a character boundary to the 255 bytes `return_msg` holds, its start kept.
- In the render queue a frame not drawn is written as the layer passed through.

#### Warnings

- A render writes its warnings to the debug log and keeps them for the Warnings rows: Depth of field Enabled with Use depth on and no Depth layer, Focus point without a depth layer or over a point it does not cover, and each rig warning of `lensed_scene_rig_warnings`.
- The rows take their names on `PF_Cmd_UPDATE_PARAMS_UI` and after each change by the user, each name set on a copy of its parameter passed to `PF_UpdateParamUI`.
- A render whose warnings differ from the last render's sets `PF_OutFlag_REFRESH_UI`.

| Rows, in this order | Name |
|---|---|
| a missing lens (Frames not drawn) | from the rig state, without a render |
| a Lens choice restored on another entry than the rig's lens | Renders <file> |
| the last render's warnings, or the reason it did not draw | a warning shortened to the 31 bytes a name holds (No depth layer, Focus clamped to <mm> mm, Unknown: <field>) |
| more than three | the third row reads <n> more warnings |
| none | the first row reads None |

- A missing lens replaces the other rows.
- A change of the rig file clears the reason of a frame not drawn.

#### Rig state

The instance's sequence data holds the rig state, saved with the project: the rig file (a path under the plugin's lens library, a pack or user reference of `docs/PACKS.md`, or an absolute path), the rig overrides (a JSON merge patch of rig fields), the scene lights file, the Retrack count, and `rows`, the version of the rows' conversion.

- A new instance (`PF_Cmd_SEQUENCE_SETUP`) has `rows` 1 and the first look: its rig file is `FIRST_LOOK.lens` (`FIRST_LOOK_LENS`, `start_rig`), or `DEFAULT_RIG` (`dgauss.50mm.json`) when the lens library lacks it, its rows start at their defaults, and the rig overrides switch on each row of `FIRST_LOOK.rowsOn` that rig has off.
- The parameters' defaults, the Lens choice's included, are those of that rig. A rig state that names no rig file renders `DEFAULT_RIG`.
- A reference is resolved at each render (`lensed_lens_resolve`); a pack that is not installed passes the layer through (Frames not drawn).
- The Lens choice lists the lens packs installed when After Effects started.
- A render reads the lens from the rig file of the rig state, never from the Lens choice. A Lens choice restored on another entry than the rig's lens (a lens menu of another size) names the lens in the first Warnings row (Renders <file>) until the next change of a parameter sets the choice again.
- A rig state with `rows` 0 is converted at the next change by the user, by the rules of the OpenFX plugin (OpenFX plugin, Layers rows); until then the render sends the rows as the conversion sets them.

| Change by the user (`PF_Cmd_USER_CHANGED_PARAM`) | The plugin |
|---|---|
| a rig field | merges the field into the rig overrides (`lensed_rig_overrides_merge`), unless it is the value the rig renders with |
| a contamination component switched on | also sets `contamination.enabled` and Contamination on |
| Lens, a library lens | sets the rig file to that lens: its path under the lens library, or its reference for a lens of a lens pack or the user lens folder (`lensed_lens_menu`) |
| Lens, Custom rig file... | opens the file dialog and sets the rig file to the chosen file |
| Rig file | opens the file dialog and sets the rig file to the chosen file |
| Reset to lens | clears the rig overrides |
| Open in Lensed | opens the effect in the app and applies its answer (App link below) |
| Barrel preset, Preset | merge the preset as the OpenFX plugin does (OpenFX plugin, Rig fields) |
| a Layers row | writes its effect's switches as the OpenFX plugin does (OpenFX plugin, Layers rows) |
| Sources set to Manual | sets Add manual source on |
| Retrack | forgets the tracked frames and counts the press |

- After every change but Retrack and Scene lights the plugin sets every rig field, Lens, the two preset choices, Sensor response, and Contamination to the rig (`lensed_rig_field_values`, `lensed_rig_rows_on`).
- A change of the rig state asks After Effects to render again (`PF_OutFlag_FORCE_RERENDER`).
- A script's `setValue` on a parameter arrives as a user change.

#### App link

Open in Lensed opens the effect's frame, lens, and look in the Lensed app, and applies what the app sends back, by the host link of `docs/SCENE.md` (the Nuke node's side is `plugins/nuke/lensed_link.py`).

| Step | The plugin |
|---|---|
| the frame | reads the layer, the Depth layer, and the parameters at the current time, as a render does |
| the rig | merges the rig file, the rig overrides, the rig patch, and the view rows of the frame (`lensed_ffi::state::merged_rig`), then sets `sources.mode`, `sources.threshold`, `sources.gain`, `sources.track.enabled`, `render.exposure`, `render.flareTint`, and `render.ghostScale` from the parameters |
| the plate | writes the layer as a 32 bit float EXR, in the linear space the engine takes it in |
| the depth layer | writes the Depth layer as a 32 bit float EXR, this layer's RGBA with the depth in mm in `depth.Z`, and names it in `inputs.depth`; without a Depth layer the scene has none |
| the link file | writes the scene with the rig, the plate, the scene schema's default manual emitter switched as Add manual source, the Layers rows as the app's layer rows (a gain in stops), and a link block: host `After Effects`, node `lensed`, the project path, the frame, the Sources choice, and the manual source in plate pixels from the bottom left |
| the app | starts it with `--link <link file>`, or opens the link on a running server in the default browser |
| the wait | shows a window with Stop waiting, and reads the return file a few times a second |

| File, in `<project folder>/<project name>_lensed/`, or the temp folder `lensed_ae` for a project that is not saved | Holds |
|---|---|
| `lensed_<effect>_<time>.lensedlink.json` | the scene the app opens |
| `lensed_<effect>_<time>.plate.exr` | the plate |
| `lensed_<effect>_<time>.depth.exr` | the depth layer |
| `lensed_<effect>_<time>.lensedreturn.json` | the app's answer |
| `lensed_<effect>.<hash>.rig.json` | a rig the app sent back, named by its content |

- `<effect>` is the low 32 bits of the instance's engine id in hexadecimal, and `<time>` the seconds since 1970 at the press.
- A press removes the link, plate, depth, and return files of the effect's earlier presses.

| The app is found from | In this order |
|---|---|
| `LENSED_APP` | the executable it names |
| the install folders | `lensed\lensed.exe` and `Programs\lensed\lensed.exe` under `%LOCALAPPDATA%` and `%ProgramFiles%` |
| the Start menu | `lensed.lnk` under the user's and the machine's Programs folder |
| `LENSED_URL` | a running server, default `http://127.0.0.1:8190`, opened in the default browser when it answers `/api/health` |

| The wait ends when | The effect |
|---|---|
| the app writes an accepted scene | takes the scene (below) |
| the app writes a cancel | is unchanged |
| the app's process exits without an answer | is unchanged |
| Stop waiting is pressed | is unchanged; an answer the app writes later is not read |

| From an accepted scene | The plugin sets |
|---|---|
| the rig, when `link.lensEdited` | the rig file to a new `.rig.json` beside the link files, and the rig overrides to none |
| `view.exposure`, else `render.exposure` | Exposure |
| `sources.threshold`, `sources.gain` | Threshold, Gain |
| `render.ghostScale`, when `link.ghostScaleEdited` | Ghost resolution |
| `render.flareTint` | Flare tint, Flare tint color |
| `camera.fit` | Lens fit |
| `sensor.focusDistanceMm`, when the app changed it and Focus from is not Rig | Focus (mm), and Focus from to Distance |
| `camera.sceneUnitToMm`, when the app changed it and Scene unit is above 0 | Scene unit |
| `sources.plateSqueeze`, when the app changed it | Plate |
| `flicker` | the flicker parameters |
| `sources.track` | Track sources and the tracking parameters |
| `link.manualPx` | Add manual source, Position, Brightness, Size |
| `view.layers.rows` | each row's gain; a row that switches an effect follows the rig, Plate and Response the row, and a soloed row leaves them off |

- Sources, Output, and Colorspace keep their values.
- A parameter with keyframes takes the value at the current time.
- The link is built for Windows; on another system the button reports that it is not available.
#### Tracking

- The plugin reads the layer at another frame by checking out the layer parameter at that time (`PF_CHECKOUT_PARAM`) during the render.
- It reads the frames from the first of the layer, and with Backward the frames down from the last of the layer (its duration), as the OpenFX plugin reads them (OpenFX plugin, Frames read while tracking).

### Debug log

With the `LENSED_AE_LOG` environment variable naming a file, the plugin appends one line to it per global setup, parameter setup, engine creation, user change, rig state change, `PF_Cmd_UPDATE_PARAMS_UI`, setting of the Warnings rows (each name and the result of `PF_UpdateParamUI`), and frame not drawn, and per render the frame, the layer size and depth, the plate's sum and peak, the number of sources, the tracked and carried sources with the three largest, the frames read for tracking, the sum of the output, the time taken, and that time split into the wait for the engine, the parameters and rig, the plate copy, the engine, and the output copy.
A rig file that changes adds one line with its warnings: the fields the build does not know and the file's recorded writer (`docs/ARCHITECTURE.md`, Schema version).
With `LENSED_PROFILE` also set, each render adds a line listing the engine stages that took longest.

### Host check

Checked in After Effects 2026 (aerender version 26.0x67) on Windows, headless: an ExtendScript run with `AfterFX.com -noui -r` builds a 32 bpc project, applies the effect by its match name, sets parameters, and renders the render queue; `aerender.exe` renders a saved project.

Plate: the discs plate of the `reference` example of `lensed-ffi` at 960 by 640 (`reference discs <rig> 960 640 4 0 <dir>`), the rig `lenses/dgauss.50mm.json` with `sources.threshold` 4 and `ghosts.minEnergy` 0, Colorspace Rec. 709 (BT.1886), Threshold 4. The output was written as a 32 bit float PSD with the output module template `_HIDDEN X-Factor 32`, which holds linear values.

| Output | After Effects | `lensed render` of the plugin's scene | Relative difference |
|---|---|---|---|
| Beauty, Min energy 0 set on the field (sum) | 809.9328839 | 809.9241660 | 1.1e-5 |
| starburst (sum of the PSD) | 236.353196 | 236.349434 | 1.6e-5 |
| starburst (largest pixel difference) | | | 2.0e-5 absolute, 9.4e-6 of the peak |

The plate the plugin decodes from the 2.4 power After Effects encodes the EXR with has a sum 4.4e-6 relative from the EXR's (960 by 540 plate).

Rig fields, against the same plate and rig through the C ABI with the same overrides as a rig patch:

| Change | Rig state after it | After Effects beauty | C ABI beauty |
|---|---|---|---|
| f-number 8 | overrides `{"iris":{"fNumber":8}}` | 1513.984351 | 1513.968848 |
| Lens, third entry | rig `patents/photo/JP1982-064716_Example01P.json`; f-number shows 2.8 | 819.6214243 | 819.613033 |
| Barrel preset bare turned bore | the preset's barrel fields; Clearance shows 0.3 | 809.5418129 | 809.533520 |
| f-number 8, project saved, opened in a new session | overrides kept | 1513.984348 | |

Tracking, ghosts output, 21 frames of the discs plate with the second disc moving right 16 pixels per frame and past the right edge at frame 20, Backward on:

| Frame | Sequence rendered (sum) | Frame rendered alone in a new session (sum) | Untracked (sum) |
|---|---|---|---|
| 10 | 10.42593047 | 10.42593062 | |
| 19, last visible | 9.194762559 | | 9.221036181 |
| 20, gone | 9.053454560, one source carried 1 frame | 9.053454667, frames 0 to 19 read | 8.093769741 |

Manual source, Sources Manual, Position 300, 200, Brightness 50, Size 4, against `lensed_scene_add_manual_source` at the same pixel:

| Output | After Effects | C ABI |
|---|---|---|
| starburst | 93.20441353 | 93.204414 |
| Beauty | 618.5320977 | 618.526906 |

The same manual source rendered by `aerender` with Resolution Full puts the centroid of the starburst at pixel 299.83, 199.71, and with Resolution Half at 149.55, 99.50 of the 480 by 320 frame.

8 and 16 bpc: the composite at Exposure -20 against the same layer without the effect, both written by the output module:

| Project depth | Output | Pixels that differ | Largest difference |
|---|---|---|---|
| 8 bpc | 8 bit TIFF | 0 | 0 |
| 16 bpc | 16 bit PNG | 69 of 614400 | 10 of 65535 |

After Effects behavior:

- After Effects rendered the 21 frame sequence out of order (frames 1, 4, 5, 3, 0, 2, 7, ...).
- `app.newProject()` ends a script run with `AfterFX.com -noui`; a script there uses the project that is open.
- A script run there cannot write files with the default preferences; `app.project.save` and the render queue write.
- An output module's Format did not take OpenEXR Sequence from a script (`setSettings` and `setSetting` report an invalid value for Format).
- After Effects 2025 open in the same session did not stop After Effects 2026 from running headless.

The app link, pressed in the After Effects 2026 interface on Windows, with the app's release build found through its Start menu shortcut and a 640 by 360 plate:

| Case | Result |
|---|---|
| Accept in the app after the next library lens, exposure -1.5, and manual source brightness 250 | Lens read Custom rig file..., Exposure -1.50, Brightness 250, and the frame rendered with the new rig |
| Accept after a change of exposure alone | Exposure changed; Lens, Position, Brightness, and Size kept their values |
| Cancel in the app | no parameter changed |
| the app's window closed | the wait ended and no parameter changed |
| Stop waiting | the wait ended with the app left open |

- After a lens change in the app the manual source comes back at the pixel its direction images to through the new rig: Position 130, 317 and Size 2 came back as -49.6, 446.5 and 3.9 from a 35 mm rig to a 47 mm rig.

Not checked:

- The app link through a running server and a browser, with 3D sources, and with a plate read at less than full resolution.
- The Effects and Presets panel, the Effect Controls panel layout, and the buttons that open a file dialog (Rig file, Lens Custom rig file..., Scene lights).
- Reset to lens and Retrack, which a script cannot press.
- After Effects 2025, Premiere Pro, and macOS.
- 3D scene sources and a color managed project.
