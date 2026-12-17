# Scenes

A scene document (`core/scene.js`) holds a rig and the session state around it: the loaded input, the manual emitters, the current frame, and view settings.
The app saves it as a scene file (Scene files), and saves a lens on its own as a lens preset (Lens presets).
A rig document (`docs/ARCHITECTURE.md`) holds none of that state.

## Schema (version 1)

```json
{
  "lensed": 1,
  "kind": "scene",
  "name": "",
  "rig": { "...": "an inline rig document, or {\"path\": \"lenses/dgauss.50mm.json\"}" },
  "inputs": null,
  "emitters": {
    "mode": "manual",
    "manual": [{ "on": true, "xDeg": 4.5, "yDeg": 2.5, "intensity": 200000, "sizeDeg": 0.1 }],
    "track": null,
    "plate": false,
    "enabled": true
  },
  "frame": null,
  "view": { "exposure": 0, "layers": null }
}
```

| Field | Default | Range or values | Does |
|---|---|---|---|
| `lensed` | 1 | 1 (`SCENE_VERSION`) | Holds the schema version, the same number as a rig's `lensed` (`core/rig.js` `RIG_VERSION`). |
| `kind` | `"scene"` | `"scene"` | Marks the file as a scene for the file picker and the drop zone. |
| `name` | `""` | string | Names the scene. |
| `rig` | the default rig | an inline rig document, or `{"path": "..."}` | Holds the rig, or names a rig file on disk or a lens reference (`docs/PACKS.md`, References). |
| `inputs` | `null` | `null`, or an object with one of `plate` and `sequence`, `depth`, or both | Names the loaded plate, image sequence, or video, and the depth layers, by path. |
| `inputs.plate.path` | | nonempty string | Names a single plate read by the sidecar. |
| `inputs.sequence.pattern` | | nonempty string | Names an image sequence by its frame pattern, or a video by its path. |
| `inputs.sequence.first`, `inputs.sequence.last` | | integers, `last` >= `first` | Set the first and last frame numbers of the sequence. |
| `inputs.plate.colorspace`, `inputs.sequence.colorspace` | absent | `rec709`, `acescg`, or `aces2065-1` | Names the plate's primaries, read in place of the hint in the EXR header. |
| `inputs.plate.inputSpace`, `inputs.sequence.inputSpace` | absent | an id of the input color spaces (`docs/INPUTS.md`) | Names the space a video is encoded in, read in place of its color tags. |
| `inputs.plate.engine`, `inputs.sequence.engine` | absent | a channel preset name of `/api/health` | Names the preset the sidecar guesses channels with (the Input section's engine). |
| `inputs.plate.position`, `inputs.sequence.position` | absent | null or three channel names | Names the position channels chosen over the guess. |
| `inputs.plate.color`, `inputs.sequence.color` | absent | null or three channel names | Names the color channels chosen over the guess. |
| `inputs.plate.cameraToWorld`, `inputs.sequence.cameraToWorld` | absent | string of 16 numbers | Holds the camera to world matrix of position mode when the EXR header has none. |
| `inputs.depth.layers` | | 1 to 3 objects, nearest first | Lists the layers of the depth of field stage (`docs/schema/depthoffield.md`). |
| `inputs.depth.layers[n].path` | | nonempty string | Names an EXR with RGB, an optional A, and a depth channel unless `depth` is set; a frame token (`%04d`, `####`) takes the frame. |
| `inputs.depth.layers[n].layer` | absent | string or null | Names the EXR part or layer the RGBA is read from, as a plate's. |
| `inputs.depth.layers[n].depthChannel` | absent | string or null | Names the depth channel; absent takes the channel the depth channel rule finds (Depth channel). |
| `inputs.depth.layers[n].depth` | absent | number > 0 or null | Sets every pixel of the layer to this depth in `depthUnit` in place of a depth channel; `depthInverse` does not apply to it. |
| `inputs.depth.first`, `inputs.depth.last` | absent | integers or null, `last` >= `first` | Set the frames the layers exist for; a frame outside them is an error. |
| `inputs.depth.depthUnit` | `"m"` | `mm`, `cm`, `m`, `in`, or `ft` | Sets the unit of the depth channel and of a layer's `depth`; Auto reads a convention that names a unit in that unit (Depth from). |
| `inputs.depth.depthFrom` | `"auto"`, or `"custom"` for an older scene (Depth from) | `auto`, `blender`, `arnold`, `karma`, `redshift`, `vray`, `unreal`, `nuke`, or `custom` | Sets how the depth channel is read (Depth from). |
| `inputs.depth.depthInverse` | `false` | boolean | Reads the depth channel as 1 / depth, 0 at infinity, under `custom`. |
| `inputs.depth.depthNormalized` | `false` | boolean | Reads the depth channel as 0 at `depthNear` and 1 at `depthFar` under `custom`, in place of `depthInverse`. |
| `inputs.depth.depthNear`, `inputs.depth.depthFar` | absent | number >= 0 or null | Set the depths in `depthUnit` where a normalized channel holds 0 and 1. |
| `inputs.depth.depthWhiteNear` | `false` | boolean | Reads a normalized channel as 1 at `depthNear` and 0 at `depthFar` under `custom`. |
| `inputs.depth.colorspace` | absent | `rec709`, `acescg`, or `aces2065-1` | Names the primaries of every layer's RGB, read in place of the hint in the EXR header. |
| `emitters.mode` | `"manual"` | `"manual"` or `"extracted"` | Records which kind of emitter the scene showed when it was saved. |
| `emitters.enabled` | `true` | boolean | Emits sources; `false` emits none, and the sensor sections still apply to the plate. |
| `emitters.plate` | `false` | boolean | Emits the sources of the rig's Sources choice (`sources.mode`): the plate's, the open stage's lights, or both. |
| `emitters.manual` | one default entry | array | Lists the manual sources, one entry per emitter. |
| `emitters.manual[n].on` | `true` | boolean | Emits the manual source. |
| `emitters.manual[n].xDeg`, `yDeg` | 4.5, 2.5 | finite, degrees | Set the field angle of the manual source. |
| `emitters.manual[n].intensity` | 200000 | > 0 | Sets the radiance of the manual source, linear Rec. 709 gray. |
| `emitters.manual[n].sizeDeg` | 0.1 | > 0, degrees | Sets the angular radius of the manual source. |
| `emitters.manual[n].spectrum` | absent (`smooth`) | `smooth`, `sodium`, `led`, or `fluorescent` | Sets the spectrum of the manual source (`core/spectra.js`). |
| `emitters.track` | `null` | `null` or an object | Holds tracked emitter state for a sequence (`sources.track`, `docs/TRACKING.md`). The web host writes `null`. |
| `frame` | `null` | `null` or a finite number | Holds the sequence frame the scene was on, or in a scene file the frame number without a sequence. |
| `view.exposure` | 0 | finite, stops | Holds the viewport exposure, a copy of the rig's `render.exposure` at save time. |
| `view.layers` | `null` | `null` or an object | Holds the Mix rows' state: `visible`, `solo`, and `gain` per row (`host/web/panes/layers.js`). |
| `view.display` | absent | `rolloff` or `clip` | Holds the viewport's highlight display (`viewport.display`). |
| `view.desqueeze` | absent | boolean | Holds the viewport's desqueeze switch (`viewport.desqueeze`). |
| `output` | absent | `null` or an object | Holds the Render dialog's settings: output folder, file pattern, file type, PNG, frames, layers, STMaps, and ghost scale (`host/web/export/renderPanel.js`). |
| `files` | absent | array | Lists the footage paths of a scene file (Scene files). |
| `files[n].field` | | JSON pointer | Names the path field the entry is for, such as `/inputs/plate/path`. |
| `files[n].path` | | nonempty string | Holds the path as the session held it when the file was saved. |
| `files[n].relative` | absent | string or null | Holds the path from the scene file's folder, null on another drive or for a download. |
| `meta.writtenBy` | absent | string | Names the host and the version of the build that wrote the file (`docs/ARCHITECTURE.md`, Schema version). |

- `defaultManualEmitter()` in `core/scene.js` returns the default manual entry, and `defaultScene()` the default scene.
- `normalizeScene` normalizes an inline rig with `normalizeRig`, which migrates an older rig through `core/migrate.js`.
- `core/scene.js` reads no path. Resolving `{"path": "..."}` belongs to a host.
- `inputs` holds at most one of `plate` or `sequence`, and at least one of `plate`, `sequence`, and `depth`. A browser decoded file (PNG, JPEG, HDR) saves as `inputs: null`. A USD stage is saved as the rig's `sources.usd.path`, with `inputs` holding the plate or sequence it is open over, or `null` without one. A video saves as a sequence of its frames, 0 based, which `lensed render` refuses (`docs/INPUTS.md`, Video).
- Without a plate or sequence, the depth layers composited front over back are the plate: sources are extracted from it, and it sets the frame size of a host that sizes the sensor from its plate.
- An EXR plate or sequence with a depth channel fills `inputs.depth` with one layer of its own file while `inputs.depth` is empty (`docs/schema/depthoffield.md`, Plate with depth).
- A depth layer's pixels with light or coverage but no finite depth, in every layer but the last, take the nearest depth among their neighbors (`fill_edge_depth` in `engine/lensed-pack/src/plate.rs`).
- The quick panel's Sources switch sets `emitters.enabled`.
- Every manual entry that is on is emitted on top of the extracted sources, with or without an input. The Manual source section edits the first entry; the others are kept as the scene holds them.
- `emitters.manual` is saved and loaded whatever `emitters.mode` says.
- The emitter made from a manual entry carries its `spectrum` and `manualIndex`, the entry's index, which names it for its flicker (`docs/schema/flicker.md`).
- The renderer takes the frame number for the sensor noise, the grain, and the flicker gain. Without a sequence the app renders frame 1.
- `core/scene.js` checks only that `view.layers` is an object or null. The Mix also keeps this state in `localStorage` under the key `layers`.
- `view.layers` is read for `solo` and `gain`, and `visible` for the plate row only. An effect row is on while the rig has its section on (`core/switches.js`), whatever its `visible` says.
- A save writes each effect row's `visible` as its section switch, and the plate row's as its view switch.

### Depth channel

A depth layer without `depthChannel` or `depth` reads the first channel this rule finds (`find_depth_channel` in `engine/lensed-pack/src/plate.rs`, `host/py/lensed_host/depth.py`, and `host/web/panes/focusPick.js`). `<layer>` is the prefix of the layer's color channels, empty for bare `R`, `G`, `B`.

| Step | Takes |
|---|---|
| 1 | `depthChannel`, exactly, when it is set |
| 2 | `<layer>.Z` |
| 3 | the first of `Z`, `depth.Z`, `depth`, `Depth.Z`, `Pz`, and `z` |
| 4 | a depth layer channel beside the color layer: one whose parent layer is that of `<layer>` (`ViewLayer` for `ViewLayer.Combined`) |
| 5 | a depth layer channel anywhere in the file |

- Steps 1 to 3 match names exactly, with case. Each name is looked for in the part of the color channels first, then in every other part in file order.
- A depth layer channel is a bare channel named like depth, or a channel whose last component is `Z`, `Y`, or `R` in a layer named like depth. A name is like depth when it is `z`, `pz`, or ends in `depth`, compared without case and without `_`, `-`, and spaces (`Z-depth`, `zDepth`, `__depth`, `WorldDepth`).
- Within step 4 and step 5 the channels are ordered by part, then by last component (`Z`, `Y`, `R`, with a bare channel counted as `Z`), then by name in byte order.
- Steps 2 to 5 never take a channel of the color layer, or a channel under a layer named `P`, `N`, `Pworld`, `Pref`, `WP`, `WorldP`, `Vector`, `Motion`, `Velocity`, or `Mist`, or under a layer whose name contains `position` or `normal`.
- The rule finds a channel by name only. Depth from sets how the channel it finds is read, as for a named channel.
- A layer without a depth channel or a `depth` is an error that lists `<layer>.Z`, `Z`, `depth.Z`, `depth`, and a depth layer such as `Depth.Z`.

The depth channels of these renderers' EXR files are found:

| Renderer | Depth channel | Step | Source |
|---|---|---|---|
| Blender (Cycles, Eevee), multilayer EXR | `<view layer>.Depth.Z` | 4 | [Blender manual, Passes](https://docs.blender.org/manual/en/latest/render/layers/passes.html) |
| Nuke | `depth.Z` | 3 | [Foundry, ZDefocus](https://learn.foundry.com/nuke/content/reference_guide/filter_nodes/zdefocus.html) |
| Arnold | `Z` | 3 | [Arnold for Maya, AOVs](https://help.autodesk.com/cloudhelp/2025/ENU/AR-Maya/files/am-Arnold_for_Maya_User_Guide/render-settings/arnold_for_maya_render_settings_aovs_html.html) |
| Houdini Karma (CPU and XPU) | `depth` (Depth (Camera Space) render var), `depth.z` | 3, 5 | [SideFX, Karma Render Settings](https://www.sidefx.com/docs/houdini/nodes/lop/karmarendersettings.html), [SideFX, Karma XPU](https://www.sidefx.com/docs/houdini/solaris/karma_xpu.html) |
| Houdini Mantra | `Pz` | 3 | [SideFX, Mantra properties](https://www.sidefx.com/docs/houdini/props/mantra.html) |
| RenderMan | `__depth.r` of the `__depth` AOV | 5 | [RenderMan, AOVs](https://rmanwiki.pixar.com/x/SHEGC) |
| V-Ray | `VRayZDepth.R` of the VRayZDepth element | 5 | [V-Ray, VRayZDepth](https://vmax-doc-next.vercel.app/VRayZDepth.html) |
| Octane | `Z-depth.Y` | 5 | [Octane for Cinema 4D, info channels](https://docs.otoy.com/cinema4d/InfoChannels.html) |
| Unreal Movie Render Queue | `FinalImageMovieRenderQueue_WorldDepth.R` | 4 | [Epic, Cinematic render passes](https://dev.epicgames.com/documentation/en-us/unreal-engine/cinematic-render-passes-in-unreal-engine) |

### Depth from

`inputs.depth.depthFrom` sets how the depth channel of every layer is read (`depth_reading` in `engine/lensed-pack/src/plate.rs`, `host/py/lensed_host/depth.py`, and `host/web/panes/focusPick.js`, with the cases of `tests/fixtures/depth_conventions.json`).

| `depthFrom` | Channel | Reads |
|---|---|---|
| `auto` | `depthChannel`, else the depth channel rule | the convention Auto finds, else a distance in `depthUnit` |
| a convention | `depthChannel`, else the first of the convention's channels the file has, else the depth channel rule | the convention's encoding in `depthUnit` |
| `custom` | `depthChannel`, else the depth channel rule | `depthNormalized`, else `depthInverse`, else a distance, in `depthUnit` |

| Encoding | Depth of a channel value v |
|---|---|
| distance | v times the unit |
| inverse | the unit over v |
| normalized | (near + t (far - near)) times the unit, t = v, or 1 - v with white near |

- A depth that is not finite or not positive lies at infinity. A layer's own `depth` is read in `depthUnit`, never as an inverse.
- A normalized reading needs a near and a far depth, both >= 0 and different. Without them the layer does not read, and its error is the readout ("V-Ray, normalized: enter near and far"), which the Depth layers notes show.
- Auto looks for each convention's stamp in the EXR header: a software attribute (any case of the name) whose value starts with the convention's software text, or an attribute whose name starts with its attribute text. It takes the first convention with a stamp, in the order of the table below, else the first whose mark the depth channel's name holds, compared in lowercase. A stamp and a mark of two conventions find none.
- The statistics are the count, the least, and the greatest of the depth channel's finite values over the display window. A distance agrees with them when the greatest is above 1, a normalized depth when every value lies within 0 to 1, and no finite value agrees with any encoding.
- When the convention found agrees with the statistics, Auto reads with its encoding, in its unit when it names one and in `depthUnit` otherwise. Otherwise Auto reads a distance in `depthUnit` and marks the reading unconfirmed.
- A compositor's stamp is no convention's: a file written from Nuke (`nuke/version`) holds the values of the renderer before it, and reads as unconfirmed unless it carries that renderer's stamp or mark.
- The Depth layers section shows the reading beside the dropdown: "Auto: Blender, m", "Auto: distance, m (unconfirmed)", "Nuke, inverse, m", "inverse, cm". Layers that read differently show each one after its row label.
- POST `/api/depth/reading` answers the header attributes, the channel found, and the statistics of each layer, from which the page resolves the readout (`depth_layer_evidence` in `engine/lensed-pack/src/plate.rs`, `evidence` in `host/py/lensed_host/depth.py`).
- Lensed reads every distance as the depth along the optical axis (`docs/schema/depthoffield.md`, Plate).
- Choosing a convention in the app sets `depthUnit` to the convention's unit when it names one. Custom edits the depth channel, inverse depth, normalized depth, and white near; the other choices show the values in effect, read only. Near and far show while the reading in effect is normalized.

| Renderer | `depthFrom` | Header stamp | Depth channel | Encoding | Unit | Sources |
|---|---|---|---|---|---|---|
| Blender (Cycles) | `blender` | `Software` starting `Blender` | `<view layer>.Depth.Z` | distance along the camera's view axis; from the camera point for a panoramic camera | m | [Cycles, camera_z_depth](https://github.com/blender/cycles/blob/main/src/kernel/camera/camera.h) |
| Arnold | `arnold` | attributes starting `arnold/` | `Z` | distance: the depth of the shading points as seen from the camera | `depthUnit` | [Arnold, AOVs](https://help.autodesk.com/cloudhelp/ENU/AR-Core/files/ac-output-aovs/arnold_user_guide_ac_output_aovs_ac_aovs_html.html), [Arnold Answers, EXR metadata](https://answers.arnoldrenderer.com/questions/31464/export-arnold-exr-metadata-to-csv.html) |
| Houdini Karma | `karma` | none | `depth` | distance from the camera origin | `depthUnit` | [SideFX, Karma Render Settings](https://www.sidefx.com/docs/houdini/nodes/lop/karmarendersettings.html) |
| Redshift | `redshift` | attributes starting `rs/` (`rs/version`) | the Depth AOV | distance in world units (Depth Mode Z); the normalized modes read under `custom` | `depthUnit` | [Redshift, EXR Metadata](https://help.maxon.net/r3d/houdini/en-us/Content/html/EXR+Metadata.html), [Redshift, AOV passes](https://help.maxon.net/zbr/en-us/Content/html/user-guide/materials-lights-rendering/rendering/redshift/redshift-aov-passes.html) |
| V-Ray | `vray` | none; mark `vrayzdepth` | `VRayZDepth.R` | normalized: 0 at zdepth min, 1 at zdepth max | `depthUnit`, with near and far | [V-Ray, VRayZDepth](https://vmax-doc-next.vercel.app/VRayZDepth.html) |
| Unreal Movie Render Queue | `unreal` | attributes starting `unreal/`; mark `movierenderqueue_worlddepth` | `FinalImageMovieRenderQueue_WorldDepth.R` | distance in world units | cm | [Epic, Cinematic render passes](https://dev.epicgames.com/documentation/en-us/unreal-engine/cinematic-render-passes-in-unreal-engine), [Epic, Units of measurement](https://dev.epicgames.com/documentation/en-us/unreal-engine/units-of-measurement-in-unreal-engine) |
| Nuke | `nuke` | none (`nuke/version` is a compositor's) | `depth.Z` | inverse: 1 / distance | `depthUnit` | [Foundry, ZDefocus](https://learn.foundry.com/nuke/content/reference_guide/filter_nodes/zdefocus.html) |

- Karma and Nuke have no stamp or mark: Auto reads their files as unconfirmed distances, and choosing them by name reads them with their encoding.
- Mantra, RenderMan, and Octane have no convention. Their depth channels are found by the depth channel rule and read as unconfirmed distances under Auto, or as set under `custom`.

### Older scenes

A scene without `depthFrom` reads `custom` when `depthUnit` is set to a unit other than `m`, `depthInverse` or `depthNormalized` is true, or a layer names a nonempty `depthChannel`, and `auto` otherwise (`depth_from` in `engine/lensed-pack/src/document.rs`, `host/py/lensed_host/depth.py`, and `host/web/panes/focusPick.js`).
Under `custom` the channel, the unit, and the inverse read as in a build without `depthFrom`.

### Emitters on the command line

`lensed render` (`engine/lensed-pack/src/document.rs` `scene_input`) emits the sources the app's sources pane emits for the scene (`host/web/panes/hostSources.js` `emittedSources`).

| Scene | Emitters |
|---|---|
| `emitters.enabled` false | none |
| `emitters.mode` `"extracted"` | the plate's sources alone; a scene without a plate or depth layers is refused |
| `emitters.plate` true, any other mode | the plate's sources, extracted at the rig's threshold, then each manual source that is on |
| `emitters.plate` false | each manual source that is on |

- The plate's sources are those of the plate or sequence frame, else of the depth layers composited front over back; without either there are none.
- A scene that asks for the plate's sources with `sources.mode` `position`, `usd`, or `luminance+usd` is refused with `sources.mode "<mode>" needs the sidecar`.
- Sources are extracted on each frame alone, without tracking.

## Migration

`core/scene.js` has no migration step: every scene is version 1.
The fields `files`, `output`, `view.display`, `view.desqueeze`, the reading settings of `inputs.plate` and `inputs.sequence`, and `depthFrom`, `depthNormalized`, `depthNear`, `depthFar`, and `depthWhiteNear` of `inputs.depth` are optional; a build that does not know them reports them as unknown fields.
A scene of a newer version than the build is refused with the message `lensed: schema version N is newer than this build supports (up to 1)`.
The schema version rule and the unknown field warnings of `validateScene` are those of a rig (`docs/ARCHITECTURE.md`, Schema version).

## The web host

`host/web/app.js` loads and saves scenes.

| Function | Does |
|---|---|
| `openCommand` (Open) | Reads a chosen file: a scene goes to `openSceneFile`, a lens preset to `loadLensPreset`, a rig replaces the rig, and a prescription the lens; a rig without `meta.writtenBy` keeps the current section switches. |
| `openSceneFile` | Asks about unsaved changes, finds the footage (Scene files), closes the session's footage, and loads the scene with `loadSceneDoc`. |
| `loadSceneDoc` | Normalizes the scene, replaces the rig, the emitters, the layer state, the viewer settings, and the Render dialog's settings, reopens `inputs` and the USD stage the rig names, and moves to `frame`. |
| `saveSceneFile` (Save, Save As) | Builds the scene file from the session and writes it (Scene files). |
| `saveLensPreset` (Save Lens, Save Lens As) | Writes the lens as a lens preset (Lens presets). |
| `openLensCommand` (Open Lens) | Puts in the lens of a chosen preset, rig, or prescription. |
| `newScene` (New) | Asks about unsaved changes, then starts an untitled scene with the start rig and the sources of `defaultScene()` (Startup scene), and no input. |

`loadSceneDoc`:

- replaces the rig with `app.replaceDoc`, one undo step;
- replaces `app.scene.emitters` with `app.updateScene`, not an undo step;
- writes `view.layers` to the layer panel's `localStorage` key when it is not null, and the panel takes it up at once (`app.reloadViewLayers`);
- sets `view.display` and `view.desqueeze` on the viewport and `output` on the Render dialog when the scene has them;
- reopens `inputs` by path with `sourcesPane.openSceneInputs`, puts back the reading settings of the plate or sequence, and opens the USD stage of `rig.sources.usd.path` over them when `sources.mode` is `usd` or `luminance+usd`;
- reports the path of a `{"path": "..."}` rig in the status line and loads nothing.

A scene file's document and a host link's return file hold the rig as the session holds it, so `sensor.z` `"auto"` stays `"auto"`.

## Scene files

A scene file is a scene document saved as `<name>.lensedscene.json`. It holds everything the session needs to draw the same frame again.

| Part | Saved as |
|---|---|
| The rig: lens, edits, coatings, iris, focus, sensor, sources settings, depth of field, output scales, animation | `rig`, inline; the lens is held in full, and `rig.meta.file` names the file it came from, or its reference for a lens of a lens pack or the user lens folder (`docs/PACKS.md`) |
| The plate, image sequence, or video, and its color space and reading settings | `inputs.plate` or `inputs.sequence`, by path |
| The depth layers: files, channels, Depth from, depth unit, inverse, normalized depth, frames | `inputs.depth`, by path |
| The USD stage, camera, and lights | `rig.sources.usd`, the stage by path |
| The manual sources | `emitters.manual` |
| The frame | `frame` |
| The exposure, layer state, highlight display, and desqueeze | `view` |
| The Render dialog's settings | `output` |

- Footage is saved by reference. `files` lists each footage path with the path from the scene file's folder.
- Opening a scene file looks for each file at its path from the scene file's folder first, then at its absolute path (`resolveFiles` in `host/web/io/scenefile.js`, `POST /api/files/exist`). A frame pattern is found when a frame of it exists.
- A file found at neither place is missing. The scene opens without it, the status line names it, and the missing files bar lists it with Locate, which asks for the moved file and opens it in its place.
- The plate or sequence of a missing file, or every depth layer when one is missing, is held back and written back by the next save until the session opens its own.
- A browser decoded plate (a dropped PNG, JPEG, or HDR file) has no path and is not saved.
- A lens of a lens pack keeps `rig.meta.pack` (`id`, `name`, `version`). A scene whose pack is not installed opens from its inline rig, and the status line adds "Lens from <pack name> <version>, which is not installed."
- Unsaved changes are changes to the rig, the manual sources, the inputs, the layer state, and the viewer settings since the file was opened or saved; the frame and the Render dialog's settings are saved but do not count.
- The title and the top bar show the file name, `untitled` before the first save, and `*` while there are unsaved changes.
- New, Open of a scene, closing the window, and quitting ask before unsaved changes are lost.
- File commands (New, Open, Save, Save As, the lens preset commands, a dropped scene) run one at a time; a dropped scene waits for the command before it to end, and a button pressed while one runs is ignored.

| Where | Open | Save |
|---|---|---|
| The desktop app | the shell's Open dialog (`docs/APP.md`, Scene files) | the scene's own file; Save As, and Save of an untitled scene, ask for a path in the shell's Save dialog |
| A browser | a file input, or a drop; the scene has no folder, so only absolute paths are looked up | a download named after the file it was opened from, else after the rig |

## Lens presets

A lens preset is a rig file holding a lens and what belongs to it, saved as `<name>.lens.json` (`lensPreset` in `host/web/io/scenefile.js`).

| Held | Not held |
|---|---|
| `name`, `meta` | `sensor` (format, focus distance, sensor response) |
| `lens`: surfaces, glass, coatings, element edits, barrel, hood, walls, zoom and focus groups | `camera`, `sources` |
| `iris`: blades, f-number, rotation, roundness, mechanism | `depthOfField`, `flicker`, `render` |
| `starburst`, `glare`, `lensBlur`, `edgeScatter`, `contamination` | `animation` |
| `ghosts.overrides`, the per ghost edits | the other `ghosts` settings |

- Open Lens, or a dropped preset, puts the held sections in place of the scene's and keeps every other section, the footage, and the sources (`applyLensPreset`); `meta.file` names the preset file.
- A preset keeps the scene's section switches (`keepSwitches` of `host/web/switches.js`): `starburst.enabled`, `glare.enabled`, `lensBlur.enabled`, `edgeScatter.enabled`, the contamination switches, `lens.barrel.enabled`, and `lens.hood.enabled` stay as the scene has them.
- A rig file that is not a preset (it has a `sensor`) opened with Open Lens loads its lens as the library loads a lens; a prescription replaces the lens surfaces.
- Save Lens writes to the preset file the lens came from, and asks for a path for a lens from anywhere else; Save Lens As always asks.
- A preset is a valid rig document: `normalizeRig` fills the sections it leaves out with their defaults.

## Startup scene

A scene saved as `startup.lensedscene.json` in the project folder opens in place of the defaults when the app starts without a host link.
The project folder is `project/` beside `serve.py`, or the `--project` folder.
The app reads the file with `GET /api/startup` once the sidecar probe has answered and loads it through `loadSceneDoc`.
A page served without `serve.py` opens `host/web/web.lensedscene.json` the same way.
A startup scene whose `rig` is `{"path": ...}` opens the rig file at that path from the repository root, and its rig name is the file's `name`.
A `path` that is a pack or user reference is read through `GET /api/lenses/file`; a pack that is not installed leaves the scene unopened, with the message of `docs/PACKS.md` in the status line.
The undo history starts empty after the startup scene.
Without a startup scene, the app starts from `defaultScene()` and from the start rig: the lens of `FIRST_LOOK.lens` (`core/switches.js`), with its file in `meta.file`, its own section switches, and the rows of `FIRST_LOOK.rowsOn` switched on with `switchRow` (`firstLook` of `host/web/switches.js`).
- Without that lens file, the start rig is the default rig with the same first look.
- The undo history starts empty, and the title shows the lens's name.

## Host links

A host such as the Nuke node (`docs/NUKE.md`) opens the app on a link file, `<name>.lensedlink.json`: a scene document plus a `link` block.

| Field | Holds |
| --- | --- |
| `link.host` | the host, `"nuke"` |
| `link.node` | the node the scene came from, shown in the window title and the top bar |
| `link.script`, `link.frame` | the host's script and the frame written to `inputs.plate` |
| `link.manualPx` | the host's manual source in its plate's pixels: `on`, `x` from the left, `y` from the bottom, `sizePx` (radius), `brightness`, and the plate's `width` and `height` |
| `link.lookOn` | the node's Look switch; `false` opens the app showing the input alone |
| `link.sources` | the node's Sources choice: `"plate"`, `"3d"`, `"manual"`, or `"plate3d"` (the plate and the 3D scene); a link without it is read as `"plate"` |
| `link.sceneLights` | with `link.sources` `"3d"` or `"plate3d"`, the lights and camera of the 3D scene plugged into the node at `link.frame`: the dict `lights_and_camera` returns (`host/py/lensed_host/usd.py`, `docs/INPUTS.md`) |

- The app opens the link from `?link=<path>` and reads it with `GET /api/link/read`. The desktop app passes its `--link <path>` argument through.
- The app places `link.manualPx` as the emitter the plugin makes of that pixel: the direction whose direct path image lands on it (`imageDirection` in `core/starburst.js`) and the angular radius of `platePixelEmitter` in `core/sources.js` (`hostManualFromPixels` in `host/web/panes/hostSources.js`). On Accept it sends back the pixel of the direction's direct path image (`chiefRayImage`, `hostManualToPixels`).
- `inputs.plate.colorspace` names the primaries of the host's frame.
- The host's tracking switch travels as `rig.sources.track.enabled`, and the node's Sources switch as `emitters.enabled`, both ways.
- A scene from a host carries no `lensed` version of its own. The app fills in its current one and migrates the inline rig from the rig's version.
- A scene that does not load leaves its error in the status line, and the link is not offered.

| Action | Writes |
|---|---|
| Accept | the current scene to `<name>.lensedreturn.json` beside the link file (`POST /api/link/write`, through a temporary file and a rename), then closes the window |
| Cancel | a scene holding only the link block, then closes the window |

The returned `link` block:

| Field | Holds |
|---|---|
| `host`, `node` | the host and node of the link |
| `action` | `"accept"` or `"cancel"` |
| `lensEdited` | whether the rig changed apart from exposure, threshold, ghost resolution, and the tracking switch |
| `ghostScaleEdited` | whether `render.ghostScale` changed |
| `lookOn` | the Look switch |
| `manualPx` | on Accept, the manual source in the host's pixels |

A browser tab the page cannot close shows that the answer was written.

### Sources in a host window

In a host window the sources pane hides its Input section (mode, plate squeeze, source, channel guesses, USD, video import options) and its open and clear buttons, and refuses dropped or picked plates.
A read only block titled "From <host> <node>" takes the section's place, driven by `link.sources` (`host/web/panes/hostSources.js`).

| `link.sources` | Block | Emitted | `sources.mode` |
| --- | --- | --- | --- |
| `plate` | the plate from the node's input and its size; the Detection section stays editable | the sources extracted from the plate, the sources the node's tracker carries off the plate (`link.carried`), and the manual source when it is on | `luminance` |
| `3d` | the scene's camera path, a dome switch (`sources.usd.includeDome`), and one row per light: on switch and gain (`sources.usd.lights`), and the reason a light gave no emitter | the emitters of `POST /api/usd/emitters` with `{scene: link.sceneLights, rig, lights, includeDome}` | `usd` |
| `manual` | the Manual source section | the manual source | unchanged |
| `plate3d` | the blocks of `plate` and `3d` together | the scene's lights, the plate's and carried sources farther than `sources.track.matchRadiusDeg` beyond the disk of every scene light (`mergeSceneSources` in `core/sources.js`), and the manual source when it is on | `luminance` |

- The app asks for the `3d` emitters again when a light control or another field the mapping reads changes (`hostUsdKey`).
- The engine merges plate sources and scene lights the same way in `lensed_scene_add_scene_lights`.
- `sources.mode` is set in the rig before the scene loads and does not count toward `lensEdited`.
- Light switches and gains are rig edits: they count toward `lensEdited` and travel back with the rig on Accept.
- The quick panel (`host/web/panes/quickbar.js`) hides the plate switch, shows the threshold for `plate` only, and shows the manual source rows for `manual` only.

## Manual source storage

The sources pane's manual source (`host/web/panes/sourcesManual.js`) is `app.scene.emitters.manual[0]`.
`initScene` in `host/web/app.js` copies a `localStorage` value stored under the key `sources.test` into it once, and records the copy under the key `scene.testEmitterImported`.
A session without that value starts from `defaultManualEmitter()`.
