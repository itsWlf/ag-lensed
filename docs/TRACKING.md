# Source tracking

Matches emitters from frame to frame, measures their angular velocity, and carries a source that leaves the frame (`core/track.js`).

On `lenses/dgauss.50mm.json` at f/2 the last ghost reaches the sensor up to 73 degrees off axis, and the frame ends at 19.7 degrees horizontally (`docs/EDGE.md`).

## Rig fields

`sources.track`:

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | `false` | boolean | Carries sources that leave the frame. Matching and velocity are measured either way. |
| `matchRadiusDeg` | 1.0 | > 0, degrees | Sets the largest angle between a track's predicted direction and an emitter matched to it. |
| `maxCarryFrames` | 240 | integer >= 0, frames | Sets the most frames a source is carried after it was last seen. |
| `fadeStartFrames` | 240 | integer >= 0, frames | Sets the frames a carried source keeps its radiance before the linear fade of `carryFade`. |
| `damping` | 0 | [0, 1] | Sets the fraction of a carried source's angular velocity lost per frame. |
| `cameraMotion` | `true` | boolean | Predicts a track that has no velocity with the motion the tracks share (`sharedMotion`). |
| `motionSearchDeg` | 15 | (0, 90], degrees | Sets the largest angle between a direction and the nearest detection paired with it for the shared motion. |
| `backward` | `true` | boolean | Tracks from the last frame to the first as well and carries a source backward before its first frame (`trackSequence`). |

## The rule

`trackEmitters(previous, current, rig, dt = 1, options)` advances the tracked emitters of the previous frame to the current frame.

| Argument | Holds |
|---|---|
| `previous` | the array `trackEmitters` returned for the previous frame, or `[]` |
| `current` | the emitters extracted for the current frame |
| `rig` | the rig document |
| `dt` | the number of frames between the two, > 0 |
| `options.cutoff` | `true` by default; `false` skips the field reach test of step 8 |
| `options.table` | a field table of `core/cutoff.js` for the rig; by default one is built and kept between calls |

It returns the current emitters in their order, followed by the carried emitters of the tracks not matched in this frame.

1. **Prediction.** Each previous track predicts its direction by rotating it by its angular velocity times `dt`. The velocity is a rotation vector, axis times rate in radians per frame. A direction moves along a great circle at a constant angular rate, which is a straight line in the pinhole image. A track seen in one frame only has no velocity and predicts its own direction. A carried track's velocity is first multiplied by `(1 - damping)^dt`: damping 0 keeps the velocity, and damping 1 stops the source where it was last seen.
   With `cameraMotion`, a track without a velocity of its own is rotated by the shared motion: the componentwise median of the step velocities when at least two tracks (`SHARED_MOTION_MIN`) have one, else the componentwise median of the rotations from each previous direction to its nearest detection within `motionSearchDeg`. The second form is used only when it brings at least two directions, and at least half of the paired ones, within `matchRadiusDeg` of a detection.
2. **Matching.** Predictions are matched to the current directions (`matchDirections`). A pair is feasible when the angle between them is at most `matchRadiusDeg`. The matching minimizes the sum of matched angles plus `matchRadiusDeg` for every track and every emitter left unmatched. Tracks and emitters are split into groups connected by feasible pairs, and each group is solved exactly with the Hungarian method (Kuhn 1955; Munkres 1957) on a matrix padded with one unmatched slot per track and per emitter. Rows follow the order of the previous tracks and columns the order of the current emitters; among assignments of equal total the result depends only on that order.
3. **Velocity.** A matched emitter keeps the track's `trackId`. Its velocity is the rotation from the track's previous direction to its current one over `dt`. When the emitter's component touches the plate edge (`edge` true) and the track already has a velocity, the track's velocity is kept (`docs/EDGE.md`).
4. **Size.** Each tracked emitter carries `whole`, the radiance and angular radius of its track's last detection that did not touch the plate edge, or null. An emitter touching the edge takes its radiance and angular radius from `whole` when there is one.
5. **New tracks.** An unmatched current emitter starts a new track. Track ids are not reused: the returned array carries `nextTrackId`.
6. **Carrying.** With `enabled` set, an unmatched track that has a velocity is carried when its predicted image disk (its direction through a pinhole of the image scale, `imageScale` in `core/sources.js`, grown by its angular radius) is not entirely on the frame. A carried emitter moves to the predicted direction and keeps its distance, and its radiance and angular radius come from `carryBase`: the values it was carried at before, else `whole`, else its last detection. The emitter is marked `carried: true`, and `carriedFrames` counts the frames since it was last seen. Its radiance is the `carryBase` radiance times `carryFade`: 1 up to `fadeStartFrames`, then `(maxCarryFrames + 1 - carriedFrames) / (maxCarryFrames + 1 - fadeStartFrames)`, and 1 throughout when `fadeStartFrames` is at or past `maxCarryFrames`. The fade is a user setting, not a physical dimming.
7. **Merging.** When an unmatched track's prediction lies within the match radius of a current emitter matched to another track, and both tracks have a velocity, both tracks are carried at their predictions with their own radiance and size, and the merged emitter is not returned. When the components separate, each track matches its own emitter again.
8. **Cutoff.** With `options.cutoff` true, a carried emitter is dropped when `fieldReach` (`core/cutoff.js`) finds no surviving ray of any drawn path landing on the sensor at its predicted direction. The drawn paths (`drawnPathIndices`) are the direct path when `render.primary` is set and every ghost not disabled in `ghosts.overrides` when `render.ghosts` is set. A carried emitter is also dropped when `carriedFrames` would exceed `maxCarryFrames`, with or without the cutoff. With `options.cutoff` false, a carried emitter is kept whatever the lens, up to `maxCarryFrames`.
9. **Re-entry.** A carried track whose prediction lies within the match radius of a current emitter is matched to it and continues with the same `trackId`, `carried: false`, and `carriedFrames: 0`.

An unmatched track whose prediction lies entirely on the frame, and that is not merged, is dropped.

Fields added to each returned emitter:

| Field | Holds |
|---|---|
| `trackId` | the track's id, which names the source for its flicker (`docs/schema/flicker.md`) |
| `velocity` | the angular velocity as a rotation vector in radians per frame, or null for a track seen once |
| `carried` | whether the emitter is carried; a carried emitter draws no direct path disk |
| `carriedFrames` | the frames since the source was last seen |
| `whole` | the radiance and angular radius of the track's last detection off the plate edge, or null |
| `carryBase` | on a carried emitter, the radiance and angular radius before the fade |
| `carryFade` | on a carried emitter, the fade gain |

A carried emitter has `edge: false`, `hiddenFraction: 1`, `inFrame` from its predicted direction, and no `pixel` or `pixelCount`.
The returned array carries `nextTrackId` and `sharedVelocity`, the shared motion or null.

`applyCutoff(list, rig, options)` applies the field reach of step 8 for a rig to a list already tracked, without matching again.

`trackSequence(frames, raws, rig, options)` runs `trackEmitters` from the first frame to the last and, with `backward`, from the last to the first. A frame's result is its forward list plus the backward carried emitters farther than `matchRadiusDeg` from every forward emitter. Those have `carriedBackward` true, `trackId` offset by `BACKWARD_TRACK_OFFSET` (1000000), and the velocity negated. `options.onProgress(k, n)` is called after each frame of each pass.

In the engine, `lensed_core::track::track_sequence` is the same sequence tracker and `backward_extras` adds the backward carried emitters to a frame; `engine/lensed-core/tests/track.rs` replays `trackSequence` fixtures through them. The OpenFX plugin runs the backward pass frame by frame from the last frame of its source (`docs/PLUGINS.md`, Tracking).

## Rig changes

`host/web/trackWorker.js` runs `trackSequence` with `options.cutoff: false`, and the sources pane keeps the run in `seqCache.tracked` (`host/web/panes/sourcesSequence.js`).
`trackedAt` calls `applyCutoff(list, app.rig)` each time a frame is read.
A carried emitter that the active rig does not reach is dropped from that frame, and resumes with its `trackId`, velocity, and size under a rig that reaches it.

| Change | Track run (`seqCache.tracked`) | Raw emitters (`seqCache.raw`) |
|---|---|---|
| Lens surfaces or `sensor.z` | kept | cleared |
| Iris, ghost settings, `render.primary`, `render.ghosts` | kept | kept |
| `sources.track.*` other than `enabled` | discarded | kept |
| `sources.*` outside `track`, sensor width, height, columns, rows, or focus distance, `camera`, EXR channels, preset, or camera matrix | discarded | cleared |

In luminance mode an emitter's direction, angular radius, and radiance come from the mapping of its pixels at the rig's image scale (`imageScale` in `core/sources.js`), which follows the lens, its focus, and the sensor plane.
A frame inside a Track run shows its tracked emitters whatever the raw cache holds.

## Sequences in the app

| Step | Does |
|---|---|
| Open | Opens a sequence from several dropped numbered PNG, JPG, or HDR files, from one EXR whose name carries a frame number, or from a USD stage with an authored time code range. |
| Frame | Shows the frame number with step buttons; the left and right arrow keys step frames when the viewport or the sources pane has focus, and Shift steps 10. |
| Extract | Extracts the emitters once per frame and keeps them until an extraction setting changes. |
| Track | Extracts every frame, runs `trackSequence(frames, raws, rig, { cutoff: false })` in the worker with a progress bar, turns `enabled` on, and draws every track's path. |
| Cancel | Cancels a running Track when the button is pressed again, and terminates the worker. |
| Playback | Plays the sequence from the viewport's transport bar and caches its frames (`docs/RENDERING.md`, Sequence playback). |

Frame file names: `name.1001.png`, `name_1001.png`, `name.1001.exr`, `name_1001.exr`, or a pattern `name.%04d.exr` or `name.####.exr`. The sidecar lists the frames on disk (`GET /api/sequence`).

- The `enabled` checkbox can be set only while a Track run matches the current settings.
- The worker is kept between runs, and `core/track.js` keeps its field tables in it.
- A Track run builds no field table. `applyCutoff` builds one the first time it reads a frame under a lens and sensor, and keeps up to 4 (`TABLE_CACHE_SIZE`).
- The playback cache key (`frameProvider.signature()`) includes the lens, iris, and ghost settings while tracked.
- The pane draws carried emitters as hollow violet circles and each tracked emitter's velocity as an arrow to where it moves in one frame.
- The track paths drawn after a run show the whole track, whatever the active lens cuts off.

## Known limits

- A source is carried only after or before frames where it was measured. A source that never appears on the plate in the sequence is not carried.
- Without `cameraMotion`, the second frame of a new track is matched against its first position. A source moving faster than `matchRadiusDeg` per frame starts a new track every frame.
- With `cameraMotion`, a source moving against the shared motion needs a `matchRadiusDeg` that covers its speed relative to the shared motion.
- A carried source moves with constant or damped angular velocity. A source that turns or accelerates after leaving the frame is not followed.
- A source that comes back farther than the match radius from its carried prediction starts a new track.
- A source that switches off while touching the frame edge, with a velocity, is carried as if it had left.
- `whole` holds the size and radiance of the last detection entirely on the plate. A source that changes brightness while partly off the plate keeps its earlier brightness.
- While two sources are merged on the plate both are carried at their predictions. A source that stops behind another is carried past it.
- `fieldReach` assumes a parallel bundle. For a source close to the lens it describes the bundle from infinity in the same direction.
- The renderer culls ghosts below `ghosts.minEnergy` of the brightest emitter's flux. A carried source whose ghosts fall below it stays in the emitter list and draws nothing.

## Position and USD modes

| Mode | Directions | Carrying |
|---|---|---|
| `luminance` | from the pinhole mapping of the plate's pixels; an edge component's center is an estimate (`docs/EDGE.md`) | a source that leaves the frame is carried |
| `position` | measured from the world position pass; an edge component keeps its measured direction, and its velocity follows step 3 | a source that leaves the frame is carried, as in luminance mode |
| `usd` | read from the stage's lights at every frame, in or out of the frame | a light is carried only when it disappears from the stage near the frame edge |

In USD mode the renderer cuts off lights outside the frame through `fieldReach`.

## Sources

- Hullin, Eisemann, Seidel, Lee, "Physically-Based Real-Time Lens Flare Rendering", SIGGRAPH 2011 (path survival by tracing).
- H. W. Kuhn, "The Hungarian method for the assignment problem", Naval Research Logistics Quarterly 2, 1955.
- J. Munkres, "Algorithms for the assignment and transportation problems", Journal of the SIAM 5(1), 1957.
