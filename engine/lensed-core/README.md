# lensed-core

Ports the physics core of Lensed to Rust: the rig schema, glass, coatings, color, the CPU ray tracer, ghost enumeration, paraxial optics, the iris, field cutoff, source extraction, and tracking.

The JavaScript modules under `core/` are the specification. The crate follows them function by function, and its tests compare it with values those modules produce. Conventions (units, frames, signs, pixel mapping) are those of `docs/ARCHITECTURE.md`. The crate has no GPU code. `engine/lensed-pack` builds the GPU tables of a frame on it (`engine/lensed-gpu/README.md`, Packing).

## Modules

| Module | Ports | Contents |
|---|---|---|
| `rig` | `core/rig.js` | `Rig` and one typed struct per section, `default_rig_value`, `validate_rig`, `normalize_rig_value`, `Rig::from_json`, `Rig::from_value`, `Rig::to_json`, `Rig::validate`, `Rig::normalize`, `ghost_id`, `barrel_walls`, `hood_aperture`, the schema constants |
| `migrate` | `core/migrate.js` | `migrate_rig` (version 0 to 1, with the `meta.migrations` notes) |
| `scene` | `core/scene.js` | `default_scene`, `validate_scene`, `normalize_scene`, on JSON values |
| `lens` | `rig.lens` | `Lens`, `Surface`, `SurfaceType`, `SensorPlane`, `IrCut`, `IrisFace`, `Wall`, `HoodAperture` |
| `glass` | `core/glass.js` | `CATALOG`, `Glass`, `index_at`, `sellmeier_index`, `cauchy_coefficients`, `nd_vd`, `glass_errors` |
| `coatings` | `core/coatings.js` | `Coating`, `CoatingLayer`, `MATERIALS`, `material_index`, `preset_layers`, `resolve_coating`, `coating_errors` |
| `color` | `core/color.js` | `WorkingSpace` (`rec709`, `acescg`), the CIE 1931 table, `cmf`, `wavelength_samples`, `spectral_rgb_weights`, `spectrum_to_rgb`, `rgb_to_spectrum_weights`, `luminance` |
| `spectra` | `core/spectra.js` | `SPECTRUM_PRESETS`, `is_spectrum_name`, `spectrum_bands`, `emitter_spectrum_weights`, `emitter_layer_scale`, `emitter_layer_color` |
| `prescription` | `core/prescription.js` | `surfaces_from_pbrt`, `surfaces_to_pbrt`, `surfaces_from_zemax_text`, `layout_surfaces`, `stop_index` |
| `trace` | `core/trace.js` | `encounter_sequence`, `trace_ray`, `trace_sequence`, `intersect_surface`, `surface_normal`, `asphere_sag`, `asphere_terms`, `asphere_odd_terms`, `asphere_a2_term`, `biconic_sag`, `surface_sag_z`, `refract`, `reflect`, `fresnel`, `stack_reflectance_sp`, `sensor_reflectance`, `medium_indices`, `propagate_to_z`, `intersect_wall`, `wall_reflectance_sp` |
| `wallsurface` | `core/wallsurface.js` | `wall_slopes`, `wall_tilted_normal`, `wall_noise`, `has_waviness`, `has_grooves`, `groove_order` |
| `ghosts` | `core/ghosts.js` | `enumerate_ghosts` (lens, sensor `s-i`, and cavity `i-jxn` ghosts), `ghost_path`, `is_anamorphic_surface` |
| `sensor` | `core/sensor.js` | `paraxial_trace` (`Paraxial`), `focus_z`, `sensor_to_pixel`, `pixel_to_sensor`, `camera_sensor_width`, `rig_camera_sensor_width`, `image_scale` (`imageScale` in `core/sources.js`), `lens_squeeze`, `nominal_squeeze`, `plate_sensor_height`, `frame_sensor_height` |
| `iris` | `core/iris.js` | `iris_scale`, `iris_edge_radius`, `iris_area` |
| `cutoff` | `core/cutoff.js` | `field_context`, `rig_paths`, `probe_field_geometry`, `probe_throughput`, `fit_field`, `FieldTable` (with `throughput`, the fine sample throughput of a traced probe, `fit.throughput` in the JavaScript), `field_reach`, `rim_loss_at` |
| `edgescatter` | `core/edgescatter.js` | `edge_scatter_active`, `edge_scatter_settings`, `edge_scatter_splats`, `finish_reflectance`, `rim_finish`, `wall_finish` |
| `energy` | `core/energy.js` | `drawn_primary_gain` |
| `flicker` | | `flicker_gain`, `flicker_emitters`, `flicker_source_key`, `mains_factor` |
| `sources` | `core/sources.js` | `Emitter`, `ImageView`, `emitters_from_luminance` (with the edge rule), `emitters_from_positions`, `field_position`, `plate_pixel_emitter`, `merge_scene_sources`, `from_entrance_pupil` |
| `scene_lights` | `host/py/lensed_host/sources.py` | `SceneLights` (the dict of `usd.py` `lights_and_camera`), `emitters_from_scene_lights`, `emitters_from_lights`, `stage_unit_to_mm` (`_stage_unit_to_mm` in `serve.py`) |
| `track` | `core/track.js` | `track_emitters` (matching, angular velocity, carrying, damping, the edge rule, merging, re-entry, the `maxCarryFrames` cutoff, and `field_reach` dropping a carried emitter), `track_sequence`, `backward_extras`, `TrackedEmitter`, `TrackState`, `Whole`, `match_directions`, `assign`, `shared_motion`, `drawn_path_indices` |
| `util` | | JavaScript semantics the specification relies on: V8's `Math.hypot`, the default merge, number formatting in messages |

Validation and normalization run on the JSON value, as in the JavaScript, and the normalized value is then read into the typed `Rig`. Error messages and their order match the JavaScript. Every typed section keeps fields it does not name in `extra` (`meta` and other unknown fields pass through). `lens.sensor_plane` is attached by normalization and never serialized.

## Tests

| Test | Compares | Fixture | Fixture written by |
|---|---|---|---|
| `tests/js_parity.rs` | the crate with the JavaScript core | `tests/fixtures/dgauss_rays.json` of the repository (144 rays), `tests/fixtures/js_core.json` (frozen: written by the JavaScript modules of `core/`), `tests/fixtures/sources.json` | `tests/dump_sources_fixture.py` for `sources.json` |
| `tests/scene_lights.rs` | `emitters_from_scene_lights` with `emitters_from_lights` of `host/py/lensed_host/sources.py` | `tests/fixtures/scene_lights.json` | `tests/dump_scene_lights_fixture.py` |
| `tests/track.rs` | `track_emitters` and `track_sequence` with the JavaScript tracker | `tests/fixtures/track.json` (frozen: written by the JavaScript `core/track.js`) | |
| `tests/merge_scene_sources.rs` | `merge_scene_sources` with the case of `tests/sources.test.js` | none | |

`tests/fixtures/js_core.json` holds:

- For each rig of `lenses/` it names and the synthetic rigs (biconics, every asphere term with odd terms, A2, and a flat base, oblique cylinders, a stop inside glass, index layers, the IR cut filter): the normalized rig, validation, paraxial values at 550 and 587.56 nm, focus, squeeze, iris scale and area, ghost ids, rays with and without Fresnel factors, and field reach.
- Spectral weights for 1 to 7 samples in both working spaces.
- Coating presets and Fresnel factors.
- Migrations, validation messages, scenes, and the pbrt and Zemax importers.

The lens comparisons of `tests/js_parity.rs` skip a fixture entry whose lens file is missing, and one whose surfaces differ from the frozen normalized surfaces in a prescription field (type, radius, thickness, glass, semi diameter, conic, asphere terms, axis, biconic radii and conics). Each test prints the skipped entries and the reason.

`tests/fixtures/sources.json` holds the four cases of `host/py/tests/test_crosscheck_core.py` and the `core/sources.js` results.

`tests/scene_lights.rs` checks every emitter's light path and order, and its direction, distance, radiance, and angular radius within 1e-9 relative (`docs/INPUTS.md`, USD lights as emitters).

`tests/fixtures/track.json` holds the sequences of `tests/track.test.js` (a source exiting the frame, two sources crossing apart and overlapping, a source re-entering, and a camera pan, with and without tracking disabled, `maxCarryFrames`, and `damping`), each as the raw per frame detections and the tracked emitters `trackEmitters` returned. `tests/track.rs` replays the raw detections and checks every frame's track ids, directions (within 1e-12), radiance, angular radius, carried flags, and carried frame counts.

Each fixture is regenerated by running its script after a change to the code it dumps.

## Not ported

- `surfacesFromAnamorphicTable` of `core/prescription.js`.
- The asynchronous parts of `createFieldTable` in `core/cutoff.js`: `sync`, `insert`, `setThroughput` states, provisional fits, `missing`, and `geometryProbe`. `FieldTable` traces each probe on first use.
- `ghostGroups` of `core/ghosts.js`.
- Coating preset metadata (`label`, `era`, `notes`, `source`, `target`). The layers are ported.
- `tags` and `usdcamera`.
- `psf`, `sensorstage`, `response`, `starburst`, `glare`, `contamination`, `sensordust`, and the parts of `stmap` the plate and lens blur stages read. `engine/lensed-pack` ports them.

## Differences from the JavaScript

- Where the JavaScript throws, functions return a `Result`. `wavelength_samples(0)`, `spectral_rgb_weights` of no wavelengths, and `focus_z` of a distance that is not positive panic.
- `Emitter::distance_mm` is `None` for a parallel bundle, where the scene format leaves the field out.
- `ghosts.overrides` is a `BTreeMap` in the typed rig, and its keys are written in sorted order.
- Integral numbers such as `8.0` read into integer fields, as `Number.isInteger` accepts them.
- Stack layer indices are computed per call, not cached per coating object. The values are the same.
