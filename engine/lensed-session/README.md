# lensed-session

Holds the scene inputs of one host, packs them with `engine/lensed-pack`, draws them on `engine/lensed-gpu`, and keeps the layers of the last render.

`engine/lensed-ffi` wraps a `Session` in the C interface of `docs/PLUGINS.md`, `engine/lensed-cli` builds one per command, and the desktop app (`app/src-tauri/src/native`) holds two on one engine: one for the Render dialog's frames and one for the viewport. Conventions (units, frames, signs, pixel mapping) are those of `docs/ARCHITECTURE.md`.

## Modules

| Module | Contents |
|---|---|
| `session` | `Session`, `ViewSettings`, `LayerImage`, `TrackedSource`, `LightsError`, `VIEW_ROWS`, `registry_layers`, `layer_mix`, `merged_rig`, `scene_light_emitters`, the layer names `BEAUTY` and `COMPOSITE` |
| `document` | `DocumentOptions`, `Session::load_scene_document`, `Session::set_scene_document` |
| `color` | `Space` (`Rec709`, `Acescg`, `Aces2065`), `conversion`, `apply` |
| `exr_out` | `write_layers`, `write_float`, `write_channels`, `write_preview`, `LayerFile`, `Upsample`, `OutLayer`, `Meta`, `upsample`, `upsample_all` |
| `api` | `Api`, `Request`, `Response`, `Outcome`: the desktop app's routes that need no Python library (`docs/APP.md`, Routes), with `lenses`, `sequence`, `channels`, `image`, and `footage` |
| `output` | `out_layers`, `ghost_attributes`, `frame_attributes`, `rig_attributes`, `write_export_pair`, `layer_stats`, `slug`, `BlackLayers`, `DROP_WHEN_BLACK` |

## Session

| Call | Does |
|---|---|
| `Session::new(kernels, force_f16)` | Makes a session and its GPU engine. |
| `Session::deferred(kernels, force_f16)` | Makes a session whose GPU engine is made by the first call that draws. |
| `sharing` | Makes a session with its own inputs, tracker, pack cache, and layers on the engine of this one. |
| `engine_stats`, `info`, `has_engine` | Return the engine's counters, the names of its adapter, backend, and layer format, and whether it is made. |
| `with_engine` | Runs a function on the GPU engine. |
| `drop_engine` | Drops the GPU engine for every session that shares it. |
| `set_rig_json`, `patch_rig`, `set_rig_overrides`, `set_view_rows` | Set the rig document and the three layers merged onto it, in the order rig, overrides, patch, view rows. |
| `set_rig` | Sets a normalized rig; the overrides, the patch, and the view rows do not apply to it, and a held plate is not converted. |
| `rig`, `scene_rig` | Return the normalized rig, and the rig with the host's sensor size applied. |
| `set_sensor_size` | Overrides `sensor.cols` and `sensor.rows` and derives `sensor.height` from them; 0 and 0 go back to the rig's. |
| `set_plate` | Sets the plate from interleaved floats in a stated linear space, converted to the working space. |
| `set_plate_image`, `read_plate` | Set a plate that is in the working space, and read one from an EXR, PNG, or JPEG file. |
| `set_emitters`, `emitters` | Set and return the scene's emitters. |
| `add_manual_source` | Appends a manual source at a pixel of the host's frame. |
| `set_scene_lights`, `add_scene_lights` | Map a scene lights document to emitters and set them, or merge them with the emitters already set. |
| `extract_emitters` | Extracts the plate's sources at a threshold, through the tracker when asked, and makes them the scene's emitters. |
| `track_latest_before`, `track_backward_earliest_after`, `track_backward`, `track_clear`, `tracked_sources` | Query, step, and clear the tracker's forward and backward histories, and list the tracked sources for display. |
| `set_frame`, `frame` | Set and return the frame number that seeds the sensor noise and grain. |
| `set_source` | Sets the value recorded in the `source` field of the packed scene. |
| `load_scene_document`, `set_scene_document` | Make a scene document the session's rig, plate, emitters, frame, and source. |
| `load_packed` | Draws a packed scene file in place of the scene built from the inputs, until an input changes. |
| `pack` | Packs the scene of the inputs set now and returns it, with no GPU engine. |
| `set_pack_cache` | Keeps or drops the parts of a packed scene between packs. |
| `set_texture_root` | Sets the folder the texture paths of a rig resolve against; a pack reads each image the rig names from it once, and without a folder a rig that names one is an error. |
| `invalidate` | Marks the scene as changed. |
| `set_scene`, `has_scene`, `layer_size` | Upload a packed scene to the engine, and report whether it holds one and its layer size. |
| `read_layers` | Reads back the layers of an engine request at their own resolutions, in the working space. |
| `draw`, `wait` | Draw the frame of an engine view, and wait for the GPU to finish. |
| `display` | Draws the frame of an engine view display encoded as RGBA8 at a given size. |
| `readback` | Reads back the linear composite of an engine view at an exposure. |
| `render` | Draws the scene, reads back the view's layers at the sensor resolution, composites them, and converts them to the plate's color space. |
| `layer`, `layer_names` | Return the layers of the last `render`. |

## Scene document options

`DocumentOptions` holds the choices of `load_scene_document`. The defaults are those of `lensed render`.

| Field | Default | Does |
|---|---|---|
| `frame` | none | Sets the frame to load in place of the scene's frame. |
| `base` | none | Sets the folder relative paths are taken from; none takes the scene file's folder. |
| `default_frame` | none | Sets the frame of a scene that has none; none reads the first frame of a sequence and packs frame 0. |
| `force_primary_ghosts` | false | Switches `render.primary` and `render.ghosts` on. |
| `sensor_from_plate` | false | Sets the sensor size from the plate and extracts the sources of an extracted scene on that sensor. |
| `track` | false | Runs the extraction of an extracted scene through the tracker. |

## Sessions on one engine

A session uploads its scene again before it draws when another session uploaded one, or the engine was dropped, since its last upload.

## Output

`exr_out::write_layers` writes one single part EXR of named RGB layers at the sensor size, ZIP with one scanline per block.

| Choice | Render dialog | `lensed render` |
|---|---|---|
| Files per frame | one: the beauty frame and every requested layer | two (`write_export_pair`): the layers, and the beauty frame |
| `BlackLayers` | `Zeros`: a black or missing layer is written as zeros | `Drop`: a layer without data and a black layer of `DROP_WHEN_BLACK` are left out |
| `LayerFile.half` | float16 unless the file type is `exr-float` | float32 unless `--half` |
| `LayerFile.upsample` | `Lit` | `All` |
| Attributes | `frame_attributes`: text, int, and float values | five text values in the layer file, two in the beauty file |
| `lensed:ghostLayers` | every requested ghost | the ghosts written |

## Tests

| File | Checks |
|---|---|
| `src/session.rs`, `src/color.rs`, `src/exr_out.rs`, `src/output.rs` | The rig merge order, the view rows, the composite, the plate copy, the plate key, the color conversions, the two upsamplings, the float16 conversion, and the slug. |
| `tests/document.rs` | That a session packs a scene document, and a rig with a plate file, to the bytes `pack_scene` gives, that errors read as those of `lensed_pack::document`, and what each option of `DocumentOptions` changes. |
| `tests/exr_files.rs` | The channels, sample types, and header attributes of the files of `lensed render` and of the Render dialog, written from one small layer set and read back. |
| `tests/sharing.rs` | That two sessions on one engine each pack the bytes `pack_scene` gives, with and without the pack cache. |

None makes a GPU device. The tests that draw are those of `engine/lensed-ffi` and `engine/lensed-cli`.
