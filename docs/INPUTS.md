# Inputs

Lists the files that drive source extraction, what is read from each, and how color is interpreted.

The app's Input section has one `source` row: a path field for an image, an image sequence, or a video, read by the sidecar (`host/web/panes/sourcesInput.js`). A USD stage has its own `USD` row.

The Input section's Sources choice (`sources.mode`, `host/web/panes/sourceChoice.js`) sets where emitters come from:

| Option | `sources.mode` | Emits |
|---|---|---|
| Plate | `luminance` | the plate's sources |
| Position | `position` | the sources of a world position pass |
| 3D | `usd` | the lights of the open USD stage |
| Plate + 3D | `luminance+usd` | the stage's lights, and the plate's sources farther than `sources.track.matchRadiusDeg` beyond the disk of every stage light (`mergeSceneSources` in `core/sources.js`) |

- The option labels are those of the Sources choice of the Nuke node, the OpenFX plugin, and the After Effects plugin; Manual there is the app's manual source with the input's sources switched off (`emitters.plate`).
- With 3D the plate is shown and gives no sources.
- The quick panel's Plate sources switch (`emitters.plate`) emits or holds back the sources of the choice, and is dimmed while nothing the choice reads is loaded.

## Supported inputs

| Input | Decoded by | Read | Encoding |
| --- | --- | --- | --- |
| OpenEXR, single part | sidecar (`exr.py`, OpenImageIO) | every channel, half, float, or uint; scanline or tiled; any OpenEXR compression (none, rle, zip, zips, piz, pxr24, b44, b44a, dwaa, dwab); data window and display window; header attributes, camera metadata, colorspace hint | linear |
| OpenEXR, multi part | sidecar | every part; channels are named `part/channel` | linear |
| Radiance HDR (`.hdr`, `.pic`) | browser (`hdr.js`); sidecar when given as a path | RGB; flat, old style run length, and new style run length scanlines; `EXPOSURE` divided out; `-Y`/`+Y` and `+X`/`-X` orientations | linear |
| PNG | browser (`image.js` `decodePNG`); sidecar when given as a path | gray, gray alpha, RGB, RGBA, palette; bit depths 1 to 16; `tRNS` transparency; Adam7 interlacing | sRGB |
| JPEG | browser (`createImageBitmap`); sidecar when given as a path | RGB | sRGB |
| WebP, BMP, Targa, GIF | sidecar, given as a path or dropped (uploaded) | channels as OpenImageIO names them | sRGB |
| Other OpenImageIO formats (TIFF, DPX, and others) | sidecar when given as a path; TIFF and DPX also dropped (uploaded) | channels as stored | linear |
| USD stage (`.usd`, `.usda`, `.usdc`, `.usdz`) | sidecar (`usd.py`, usd-core) | every camera and every light (sphere, disk, rect, cylinder, distant, dome, portal, and geometry or mesh lights), instanced and referenced ones included, with a value per authored time code; a mesh or xform that is not a light when switched on | light color is linear |
| Video (`.mp4`, `.mov`, `.mxf`, `.mkv`, `.webm`) | sidecar (`video.py`, PyAV), one frame at a time by its index | frame count, frame rate, size, pixel format, and color tags (`/api/video/info`); frames decode to float32 RGB, through a 16 bit intermediate for sources above 8 bits per component | the file's encoded space, read from its color tags or chosen in the video row; converted to linear as each frame is read |

## Color rule

- EXR and Radiance HDR values are linear and are used as stored. EXR color is taken as premultiplied by alpha, the OpenEXR convention.
- PNG, JPEG, WebP, BMP, Targa, and GIF values are sRGB encoded. They are linearized with the inverse sRGB transfer function of IEC 61966-2-1, then multiplied by alpha (straight alpha). Alpha is not linearized.
- Embedded gamma (`gAMA`), chromaticities (`cHRM`), and ICC profiles are ignored, in the browser and in the sidecar. The browser decodes JPEG with `colorSpaceConversion: 'none'`.
- An EXR header names its primaries through `acesImageContainerFlag` (ACES2065-1, SMPTE ST 2065-4), `chromaticities`, or a string attribute whose name ends in `colorspace` (`exr.colorspace_hint`).
- Extraction converts the color pass from the hinted primaries, or from the `colorspace` passed to `/api/exr/emitters` (`rec709`, `acescg`, or `aces2065-1`), to the rig's working space (`render.colorspace`).
- Browser decoded plates are taken as Rec. 709.
- The sidecar preview (`/api/exr/preview`) converts three or four channels to Rec. 709 with the same hint, box averages to `maxSize`, then applies the sRGB transfer function.
- Browser display canvases are box averaged to at most 2048 pixels on the longer side before encoding (`DISPLAY_MAX_SIZE`).
- The plate layer, and the primary layer when `render.primarySource` is `relensed`, use the linear data of a browser plate as decoded.
- An EXR plate is rebuilt in the browser from sidecar previews with the default color channel guess (`host/web/gpu/plate.js`). Each pixel comes from the brightest preview in which no channel reaches the clip level.

| Constant (`host/web/gpu/constants.js`) | Value |
|---|---|
| `EXR_BRACKET_SIZE` | 2048 pixels on the longer side |
| `EXR_BRACKETS` | exposures of 0, -4, -8, -12, and -16 stops |
| `BRACKET_CLIP` | 0.9 |

## Plate values

A plate value that is not finite reads, each channel on its own and before any color conversion, as follows.

| Value | Reads as |
|---|---|
| NaN | 0 |
| Negative infinity | 0 |
| Positive infinity | 65504, the largest finite half float (`PLATE_POSITIVE_INFINITY`) |

A value of a depth of field layer (color, alpha, or depth) that is not finite reads as 0.

| Path | Where |
|---|---|
| Source extraction, in the browser, the sidecar, and the desktop app | `plate_value` in `engine/lensed-core/src/sources.rs` (`core/sources.js` through the WebAssembly core), `plate_values` in `host/py/lensed_host/sources.py` |
| The sidecar preview, and so the browser's EXR plate rebuilt from it | `exr.preview_png`; the box average of `read_channels` and `video.frame_channels` above step 1 |
| The desktop app's preview and box averages | `engine/lensed-session/src/api/footage.rs` and `image.rs` |
| A plate read by the command line tool and the desktop app's renders | `read_plate` and `read_depth_plate` in `engine/lensed-pack/src/plate.rs` |
| The OpenFX and After Effects plugins | the plate the host hands over (`plugins/ofx/src/lensed_ofx_render.cpp`, `plugins/ae/src/render.rs`) |

## USD scenes

`usd.py` reads a USD stage with usd-core. Both functions take a path to a stage file or an open `Usd.Stage` (such as the one Nuke's `node.getStage()` returns).

| Function | Does | Used by |
|---|---|---|
| `lights_and_camera(path, camera_prim, time)` | Returns one camera and the visible lights at one time code. | `/api/usd/emitters`, `/api/usd/camera` |
| `stage_inventory(path)` | Lists every camera and light, whatever its visibility, with a value per authored time code. | `/api/usd/inventory`: the sources pane's camera dropdown, frame slider, and light list |

Camera fields:

| Field | USD attribute | Value when not authored | Holds |
|---|---|---|---|
| `path` | | | the prim path |
| `cameraToWorld` | | | 16 numbers, row major, column vector convention |
| `focalLengthMm` | `focalLength` | 50 | the focal length times `lensUnitMm` |
| `horizontalApertureMm` | `horizontalAperture` | 20.955 | the horizontal aperture times `lensUnitMm` |
| `verticalApertureMm` | `verticalAperture` | 15.2908 | the vertical aperture times `lensUnitMm` |
| `fNumber` | `fStop` | 0 | the f-number |
| `focusDistance` | `focusDistance` | 0 | the focus distance in scene units |
| `projection` | `projection` | `perspective` | the projection |
| `clippingRange` | `clippingRange` | [1, 1000000] | [near, far] in scene units |

Lens units (`usd.py` `lens_unit`):

| `lensUnitSource` | `lensUnitMm` | Applies when |
|---|---|---|
| `hundredths` | 100 | the authored horizontal aperture times 100 is within 1 to 100 mm, or neither reading is |
| `millimeters` | 1 | the authored aperture times 100 is outside 1 to 100 mm and the authored aperture is inside it |

- With `hundredths`, an authored `focalLength` of 0.32 is a 32 mm lens. With `millimeters`, the values are as Nuke's USD camera writes them (50 and 20.955).
- In `lights_and_camera` the camera returned sets the factor; with no camera named, the first camera does. In `stage_inventory` the first camera sets the factor for every camera.
- The stage's `metersPerUnit`, the `sceneUnitToMm` of `/api/usd/camera` and `/api/usd/inventory`, the rig's `camera.sceneUnitToMm`, and the Nuke node's Scene unit do not change the camera's lens values.

Light fields:

| Field | Holds |
|---|---|
| `path` | the prim path |
| `type` | the USD schema type name (`SphereLight`), or the geometry prim's type name (`Mesh`) for a mesh light |
| `isGeometryLight` | whether the `LightAPI` schema is applied to a prim that is not one of the UsdLux light types |
| `position` | the world position |
| `direction` | the light's -z axis in world space, the direction light travels |
| `color`, `intensity`, `exposure` | the light's inputs; `color` is linear |
| `colorTemperature` | the color temperature when enabled; it is not applied to `color` |
| `radius`, `width`, `height`, `length` | the size inputs, scaled by the light's world scale |
| `angleDeg` | a distant light's `angle` |
| `visibility` | `inherited` or `invisible` |
| `purpose` | `default`, `render`, `proxy`, or `guide` |
| `lightLink` | the raw `includes` and `excludes` targets and `includeRoot` of an authored `lightLink` collection; absent without one |
| `subsets` | on a mesh, the names of its GeomSubsets |

- Light inputs are read from `inputs:<name>`, then from the bare `<name>` of the UsdLux schema before USD 21.02 (`usd.py` `_input`).
- The `lightLink` collection is not expanded against the stage.

`stage_inventory` fields:

| Field | Holds |
|---|---|
| `frameRange` | `{start, end, timeCodesPerSecond}` of the stage's authored time code range, or null without one |
| `cameras`, `lights` | one entry per prim with `path`, `animated`, and `samples`; a light entry also has `type` |
| `animated` | whether any attribute of the prim, transform ops included, carries authored time samples |
| `samples` | one `{time, ...}` entry per authored time code, or one entry with `time: null` at the default time code |
| `sources` | the meshes and xforms that are not lights, each `{path, type}` and for a mesh `subsets`; at most 2000 (`MAX_LISTED_SOURCES`), guide purpose left out |
| `metersPerUnit`, `metersPerUnitAuthored`, `upAxis` | the stage metadata; `metersPerUnit` is 0.01 when the stage does not author it |
| `lensUnitMm`, `lensUnitSource` | the lens unit factor applied to every camera |

### USD lights as emitters

`sources.emitters_from_lights(lights, camera_to_world, rig, selection, include_dome)` turns the lights of `lights_and_camera` or `stage_inventory` into emitters.

| Light | Placement | `angularRadius` |
|---|---|---|
| `SphereLight` | its world position | `asin(radius / distance)` |
| `DiskLight` | its world position | `atan(r / distance)`, `r` the radius |
| `RectLight` | its world position | `atan(r / distance)`, `r = sqrt(width * height / pi)` |
| `CylinderLight` | its world position | `atan(r / distance)`, `r = sqrt(length * 2 * radius / pi)` |
| `DistantLight` | `sources.assumedDistanceMm` back along its direction of travel | half its `angle` |
| `DomeLight` | skipped unless `include_dome` is true; then one placeholder emitter down the camera's -z axis at `sources.assumedDistanceMm`, with its own `color`, `intensity`, and `exposure` | pi |
| Mesh light (`LightAPI` on a mesh) and mesh source | one emitter at the placement candidate its selection entry picks | `atan(r / distance)`, `r` the candidate's radius |
| `PortalLight`, `GeometryLight`, `PluginLight` | no emitter | |

- Radiance is `color * intensity * 2 ** exposure * gain`.
- Emitters are ranked by luminance times solid angle, then by luminance, and capped at `sources.maxEmitters`.
- A light at or behind the camera plane (`position.z >= 0` in camera space, or a distant light's direction pointing away from -z) is skipped (`docs/ARCHITECTURE.md`, Emitter direction).
- USD extraction does not clip by field angle. `core/cutoff.js` decides vignetting, as for any other emitter.
- The emitters keep the light's direction from the camera. The renderer moves each one so its direct path image lands where the camera puts the light while the plate keeps the frame's geometry (`docs/schema/sources.md`, Placement on the plate).
- Each returned emitter carries `lightPath`, the source light's USD path. Renderers read it to name the source for its flicker (`docs/schema/flicker.md`), and a source with it draws no disk of its own.

Placement candidates of a mesh light or mesh source, recorded by `usd.py` `_place_geometry`:

| Candidate | Holds |
|---|---|
| `origin` | the prim's transform origin |
| `bounds` | the center of the world box of a mesh's points (`UsdGeom.PointBased.ComputeExtent`), or of an xform's children, and `r`, the radius of a disk with the area of the box's two largest sides |
| `subsetBounds` | for a mesh with GeomSubsets, the same box over the points of each subset's faces, by name |

- The mapping picks a candidate per selection entry (`_geometry_placement` in `sources.py`, `geometry_placement` in `scene_lights.rs`): `shape` `point` takes `origin`, otherwise the bounds of the subset `subset` names, else the whole `bounds`, else `origin`.
- An entry's `radius` replaces the candidate's. An `origin` has radius 0 without it.
- No face is read one by one, and a mesh's authored `extent` is not used.
- A mesh or xform that is not a light is read only when its entry in `sources.usd.lights` has `enabled` true, with color white, intensity 1, and exposure 0 until the entry sets them.
- The lights returned for mesh sources have type `GeometrySource` and `primType`.
- An xform with no geometry under it is a point at its origin with radius `radius`.

Occlusion (`lights_and_camera` with `occlusion`, `usd.py` `light_visibility`):

| Field | Default | Range | Holds |
|---|---|---|---|
| `visibleFraction` | 1 | 0 to 1 | the share of the light's emitting area the camera sees, by rays from sample points over the area to the camera |
| `visiblePosition` | `position` | world position | the centroid of the visible part |

- A positional light is placed at `visiblePosition`, every light's `angularRadius` is multiplied by `sqrt(visibleFraction)` (small angle approximation), and its radiance is unchanged.
- A light whose fraction is 0 after clamping is skipped and reported as `occluded`.
- Dome lights get neither field.
- A disk is sampled with a Vogel spiral of 96 points (`OCCLUSION_SAMPLES`) and a rectangle with a grid of side 10 (`OCCLUSION_GRID`).
- The sources pane sets it with Occlusion (`sources.usd.occlusion`) and Ignore (`sources.usd.occlusionIgnore`) in the USD block, and reads the stage again when either changes.
- A stage file read again with its layer files unchanged (path, modification time, and size) reuses the open stage, and with it the triangles of meshes whose points and transforms do not change; at most `OPEN_STAGES_MAX` (4) files stay open.
- With numpy, the triangles, their grid, and the ray tests run on arrays with the arithmetic of the loop without numpy, and give the same fractions and centroids.
- Two threads that read one stage file at once get one open stage.
- One occlusion computation runs at a time in the sidecar (`_occlusion_lock`); a request that arrives during another waits for it.
- Each light's `visibleFraction` and `visiblePosition` are kept for a stage read from a file (`_visibility_cache`, at most `VISIBILITY_CACHE_MAX` lights, least recently used dropped first). The key is the file and its layer signature, the time code, the Ignore patterns, the camera position, and the light's path, world matrix, type, position, direction, and size inputs. A stage passed in open (the Nuke node's) is not kept.

| `/api/usd/emitters` with occlusion on the attic sample's night shot (524 lights, 1340 meshes), measured 2026-12-12 | Seconds per request |
|---|---|
| Frame 1, the first read of the stage | 4.6 |
| Another frame alone | 3.8 to 3.9 |
| Two frames at once | 3.9 and 7.6 |
| Three frames at once | 4.0, 7.8, and 11.4 |
| The same frame twice at once | 4.0 each |
| Frame 1 again after another frame, or after occlusion off and on | 0.15 |
| Occlusion off | 0.14 |

Selection (`sources.usd.lights` of the rig document, `{<path>: {...}}`):

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | on for a light, off for a mesh or xform | boolean | Emits the light; `false` skips it, and a mesh or xform is read only with `true`. |
| `gain` | 1 | >= 0 | Scales the light's radiance. |
| `color` | the light's own | three numbers >= 0, linear | Replaces the light's color. |
| `intensity` | the light's own | >= 0 | Replaces the light's intensity. |
| `exposure` | the light's own | number, stops | Replaces the light's exposure. |
| `shape` | `auto` | `auto`, `bounds`, or `point` | Picks the placement candidate of a mesh light or mesh source. |
| `subset` | absent | a GeomSubset name of the mesh | Places the emitter on that subset's faces. |
| `radius` | the candidate's | >= 0, scene units | Replaces the radius computed from the box. |

A light missing from the selection is enabled at gain 1. The sources pane sets every field per source, in the list under each light, in the meshes list, and in the From the host block's rows.

`POST /api/usd/emitters`:

- accepts `scene`, a `lights_and_camera` dict a host read itself (`docs/SCENE.md`, `link.sceneLights`), in place of `path`, `cameraPrim`, and `time`; the stage is then not opened;
- scales scene units by the stage's `metersPerUnit` times 1000 when the stage authors it, else by `camera.sceneUnitToMm` (`_stage_unit_to_mm` in `serve.py`);
- reports `skipped`, the lights that produced no emitter, each with its `path`, `type`, and `reason`: `disabled`, `dome`, `unsupportedType`, `occluded`, or `behindCameraOrNoDirection`;
- with `occlusion` true reads a stage file with `lights_and_camera`'s `occlusion`, and `occlusionIgnore` (a string of fnmatch patterns separated by spaces or commas) as its `occlusion_ignore`; both are ignored with `scene`, whose host read its own.

The mapping has a Rust implementation in `engine/lensed-core`, `scene_lights::emitters_from_scene_lights(scene, rig)`. `scene` is the dict of `lights_and_camera` as JSON (`SceneLights`). It does what `POST /api/usd/emitters` does after reading the stage (`stage_unit_to_mm`), with the rig's `sources.usd.lights` and `sources.usd.includeDome`. Its emitters carry `lightPath`. The C ABI runs it in `lensed_scene_set_scene_lights` (`docs/PLUGINS.md`).

Parity: `engine/lensed-core/tests/dump_scene_lights_fixture.py` (run with `uv run python` from `host/py`, optionally with a stage file to add as one more case) writes scenes, their rig patches, and the emitters `sources.py` makes of them to `engine/lensed-core/tests/fixtures/scene_lights.json`. `engine/lensed-core/tests/scene_lights.rs` requires the same emitters in the same order, each number within 1e-9 relative (1e-9 absolute below 1).

The fixture cases cover:

- every light type;
- distant lights ahead of and behind the camera;
- a dome with `includeDome` off and on;
- lights behind and on the camera plane;
- a selection with one light disabled and gains of 3 and 0.5;
- a stage with `metersPerUnit` authored (0.01 and 1) and one without;
- a rotated and translated camera in both matrix layouts;
- the `acescg` working space;
- more lights than `sources.maxEmitters` with equal ranks;
- occluded lights, mesh sources, and placement candidates.

### Rig fields

Camera lens match (`core/usdcamera.js`, `cameraLensReport(samples, lensEflMm, sceneUnitToMm)`), shown under the camera row after a scan or a camera choice:

| Case | Verdict | `camera.fit` | Note |
|---|---|---|---|
| Focal length constant, within 2 percent of the lens efl | `match` | either | the focal length matches the lens |
| Focal length constant, more than 2 percent off | `mismatch` | `camera` | plain note: the camera's and the lens's focal lengths, sensor width fitted to the camera |
| Focal length constant, more than 2 percent off | `mismatch` | `physical` | warning: ghosts and the plate do not line up |
| Focal length animated | `animated` | `camera` | the range, the first sample's focal length the sensor width is fitted to, and the count of samples more than 2 percent from it; a warning when that count is above 0 |
| Focal length animated | `animated` | `physical` | warning with the range and the count of samples off the lens |
| Focus distance constant and above 0 | | `sensor.focusDistanceMm` set to focusDistance times `camera.sceneUnitToMm` when the camera is chosen |
| Focus distance animated | | reported with its range, not applied |

| Constant | Value |
|---|---|
| `FOCAL_MISMATCH_TOLERANCE` | 0.02, relative |
| `CONSTANT_TOLERANCE` | 1e-4, relative spread below which a value counts as constant |
| Wavelength of the lens efl in the sources pane | 587.56 nm |

`sources.usd` (rig schema, `docs/schema/sources.md`):

| Field | Default | Range or values | Does |
|---|---|---|---|
| `path` | `""` | string | Holds the stage path last extracted. |
| `camera` | `null` | a prim path or `null` | Picks the camera; `null` is the stage's first camera. |
| `lights` | `{}` | the selection above | Holds the per source choices. |
| `includeDome` | `false` | boolean | Includes dome lights as one placeholder emitter. |
| `frame` | `null` | a time code or `null` | Sets the time code passed to `/api/usd/emitters` as `time`; `null` is the stage's default time. |
| `occlusion` | `true` | boolean | Hides the part of each light the stage's meshes cover from the camera; passed to `/api/usd/emitters` as `occlusion`. |
| `occlusionIgnore` | `""` | string | Lists prim path patterns of meshes that do not block, separated by spaces or commas; passed as `occlusionIgnore`. |

- Choosing a camera sets `sensor.width` from its `horizontalApertureMm` through `cameraSensorWidth` (`core/sensor.js`, `camera.fit`) and `sensor.height` to its `verticalApertureMm`, from the camera's first time sample. With `camera.fit` `camera` the width is the aperture times the lens's x z section efl over the first sample's focal length, and it is not set again per frame.
- The note under the camera row follows the Lens fit choice and the lens.
- With no plate loaded, a stage with an authored time code range opens as a frame sequence of its integer time codes at its `timeCodesPerSecond`. The sequence frame is the `time` passed to `/api/usd/emitters`, and `frame` is set to the playhead when playback stops (`docs/RENDERING.md`, Sequence playback).
- A stage opens over a loaded plate or plate sequence and leaves it loaded and shown; the frames are the plate's.
- Over a plate sequence each frame reads the stage at the time code equal to its frame number: frame 12 of `night.%04d.exr` reads time code 12. A time code between or beyond the stage's samples is evaluated by usd-core, interpolated or held. The frame row is hidden.
- Over a single plate the stage is read at `frame`.
- The stage's lights are not tracked; tracking (`docs/TRACKING.md`) applies to the plate's sources.
- Opening a plate while a stage is open keeps the stage. The header names both, and Clear closes both.
- A scene file keeps the plate or sequence in `inputs` and the stage in `sources.usd.path`; opening it opens the plate, then the stage over it, when the Sources choice reads a stage (`docs/SCENE.md`).

Errors of the USD routes:

| Case | Answer |
|---|---|
| a file usd-core cannot read (`usd.StageError`) | 400, "`<file>` could not be read as a USD stage", with usd-core's first message about the file's content when it gives one |
| a stage, or a host's `scene`, without a camera | 400, "`<file>` has no camera to place its lights from" (`/api/usd/emitters`, `/api/usd/camera`) |

### Known limits (USD)

- Per frame focus and zoom are not read from the stage: an animated focus distance or focal length is reported, not applied. Keys on `sensor.focusDistanceMm` and `lens.zoom.position` animate them (`docs/schema/animation.md`).
- `lightLink` collections are reported raw. The sources pane and the emitter mapping do not use them.
- Only meshes block lights in occlusion: curves, points, and implicit shapes such as `Sphere` and `Cube` prims do not.
- A mesh source is one emitter with a disk's angular size and uniform radiance: no outline, per face radiance, texture, or direction of emission.
- A mesh light emits toward the camera whichever way its faces point.
- The Nuke node lists the lights of the scene with a switch and a gain each. The other per source fields, and the meshes and xforms, are set in the app or in the rig's `sources.usd.lights`.
- A dome light's emitter is one placeholder: it ignores the dome's texture and angular distribution.
- Barn doors, shaping (`inputs:shaping:*`), and `normalize` are not read.
- Color temperature is reported and not applied.
- Lights and the camera are evaluated at one time code per request: the requested time, else the stage start time when the stage authors a time range, else the default time. Time codes between integers are not played back.

## Video

Reads a video file as a frame sequence: the sidecar lists its frames and decodes each one as it is asked for (`video.py`, `footage.py`).

| Route | Does |
|---|---|
| `GET /api/video/info` | Reads the file's size, frame rate, frame count, pixel format, and color tags. |
| `GET /api/sequence` | Lists the file's frames, 0 to the frame count less one, with the file's path as `pattern`, `video` true, and `fps`, `width`, and `height`. |
| `GET /api/exr/info`, `POST /api/exr/preview`, `POST /api/exr/emitters` | Read one frame of the file as an image of float channels `R`, `G`, `B`. |
| `GET /api/video/frame` | Returns one frame's pixels: the width and height as little endian uint32, then float32 RGB, pixel interleaved, rows top first. |

| Field | Default | Range or values | Does |
|---|---|---|---|
| `path` | | a video file | Names the video. |
| `frame` | 0 | 0 based | Names the frame. |
| `inputSpace` | from the file's color tags | an id from the input color spaces table | Names the space the video is encoded in. |
| `maxSize` (`/api/video/frame`) | none | pixels | Box averages the frame until the longer side fits. |

| Constant (`video.py`) | Value | Holds |
|---|---|---|
| `DEFAULT_SPACE` | `rec709_bt1886` | the input space of a file whose color tags name none |
| `FORWARD_FRAMES` | 48 | the frames ahead of the last one read that are reached by decoding forward |
| `MAX_OPEN_FILES` | 2 | the files kept open for frame reads |
| `FRAME_CACHE_BYTES` | 768 MB | the linear frames kept for the reads that follow one another on a frame |

- A frame's index is its presentation time from the stream's start times the frame rate, rounded.
- A frame further ahead than `FORWARD_FRAMES`, or behind the last one read, is reached by a seek to the key frame before it.
- Frames decode to float32 RGB in the file's encoded space, and each is converted from the input space to scene linear Rec. 709 through `color.py` as it is read. Sources with more than 8 bits per component decode through a 16 bit intermediate.
- A frame's `info` carries the attributes of the header attribute table below in `metadata`, and the file's probe with `frames` and `inputSpace` in `video`.
- The sources pane opens a video as a sequence and shows a video row with the file's format and a `space` selector for the input space.
- The viewport reads a video frame's plate through `/api/video/frame` at up to `EXR_BRACKET_SIZE` pixels on the longer side; a render in the desktop app reads it at the video's size.
- A scene names a video as `inputs.sequence`, with the file's path as `pattern` and the input space as `inputSpace` (`docs/SCENE.md`).
- The command line tool (`lensed render`) decodes no video and refuses a scene or `--plate` that names a video file. Such a scene renders in the app, or after its video is converted to an EXR sequence (Import to an EXR sequence, below).

### Import to an EXR sequence

`POST /api/video/import` converts a video to a linear OpenEXR frame sequence. The app opens a video without it.

| Step | Route | Does |
|---|---|---|
| Import | `POST /api/video/import` | Starts the conversion as a background job. |
| Progress | `GET /api/video/progress` | Polls the job. |

| Import field | Default | Range or values | Does |
|---|---|---|---|
| `path` | | a video file | Names the video. |
| `name` | | string | Names the plate folder and the frame files. |
| `colorspace` | | an id from the input color spaces table | Names the space the video is encoded in. |
| `firstFrame`, `lastFrame` | the whole file | 0 based, inclusive | Limit the frame range. |
| `maxSize` | none | pixels | Scales frames down until the longer side fits. |

- A colorspace the loaded OCIO config does not hold, a frame number that is not a whole number from 0, a `lastFrame` before `firstFrame`, or a `firstFrame` past the file's last frame is refused with a 400 before the job starts (`video.check_import`).
- Frames are written to `project/plates/<name>/<name>.<frame>.exr`, `<frame>` zero padded to at least four digits (`MIN_PADDING`).
- Frame numbers in the written sequence are the video's decode order, 0 based; a range keeps its original numbering.
- Frames decode to float32 RGB in the file's encoded space. Sources with more than 8 bits per component decode through a 16 bit intermediate.
- Every frame is converted from the chosen input space to scene linear Rec. 709 through `color.py` before it is written.
- The playback transport reads `lensed:framesPerSecond` as the sequence frame rate (`docs/RENDERING.md`, Sequence playback).

Header attributes of an imported frame, and `metadata` of a frame read from the file:

| Attribute | Holds |
|---|---|
| `lensed:colorSpace` | `linear Rec. 709` |
| `lensed:inputColorspace` | the label of the chosen space |
| `lensed:inputColorspaceId` | the id of the chosen space |
| `lensed:sourceFile` | the video's file name |
| `lensed:sourceFrame` | the frame's index in the video |
| `lensed:framesPerSecond` | the video's frame rate, when the container reports one |

Default input space, from the video's color tags (`video.colorspace_hint`):

| Primaries | Transfer | Input space |
|---|---|---|
| BT.709 | BT.709 or SMPTE 170M | Rec. 709 (BT.1886) |
| BT.709 | sRGB | sRGB |
| BT.709 | linear | Linear Rec. 709 |
| BT.2020 | PQ | Rec. 2020 PQ |
| BT.2020 | HLG | Rec. 2020 HLG |
| any other combination, or no tags | | Rec. 709 (BT.1886) |

## Input color spaces

`color.py` converts a plate from a named input space to the scene linear working space through OpenColorIO's built in studio config (`ocio://studio-config-latest`, else `ocio://default`).
The `space` selector of the sources pane's video row lists these spaces.

| Id | Input space | OCIO color space |
| --- | --- | --- |
| `srgb` | sRGB | `sRGB Encoded Rec.709 (sRGB)` |
| `rec709_bt1886` | Rec. 709 (BT.1886) | `Rec.1886 Rec.709 - Display` |
| `rec2020_pq` | Rec. 2020 PQ | `Rec.2100-PQ - Display` |
| `rec2020_hlg` | Rec. 2020 HLG | `Rec.2100-HLG - Display` |
| `logc3_awg3` | ARRI LogC3 Wide Gamut 3 | `ARRI LogC3 (EI800)` |
| `logc4_awg4` | ARRI LogC4 | `ARRI LogC4` |
| `slog3_sgamut3cine` | Sony S-Log3 S-Gamut3.Cine | `S-Log3 S-Gamut3.Cine` |
| `redlog3g10_rwg` | RED Log3G10 Wide Gamut | `Log3G10 REDWideGamutRGB` |
| `canonlog3_cinemagamut` | Canon Log 3 Cinema Gamut | `CanonLog3 CinemaGamut D55` |
| `vlog_vgamut` | Panasonic V-Log V-Gamut | `V-Log V-Gamut` |
| `acescct` | ACEScct | `ACEScct` |
| `acescg` | ACEScg | `ACEScg` |
| `aces2065_1` | ACES2065-1 | `ACES2065-1` |
| `linear_rec709` | Linear Rec. 709 | `Linear Rec.709 (sRGB)` |

- A space missing from the loaded config is left out of the list.
- `GET /api/health` reports the spaces available (`colorspaces`) and a note for each one left out (`colorspaceNotes`).
- An EXR is not read through this list: its primaries come from its header hint, or from a scene's `inputs` (`docs/SCENE.md`).

## Channel guess

`channels.guess(names, preset)` picks the position and color triplets. A name splits into part (`part/`), layer (before the last dot), and component (after the last dot). Presets match layer or part names:

| Preset | Position | Color, in priority order |
| --- | --- | --- |
| `vray` | `VRaySamplerInfo`, `samplerInfo`, `pointWorld`, `Pworld`, `worldPosition` | bare `R G B`, `rgba`, `rgb`, `RGB_color`, `beauty` |
| `karma` | `P`, `Pworld`, `worldPosition` | `Cd`, `C`, `beauty`, `rgba`, bare |
| `arnold` | `P`, `Pworld`, `position` | `rgba`, bare, `beauty`, `rgb` |
| `generic` | `P`, `Pworld`, `Pw`, `worldPosition`, `position`, `pointWorld`, `samplerInfo`, `wp` | bare, `rgba`, `rgb`, `beauty`, `C`, `Cd`, `color`, `RGB_color`, `combined` (Blender `ViewLayer.Combined`) |

- Matching ignores case and every character other than letters and digits.
- A preset name of four or more characters also matches as a suffix, such as `vrayextratex_samplerinfo`.
- Components are `x y z`, `r g b`, or `red green blue`.
- When no preset name matches, color falls back to the first group with red, green, and blue components, then to a lone `Y` channel used for all three.

## Known limits

- Deep EXR parts are listed by `info` and refused by `read_channels`.
- Mipmap and ripmap levels other than the first are ignored.
- Luminance and chroma EXRs (`Y RY BY`) are read as OpenImageIO converts them.
- Radiance `32-bit_rle_xyze` files are refused by the browser decoder, and resolution lines with X before Y (rotated images) are refused.
- Radiance mantissas are decoded as `(m + 0.5) * 2^(e - 136)` in the browser (Radiance `colr_color`) and as `m * 2^(e - 136)` by OpenImageIO, a difference under half a code value.
- JPEG decodes through the browser at 8 bits per channel. Exif orientation is applied by the browser and not by the sidecar.
- A PNG or JPEG holds values up to 1.0, and the extraction threshold has to be at or below 1.0 for such plates.
- The browser hides the path of a dropped file. EXR and USD files reach the sidecar by path on disk or by upload.
- Emitter distances from a position pass are scaled by the rig's `camera.sceneUnitToMm`.
- A video's frame count is the container's count when it reports one, else the duration times the frame rate, rounded. With neither, the file lists one frame, and an import is not range checked ahead of decoding.
- A video whose frame times do not match its frame rate (a variable frame rate) is read from its first frame in decode order.
- An import reads frames in order from the start of the file. An import with a `firstFrame` into the file decodes the frames before it.
- Video color tag recognition covers the combinations in the default input space table. Any other file needs the input space chosen by hand.

## Sources

- IEC 61966-2-1:1999, sRGB transfer function.
- PNG Specification, Third Edition, W3C, 2025.
- Greg Ward, "Real Pixels", Graphics Gems II, 1991, and the Radiance file format notes.
- SMPTE ST 2065-4, ACES image container file layout.
- OpenEXR file layout and multi part documentation, openexr.com.
- OpenColorIO documentation and built in configs, opencolorio.org (the studio config names the transfer functions and primaries in the input color spaces table).
- PyAV documentation, pyav.org (FFmpeg bindings used by `video.py`).
