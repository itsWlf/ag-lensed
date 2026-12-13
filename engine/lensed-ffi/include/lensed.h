/*
 * lensed.h: the C ABI of the lensed engine (engine/lensed-ffi), for compositor plugins.
 * docs/PLUGINS.md describes the calls and the composite; docs/ENGINE.md describes the engine and its layers.
 * This file is written by hand and engine/lensed-ffi/tests/header.rs checks it against src/lib.rs.
 *
 * Safety contract of every call follows.
 * An engine pointer is one returned by lensed_engine_create and not yet destroyed.
 * Strings are UTF-8 and NUL terminated.
 * A buffer holds at least the number of elements its capacity argument states.
 * One engine is used by one thread at a time, and separate engines may run on separate threads.
 * No call lets a panic or exception cross the boundary: a failure returns a status and lensed_last_error describes it.
 * After LENSED_PANIC the engine refuses further calls and must be destroyed.
 */
#ifndef LENSED_H
#define LENSED_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Version of the declarations in this file. */
#define LENSED_ABI_VERSION 13

/* Status of a call. */
typedef int32_t LensedStatus;
#define LENSED_OK 0
#define LENSED_ERROR 1
#define LENSED_INVALID_ARGUMENT 2
#define LENSED_NO_SCENE 3
#define LENSED_NOT_FOUND 4
#define LENSED_BUFFER_TOO_SMALL 5
#define LENSED_PANIC 6
#define LENSED_CANCELLED 7

/* Linear color space of a plate; layers come back in the plate's space. */
typedef int32_t LensedColorspace;
#define LENSED_COLORSPACE_LINEAR_REC709 0
#define LENSED_COLORSPACE_ACESCG 1
#define LENSED_COLORSPACE_ACES2065_1 2

/* An engine: one GPU device, its kernels, the scene inputs, and the layers of the last render. */
typedef struct LensedEngine LensedEngine;

/* Options of lensed_engine_create; a null pointer takes the defaults. */
typedef struct LensedEngineOptions {
    /* The kernels/ folder, or null for the default search of engine/lensed-gpu/README.md. */
    const char *kernels_dir;
    /* Nonzero accumulates in rgba16float even when the adapter has float32-blendable. */
    int32_t force_f16;
} LensedEngineOptions;

/* An emitter (docs/ENGINE.md, Scene). */
typedef struct LensedEmitter {
    /* Unit direction toward the source in the camera frame; scene points have negative z. */
    double dir[3];
    /* Distance in millimeters; zero, negative, or infinite is a parallel bundle. */
    double distance_mm;
    /* Linear radiance in the rig's working space, in pixel value units. */
    double radiance[3];
    /* Angular radius in radians; zero takes the solid angle of one sensor pixel. */
    double angular_radius;
} LensedEmitter;

/* A tracked source as a host displays it (lensed_scene_tracked_sources). */
typedef struct LensedTrackedSource {
    /* The track's id, the same from frame to frame. */
    uint64_t track_id;
    /* 1 when the source is carried (not seen on the plate this frame), else 0. */
    int32_t carried;
    /* 1 when it is carried backward, to a frame before its source was first seen (sources.track.backward), else 0. */
    int32_t backward;
    /* Frames since the source was last seen; 0 when it is seen. */
    double carried_frames;
    /* Gain of the fade on its radiance (sources.track.fadeStartFrames); 1 when it is seen. */
    double fade;
    /* Plate pixel position, x right and y down from the top left corner, outside the plate for a source off it; NaN when the direction is at or behind the lens plane. */
    double x, y;
    /* Radius of its pinhole image in pixels. */
    double radius;
    /* Motion of its image in pixels per frame; 0 for a track seen once. */
    double vx, vy;
} LensedTrackedSource;

/* The gain of one named layer in the composite. */
typedef struct LensedLayerGain {
    const char *name;
    float gain;
} LensedLayerGain;

/* Called between the steps of a render and between the depth of field stage's units of GPU work; returning nonzero cancels it with LENSED_CANCELLED. */
typedef int32_t (*LensedCancelFn)(void *user);

/* The settings of one render that change the composite but not the scene. */
typedef struct LensedView {
    /* Stops on the light layers of the composite. */
    double exposure;
    /* Nonzero takes render.exposure of the rig instead of exposure. */
    int32_t use_rig_exposure;
    /* Nonzero also reads back one ghost_<id> layer per enabled ghost. */
    int32_t per_ghost;
    /* Gains of named layers in the composite; a layer not listed has gain 1, and gain 0 leaves it out. */
    const LensedLayerGain *gains;
    size_t gain_count;
    /* May be null. */
    LensedCancelFn cancel;
    void *cancel_user;
    /* Names of the layers to read back: "beauty", "composite", or registry layers; null with layer_count 0 reads every layer. */
    const char *const *layers;
    size_t layer_count;
} LensedView;

/* The version string, static. */
const char *lensed_version(void);

/* LENSED_ABI_VERSION of the library. */
uint32_t lensed_abi_version(void);

/* LENSED_OK when the struct sizes the caller was compiled with match the library. */
LensedStatus lensed_abi_check(size_t options_size, size_t emitter_size, size_t layer_gain_size, size_t view_size);

/* The last error of a call made on this thread, or "" after a success; valid until the next call on this thread. */
const char *lensed_last_error(void);

/* The registry layers (docs/ENGINE.md, Layers) in layered EXR order, the per ghost layers excepted; names are static, null past the end. */
uint32_t lensed_registry_layer_count(void);
const char *lensed_registry_layer_name(uint32_t index);

/* How the composite takes registry layer index: "light" (times its gain and 2^exposure), "difference" (times its gain), "plate" (times its gain), "mask" (multiplies the rest), or "none"; static, null past the end. */
const char *lensed_registry_layer_mix(uint32_t index);

/* The view rows: the layer switches of the app's quick panel, in its order; most keys are registry layer names, lensBlur and contamination are not; names are static, null past the end. */
uint32_t lensed_view_row_count(void);
const char *lensed_view_row_name(uint32_t index);

/* Creates an engine: the GPU device and every kernel; null on failure. */
LensedEngine *lensed_engine_create(const LensedEngineOptions *options);

/* Creates an engine that renders on the process's engine pool for these options instead of a GPU engine of its own; null on failure.
 * The pool holds LENSED_ENGINES GPU engines (2 when unset); a render takes one, uploads this engine's scene when it holds another, and gives it back.
 * No GPU device is made here; the first render makes it. */
LensedEngine *lensed_engine_create_pooled(const LensedEngineOptions *options);

/* Destroys an engine; null is ignored. */
void lensed_engine_destroy(LensedEngine *engine);

/* The adapter, backend, and layer format, valid until the engine is destroyed. */
const char *lensed_engine_info(const LensedEngine *engine);

/* Sets the rig document (docs/ARCHITECTURE.md, Rig schema) as JSON text; it is migrated and normalized. */
LensedStatus lensed_scene_set_rig_json(LensedEngine *engine, const char *json);

/* Sets a JSON merge patch (RFC 7386) applied on top of the rig document, such as {"render": {"ghostScale": 0.5}}; "null" removes it.
 * The patch is kept when the rig is set again. */
LensedStatus lensed_scene_patch_rig(LensedEngine *engine, const char *patch_json);

/* Overrides sensor.cols and sensor.rows of the rig, the resolution of every layer; 0 and 0 go back to the rig's.
 * sensor.height follows them (lensed_core::sensor::frame_sensor_height): sensor.width times rows over cols, times the lens's nominal squeeze (the squeeze without focus travel) for a desqueezed plate. */
LensedStatus lensed_scene_set_sensor_size(LensedEngine *engine, uint32_t cols, uint32_t rows);

/* Sets the view rows, a JSON object {key: shown} over the view row keys, folded into the rig after the patch; a row that can switch sections on sets them to whether it is shown, and contamination, noise, and grain only switch off what the rig has on; "null" clears them. */
LensedStatus lensed_scene_set_view_rows(LensedEngine *engine, const char *rows_json);

/* Sets the plate: width times height pixels of channels floats (3 or 4, alpha ignored), rows top first, linear in colorspace; null data clears it. */
LensedStatus lensed_scene_set_plate(LensedEngine *engine, uint32_t width, uint32_t height, uint32_t channels, const float *data, LensedColorspace colorspace);

/* Sets the layered plate of the depth of field stage (docs/schema/depthoffield.md): layers layers (1 to 3) nearest first, each width times height pixels of premultiplied RGBA floats linear in colorspace and of depth floats along the optical axis in mm, rows top first, the layers one after another in each buffer.
 * A depth that is not finite or not positive is infinity; null rgba clears the depth plate. */
LensedStatus lensed_scene_set_depth_plate(LensedEngine *engine, uint32_t width, uint32_t height, uint32_t layers, const float *rgba, const float *depth_mm, LensedColorspace colorspace);

/* Appends a manual source to the scene's emitters, keeping those already set (the plate's tracked sources among them): a disk of radius_px pixels around continuous pixel (x, y) of the host's frame, x right and y down from its top left corner, of linear radiance (r, g, b) in the rig's working space.
 * index names it for its flicker (manual:<index>). A radius <= 0 or a value that is not finite is LENSED_INVALID_ARGUMENT. */
LensedStatus lensed_scene_add_manual_source(LensedEngine *engine, double x, double y, double radius_px, double r, double g, double b, uint32_t index);

/* Sets the rig overrides: a JSON merge patch of rig fields a host's user set, applied on top of the rig document and under the patch of lensed_scene_patch_rig; "null" or "{}" removes them.
 * Overrides the rig cannot read (a field of the wrong type) are LENSED_ERROR, and the overrides before the call stay; ranges are not checked, as for a rig document. */
LensedStatus lensed_scene_set_rig_overrides(LensedEngine *engine, const char *json);

/* Sets the emitters, copied. */
LensedStatus lensed_scene_set_emitters(LensedEngine *engine, const LensedEmitter *emitters, size_t count);

/* Extracts emitters from the plate and makes them the scene's emitters.
 * threshold replaces sources.threshold when >= 0; nonzero track matches them to the tracked sources of the frame before (lensed_scene_set_frame) and carries lost ones.
 * The tracker keeps every frame it tracked: a frame tracked again on the same plate gives the same sources, and one tracked on a new plate drops the frames after it (docs/PLUGINS.md, Tracking).
 * Up to capacity emitters are copied to out when it is not null; out_count, when not null, receives the number found. */
LensedStatus lensed_scene_extract_emitters(LensedEngine *engine, double threshold, int32_t track, LensedEmitter *out, size_t capacity, size_t *out_count);

/* Writes to out_frame the latest frame before frame the tracker holds a state for, or -1, for extraction at threshold.
 * A host tracks each frame from that one up to frame before extracting frame itself, so a frame gives the same sources whatever order it is rendered in. */
LensedStatus lensed_scene_track_latest_before(LensedEngine *engine, double threshold, uint32_t frame, int64_t *out_frame);

/* Writes to out_frame the earliest frame after frame the backward pass from last_frame holds a state for, or -1, for extraction at threshold.
 * A host steps the backward pass on each frame from the one before it, or from last_frame, down to frame before extracting frame. */
LensedStatus lensed_scene_track_backward_earliest_after(LensedEngine *engine, double threshold, uint32_t frame, uint32_t last_frame, int64_t *out_frame);

/* Steps the backward pass of the tracker (sources.track.backward) from last_frame to the frame and plate set now; a tracked extraction of the frame then adds the sources it carries back. */
LensedStatus lensed_scene_track_backward(LensedEngine *engine, double threshold, uint32_t last_frame);

/* Forgets every tracked frame. */
LensedStatus lensed_scene_track_clear(LensedEngine *engine);

/* Copies up to capacity tracked sources of the last tracked extraction to out (none after an untracked one); out_count, when not null, receives their number.
 * struct_size is sizeof(LensedTrackedSource). */
LensedStatus lensed_scene_tracked_sources(LensedEngine *engine, size_t struct_size, LensedTrackedSource *out, size_t capacity, size_t *out_count);

/* Maps a scene lights document to emitters and makes them the scene's emitters, as lensed_scene_set_emitters does.
 * scene_lights_json is the JSON of host/py/lensed_host/usd.py lights_and_camera: {camera: {cameraToWorld, ...}, lights: [...], metersPerUnit, metersPerUnitAuthored, ...} (docs/INPUTS.md, USD scenes).
 * The mapping is lensed_core::scene_lights against the engine's rig: sources.usd.lights selects and scales the lights, sources.usd.includeDome includes dome lights, and an authored metersPerUnit replaces camera.sceneUnitToMm.
 * out_count, when not null, receives the number of emitters.
 * Invalid JSON, a scene without a camera, or a light missing a field its type needs is LENSED_INVALID_ARGUMENT; no rig set is LENSED_ERROR. */
LensedStatus lensed_scene_set_scene_lights(LensedEngine *engine, const char *scene_lights_json, size_t *out_count);

/* Maps a scene lights document as lensed_scene_set_scene_lights does and adds the emitters to those already set, for a host's Plate + 3D choice.
 * An emitter already set (the plate's) within the rig's sources.track.matchRadiusDeg beyond the disk of a scene light is dropped, so a light in both draws once, from the scene (core/sources.js mergeSceneSources).
 * out_count, when not null, receives the number of emitters added from the scene. */
LensedStatus lensed_scene_add_scene_lights(LensedEngine *engine, const char *scene_lights_json, size_t *out_count);

/* Writes to out_width_mm the sensor width that sees what a spherical camera of horizontal aperture aperture_mm and focal length focal_mm sees through the rig's lens: aperture_mm times the rig's across image scale for a source at sources.assumedDistanceMm (the across efl at infinity focus) over focal_mm; with the rig's camera.fit "physical" or focal_mm 0, aperture_mm over the lens's nominal anamorphic squeeze, the squeeze without focus travel (lensed_core::sensor::rig_camera_sensor_width).
 * focal_mm 0 takes the lens as matching the camera: aperture_mm over the lens's nominal anamorphic squeeze.
 * A host matching a CG or 3D camera sets sensor.width to it; the sensor height follows the frame.
 * aperture_mm <= 0 or a null out_width_mm is LENSED_INVALID_ARGUMENT; no rig set is LENSED_ERROR. */
LensedStatus lensed_scene_camera_sensor_width(LensedEngine *engine, double aperture_mm, double focal_mm, double *out_width_mm);

/* Writes the horizontal aperture and focal length in mm of the camera of a scene lights document, so a host takes them from the scene it renders.
 * out_focal_mm receives 0 for a camera without a focal length; either output may be null.
 * A document without a camera, or a camera without a horizontal aperture, is LENSED_NOT_FOUND. */
LensedStatus lensed_scene_lights_camera(const char *scene_lights_json, double *out_aperture_mm, double *out_focal_mm);

/* Writes the focus distance in mm (sensor.focusDistanceMm, from the first surface vertex) that focuses a rig on a depth of the depth of field plate (from the plate camera center).
 * rig_json is the rig document before normalization, a sensor.z of "auto" moving with the focus; a depth that is not finite or not positive gives 1e9. */
LensedStatus lensed_focus_for_depth(const char *rig_json, double depth_mm, double *out_focus_mm);

/* Writes the focal lengths in mm that relate a rig's frame to directions from the plate camera center: the lens's efl focused at infinity, the magnification at the focus distance times that distance, and the plate camera's.
 * rig_json is the rig document before normalization, a sensor.z of "auto" moving with the focus; any output may be null. */
LensedStatus lensed_frame_focal(const char *rig_json, double *out_efl_mm, double *out_focus_mm, double *out_plate_mm);

/* Writes the sensor height in mm a host's frame of cols by rows pixels sets on a rig, as lensed_scene_set_sensor_size does (lensed_core::sensor::frame_sensor_height).
 * rig_json is the rig document before normalization; its sources.plateSqueeze says whether the frame holds a desqueezed plate.
 * cols or rows 0 or a null out_height_mm is LENSED_INVALID_ARGUMENT. */
LensedStatus lensed_frame_sensor_height(const char *rig_json, uint32_t cols, uint32_t rows, double *out_height_mm);

/* Writes the nominal anamorphic squeeze of a rig's lens (lensed_core::sensor::nominal_squeeze): lens.squeeze when the rig states it, else the squeeze of its prescription without focus travel, 1 for a spherical lens.
 * rig_json is the rig document before normalization.
 * A null out_squeeze is LENSED_INVALID_ARGUMENT. */
LensedStatus lensed_lens_squeeze(const char *rig_json, double *out_squeeze);

/* Writes the value each rig field renders with, one line per path of paths (newline separated): the override, else the rig file's value, else the section default (plugins/nuke/lensed_rig.py value), as JSON, null when there is none.
 * depthOfField.quality and the fields its rungs set take the values normalization gives them: a quality that names a rung shows the rung's values.
 * rig_json is the raw rig file and overrides_json the rig overrides; null or empty text is an empty document.
 * Invalid JSON is LENSED_INVALID_ARGUMENT; dst may be null to ask for the length, which out_len receives without the NUL. */
LensedStatus lensed_rig_field_values(const char *rig_json, const char *overrides_json, const char *paths, char *dst, size_t capacity, size_t *out_len);

/* Writes the rig overrides with a JSON merge patch of rig fields merged in, as compact JSON with sorted keys, "" when none are left (plugins/nuke/lensed_rig.py set_value and clear_value).
 * A null in the patch removes that override and the objects it leaves empty.
 * A field set under lens.barrel sets lens.walls to null when the rig file lists walls of its own.
 * lens.barrel.throat.enabled set to true gives each throat field that neither the overrides nor the rig file set the barrel's value.
 * sensor.focusDistanceMm set while sensor.z is a number sets sensor.z to "auto".
 * depthOfField.quality set to a rung removes the overrides of the fields the rung sets; set to "custom" it sets them to the values they rendered with.
 * A field a rung sets, set while the quality names a rung, sets the quality to "custom" and the other fields the rung sets to the values they rendered with.
 * A depthOfField override on a rig file without a depthOfField section also sets the quality it rendered with, unless the overrides name one.
 * rig_json and overrides_json may be null or empty; invalid JSON or a patch that is not an object is LENSED_INVALID_ARGUMENT; dst may be null to ask for the length. */
LensedStatus lensed_rig_overrides_merge(const char *rig_json, const char *overrides_json, const char *patch_json, char *dst, size_t capacity, size_t *out_len);

/* Writes whether each effect row of the rig file under the rig overrides is on (rowOn of core/switches.js), "true" or "false" per line of rows.
 * Each line of rows is "key\tkind\tswitches\tcomponents", the paths separated by spaces; the rig is normalized first, except for the finish kind.
 * Kinds: any (a switch is true), walls (the rig draws walls), edgeScatter (a rim or wall scatters), components (no switch is false and a component is true), finish (the lens, a surface, the barrel, or a wall names an edge finish other than none).
 * rig_json and overrides_json may be null or empty; invalid JSON, a rig that does not normalize, or an unknown kind is LENSED_INVALID_ARGUMENT; dst may be null to ask for the length. */
LensedStatus lensed_rig_rows_on(const char *rig_json, const char *overrides_json, const char *rows, char *dst, size_t capacity, size_t *out_len);

/* Writes the rigs of the lens library under dir (UTF-8), one line per rig, "<path under dir>	<menu label>", in the order and with the labels of the Nuke node's Lens menu (plugins/nuke/lensed_nuke.py library).
 * A rig is a JSON file that parses as an object with a lens; a folder that cannot be read lists nothing; dst may be null to ask for the length. */
LensedStatus lensed_lens_library(const char *dir, char *dst, size_t capacity, size_t *out_len);

/* Writes the lenses of the installed lens packs and of the user's own lenses (docs/PACKS.md), one line per lens, "<reference>	<menu label>	<file>", each pack by name and then "My lenses".
 * The roots are the studio folders of LENSED_LENS_PATH and the user folder; builtin_dir (may be null) is the host's own lenses folder, which lensed_lens_library lists.
 * dst may be null to ask for the length; with no pack and no user lens the text is empty. */
LensedStatus lensed_lens_menu(const char *builtin_dir, char *dst, size_t capacity, size_t *out_len);

/* Writes the file a lens reference names, with forward slashes: "pack:<pack id>/<file>", "user:<file>", or a path under builtin_dir (may be null).
 * A reference whose pack is not installed, or whose lens the installed pack does not have, is LENSED_NOT_FOUND with the message of docs/PACKS.md in lensed_last_error.
 * A refused reference (a "..", an absolute path, a backslash) is LENSED_INVALID_ARGUMENT; dst may be null to ask for the length. */
LensedStatus lensed_lens_resolve(const char *builtin_dir, const char *reference, char *dst, size_t capacity, size_t *out_len);

/* Sets the frame number: the frame of the animated values of the rig (docs/schema/animation.md) and of the flicker, and the seed of the sensor noise and grain.
 * The rig is normalized again only when an animated value differs from the frame before; animated values the rig cannot take are LENSED_ERROR. */
LensedStatus lensed_scene_set_frame(LensedEngine *engine, uint32_t frame);

/* Sets the inputs of the host: a JSON object of numbers by name, such as {"focalLength": 50, "focusDistance": 2000, "fNumber": 2.8}, which the input channels of the animation section read; "null" or "{}" removes them.
 * The rig is normalized again only when an animated value changes; values the rig cannot take are LENSED_ERROR, and the inputs before the call stay. */
LensedStatus lensed_scene_set_inputs(LensedEngine *engine, const char *json);

/* Draws a packed scene file (engine/lensed-gpu/README.md) in place of the scene built from the rig, until a scene input changes. */
LensedStatus lensed_scene_load_packed(LensedEngine *engine, const char *path);

/* Draws the scene and reads back every layer; view may be null for render.exposure and unit gains. */
LensedStatus lensed_render(LensedEngine *engine, const LensedView *view);

/* Writes the focus distance in mm from the first surface vertex that focuses the engine's rig (the rig set as JSON text under the overrides, the patch, the view rows, and the frame's animated values) on a depth in mm from the plate camera center.
 * A depth that is not finite or not positive, or at 1e9 mm or beyond, gives 1e9; a distance closer than the lens focuses is clamped when the rig renders. */
LensedStatus lensed_scene_focus_for_depth(LensedEngine *engine, double depth_mm, double *out_focus_mm);

/* The rig warnings of the rig the engine renders with, one per line, NUL terminated, into dst of capacity bytes; out_len receives the length without the NUL; "" when there are none.
 * They are the fields of the merged rig document this build does not know and a focus distance clamped to the lens's closest focus; dst may be null to ask for the length. */
LensedStatus lensed_scene_rig_warnings(LensedEngine *engine, char *dst, size_t capacity, size_t *out_len);

/* The names of the layers of the last render, one per line, NUL terminated, into dst of capacity bytes; out_len receives the length without the NUL.
 * dst may be null to ask for the length. */
LensedStatus lensed_layer_names(LensedEngine *engine, char *dst, size_t capacity, size_t *out_len);

/* Copies one layer of the last render: RGB floats at the sensor resolution, rows top first, out_channels is 3.
 * name is "beauty", "composite", a registry layer, or ghost_<id>; dst may be null to ask for the size, else it holds capacity floats. */
LensedStatus lensed_layer_get(LensedEngine *engine, const char *name, uint32_t *out_width, uint32_t *out_height, uint32_t *out_channels, float *dst, size_t capacity);

/* Flags of lensed_engine_set_memory_policy. */
/* Keeps only the layers a render's view names (and its per ghost layers), not the layers a composite was summed from. */
#define LENSED_MEMORY_KEEP_REQUESTED_LAYERS 1
/* Releases the engine's readback buffers after each render. */
#define LENSED_MEMORY_RELEASE_READBACK 2

/* Sets what a render keeps after it returns, a combination of the LENSED_MEMORY_ flags; 0, the default, keeps every layer read back and the readback buffers. */
LensedStatus lensed_engine_set_memory_policy(LensedEngine *engine, uint32_t flags);

/* The least and the most GPU memory share lensed_engine_set_memory_share takes. */
#define LENSED_MEMORY_SHARE_MIN 0.05
#define LENSED_MEMORY_SHARE_MAX 1.0

/* Sets the share of the adapter's memory the engine may use (0.7 when never set); the engines of a pool split it, and each render takes the share of the engine it renders for.
 * The scene the GPU engine holds is planned again at the next render: which caches are kept and whether a frame is refused may change, the picture does not.
 * A share outside LENSED_MEMORY_SHARE_MIN to LENSED_MEMORY_SHARE_MAX, or one that is not finite, is LENSED_INVALID_ARGUMENT; LENSED_GPU_BUDGET overrides it. */
LensedStatus lensed_engine_set_memory_share(LensedEngine *engine, double share);

/* Drops the layers of the last render, for a host that has copied what it needs; lensed_layer_get then finds none until the next render. */
LensedStatus lensed_layers_release(LensedEngine *engine);

/* Releases the GPU side of an engine and the layers of its last render, keeping its inputs, pack cache, and tracker history; the next render makes a GPU engine again and uploads the scene.
 * For a pooled engine this drops every GPU engine of its pool that no render holds now. */
LensedStatus lensed_engine_release_gpu(LensedEngine *engine);

#ifdef __cplusplus
}
#endif

#endif
