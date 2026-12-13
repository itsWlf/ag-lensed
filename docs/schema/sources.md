# sources

Sets how emitters are extracted from a plate, a position pass, or a USD stage.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `mode` | `luminance` | `luminance`, `position`, `usd`, `luminance+usd` | Selects the source of emitters. |
| `threshold` | 1.0 | >= 0 | Sets the luminance at or above which a plate pixel joins a source. |
| `gain` | 1 | >= 0 | Multiplies the radiance of every emitter taken from the plate. |
| `minPixels` | 2 | integer >= 1 | Drops components with fewer pixels. |
| `maxEmitters` | 512 | integer >= 1 | Caps the emitter count, brightest first. |
| `assumedDistanceMm` | 1e9 | > 0 | Sets the distance of emitters in `luminance` mode. |
| `overscan` | 0.5 | >= 0 | Sets how far beyond the frame, as a fraction of its width and height, emitters are shown and placed. |
| `plateSqueeze` | `desqueezed` | `desqueezed`, `squeezed` | Sets how the plate's pixels relate to the sensor. |
| `track` | see below | object | Holds the frame to frame tracking settings. |
| `usd` | see below | object | Holds the USD stage choices. |

- `mode` `luminance` reads the plate only and places emitters at `assumedDistanceMm` in the direction of their pixel through a pinhole of the rig's image scale for a source at that distance (`imageScale` in `core/sources.js`). The renderer moves them onto their pixel through the lens (Placement on the plate).
- The image scale follows `sensor.z` and `sensor.focusDistanceMm`: at infinity focus it is the paraxial efl, and at close focus it grows with the sensor's distance behind the back focal plane. A plate source's radiance is its plate value times the scale's area over the efl's. `position` reads a world position pass plus a camera matrix. `usd` reads lights from a USD stage.
- `luminance+usd` reads the plate as `luminance` does and the lights of a USD stage as `usd` does, and emits them merged by `mergeSceneSources` with `sources.track.matchRadiusDeg`.
- The app's Sources choice sets `mode`: Plate is `luminance`, Position `position`, 3D `usd`, and Plate + 3D `luminance+usd` (`host/web/panes/sourceChoice.js`). A host's Sources choice is its own setting (`docs/SCENE.md`, Sources in a host window).
- `lensed render` and the native renderer extract `luminance` only; the other modes need the emitters the app sends.
- `gain` applies to the plate's sources in `luminance`, `position`, and `luminance+usd` modes, in `core/sources.js`, `lensed_core::sources`, and `host/py/lensed_host/sources.py`. The threshold, the sizes, and the order by power are the plate's own.
- Plate edge extrapolation (`docs/EDGE.md`) places an emitter center at most `overscan` outside the plate. The lens clips emitters by field angle (`core/cutoff.js`).
- `plateSqueeze` `squeezed` is the sensor image of an anamorphic lens, one sensor pixel per plate pixel. `desqueezed` is stretched across by the lens squeeze, as is every spherical image.
- `plateSqueeze` sets the sensor height for the plate (`sensor`). The pinhole maps a plate pixel to the same direction either way.
- Loading an EXR whose pixel aspect (`PixelAspectRatio`, or the camera metadata's `pixelAspect`) is above 1.01 sets `squeezed`. A pixel aspect of 1 leaves the field unchanged.
- The viewport's desqueeze stretches the view by the squeeze times the sensor pixel's width over its height, 1 for a desqueezed plate.
- `mergeSceneSources(plate, scene, radiusDeg)` in `core/sources.js` (`merge_scene_sources` in lensed-core, `lensed_scene_add_scene_lights` in lensed-ffi) keeps the scene's emitters and each plate emitter that lies further than `radiusDeg` beyond the disk of every scene emitter. Hosts pass `sources.track.matchRadiusDeg`.

`sources.track` (`docs/TRACKING.md`):

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Carries a source that leaves the frame along its angular velocity while `fieldReach` finds its light on the sensor. |
| `matchRadiusDeg` | 1.0 | > 0 | Sets the largest angle between a track's predicted direction and an emitter matched to it. |
| `maxCarryFrames` | 240 | integer >= 0 | Caps the frames a source is carried. |
| `fadeStartFrames` | 240 | integer >= 0 | Sets the frames a carried source keeps its radiance before it falls linearly to 0 at `maxCarryFrames` (`carryFade`). |
| `damping` | 0 | [0, 1] | Sets the fraction of a carried source's angular velocity lost per frame. |
| `cameraMotion` | true | boolean | Predicts a track without a velocity of its own with the motion the tracks share (`sharedMotion`). |
| `motionSearchDeg` | 15 | (0, 90] | Sets the largest angle between a direction and the detection it is paired with when the shared motion is estimated. |
| `backward` | true | boolean | Tracks from the last frame to the first as well (`trackSequence`). |

`sources.usd` (`docs/INPUTS.md`):

| Field | Default | Range or values | Does |
|---|---|---|---|
| `path` | `""` | string | Holds the stage path last extracted. |
| `camera` | null | string or null | Names the camera prim. null is the stage's first camera. |
| `lights` | `{}` | `{<path>: {enabled, gain, color, intensity, exposure, shape, subset, radius}}` | Holds the choices per light. |
| `includeDome` | false | boolean | Includes dome lights as a placeholder emitter. |
| `frame` | null | number or null | Holds the time code read. |
| `occlusion` | true | boolean | Hides the part of each light the stage's meshes cover from the camera. |
| `occlusionIgnore` | `""` | string | Lists prim path patterns of meshes that do not block, separated by spaces or commas. |

## Placement on the plate

Moves an emitter that comes from a picture position in the plate, a USD light or a plate source, so its direct path image lands on that position (`engine/lensed-pack/src/placement.rs`).

- The plate keeps the frame's geometry when the depth of field images it with `depthOfField.compensateDistortion` on, or when the depth of field does not image it and `render.primarySource` is not `relensed`. Otherwise every emitter keeps its direction.
- A USD light (an emitter with `lightPath`) is at the picture position its camera gives it: its direction from the entrance pupil (`fromEntrancePupil`) through a pinhole of the image scale for a source at `assumedDistanceMm` (`fieldPosition`). With `camera.fit` `physical` it keeps its direction.
- A plate source (an emitter with `pixelCount` above 0, or `carried`) is at the image of its direction from the lens origin through that pinhole, the pixel it was extracted from. With `mode` `position` its direction is from the entrance pupil, as a USD light's, and with `camera.fit` `physical` it keeps its direction.
- The emitter moves, at its distance from the entrance pupil (a `luminance` plate source: from the lens origin), to the direction whose direct path image (`chief_ray_image` in lensed-pack, `chiefRayImage` in `core/starburst.js`) lands on its picture position. That distance and the radiance do not change.
- A USD light keeps its angular radius. A plate source's solid angle is multiplied by the solid angle a sensor area sees through the lens over the one it sees through the pinhole, `cos^3(theta') abs(det(ds'/dp)) across down / cos^3(theta)` at the nearest point of the map, with s' the slopes of the map's chief ray at sensor point p (`plate_solid_angle`).
- The direction is read from a map of the 550 nm chief rays that land on nodes over the frame and its overscan, traced back through the stop center without clipping (`chief_ray_from_sensor`, `docs/schema/render.md`, STMaps), Catmull-Rom between the nodes. Every point of such a ray images on its node, at any distance.
- A node is exact when the direct path image of its ray, for a source at `assumedDistanceMm`, lands within `PLACEMENT_EXACT_PX` of it; nodes are checked within two node spacings of the frame. Where the interpolation at the frame's nearest point weighs a node that is not exact, Newton steps on the direct path image take the direction on from the map's.
- In the frame the emitter lands on its picture position. Past the frame it takes the Newton change of the frame's nearest point, and past the overscan the ray of the overscan's nearest point with its slopes moved by the difference of the two points' pinhole slopes, so the direction is continuous across both edges.
- Where the direct path image jumps (it moves from the chief ray to the centroid of the rays that pass the rims), no direction lands between, and the emitter takes the direction of the Newton step that lands nearest.
- The map is kept per lens, sensor size and position, focus distance, `assumedDistanceMm`, and `overscan`, and each placement per emitter direction and distance.

| Constant | Value | Does |
|---|---|---|
| `PLACEMENT_NODES_X` | 65 | Map nodes across the frame and its overscan; rows follow the aspect ratio, at least 2. |
| `PLACEMENT_EXACT_PX` | 0.001 | Distance in sensor pixels within which a node's direct path image makes it exact. |
| `PLACEMENT_STEPS` | 8 | Most Newton steps of an emitter. |
| `PLACEMENT_TOL_PX` | 0.002 | Distance in sensor pixels from the picture position that ends the steps. |
| `PLACEMENT_HALVINGS` | 6 | Halvings of a step that loses the image or lands farther. |
| `PLACEMENT_KEPT` | 8192 | Placements kept per map. |

Measured on the Canon EF 24mm f/1.4L II of US 7,715,117 (1920 by 1080, sensor width fitted to a 24 mm camera of 20.955 mm aperture) and the Cooke Anamorphic/i Special Flare 50mm lookalike, a 13 by 9 grid of frame positions corner to corner, USD lights at 0.3, 1, 6 m and 1e9 mm and plate sources (`engine/lensed-pack/tests/placement_lands.rs`), 2026-12-12:

| Lens | Farthest landing, pixels | Positions at a jump of the direct path image |
|---|---|---|
| Canon EF 24mm f/1.4L II | 0.0004 | 0 |
| Cooke Anamorphic/i Special Flare 50mm | 0.0027 | 2, top and bottom edge, 6 m |

Placement of 512 USD lights per frame on the CPU of the development workstation, `--release`, the light directions new each frame, 2026-12-12:

| Lens | Map, first frame, ms | Each frame, ms |
|---|---|---|
| Canon EF 24mm f/1.4L II | 6 to 14 | 0.2 |
| Cooke Anamorphic/i Special Flare 50mm, lights over the frame and 30 percent past each edge | 83 | 58 |
