# Nuke panel

Wraps the Lensed OpenFX plugin (`docs/PLUGINS.md`) in a Nuke Group with the app's quick panel controls and a link to the app.

| File in `plugins/nuke/` | Does |
|---|---|
| `lensed_nuke.py` | Holds the panel's tables, the lens library, and what the Group does when a knob changes; every name of the four files below is also a name of this module. |
| `lensed_nuke_build.py` | Builds the Group named Lensed around one `OFXorg.lensed.lens_v0` node, its knobs, and its links. |
| `lensed_nuke_lights.py` | Reads the 3D scene on the Scene input and keeps the Sources choice and the light rows. |
| `lensed_nuke_tabs.py` | Keeps the rig field knobs of the tabs, the Contamination section, and the sensor presets. |
| `lensed_nuke_focus.py` | Wires the depth inputs to the plugin, picks the focus from the depth, and draws the focal plane and layer setup views. |
| `lensed_rig.py` | Reads and writes the rig overrides of the node's tabs. |
| `lensed_link.py` | Opens the Group in the app and applies the scene the app returns. |
| `lensed_rig_data.json` | Holds the rig fields of the tabs, and the rig defaults, presets, finishes, choices, and field limits the panel reads. |
| `menu.py` | Adds Filter/Lensed to the Nodes menu, removes the plugin's own entry, and adds the Lensed menu (Lens packs below). |
| `tests/` | Holds the checks that run inside Nuke (`tests/run_in_nuke.py`). |

`tools/nuke_panel_data.mjs` writes `lensed_rig_data.json` from `core/` and its own tables of the tabs' rig fields and of the flicker and tracking knobs, and the same fields as `plugins/ofx/src/lensed_fields.inc` for the OpenFX plugin and `plugins/ae/src/fields.rs` for the After Effects plugin. `tests/nukepanel.test.js` fails when either file is out of date.

`host/py/tests/test_nuke_switches.py` builds the panel against a stand in `nuke` module (`host/py/tests/nuke_stub.py`) and checks a new node, the row switches, the rebuild of an earlier panel, and the round trip to the app without Nuke.
`host/py/tests/test_nuke_packs.py` checks the lens pack entries of the Lens dropdown, the rig knob's reference, the inner `lensRef`, the missing pack message, and Refresh against the same stand in, with the fixture pack in a temporary user folder.

## Group

| Node | Does |
|---|---|
| Source (input 0) | Takes the plate. |
| Scene (input 1) | Takes a 3D scene whose stage gives the camera and lights. |
| Depth (input 2) | Takes the depth of the Source plate while Separate layers is off. |
| Layer1, Layer1_depth, and on (inputs 2 and up) | Take the depth layers, nearest first, each layer's RGBA then its depth, in place of Depth while Separate layers is on. |
| `depth_fit1` to `depth_fit3` | Copy each layer's depth channel into red over the layer's image, with the image's bounding box, for the plugin's depth clips (Copy nodes). |
| `lensed` | Renders the plugin. |
| `plate_black`, `plate_merge`, `plate_fallback` | Put a black RGBA frame of the script's format under the Source input. |
| `view_switch` | Outputs the plugin's result, or the Source input when Look is off. |
| `focus_preview` | Draws the focal plane setup and the layer setup from the nearest depth layer's image and depth (a MergeExpression). |
| `focus_switch` | Outputs `view_switch`, or `focus_preview` while View is a setup view. |

- The Group drives every plugin parameter except the rig path by expression. A render does not need the module.
- A knob animates when it drives a plugin parameter that animates and that the render reads at its frame (Animation below); every other knob takes no keys.
- The module finds the bundle on `nuke.pluginPath()`.
- The Group stores a library rig by its path in the lens library or by its pack or user reference (`rig`, `docs/PACKS.md`), or the rig file the app sent (`rig_file`), and resolves it again when the script loads.
- The inner node's `lensRef` holds the same reference; the plugin reads the file it resolves to when `rigFile` is not on the machine that renders.
- The inner node's Lens choice is not saved with the script (`DO_NOT_WRITE`); the Group sets the lens through `rigFile` and `lensRef`.
- A Group whose lens the library does not list keeps its `rig` knob, its rig overrides, and its saved name; its Lens dropdown shows that name under Not in library.
- A new node takes its Colorspace from the working space: ACES2065-1 or linear Rec. 709 when the working space's name says so, else ACEScg.
- A new node takes its flicker Frame rate from the script's frame rate.
- A Group that lacks a knob of the current panel has its panel rebuilt when the script loads. Values of knobs that keep their name carry over (`plugins/nuke/tests/tabs_check.py`); the Lens dropdown follows the `rig` knob.
- `plugins/nuke/tests/saved_lens_check.py` opens saved scripts and checks each Group's Lens dropdown and message, and that the saved copy writes no inner Lens choice.
- The panel opens on the Lensed tab.

## Lens packs

Lists the lenses of the installed lens packs and of the user lens folder (`docs/PACKS.md`) after the bundle's lenses in the Lens dropdown.

| Item | Does |
|---|---|
| Lens module | `lenslib.py` of the bundle's `Resources/python`, else `host/py/lensed_host/lenslib.py` of the repository the panel is in. |
| Labels | The pack's name and the lens's name, separated by a bar; the lenses of the user lens folder under My lenses. |
| `rig` knob | The lens's reference, such as `pack:example.anamorphic-a/anamorphic-a.50mm.json`. |
| Lensed > Refresh lens library | Lists the lens library again and points the Lens dropdown of every Lensed Group at it. |
| Lensed > Show lens packs folder | Opens the `packs` folder of the user lens folder, made when it is missing. |

- A pack is installed with the app, with `lensed pack install`, or by extracting its zip into `packs/` of the user folder or of a folder of `LENSED_LENS_PATH`.
- A lens whose pack is not installed renders nothing; the line under Lens and the plugin's error give the message of `docs/PACKS.md`.

## Lensed tab

Holds the controls of the app's quick panel (`host/web/panes/quickbar.js`), in its order.

Lens:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Lens | `lens_choice` | choice | the start lens (New node) | the lens library, the lenses of the installed lens packs and the user lens folder, Edited in Lensed | Sets the lens from the lens library; Edited in Lensed is a lens edited in the app. |
| Reset to lens | `reset_lens` | button |  |  | Sets every setting of the Sources, Barrel and hood, Flare, DoF, Contamination, and Sensor tabs back to the lens's own. |
| Build | `condition_build` | choice | the lens's | perfect, precision, standard, commercial, economy, custom | Sets the figure error of every glass surface and the rim finish from a build quality; custom is a lens edited by hand. |
| Wear | `condition_wear` | choice | the lens's | clean, used, worn, neglected, custom | Sets the dust, cleaning marks, smear, and film of both elements from a wear level; custom is contamination edited by hand. |
| Seed | `condition_seed` | integer | 1 | 0 to 1000 | Seeds the build quality and the wear level: surface k takes this seed plus k, and each contamination component its own offset. |
| Hood | `hood_on` | switch | the lens's |  | Switches the hood on or off in the rig. |
| Sensor response | `sensorResponse_on` | switch | on |  | Switches the sensor response on or off in the rig. |
| Depth of field | `dof_on` | link | off |  | Switches the depth of field on or off in the rig: the DoF tab's Enabled (`rig_depthOfField_enabled`). |
| Quality | `dof_quality` | link | medium |  | Shows the DoF tab's Quality (`rig_depthOfField_quality`). |
| Compensate vignetting | `dof_vignetting` | link | off |  | Shows the DoF tab's Compensate vignetting (`rig_depthOfField_compensateVignetting`). |
| Compensate distortion | `dof_distortion` | link | off |  | Shows the DoF tab's Compensate distortion (`rig_depthOfField_compensateDistortion`). |
| Focus distance (mm) | `dof_focus` | link | 1e9 |  | Shows the DoF tab's Focus distance (`rig_sensor_focusDistanceMm`). |
| f-number | `rig_iris_fNumber` | float | the lens's | 0.7 to 64 | Sets the aperture of the iris (`iris.fNumber`). |
| Zoom | `rig_lens_zoom_position` | float | the lens's | 0 to 1 | Sets the zoom position of a zoom lens, 0 at its first tabulated state and 1 at its last (`lens.zoom.position`). |
| Squeeze | `lens_squeeze` | float, read only | the lens's |  | Gives the squeeze the plate is desqueezed at, the one the lens is sold with; without it, the traced squeeze applies (`lens.squeeze`). |
| Fit to plate | `plate_fit` | switch | on |  | Keeps the sensor width and plate focal length matched to the Source's camera metadata at the lens's focus; off returns the lens's own. |

- The line under Lens shows the lens's name and facts, the message of `docs/PACKS.md` when the lens's pack is not installed, or "Lensed: lens ... is not in the lens library" for a library lens this machine lacks.
- The line under Zoom (`plate_info`) shows the plate camera's horizontal field of view and the frame's at the lens's focus, in amber when they differ by more than 2 percent.
- With camera metadata the line also recommends a focal length at infinity: the width of the lens's design format over 2 tan(half the plate's horizontal field of view).
- The design format width comes from `meta.tags.format` (`FORMAT_SIZES_MM` in `lensed_nuke_focus.py`: full frame 36 mm, Super 35 24.89 mm, and the others), else the lens file's sensor width.
- When the lens's breathing (the focus focal length over the efl of `lensed_frame_focal`) is over 1 percent, the line also gives that focal length over the breathing at the current focus.
- The line warns in amber when the frame's corner, at the focus, lies more than 0.5 degree further off axis than the lens's image circle covers focused at infinity (the format diagonals of `FORMAT_IMAGE_HEIGHT_TABLE` in `core/tags.js`).
- The plate camera comes from the Source's `exr/worldToCamera` and `exr/worldToNDC` metadata (OpenEXR standard attributes, written by Karma and other renderers): the projection is the inverse of worldToCamera times worldToNDC, and its first two diagonal entries are 1 over the tangents of half the fields of view.
- The frame's field of view at focus is 2 atan(`sensor.width` / 2 f), with f the focus focal length of `lensed_frame_focal` (`docs/PLUGINS.md`): the lateral magnification at the focus distance times that distance from the plate camera center, the lens's breathing included.
- Fit to plate on sets two rig overrides: `sensor.width` to 2 f tan(half the plate's horizontal field of view), and `depthOfField.plateFocalMm` to `sensor.width` (1 + 2 `depthOfField.plateOverscan`) / (2 tan(half the plate's horizontal field of view)).
- While Fit to plate is on, it fits again when the focus distance, the lens, the zoom, the plate overscan, or the Source input changes.
- Editing Sensor width (mm) on the Sensor tab or Plate focal (mm) on the DoF tab by hand switches Fit to plate off.
- Fit to plate off removes both overrides, and the lens's own values apply.
- With Fit to plate on, a lens accepted from the app with the sensor width and plate focal length Nuke sent gets the lens's own values back in its rig file, and the fit stays on as overrides.
- With Fit to plate on, a lens chosen in the app (another `name` or `meta.file`) keeps Fit to plate on and is fitted again; the plate focal length Nuke sent is left out of its rig file.
- A rig accepted with the same lens and either value changed in the app keeps the app's values and switches Fit to plate off.
- Fit to plate is enabled only while the Source has camera metadata, and needs a plugin bundle that exports `LensedFrameFocal`. Without the metadata it is disabled and does nothing.
- Build and Wear show the preset the rig matches for the seed (`build_of` and `wear_of` of `plugins/nuke/lensed_condition.py`, a port of `core/conditionpresets.js`), and custom for none.
- Build writes the figure of every glass surface and the rim finish as rig overrides, with the lens's surface list. A build with a rim finish switches the Edge scatter row on.
- When the lens changes, a surface list made for the last lens is dropped, and the Build menu's quality, unless perfect, is written for the new lens.
- Wear writes the contamination of both elements as rig overrides. A level other than clean switches the Contamination row on.
- Seed writes the build quality and the wear level the rig matches again with the new seed.
- f-number and Zoom are rig fields, edited as rig overrides like the fields of the other tabs.
- Zoom is enabled only for a lens with `lens.zoom`. The render leaves out a zoom position from the overrides for any other lens.
- Squeeze shows the nominal squeeze of the rig file's lens (`LensedLensSqueeze` of the plugin bundle, `docs/PLUGINS.md`, Sensor size), which sets the sensor height of a desqueezed plate. It is not a rig override and does not edit.
- Open in Lensed (`open_app`) opens the shot in the app (Open in Lensed below).
- Hood, Sensor response, and Depth of field are switches of rig sections, as the Layers rows are (Layers below).
- Choosing a library lens replaces a rig file the app sent.

Look:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Look | `look_on` | switch | on |  | Shows the lens's result; off shows the input alone. |
| Exposure | `exposure` | float | 0 | -10 to 10 | Sets the exposure of the lens light in stops; the plate keeps its level. |
| Output | `output` | choice | Composite | Composite, Beauty, primary, ghosts, barrel, starburst, glare, contamination, edgeScatter, bloom, halation, dust, plate, response, noise, grain | Sets the output. |
| Ghost resolution | `ghost_scale` | float | 0 | 0 to 1 | Sets the resolution of the ghost layers relative to the frame; 0 keeps the lens's value. |
| GPU memory share | `memory_share` | float | 0.7 | 0.2 to 0.9 | Sets the share of GPU memory the Lensed engines may use; a higher value keeps more cached between edits and leaves less for the host. |
| Flare output | `flare_output` | link | Full |  | Shows the Flare tab's Flare output (`rig_render_flareOutput`). |
| Plate effects output | `plate_effects_output` | link | Full |  | Shows the Flare tab's Plate effects output (`rig_render_plateEffectsOutput`). |

- Ghost resolution above 0 is at least 1/16.

Sources:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Sources | `sources_on` | switch | on |  | Switches every source. Off, the sensor sections still apply to the plate. |
| Sources | `sources` | choice | Manual | Plate, 3D, Manual, Plate + 3D | Sets where sources come from. |
| Threshold | `threshold` | float | 1 | 0.01 to 10000, log | Sets the luminance a pixel of the plate must reach to become a source. Every pixel above it counts toward its source's size. |
| Gain | `source_gain` | float | 1 | 0 to 100 | Multiplies the brightness of every source taken from the plate; the threshold reads the plate's own values. |
| Max sources | `max_sources` | link | 512 | 1 to 512 | Shows the Sources tab's Max sources (`sources.maxEmitters`): the most sources kept, brightest first. |
| Add manual source | `manual_add` | switch | off |  | Adds the manual source to the plate's sources. |
| Track sources | `track` | switch | off |  | Matches the plate's sources from frame to frame and carries a source that leaves the frame along its motion. |
| Show tracks | `track_overlay` | link | on |  | Draws the tracked sources in the Viewer: amber on the frame, blue past its edge, violet when carried. |
| Position | `manual_pos` | xy | 0.68, 0.62 of the frame |  | Sets the center of the manual source in pixels. |
| Brightness | `manual_brightness` | float | 200000 | 1 to 1e+07, log | Sets the linear pixel value of the manual source; white is 1. |
| Size | `manual_size` | float | 3 | 0.5 to 50 | Sets the radius of the manual source in pixels. |

| Sources choice | Knobs shown |
|---|---|
| Plate | Threshold, Gain, Max sources, Add manual source, Track sources, Show tracks, and the Tracking knobs |
| 3D | the 3D scene knobs and light rows of the Sources tab, as links (`mirror_<knob>`, linked to `this.<knob>`) |
| Manual | Position, Brightness, Size |
| Plate + 3D | the knobs of Plate and of 3D |

- Position has a Viewer handle.
- Show tracks is a link to the plugin's `showTracks`.
- With the Sources switch off, the plugin takes its manual source, switched off, and draws no source.

Layers:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Layers | `layers_on` | switch | on |  | Switches every row of the Layers section at once; on again switches on the rows that were on. |

| Row | Switch | Gain | Plugin parameters | Rig switches |
|---|---|---|---|---|
| Plate | `plate_on` | `plate_gain` | `plateEnable`, `plateGain` |  |
| Lens blur | `lensBlur_on` |  | `lensBlurEnable` | `lensBlur.enabled` |
| Primary | `primary_on` | `primary_gain` | `primaryEnable`, `primaryGain` | `render.primary` |
| Ghosts | `ghosts_on` | `ghosts_gain` | `ghostsEnable`, `ghostsGain` | `render.ghosts` |
| Barrel | `barrel_on` | `barrel_gain` | `barrelEnable`, `barrelGain` | `lens.barrel.enabled` |
| Starburst | `starburst_on` | `starburst_gain` | `starburstEnable`, `starburstGain` | `starburst.enabled` |
| Glare | `glare_on` | `glare_gain` | `glareEnable`, `glareGain` | `glare.enabled` |
| Contamination | `contamination_on` | `contamination_gain` | `contaminationEnable`, `contaminationGain` | `contamination.enabled` |
| Edge scatter | `edgeScatter_on` | `edgeScatter_gain` | `edgeScatterEnable`, `edgeScatterGain` | `edgeScatter.enabled` |
| Bloom | `bloom_on` | `bloom_gain` | `bloomEnable`, `bloomGain` | `sensor.bloom.enabled` |
| Halation | `halation_on` | `halation_gain` | `halationEnable`, `halationGain` | `sensor.halation.enabled` |
| Sensor dust | `dust_on` | `dust_gain` | `dustEnable`, `dustGain` | `sensor.dust.enabled` |
| Noise | `noise_on` | `noise_gain` | `noiseEnable`, `noiseGain` | `sensor.noise.enabled` |
| Grain | `grain_on` | `grain_gain` | `grainEnable`, `grainGain` | `sensor.grain.enabled` |
| Sensor response (under Lens) | `sensorResponse_on` |  | `sensorResponseEnable` | `sensor.olpf.enabled`, `sensor.mosaic.enabled`, `sensor.highlights.enabled` |
| Hood (under Lens) | `hood_on` |  | `hoodEnable` | `lens.hood.enabled` |
| Depth of field (under Lens) | `dof_on` |  |  | `depthOfField.enabled` |

- A row's switch is its effect's rig section switch. The rows and their rig switches are `switches.rows` of `lensed_rig_data.json` (`ROW_SWITCHES` of `core/switches.js`).
- Each switch has the tooltip "Switches the (row) on or off in the rig."; the Plate row's is "Shows the plate under the lens light."
- Each gain multiplies its layer in the composite, linear, with a slider of 0 to 100. A gain of 0 keeps the section on and computed.
- The Layers switch shows on while any row is on.
- Every row keeps its switch when the lens changes.
- A row shows on as `rowOn` of `core/switches.js` reads the rig: the Barrel row while the rig draws walls (an enabled barrel, or a wall list of its own with the barrel not switched off), Edge scatter while a rim or wall has a finish, Contamination while `contamination.enabled` and a component are on, and any other row while any of its rig switches is on.

Switching a row on writes what `switchRow` of `core/switches.js` writes:

| Row | Written as rig overrides when switched on |
|---|---|
| Noise, Grain | the row's rig switch |
| Sensor response | `sensor.olpf.enabled`, `sensor.mosaic.enabled`, and `sensor.highlights.enabled` |
| Edge scatter | `edgeScatter.enabled`, and `lens.edgeFinish` "inked" (`switches.edgeScatterFinish`) while no rim, surface, or wall has a finish |
| Contamination | `contamination.enabled`, and Wear "used" (`switches.contaminationWear`) while no component is on |
| Depth of field | `depthOfField.enabled`, `depthOfField.fill`, and `depthOfField.compensateVignetting` (`switches.rowOn`), with the default quality on a rig file without the section; `depthOfField.compensateDistortion` stays as it is |
| Lens blur, Primary, Ghosts, Barrel, Starburst, Glare, Bloom, Halation, Sensor dust, Hood | nothing: the row's switch is folded into the rig by the plugin |

- Switching a row off writes nothing to the overrides; the plugin folds the off switch into the rig.
- The Layers switch writes the same for each row it switches on.
- While Sensor response is off, the Sensor tab's OLPF, Mosaic, and Highlight rolloff are disabled. While Contamination is off, the Contamination tab's component switches are disabled.

Switch sections:

- The Group turns on the plugin's Switch sections (`viewRows`). The plugin folds each row's switch into the rig after the overrides (`lensed_scene_set_view_rows`, `VIEW_ROWS` of `engine/lensed-session/src/session.rs`).
- Lens blur, Primary, Ghosts, Barrel, Starburst, Glare, Bloom, Halation, Sensor dust, and Hood write their switches as the row has them, making a section the rig leaves out.
- Contamination, Edge scatter, Noise, Grain, and Sensor response only turn off switches the rig has, so switching one on writes its rig switches as overrides.

New node:

| Setting | New node | From |
|---|---|---|
| Lens | `patents/photo/US004364644_Example01P.json` (Canon FD50mm f/1.2L), or `dgauss.50mm.json` (`DEFAULT_RIG`) when the library lacks it | `switches.firstLook.lens` (`start_rig` of `lensed_nuke.py`) |
| Rows | as the lens has its sections (`rowOn`), Plate on | `switches.firstLook.rowsFromLens` |
| Sensor response | on, through the switch above | `switches.firstLook.rowsOn` |
| Sources, Sources choice | on, Manual | `switches.firstLook.sources` |
| Position | (0.68 width, 0.62 height) of the input's format, or of the script's format without an input | `switches.firstLook.manualFrame` |
| Brightness | 200000 | `switches.manual.intensity`, the scene schema's manual source |
| Size | 3 px | `switches.firstLook.manualSizePx` |
| Threshold, Max sources | 1, the lens's | the knob, the rig |
| Fit to plate | on, active only with camera metadata | `switches.firstLook.fitToPlate` |
| Depth of field, Quality | off, medium | the rig schema (`depthOfField.quality`) |
| Look, Layers | on | |
| Flicker | off | the flicker switch's default |

- `first_look` of `lensed_nuke_build.py` sets the new node's rows, its manual source position, and the fit.
- The Canon FD50mm f/1.2L starts with Primary, Ghosts, Starburst, Glare, Bloom, and Sensor response on.
- A node whose `rig` knob is empty renders `DEFAULT_RIG`.
- A Group without the hidden `rows_switch_sections` knob keeps its rows and values and is rebuilt once with the current labels and tooltips.

## Sources tab

Input:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Plate | `plate_squeeze` | choice | Auto | Auto, Spherical or desqueezed, Squeezed anamorphic | Sets how an anamorphic lens reads the input. |
| Colorspace | `colorspace` | choice | ACEScg | Linear Rec. 709, ACEScg, ACES2065-1 | Sets the linear color space of the input and the output. |

3D scene:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Camera | `scene_camera` | choice | First camera | First camera, the cameras of the stage | Sets the camera of the 3D scene the lights are seen through. |
| Scene unit | `scene_unit` | choice | Meters | Centimeters, Meters, Millimeters, Inches, Feet | Sets the length of one unit of a 3D scene whose stage does not author metersPerUnit. |
| Lens fit | `lens_fit` | choice | Fit to camera | Fit to camera, Physical | Sizes the sensor. Fit to camera: maps the lens to the 3D camera's field. Physical: uses the camera's aperture over the lens's squeeze. |
| Occlusion | `occlusion` | switch | on |  | Hides the part of each light the scene's geometry covers from the camera. |
| Ignore | `occlusion_ignore` | string |  |  | Lists the meshes that do not block the lights, as prim path patterns separated by spaces or commas, such as *glass* */bulb_cover. |
| Reread scene | `reread_scene` | button |  |  | Reads the cameras, lights, meshes, and transforms of the 3D scene again. |
| light n | `scene_light1` | switch | on |  | Switches this light of the 3D scene (sources.usd.lights). |
| light n gain | `scene_light1_gain` | float | 1 | 0 to 1000, log | Multiplies this light's brightness. |

- Scene unit choices: Centimeters (10 mm), Meters (1000 mm), Millimeters (1 mm), Inches (25.4 mm), Feet (304.8 mm).
- A row per light of the scene, for the first 32 lights, holds its switch and gain (`sources.usd.lights`).
- The line under the knobs lists the number of lights, the camera with its focal length and aperture, the lights that are partly hidden, and the stage's unit when authored.

Tracking:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Retrack | `retrack` | button |  |  | Forgets the tracked frames and tracks again from the first frame of the input. |

| Label | Knob | Plugin parameter | Rig field | Default | Slider | Does |
|---|---|---|---|---|---|---|
| Carry frames | `track_carry` | `trackCarryFrames` | `sources.track.maxCarryFrames` | 240 | 0 to 480 | Sets the most frames a source is carried after it was last seen on the plate. |
| Fade after | `track_fade` | `trackFadeStart` | `sources.track.fadeStartFrames` | 240 | 0 to 480 | Sets the frames a carried source keeps its full brightness before it dims to 0 at Carry frames. |
| Match radius | `track_match` | `trackMatchRadius` | `sources.track.matchRadiusDeg` | 1 | 0.1 to 10 | Sets the largest angle in degrees between a source's predicted position and a plate source matched to it. |
| Damping | `track_damping` | `trackDamping` | `sources.track.damping` | 0 | 0 to 1 | Sets how much a carried source slows each frame, from 0 (keeps its motion) to 1 (stops). |
| Backward | `track_backward` | `trackBackward` | `sources.track.backward` | on |  | Also tracks from the last frame back to the first, carrying a source that enters the frame back to earlier frames. |
| Camera motion | `track_camera` | `trackCameraMotion` | `sources.track.cameraMotion` | on |  | Moves a source seen only once with the motion the other sources share. |
| Motion search | `track_search` | `trackMotionSearch` | `sources.track.motionSearchDeg` | 15 | 1 to 45 | Sets the largest angle in degrees searched when the shared motion is estimated. |

Detection:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Min pixels | `rig_sources_minPixels` | `sources.minPixels` | integer | 2 | 1 to 100 | Sets the smallest bright area, in pixels, that becomes a source. |
| Max sources | `rig_sources_maxEmitters` | `sources.maxEmitters` | integer | 512 | 1 to 512 | Sets the most sources kept, brightest first. |
| Distance (mm) | `rig_sources_assumedDistanceMm` | `sources.assumedDistanceMm` | float | 1000000000 | 1000 to 1e+06, log | Sets the distance given to the plate's sources. |
| Overscan | `rig_sources_overscan` | `sources.overscan` | float | 0.5 | 0 to 2 | Sets the border beyond the frame where sources are placed or estimated, as a fraction of the frame size. |

Scene lights:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Dome | `rig_sources_usd_includeDome` | `sources.usd.includeDome` | switch | off |  | Includes dome lights as a single placeholder emitter pointed down the camera axis. |

## Barrel and hood tab

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Barrel preset | `rig_barrel_preset` | choice | off | off, blackened modern, machined, anodized, bare turned bore, vintage, worn, rough cast, sweet spot, custom | Sets the barrel's fields below and the Barrel row to a preset; custom is a barrel that matches none. |

The barrel presets are those of `core/barrels.js`. The line above the preset says which walls are in use.

Barrel:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_lens_barrel_gain` | `lens.barrel.gain` | float |  | 0 to 10 | Sets the gain of the barrel layer: every wall path and its groove orders. |
| Clearance (mm) | `rig_lens_barrel_clearanceMm` | `lens.barrel.clearanceMm` | float |  | 0.01 to 5, log | Sets the gap between the rims and the walls. |
| Reflectance | `rig_lens_barrel_reflectance` | `lens.barrel.reflectance` | float |  | 0 to 0.999 | Sets the normal incidence reflectance of the walls' finish. |
| Roughness (nm) | `rig_lens_barrel_roughnessNm` | `lens.barrel.roughnessNm` | float |  | 0 to 500 | Sets the rms roughness of the walls. |
| Waviness (rad) | `rig_lens_barrel_wavinessRad` | `lens.barrel.wavinessRad` | float |  | 0 to 0.3 | Sets the rms slope of the walls' waviness; 0 is a smooth bore. |
| Waviness size (mm) | `rig_lens_barrel_wavinessMm` | `lens.barrel.wavinessMm` | float |  | 0.05 to 20, log | Sets the size of the waviness facets. |
| Grooves (um) | `rig_lens_barrel_grooveDepthUm` | `lens.barrel.grooveDepthUm` | float |  | 0 to 5 | Sets the depth of the turning marks, which split the reflections into rainbow orders; 0 is none. |
| Groove pitch (mm) | `rig_lens_barrel_grooveMm` | `lens.barrel.grooveMm` | float |  | 0.01 to 2, log | Sets the pitch of the turning marks. |
| Groove orders | `rig_lens_barrel_grooveOrders` | `lens.barrel.grooveOrders` | integer |  | 0 to 20 | Sets the largest groove order traced. |
| Seed | `rig_lens_barrel_seed` | `lens.barrel.seed` | integer |  | 0 to 1000 | Sets the seed of the waviness. |
| Finish | `rig_lens_barrel_finish` | `lens.barrel.finish` | choice |  | none, ground, inked, anodized | Sets the diffuse finish of the walls for the edge scatter; none scatters nothing. |

Mount throat:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Own settings | `rig_lens_barrel_throat_enabled` | `lens.barrel.throat.enabled` | switch |  |  | Gives the throat, the wall from the last element to the sensor, the settings below in place of the barrel's. |
| Clearance (mm) | `rig_lens_barrel_throat_clearanceMm` | `lens.barrel.throat.clearanceMm` | float |  | 0.01 to 10, log | Sets the gap between the frame's corner, or the last rim when larger, and the throat. |
| Reflectance | `rig_lens_barrel_throat_reflectance` | `lens.barrel.throat.reflectance` | float |  | 0 to 0.999 | Sets the normal incidence reflectance of the throat's finish. |
| Roughness (nm) | `rig_lens_barrel_throat_roughnessNm` | `lens.barrel.throat.roughnessNm` | float |  | 0 to 500 | Sets the rms roughness of the throat. |
| Waviness (rad) | `rig_lens_barrel_throat_wavinessRad` | `lens.barrel.throat.wavinessRad` | float |  | 0 to 0.3 | Sets the rms slope of the throat's waviness; 0 is a smooth bore. |
| Waviness size (mm) | `rig_lens_barrel_throat_wavinessMm` | `lens.barrel.throat.wavinessMm` | float |  | 0.05 to 20, log | Sets the size of the throat's waviness facets. |
| Grooves (um) | `rig_lens_barrel_throat_grooveDepthUm` | `lens.barrel.throat.grooveDepthUm` | float |  | 0 to 5 | Sets the depth of the throat's turning marks or ribs; 0 is none. |
| Groove pitch (mm) | `rig_lens_barrel_throat_grooveMm` | `lens.barrel.throat.grooveMm` | float |  | 0.01 to 2, log | Sets the pitch of the throat's turning marks or ribs. |
| Groove orders | `rig_lens_barrel_throat_grooveOrders` | `lens.barrel.throat.grooveOrders` | integer |  | 0 to 20 | Sets the largest groove order traced on the throat. |
| Finish | `rig_lens_barrel_throat_finish` | `lens.barrel.throat.finish` | choice |  | none, ground, inked, anodized | Sets the diffuse finish of the throat for the edge scatter; none scatters nothing. |

Hood:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Length (mm) | `rig_lens_hood_lengthMm` | `lens.hood.lengthMm` | float |  | 0.1 to 300, log | Sets the distance from the first element to the hood opening. |
| Opening (mm) | `rig_lens_hood_openingRadiusMm`, `rig_lens_hood_openingRadiusMm_auto` | `lens.hood.openingRadiusMm` | float or auto |  | 1 to 200, log | Sets the radius of the hood opening. |
| Margin (deg) | `rig_lens_hood_marginDeg` | `lens.hood.marginDeg` | float |  | 0 to 44 | Sets how far past the frame corner the opening passes light. |

Rims:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Rim finish | `rig_lens_edgeFinish` | `lens.edgeFinish` | choice |  | none, ground, inked, anodized | Sets the diffuse finish of the lens rims for the edge scatter; none scatters nothing. |

Edge scatter:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_edgeScatter_gain` | `edgeScatter.gain` | float | 1 | 0 to 10 | Sets the gain of the edge scatter layer: the diffuse light of every rim and wall that has a finish. |
| Pupil samples | `rig_edgeScatter_pupilSamples` | `edgeScatter.pupilSamples` | integer | 64 | 8 to 512 | Sets the rays per axis of the entrance plane grid each emitter traces to find the light that dies at the rims and walls. |
| Max samples | `rig_edgeScatter_maxSamples` | `edgeScatter.maxSamples` | integer | 4096 | 64 to 65536 | Caps the scattered samples of one emitter, shared over the wavelengths. |
| Neighbors | `rig_edgeScatter_neighbors` | `edgeScatter.neighbors` | integer | 16 | 1 to 64 | Sets k: each scattered sample spreads over the area set by its k-th nearest landed sample of the same emitter, every wavelength included. |
| Min splat (px) | `rig_edgeScatter_splatPixels` | `edgeScatter.splatPixels` | float | 2 | 0.01 to 10, log | Sets the smallest standard deviation of a scattered sample on the pattern layer, in its pixels. |

- Turning Own settings on starts each throat field from the barrel's.
- A barrel field edited while the lens lists walls of its own (`lens.walls`) also sets that list aside with an override of null.

## Flare tab

Tint:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Flare tint | `flare_tint_on` | switch | off |  | Multiplies the ghosts, barrel, starburst, glare, contamination, and edge scatter by the color (render.flareTint). |
| Flare tint color | `flare_tint` | color | 1, 1, 1 |  | Sets the color the flare is multiplied by while Flare tint is on. |

Iris:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Blades | `rig_iris_blades` | `iris.blades` | integer | 8 | 0 to 20 | Sets the number of iris blades; 0 is round. |
| Roundness | `rig_iris_roundness` | `iris.roundness` | float | 0.1 | 0 to 1 | Sets how round the blades' edges are. |
| Rotation (deg) | `rig_iris_rotation` | `iris.rotation` | float | 0 | -180 to 180 | Sets the rotation of the iris. |
| Mechanism | `rig_iris_mechanism_enabled` | `iris.mechanism.enabled` | switch | off |  | Sets the opening's size, rotation, and roundness at each f-number from the blades' pivots, arms, and curved edges. |
| Pivot radius | `rig_iris_mechanism_pivotRadius` | `iris.mechanism.pivotRadius` | float | 2.5 | 0.1 to 3.5 | Sets the distance from the axis to each blade's pivot pin, in stop semi diameters. |
| Arm length | `rig_iris_mechanism_armLength` | `iris.mechanism.armLength` | float | 1.5 | 0.5 to 4.5 | Sets the distance from a blade's pivot to the center of its working edge, in stop semi diameters. |
| Edge radius | `rig_iris_mechanism_edgeRadius` | `iris.mechanism.edgeRadius` | float | 2 | 1 to 10 | Sets the radius of the circular arc of each blade's working edge, in stop semi diameters. |
| Pivot rotation (deg) | `rig_iris_mechanism_rotation` | `iris.mechanism.rotation` | float | 0 | -180 to 180 | Rotates the blades' pivots about the axis. |
| Face reflectance | `rig_iris_faceReflectance` | `iris.faceReflectance` | float | 0 | 0 to 1 | Sets the reflectance of the closed blade area, which draws the iris face ghosts. |
| Barrel radius (mm) | `rig_iris_barrelRadius`, `rig_iris_barrelRadius_auto` | `iris.barrelRadius` | float or auto | auto | 0.1 to 50, log | Sets the inner radius of the barrel at the stop, the outer edge of the iris face. |

- With Mechanism on, Rotation (deg) and Roundness are disabled: normalization sets them from the blades (`docs/schema/iris.md`).

Ghosts:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Reflections | `rig_ghosts_maxReflections` | `ghosts.maxReflections` | choice | 2 | 0, 2, 4, 6 | Sets the most reflections a ghost path takes; 4 and 6 add the fainter ghosts. |
| Min energy | `rig_ghosts_minEnergy` | `ghosts.minEnergy` | float | 1e-05 | 0 to 0.001 | Draws ghosts below this share of the direct light on a coarse grid. |
| Grid size | `rig_ghosts_gridSize` | `ghosts.gridSize` | integer | 128 | 8 to 512 | Sets the rays per side of each ghost's grid. |
| Culled grid size | `rig_ghosts_culledGridSize` | `ghosts.culledGridSize` | integer | 8 | 0 to 512 | Sets the grid size of the ghosts min energy culls, drawn coarse instead of dropped; 0 drops them. |
| Cull fade (stops) | `rig_ghosts_cullFadeStops` | `ghosts.cullFadeStops` | float | 1 | 0 to 8 | Sets the range above min energy over which a ghost fades from the culled grid to its own; 0 switches at once. |
| Cell pixels | `rig_ghosts_cellPixels` | `ghosts.cellPixels` | float | 1 | 0 to 64 | Sets the largest extent in ghost layer pixels a grid cell of a kept ghost may span; 0 traces every ghost at the grid size. |
| Edge diffraction | `rig_ghosts_edgeDiffraction` | `ghosts.edgeDiffraction` | switch | on |  | Softens each ghost's edge by its diffraction. |
| Wavelengths | `rig_render_wavelengths` | `render.wavelengths` | integer | 9 | 1 to 33 | Sets the number of wavelengths traced across the spectrum. |

- Culled grid size takes 0, or 2 to 512; the node takes 1 as 2 (`gapFields` of `lensed_rig_data.json`).

Starburst:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Wave image | `rig_render_waveImage` | `render.waveImage` | switch | off |  | Draws each source as the diffraction pattern of its traced pupil in place of the direct path disk; draft qualities draw the disk. |
| Strength | `rig_starburst_gain` | `starburst.gain` | float | 0.1 | 0 to 10 | Sets the brightness of the starburst, before its layer gain. |
| Size | `rig_starburst_size` | `starburst.size` | float | 1 | 0.1 to 10 | Sets the size of the starburst against its physical scale. |
| Falloff | `rig_starburst_falloff` | `starburst.falloff` | float | 5.3 | 0 to 20 | Sets how fast the starburst's rays fade away from the source. |
| Field dependent | `rig_starburst_fieldDependent` | `starburst.fieldDependent` | switch | off |  | Draws each source's starburst from the iris as seen from its own field angle. |

Glare:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_glare_gain` | `glare.gain` | float | 1 | 0 to 10 | Sets the brightness of the glare, before its layer gain. |
| Fraction | `rig_glare_fraction` | `glare.fraction` | float | 0.002 | 0 to 0.05 | Sets the share of each source's light the glare spreads. |
| Exponent | `rig_glare_exponent` | `glare.exponent` | float | 2.5 | 1 to 4 | Sets how fast the glare falls off with angle. |
| Core (deg) | `rig_glare_thetaZero` | `glare.thetaZero` | float | 0.05 | 0.001 to 1, log | Sets the angle inside which the glare holds flat. |
| Veil | `rig_glare_veil` | `glare.veil` | float | 0.00025 | 0 to 0.01 | Sets the uniform veil the glare spreads over the frame. |

Lens blur:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Mix | `rig_lensBlur_mix` | `lensBlur.mix` | float | 1 | 0 to 1 | Sets how much of the relensed plate replaces the plate. |
| Field samples | `rig_lensBlur_fieldSamples` | `lensBlur.fieldSamples` | two integers | 9, 7 | 2 to 33 | Sets the PSF nodes across and down the sensor. |
| Pupil samples | `rig_lensBlur_pupilSamples` | `lensBlur.pupilSamples` | integer | 64 | 8 to 512 | Sets the rays per axis of the pupil grid traced at each node and wavelength. |
| Max radius (px) | `rig_lensBlur_maxRadiusPx` | `lensBlur.maxRadiusPx` | integer | 16 | 0 to 22 | Sets the largest blur radius drawn. |
| Diffraction | `rig_lensBlur_diffraction` | `lensBlur.diffraction` | switch | on |  | Includes the diffraction of the iris in the blur. |
| Edge | `rig_lensBlur_edge` | `lensBlur.edge` | choice | repeat | black, repeat | Sets what the blur reads outside the frame: black reads nothing; repeat reads the nearest edge pixel. |

Render:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Primary source | `rig_render_primarySource` | `render.primarySource` | choice | none | none, plate relensed, emitter disks | Sets what the primary layer shows: none draws nothing, plate relensed warps the plate through the lens, emitter disks draws the emitters as disks. |
| Pattern scale | `rig_render_patternScale` | `render.patternScale` | choice | 1 | 1, 1/2, 1/4, 1/8, 1/16 | Sets the resolution of the pattern layer (starburst, glare, lens contamination, and edge scatter) relative to the sensor. |
| Flare output | `rig_render_flareOutput` | `render.flareOutput` | choice | Full | Full, 1/2, 1/4, 1/8 | Sets the resolution the ghosts, starburst, glare, contamination, and edge scatter are drawn at before they are upsampled to the output. |
| Plate effects output | `rig_render_plateEffectsOutput` | `render.plateEffectsOutput` | choice | Full | Full, 1/2, 1/4, 1/8 | Sets the resolution the relensed plate, lens blur, and depth of field are computed at before they are upsampled to the output. |

## DoF tab

Focus:

| Label | Knob | Rig field | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| f-number | `dof_fnumber` | `iris.fNumber` | link |  |  | Shows the Lensed tab's f-number (`rig_iris_fNumber`). |
| Focus distance (mm) | `rig_sensor_focusDistanceMm` | `sensor.focusDistanceMm` | float | 1000000000 | 100 to 1e+05, log | Sets the focus distance from the first surface vertex. |
| Focus point | `focus_point` |  | position | the frame's center |  | Sets Focus distance (mm) to the depth under the point. |

- Moving Focus point reads the nearest layer's depth at that pixel and the current frame, with Depth unit and Inverse depth, as the plugin reads the depth: the depth channel of the Depth input, the Source's depth channel, or the depth channel of Layer1_depth with Separate layers on.
- The pixel read is the plate pixel that holds the direction Focus point sees at the lens's focus: its offset from the frame center times the plate focal length over the focus focal length (`lensed_frame_focal`), the lens's breathing included.
- The point maps to the depth image across the frame and the Plate overscan on each side.
- A depth that is not finite or not positive sets the focus to 1e9 mm.
- The line under Focus point shows the depth read and the focus set.
- Setting Focus distance (mm), from the field or Focus point, on a rig whose `sensor.z` is a number also overrides `sensor.z` with `"auto"`, since only an automatic sensor plane focuses at `sensor.focusDistanceMm` (`docs/schema/sensor.md`).
- With keys or an expression on Focus distance (mm), Focus point sets a key at the current frame, or with an expression alone sets nothing.
- The depth is measured from the plate camera center (`docs/schema/depthoffield.md`) and Focus distance (mm) from the first surface vertex (`docs/schema/sensor.md`); Focus point converts one to the other with the plugin's `LensedFocusForDepth` (`lensed_focus_for_depth`, `docs/PLUGINS.md`), so the depth of field stage focuses on the depth under the point.

Setup:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| View | `focus_view` | choice | Result | Result, Focal plane setup, Layer setup | Sets the output. |
| Focus tolerance (px) | `focus_tolerance` | float | 1 | 0 to 10 | Sets the largest blur radius in pixels the focal plane setup shows as in focus. |

- Focal plane setup colors each pixel of the nearest layer's image by its thin lens blur radius r: red below minus the tolerance (in front of the focus), green within the tolerance, blue above it (behind the focus).
- r = f^2 / (2 N (S - f)) (1 - S / z) in output pixels, with f the focal length of the lens file's tags, N the f-number, S the depth the lens is focused on from the plate camera center, and z the depth.
- Layer setup colors each pixel by its depth band, six hues in turn: bands of Band (px), the band that renders, in the blur radius of the lens at its wide open f-number focused at infinity, as the depth of field stage bins them (`docs/schema/depthoffield.md`, Convolution).
- Both views shade their colors by the luminance of that image.
- Nuke draws both views from the thin lens formula; the render traces the prescription.

Depth:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Depth unit | `depth_unit` | choice | m | mm, cm, m, in, ft | Sets the unit of the depth inputs. |
| Inverse depth | `depth_inverse` | switch | off |  | Reads the depth inputs as 1 / depth. |
| Separate layers | `depth_layers_on` | switch | off |  | Adds an input and a depth input per layer, Layer1 nearest, in place of the Depth input. |
| Layers | `depth_layers` | integer | 2 | 1 to 3 | Sets the number of depth layers. |

- With Separate layers off, the depth of field takes the Source input as its one layer, with the Depth input as its depth, or the Source's depth channel while nothing is on Depth.
- A Source's depth channel is the first it has of `depth.Z`, `depth_extra.z`, and `depth_extra.Z`. Nuke reads an EXR's `depth.z` channel, which Karma writes, as `depth_extra.z`.
- A depth input's depth channel is the first of those it has, else red, else alpha; its fit node copies that channel into red, the channel the plugin reads.
- With Separate layers on, the Group has the inputs Layer1, Layer1_depth, up to Layers, and no Depth input; a layer is used when both its inputs have a node.
- Turning Separate layers on gives Layer1_depth the Depth input's node and Layer1 the Source's node; turning it off gives the Depth input Layer1_depth's node and removes the layer inputs.
- The plugin takes at most 3 layers (`kDepthLayerCount`).
- The plugin's depth clips are connected only while Depth of field is on.
- With Use depth off and no depth, the plugin images the Source as one layer at Flat depth (mm) (`docs/schema/depthoffield.md`, Flat plate).
- The line under the knobs says where the depth comes from, or how many layers have an image and a depth.
- A depth value is taken times its unit, or as its unit over the value with Inverse depth on; no range is normalized.
- A Group with the FG, FG_depth, MG, MG_depth, BG, and BG_depth inputs of an earlier version has them removed when the script loads, and the Depth input takes FG_depth's node; Separate layers stays off.

Depth of field:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Enabled | `rig_depthOfField_enabled` | `depthOfField.enabled` | switch | off |  | Renders the depth layers through the lens in place of the plate; the native engine draws it. |
| Use depth | `rig_depthOfField_useDepth` | `depthOfField.useDepth` | switch | on |  | Reads each pixel's distance from the depth channel; off places the whole plate at the flat depth. |
| Flat depth (mm) | `rig_depthOfField_flatDepthMm` | `depthOfField.flatDepthMm` | float | 3000 | 100 to 1e+05, log | Sets the distance of the whole plate in mm while the depth channel is not used. |
| Quality | `rig_depthOfField_quality` | `depthOfField.quality` | choice | low | preview, low, medium, high, full, custom | Sets mode and the sample fields to a rung, preview lowest and full highest; custom keeps the fields as set by hand. |
| Mode | `rig_depthOfField_mode` | `depthOfField.mode` | choice | draft | draft, full | Sets the method: draft convolves every pixel with interpolated kernels; full also traces the brightest pixels one by one. |
| Band (px) | `rig_depthOfField_bandPx` | `depthOfField.bandPx` | float | 2 | 0.05 to 16, log | Sets the depth band step in output pixels of blur radius. |
| Node spacing (px) | `rig_depthOfField_nodePx` | `depthOfField.nodePx` | integer | 384 | 16 to 1024 | Sets the largest spacing of the field nodes whose kernels are traced, in output pixels. |
| Pupil samples | `rig_depthOfField_pupilSamples` | `depthOfField.pupilSamples` | integer | 48 | 16 to 512 | Sets the rays per axis of the pupil grid of each kernel and each exact pixel. |
| Max conv radius (px) | `rig_depthOfField_maxConvRadiusPx` | `depthOfField.maxConvRadiusPx` | integer | 32 | 16 to 1024 | Sets the largest kernel margin convolved at full resolution, in convolution pixels. |
| Exact threshold | `rig_depthOfField_exactThreshold` | `depthOfField.exactThreshold` | float | 4 | 0.001 to 1000, log | Sets the luminance where full mode starts to trace a pixel on its own. |
| Exact blur (px) | `rig_depthOfField_exactBlurPx` | `depthOfField.exactBlurPx` | float | 1 | 0 to 64 | Sets the kernel radius where full mode starts to trace a bright pixel on its own; 0 traces every bright pixel. |
| Plate overscan | `rig_depthOfField_plateOverscan` | `depthOfField.plateOverscan` | float | 0 | 0 to 1 | Sets how far the depth layers extend past each edge of the frame, as a share of the frame's size. |
| Extend edges | `rig_depthOfField_extendEdges` | `depthOfField.extendEdges` | switch | on |  | Repeats the plate's edge pixels past its edges as far as the blur reaches. |
| Plate focal (mm) | `rig_depthOfField_plateFocalMm` | `depthOfField.plateFocalMm` | float | 0 | 0 to 2000 | Sets the horizontal focal length of the layers' pinhole camera in mm; 0 takes the lens's horizontal efl focused at infinity. |
| Compensate vignetting | `rig_depthOfField_compensateVignetting` | `depthOfField.compensateVignetting` | switch | off |  | Removes the lens's falloff toward the frame's edges and corners from the result. |
| Compensate distortion | `rig_depthOfField_compensateDistortion` | `depthOfField.compensateDistortion` | switch | off |  | Places each plate pixel at the scene point whose chief ray at the focus distance lands on that pixel's position in the frame. |
| Fill | `rig_depthOfField_fill` | `depthOfField.fill` | switch | off |  | Adds a fill layer behind the foreground edges of a single depth layer. |

- Mode, Band (px), Node spacing (px), Pupil samples, Max conv radius (px), Exact threshold, and Exact blur (px) are the sample knobs, which a rung sets (`docs/schema/depthoffield.md`, Quality).
- The sample knobs show the values that render: a rung's values while Quality names one, from the rig file or the overrides alike.
- Choosing a rung removes the overrides of the sample knobs; choosing custom sets them to the values the knobs show.
- A sample knob edited while Quality names a rung sets Quality to custom and the other sample knobs to the rung's values, as overrides.
- A Depth of field knob edited on a rig file without a `depthOfField` section also sets the quality shown as an override; a section that names no quality renders as custom with the values of high.
- The OpenFX plugin shows the Focus and Depth of field fields on its Flare page.

## Contamination tab

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Preset | `contamination_preset` | choice | clean | clean, light dust, dusty, fingerprint smudge, scratched, hazy, dirty, custom | Sets the dust, scratches, smudge, and haze of the front and rear elements to a preset; custom matches none. |

The presets are those of `core/contaminationpresets.js`. A preset other than clean also switches the Contamination row on.

Contamination settings:

| Label | Knob | Rig field | Type | Schema default | Slider |
|---|---|---|---|---|---|
| Gain | `cont_gain` | `contamination.gain` | float | 1 | 0 to 10 |
| Min value | `cont_minValue` | `contamination.minValue` | float | 0.00001 | 0 to 0.001 |
| Front dust | `cont_front_dust_enabled` | `contamination.front.dust.enabled` | switch | off |  |
| Level | `cont_front_dust_level` | `contamination.front.dust.level` | float | 2000 | 2 to 5000 |
| Min size (um) | `cont_front_dust_minSizeUm` | `contamination.front.dust.minSizeUm` | float | 50 | 1 to 1000 |
| Diffuse | `cont_front_dust_diffuse` | `contamination.front.dust.diffuse` | float | 0 | 0 to 1 |
| Seed | `cont_front_dust_seed` | `contamination.front.dust.seed` | integer | 1 | 0 to 1000 |
| Front scratches | `cont_front_scratches_enabled` | `contamination.front.scratches.enabled` | switch | off |  |
| Count | `cont_front_scratches_count` | `contamination.front.scratches.count` | integer | 60 | 0 to 256 |
| Length (mm) | `cont_front_scratches_lengthMm` | `contamination.front.scratches.lengthMm` | float | 15 | 0.01 to 200 |
| Width (um) | `cont_front_scratches_widthUm` | `contamination.front.scratches.widthUm` | float | 4 | 0.1 to 100 |
| Angle (deg) | `cont_front_scratches_angle` | `contamination.front.scratches.angle` | float | 30 | -180 to 180 |
| Spread (deg) | `cont_front_scratches_angleSpread` | `contamination.front.scratches.angleSpread` | float | 8 | 0 to 180 |
| Width variation | `cont_front_scratches_widthVariation` | `contamination.front.scratches.widthVariation` | float | 0.4 | 0 to 2 |
| Arc radius (mm) | `cont_front_scratches_arcRadiusMm` | `contamination.front.scratches.arcRadiusMm` | float | 150 | 0 to 500 |
| Strength | `cont_front_scratches_strength` | `contamination.front.scratches.strength` | float | 0.8 | 0 to 1 |
| Seed | `cont_front_scratches_seed` | `contamination.front.scratches.seed` | integer | 2 | 0 to 1000 |
| Front smudge | `cont_front_smudge_enabled` | `contamination.front.smudge.enabled` | switch | off |  |
| Radius (mm) | `cont_front_smudge_radiusMm` | `contamination.front.smudge.radiusMm` | float | 12 | 0.1 to 200 |
| Thickness (nm) | `cont_front_smudge_thicknessNm` | `contamination.front.smudge.thicknessNm` | float | 400 | 0 to 10000 |
| Streaks rms (nm) | `cont_front_smudge_rmsNm` | `contamination.front.smudge.rmsNm` | float | 60 | 0 to 1000 |
| Streak width (um) | `cont_front_smudge_streakWidthUm` | `contamination.front.smudge.streakWidthUm` | float | 8 | 0.1 to 1000 |
| Streak length (um) | `cont_front_smudge_streakLengthUm` | `contamination.front.smudge.streakLengthUm` | float | 400 | 0.1 to 1e+5 |
| Wipe angle (deg) | `cont_front_smudge_wipeAngle` | `contamination.front.smudge.wipeAngle` | float | 0 | -180 to 180 |
| Wipe radius (mm) | `cont_front_smudge_wipeRadiusMm` | `contamination.front.smudge.wipeRadiusMm` | float | 15 | 0 to 500 |
| Ridges | `cont_front_smudge_ridgeCount` | `contamination.front.smudge.ridgeCount` | integer | 40 | 0 to 400 |
| Ridge thickness (nm) | `cont_front_smudge_ridgeThicknessNm` | `contamination.front.smudge.ridgeThicknessNm` | float | 300 | 0 to 5000 |
| Ridge width (um) | `cont_front_smudge_ridgeWidthUm` | `contamination.front.smudge.ridgeWidthUm` | float | 30 | 1 to 1000 |
| Tail exponent | `cont_front_smudge_tailExponent` | `contamination.front.smudge.tailExponent` | float | 2 | 0 to 8 |
| Smudge index | `cont_front_smudge_index` | `contamination.front.smudge.index` | float | 1.48 | 1 to 3 |
| Seed | `cont_front_smudge_seed` | `contamination.front.smudge.seed` | integer | 3 | 0 to 1000 |
| Front haze | `cont_front_haze_enabled` | `contamination.front.haze.enabled` | switch | off |  |
| Haze rms (nm) | `cont_front_haze_rmsNm` | `contamination.front.haze.rmsNm` | float | 10 | 0 to 100 |
| Correlation (um) | `cont_front_haze_correlationUm` | `contamination.front.haze.correlationUm` | float | 2 | 0.1 to 1000 |
| Haze index | `cont_front_haze_index` | `contamination.front.haze.index` | float | 1.5 | 1 to 3 |
| Front drops | `cont_front_drops_enabled` | `contamination.front.drops.enabled` | switch | off |  |
| Coverage | `cont_front_drops_coverage` | `contamination.front.drops.coverage` | float | 0.05 | 0 to 0.9 |
| Min radius (mm) | `cont_front_drops_radiusMinMm` | `contamination.front.drops.radiusMinMm` | float | 0.2 | 0.01 to 10 |
| Max radius (mm) | `cont_front_drops_radiusMaxMm` | `contamination.front.drops.radiusMaxMm` | float | 1.5 | 0.01 to 10 |
| Contact angle (deg) | `cont_front_drops_contactAngle` | `contamination.front.drops.contactAngle` | float | 40 | 1 to 90 |
| Seed | `cont_front_drops_seed` | `contamination.front.drops.seed` | integer | 4 | 0 to 1000 |
| Rear dust | `cont_rear_dust_enabled` | `contamination.rear.dust.enabled` | switch | off |  |
| Level | `cont_rear_dust_level` | `contamination.rear.dust.level` | float | 2000 | 2 to 5000 |
| Min size (um) | `cont_rear_dust_minSizeUm` | `contamination.rear.dust.minSizeUm` | float | 50 | 1 to 1000 |
| Diffuse | `cont_rear_dust_diffuse` | `contamination.rear.dust.diffuse` | float | 0 | 0 to 1 |
| Seed | `cont_rear_dust_seed` | `contamination.rear.dust.seed` | integer | 11 | 0 to 1000 |
| Rear scratches | `cont_rear_scratches_enabled` | `contamination.rear.scratches.enabled` | switch | off |  |
| Count | `cont_rear_scratches_count` | `contamination.rear.scratches.count` | integer | 60 | 0 to 256 |
| Length (mm) | `cont_rear_scratches_lengthMm` | `contamination.rear.scratches.lengthMm` | float | 15 | 0.01 to 200 |
| Width (um) | `cont_rear_scratches_widthUm` | `contamination.rear.scratches.widthUm` | float | 4 | 0.1 to 100 |
| Angle (deg) | `cont_rear_scratches_angle` | `contamination.rear.scratches.angle` | float | 30 | -180 to 180 |
| Spread (deg) | `cont_rear_scratches_angleSpread` | `contamination.rear.scratches.angleSpread` | float | 8 | 0 to 180 |
| Width variation | `cont_rear_scratches_widthVariation` | `contamination.rear.scratches.widthVariation` | float | 0.4 | 0 to 2 |
| Arc radius (mm) | `cont_rear_scratches_arcRadiusMm` | `contamination.rear.scratches.arcRadiusMm` | float | 150 | 0 to 500 |
| Strength | `cont_rear_scratches_strength` | `contamination.rear.scratches.strength` | float | 0.8 | 0 to 1 |
| Seed | `cont_rear_scratches_seed` | `contamination.rear.scratches.seed` | integer | 12 | 0 to 1000 |
| Rear smudge | `cont_rear_smudge_enabled` | `contamination.rear.smudge.enabled` | switch | off |  |
| Radius (mm) | `cont_rear_smudge_radiusMm` | `contamination.rear.smudge.radiusMm` | float | 12 | 0.1 to 200 |
| Thickness (nm) | `cont_rear_smudge_thicknessNm` | `contamination.rear.smudge.thicknessNm` | float | 400 | 0 to 10000 |
| Streaks rms (nm) | `cont_rear_smudge_rmsNm` | `contamination.rear.smudge.rmsNm` | float | 60 | 0 to 1000 |
| Streak width (um) | `cont_rear_smudge_streakWidthUm` | `contamination.rear.smudge.streakWidthUm` | float | 8 | 0.1 to 1000 |
| Streak length (um) | `cont_rear_smudge_streakLengthUm` | `contamination.rear.smudge.streakLengthUm` | float | 400 | 0.1 to 1e+5 |
| Wipe angle (deg) | `cont_rear_smudge_wipeAngle` | `contamination.rear.smudge.wipeAngle` | float | 0 | -180 to 180 |
| Wipe radius (mm) | `cont_rear_smudge_wipeRadiusMm` | `contamination.rear.smudge.wipeRadiusMm` | float | 15 | 0 to 500 |
| Ridges | `cont_rear_smudge_ridgeCount` | `contamination.rear.smudge.ridgeCount` | integer | 40 | 0 to 400 |
| Ridge thickness (nm) | `cont_rear_smudge_ridgeThicknessNm` | `contamination.rear.smudge.ridgeThicknessNm` | float | 300 | 0 to 5000 |
| Ridge width (um) | `cont_rear_smudge_ridgeWidthUm` | `contamination.rear.smudge.ridgeWidthUm` | float | 30 | 1 to 1000 |
| Tail exponent | `cont_rear_smudge_tailExponent` | `contamination.rear.smudge.tailExponent` | float | 2 | 0 to 8 |
| Smudge index | `cont_rear_smudge_index` | `contamination.rear.smudge.index` | float | 1.48 | 1 to 3 |
| Seed | `cont_rear_smudge_seed` | `contamination.rear.smudge.seed` | integer | 13 | 0 to 1000 |
| Rear haze | `cont_rear_haze_enabled` | `contamination.rear.haze.enabled` | switch | off |  |
| Haze rms (nm) | `cont_rear_haze_rmsNm` | `contamination.rear.haze.rmsNm` | float | 10 | 0 to 100 |
| Correlation (um) | `cont_rear_haze_correlationUm` | `contamination.rear.haze.correlationUm` | float | 2 | 0.1 to 1000 |
| Haze index | `cont_rear_haze_index` | `contamination.rear.haze.index` | float | 1.5 | 1 to 3 |
| Rear drops | `cont_rear_drops_enabled` | `contamination.rear.drops.enabled` | switch | off |  |
| Coverage | `cont_rear_drops_coverage` | `contamination.rear.drops.coverage` | float | 0.05 | 0 to 0.9 |
| Min radius (mm) | `cont_rear_drops_radiusMinMm` | `contamination.rear.drops.radiusMinMm` | float | 0.2 | 0.01 to 10 |
| Max radius (mm) | `cont_rear_drops_radiusMaxMm` | `contamination.rear.drops.radiusMaxMm` | float | 1.5 | 0.01 to 10 |
| Contact angle (deg) | `cont_rear_drops_contactAngle` | `contamination.rear.drops.contactAngle` | float | 40 | 1 to 90 |
| Seed | `cont_rear_drops_seed` | `contamination.rear.drops.seed` | integer | 14 | 0 to 1000 |
| Pane distance (mm) | `cont_pane_distanceMm` | `contamination.pane.distanceMm` | float | 100 | 1 to 10000 |
| Pane index | `cont_pane_index` | `contamination.pane.index` | float | 1.52 | 1 to 3 |
| Pane drops | `cont_pane_drops_enabled` | `contamination.pane.drops.enabled` | switch | off |  |
| Coverage | `cont_pane_drops_coverage` | `contamination.pane.drops.coverage` | float | 0.05 | 0 to 0.9 |
| Min radius (mm) | `cont_pane_drops_radiusMinMm` | `contamination.pane.drops.radiusMinMm` | float | 0.2 | 0.01 to 10 |
| Max radius (mm) | `cont_pane_drops_radiusMaxMm` | `contamination.pane.drops.radiusMaxMm` | float | 1.5 | 0.01 to 10 |
| Contact angle (deg) | `cont_pane_drops_contactAngle` | `contamination.pane.drops.contactAngle` | float | 40 | 1 to 90 |
| Seed | `cont_pane_drops_seed` | `contamination.pane.drops.seed` | integer | 24 | 0 to 1000 |
| Pane dust | `cont_pane_dust_enabled` | `contamination.pane.dust.enabled` | switch | off |  |
| Level | `cont_pane_dust_level` | `contamination.pane.dust.level` | float | 2000 | 2 to 5000 |
| Min size (um) | `cont_pane_dust_minSizeUm` | `contamination.pane.dust.minSizeUm` | float | 50 | 1 to 1000 |
| Diffuse | `cont_pane_dust_diffuse` | `contamination.pane.dust.diffuse` | float | 0 | 0 to 1 |
| Seed | `cont_pane_dust_seed` | `contamination.pane.dust.seed` | integer | 21 | 0 to 1000 |
| Inner surface | `cont_inner_surface` | `contamination.inner.surface` | integer | 1 | 1 to 40 |
| Inner dust | `cont_inner_dust_enabled` | `contamination.inner.dust.enabled` | switch | off |  |
| Level | `cont_inner_dust_level` | `contamination.inner.dust.level` | float | 2000 | 2 to 5000 |
| Min size (um) | `cont_inner_dust_minSizeUm` | `contamination.inner.dust.minSizeUm` | float | 50 | 1 to 1000 |
| Diffuse | `cont_inner_dust_diffuse` | `contamination.inner.dust.diffuse` | float | 0 | 0 to 1 |
| Seed | `cont_inner_dust_seed` | `contamination.inner.dust.seed` | integer | 31 | 0 to 1000 |

## Sensor tab

Presets:

| Label | Knob | Type | Default | Slider or choices | Does |
|---|---|---|---|---|---|
| Grain preset | `grain_preset` | choice | custom | the grain presets, custom | Sets the film grain to a film stock's published granularity and switches the Grain row on; custom matches none. |
| Noise preset | `noise_preset` | choice | custom | the noise presets, custom | Sets the sensor noise and photosite to a sensor's EMVA 1288 measurement and switches the Noise row on; custom matches none. |

- The presets are those of `core/sensorpresets.json`, as the app's rig panel lists them.
- A preset sets its fields as rig overrides. A rig whose fields match a preset within a relative 1e-6 shows that preset, and any other shows custom.

Sensor:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Sensor width (mm) | `rig_sensor_width` | `sensor.width` | float | 36 | 1 to 80 | Sets the width of the sensor. |
| Sensor z (mm) | `rig_sensor_z`, `rig_sensor_z_auto` | `sensor.z` | float or auto | auto | 0 to 500 | Sets the z of the sensor plane. |

- The sensor height follows the frame: the plugin sets `sensor.height` from `sensor.width` and the input's size at each render (`frame_sensor_height` of `engine/lensed-core/src/sensor.rs`, `docs/PLUGINS.md`, Sensor size), as the app does for a plate.
- With Sources on 3D or Plate + 3D and a camera on the stage, the plugin sets `sensor.width` from the camera at each render, over Sensor width (mm).

Active area:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Active area | `rig_sensor_activeArea_enabled` | `sensor.activeArea.enabled` | switch | off |  | Limits the sensor reflection to the active area; off, the whole sensor plane reflects. |
| Width (mm) | `rig_sensor_activeArea_widthMm`, `rig_sensor_activeArea_widthMm_auto` | `sensor.activeArea.widthMm` | float or auto | auto | 1 to 80 | Sets the width of the reflecting rectangle. |
| Height (mm) | `rig_sensor_activeArea_heightMm`, `rig_sensor_activeArea_heightMm_auto` | `sensor.activeArea.heightMm` | float or auto | auto | 1 to 60 | Sets the height of the reflecting rectangle. |
| Offset x (mm) | `rig_sensor_activeArea_offsetXMm` | `sensor.activeArea.offsetXMm` | float | 0 | -10 to 10 | Sets the center of the active area along x. |
| Offset y (mm) | `rig_sensor_activeArea_offsetYMm` | `sensor.activeArea.offsetYMm` | float | 0 | -10 to 10 | Sets the center of the active area along y. |

Reflection:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Reflectance | `rig_sensor_reflectance` | `sensor.reflectance` | float | 0.04 | 0 to 1 | Sets the spectrally flat reflectance of the sensor behind its filters, the source of the sensor ghosts s-i. |
| IR cut filter | `rig_sensor_irCut_enabled` | `sensor.irCut.enabled` | switch | off |  | Adds a dichroic IR cut filter at the sensor plane that reflects red light into the sensor ghosts. |
| IR cut edge (nm) | `rig_sensor_irCut_edgeNm` | `sensor.irCut.edgeNm` | float | 650 | 380 to 900 | Sets the wavelength at which the filter reflects half its maximum. |
| IR cut width (nm) | `rig_sensor_irCut_widthNm` | `sensor.irCut.widthNm` | float | 10 | 0.5 to 200, log | Sets the width of the edge; the reflectance rises from 10 to 90 percent of its maximum over 4.39 widths. |
| IR cut reflectance | `rig_sensor_irCut_reflectance` | `sensor.irCut.reflectance` | float | 0.9 | 0 to 1 | Sets the reflectance of the filter well above its edge. |

Bloom:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_sensor_bloom_gain` | `sensor.bloom.gain` | float | 0.02 | 0 to 0.2 | Sets the share of a bright pixel's light the bloom spreads, before its layer gain. |
| Radius (px) | `rig_sensor_bloom_radiusPx` | `sensor.bloom.radiusPx` | float | 3 | 0.5 to 20 | Sets the radius of the bloom's core. |
| Threshold | `rig_sensor_bloom_threshold` | `sensor.bloom.threshold` | float | 1 | 0 to 100 | Sets the pixel value above which pixels bloom. |
| Tail | `rig_sensor_bloom_tailFraction` | `sensor.bloom.tailFraction` | float | 0.3 | 0 to 1 | Sets the share of the bloom in its long tail. |
| Tail exponent | `rig_sensor_bloom_tailExponent` | `sensor.bloom.tailExponent` | float | 3 | 1 to 6 | Sets how fast the tail falls off. |

Halation:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_sensor_halation_gain` | `sensor.halation.gain` | float | 0.01 | 0 to 0.1 | Sets the share of a bright pixel's light the halation spreads, before its layer gain. |
| Radius (px) | `rig_sensor_halation_radiusPx` | `sensor.halation.radiusPx` | float | 12 | 2 to 100 | Sets the radius of the halation. |
| Tint | `rig_sensor_halation_tint` | `sensor.halation.tint` | color | 1, 0.25, 0.1 |  | Sets the color of the halation. |

Noise:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_sensor_noise_gain` | `sensor.noise.gain` | float | 1 | 0 to 4 | Scales the difference from the noise free count. |
| Shot | `rig_sensor_noise_shot` | `sensor.noise.shot` | switch | on |  | Adds photon shot noise, from the light each pixel collects. |
| Read (e-) | `rig_sensor_noise_readElectrons` | `sensor.noise.readElectrons` | float | 3 | 0 to 50 | Sets the read noise. |
| Row (e-) | `rig_sensor_noise_rowElectrons` | `sensor.noise.rowElectrons` | float | 0 | 0 to 10 | Sets the noise shared along each row. |
| Column (e-) | `rig_sensor_noise_columnElectrons` | `sensor.noise.columnElectrons` | float | 0 | 0 to 10 | Sets the noise shared down each column. |
| PRNU | `rig_sensor_noise_prnu` | `sensor.noise.prnu` | float | 0 | 0 to 0.05 | Sets the photo response nonuniformity, the fixed pixel to pixel gain spread. |
| Seed | `rig_sensor_noise_seed` | `sensor.noise.seed` | integer | 0 | 0 to 1000 | Sets the seed of the noise. |
| Full well (e-) | `rig_sensor_photosite_fullWellElectrons` | `sensor.photosite.fullWellElectrons` | float | 30000 | 1000 to 200000, log | Sets the electrons a pixel holds before it clips. |
| Electrons per unit | `rig_sensor_photosite_electronsPerUnit` | `sensor.photosite.electronsPerUnit` | float | 2000 | 10 to 20000, log | Sets the electrons for a pixel value of 1. |

Grain:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_sensor_grain_gain` | `sensor.grain.gain` | float | 1 | 0 to 4 | Scales the grain. |
| Radius (um) | `rig_sensor_grain_radiusUm` | `sensor.grain.radiusUm` | color | 0.12, 0.1, 0.16 |  | Sets the radius of the grains of the red, green, and blue layers. |
| Gamma | `rig_sensor_grain_gamma` | `sensor.grain.gamma` | float | 0.6 | 0.1 to 2 | Sets the contrast of the film's response. |
| Fog | `rig_sensor_grain_fogDensity` | `sensor.grain.fogDensity` | float | 0.1 | 0 to 1 | Sets the base density of the film. |
| Toe | `rig_sensor_grain_toe` | `sensor.grain.toe` | float | 0.01 | 0 to 0.1 | Sets the softness of the response at the darkest values. |
| Seed | `rig_sensor_grain_seed` | `sensor.grain.seed` | integer | 0 | 0 to 1000 | Sets the seed of the grain. |

Highlights:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Highlight rolloff | `rig_sensor_highlights_enabled` | `sensor.highlights.enabled` | switch | off |  | Rolls off the highlights as a sensor does. |
| Clip | `rig_sensor_highlights_clip` | `sensor.highlights.clip` | switch | on |  | Clips at the full well. |
| Desaturation | `rig_sensor_highlights_desaturation` | `sensor.highlights.desaturation` | float | 1 | 0 to 1 | Sets how far highlights lose their color. |
| Desaturation start | `rig_sensor_highlights_desaturationStart` | `sensor.highlights.desaturationStart` | float | 0.8 | 0 to 0.99 | Sets the level where the desaturation starts, as a share of the clip. |
| Shoulder | `rig_sensor_highlights_shoulder` | `sensor.highlights.shoulder` | switch | off |  | Uses a soft shoulder in place of a hard clip. |
| Shoulder start | `rig_sensor_highlights_shoulderStart` | `sensor.highlights.shoulderStart` | float | 4 | 0 to 16 | Sets the level where the shoulder starts. |
| Shoulder white | `rig_sensor_highlights_shoulderWhite` | `sensor.highlights.shoulderWhite` | float | 16 | 1 to 64 | Sets the level where the shoulder reaches white, above the start. |

Filter and mosaic:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| OLPF | `rig_sensor_olpf_enabled` | `sensor.olpf.enabled` | switch | off |  | Adds the optical low pass filter in front of the sensor. |
| OLPF spacing (px) | `rig_sensor_olpf_spacingPx` | `sensor.olpf.spacingPx` | float | 1 | 0 to 2 | Sets the split of the low pass filter. |
| Mosaic | `rig_sensor_mosaic_enabled` | `sensor.mosaic.enabled` | switch | off |  | Samples through a color filter array and demosaics. |
| Pattern | `rig_sensor_mosaic_pattern` | `sensor.mosaic.pattern` | choice | rggb | rggb, bggr, grbg, gbrg | Sets the layout of the color filter array. |
| Demosaic | `rig_sensor_mosaic_demosaic` | `sensor.mosaic.demosaic` | choice | malvar | bilinear, malvar, ahd | Sets how the mosaic is filled back in. |

Sensor dust:

| Label | Knob | Rig field | Type | Schema default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Strength | `rig_sensor_dust_gain` | `sensor.dust.gain` | float | 1 | 0 to 2 | Scales the shadow depth; 1 is opaque particles. |
| Level | `rig_sensor_dust_level` | `sensor.dust.level` | float | 600 | 0 to 5000 | Sets the cleanliness level of the dust (IEST-STD-CC1246E); higher is more dust. |
| Min size (um) | `rig_sensor_dust_minSizeUm` | `sensor.dust.minSizeUm` | float | 30 | 1 to 200, log | Sets the smallest particle size drawn. |
| Distance (mm) | `rig_sensor_dust_distanceMm` | `sensor.dust.distanceMm` | float | 1 | 0.1 to 5 | Sets the distance of the dust in front of the sensor. |
| Seed | `rig_sensor_dust_seed` | `sensor.dust.seed` | integer | 1 | 0 to 1000 | Sets the seed of the dust. |
| Display | `rig_sensor_dust_display` | `sensor.dust.display` | choice | apply to layers | apply to layers, show gain map | Chooses what the dust does: apply to layers multiplies the layers by its gain map, show gain map shows the map. |

## Flicker tab

| Label | Knob | Plugin parameter | Rig field | Default | Slider or choices | Does |
|---|---|---|---|---|---|---|
| Flicker | `flicker_on` | `flickerEnabled` | `flicker.enabled` | off |  | Varies each source's brightness from frame to frame. |
| Frame rate | `flicker_fps` | `flickerFps` | `flicker.fps` | 24 | 1 to 120 | Sets the frames per second of the shot. |
| Shutter angle | `flicker_shutter` | `flickerShutter` | `flicker.shutterAngle` | 180 | 1 to 360 | Sets the shutter angle in degrees. |
| Mains | `flicker_mains` | `flickerMains` | `flicker.mains.amount` | 0 | 0 to 1 | Sets the depth of the AC mains pulse of sodium, fluorescent, and some LED lights. |
| Line frequency | `flicker_line` | `flickerLineHz` | `flicker.mains.lineHz` | 60 Hz | 50 Hz, 60 Hz | Sets the mains frequency; lights pulse at twice it. |
| Organic | `flicker_organic` | `flickerOrganic` | `flicker.organic.amount` | 0 | 0 to 1 | Sets the amount of smooth random flicker, as of fire, candles, and failing bulbs. |
| Organic speed | `flicker_organic_speed` | `flickerOrganicSpeed` | `flicker.organic.speedHz` | 2 | 0.1 to 20 | Sets the speed of the organic flicker in Hz. |
| Twinkle | `flicker_twinkle` | `flickerTwinkle` | `flicker.twinkle.amount` | 0 | 0 to 1 | Sets the amount of fast twinkle, as of distant lights through the air. |
| Twinkle speed | `flicker_twinkle_speed` | `flickerTwinkleSpeed` | `flicker.twinkle.speedHz` | 10 | 1 to 50 | Sets the speed of the twinkle in Hz. |
| Variation | `flicker_variation` | `flickerVariation` | `flicker.variation` | 1 | 0 to 1 | Sets how much each source's flicker differs from the others, from 0 (together) to 1 (each on its own). |
| Seed | `flicker_seed` | `flickerSeed` | `flicker.seed` | 0 |  | Sets the seed of the flicker. |

The plugin patches the flicker parameters into the rig's `flicker` section (`docs/schema/flicker.md`) on every render.

The Flicker tab and the tracking knobs come from `panel.flickerParams` and `panel.trackParams` of `lensed_rig_data.json`, the table the OpenFX and After Effects plugins are written from (`docs/PLUGINS.md`). A link file takes each number knob kept to the valid range of its plugin parameter (`plugin_value` of `lensed_nuke.py`).

## Rig overrides

A field changed on the Sources, Barrel and hood, Flare, DoF, Contamination, or Sensor tab is a rig override.

- The overrides are a JSON merge patch on the plugin's hidden Rig overrides parameter (`rigOverrides`), which the plugin hands to `lensed_scene_set_rig_overrides`.
- The overrides sit on top of the rig file and under the plugin's own patch.
- The overrides are rendered at once and saved with the script.
- Every field follows the rig file and its overrides.
- A section's switch is the Group's row knob. The rows fold into the rig after the overrides.
- The threshold, the source gain, tracking, and flicker are knobs of the plugin's own parameters.
- Reset to lens removes every override.
- Open in Lensed sends the rig with the overrides, and a lens accepted from the app clears them.
- A float field whose slider range lies above 0 and spans more than two decades has a logarithmic slider (`log_slider` of `lensed_nuke_tabs.py`). A typed value may go past the slider to the field's valid range.
- A field's knob keeps its value to the field's valid range, `limits` in `lensed_rig_data.json`. Each bound is found by bisection against `validateRig` and `normalizeRig`. A field whose valid values have gaps, such as `ghosts.maxReflections`, has none.
- An override out of its range in a saved script is clamped when the Group loads (`lensed_rig.sanitize`).
- A schema default in the tables above is that of `lensed_rig_data.json`. A knob shows the lens file's value.
- A field of type float or auto has a number knob and an auto switch beside it (`autoFields` of `lensed_rig_data.json`). Auto on writes `"auto"`, or for an active area size an override of null, which leaves the rig file's number out.
- While a field is automatic its number knob is disabled and shows:

| Field | Automatic value |
|---|---|
| Barrel radius (mm) | the stop's semi diameter |
| Width (mm), Height (mm) of the active area | the sensor width, and the height at the Source's aspect |
| Opening (mm) | the first surface's semi diameter plus Length (mm) times the tangent of the frame corner's field, at the focal length of the lens's tags, plus Margin (deg) |

- Auto off writes the number the knob shows. For Sensor z (mm), a knob that holds no number behind the last surface vertex gives that vertex plus the focal length of the lens's tags.
- Sensor z (mm) takes a typed number only behind the last surface vertex.
- Barrel radius (mm) is kept at least the stop's semi diameter.
- The OpenFX and After Effects plugins have no parameter for a field of type float or auto, or of type two integers.
- The lens's own prescription (surfaces, coatings, figures, walls, and the sensor stack) and each ghost's switch, gain, and tint (`ghosts.overrides`) are edited in the app with Open in Lensed, and travel in the rig file.
- The contamination and sensor dust textures have no knob: the plugin refuses a rig that names one (`docs/schema/contamination.md`).

## Animation

A knob animates when the render reads its value at each frame. Every other knob of the panel has `NO_ANIMATION` (`ANIMATED_KNOBS` of `lensed_nuke.py`).

| Knobs | Animate | Through |
|---|---|---|
| Focus distance (mm), on the DoF tab and on the Lensed tab | yes | the plugin's Focus (mm) by expression; Focus from is Distance while the knob has keys or an expression, and Rig otherwise |
| f-number, on the Lensed tab and on the DoF tab | yes | the plugin's hidden Frame f-number by expression while the knob has keys or an expression, else 0 |
| Zoom | yes | the plugin's hidden Frame zoom by expression while the knob has keys or an expression, else -1; a lens without `lens.zoom` ignores it |
| Exposure, Ghost resolution, Threshold, Gain | yes | the plugin's parameters of the same names |
| Add manual source, Position, Brightness, Size | yes | the plugin's manual source |
| Flare tint and its color | yes | the plugin's Flare tint and Flare tint color |
| Look | yes | the `view_switch` node |
| Each layer row's switch and gain, Hood, Sensor response | yes | the plugin's `<row>Enable` and `<layer>Gain` |
| The Flicker tab | yes | the plugin's flicker parameters |
| Scene unit | yes | the plugin's Scene unit |
| View, Focus tolerance (px) | yes | the `focus_preview` and `focus_switch` nodes |
| Every other rig field knob, its auto switch, and the presets | no | the rig overrides, one value |
| Lens, Build, Wear, Seed, Fit to plate, Focus point, the Contamination fields | no | the rig overrides, one value |
| Sources, the Sources switch, the Layers switch, Output, Colorspace, Plate, Depth unit, Inverse depth, Lens fit, Track sources, the tracking knobs, GPU memory share | no | plugin parameters that do not animate |
| The scene's light rows, Camera, Occlusion, Ignore, Separate layers, Layers | no | the module |

- The rig override of an animated rig field holds its value at the frame it was last edited; the render takes the knob's value at each frame.
- The tabs keep a knob with keys or an expression as it is when the rig changes.
- The setup views take the focus at each frame: Focus distance (mm) plus the difference between the depth and the focus distance at the rig override's focus.
- Fit to plate fits at the focus of the rig override.
- A saved script with keys or an expression on a knob that does not animate loads; the keys and the expression are removed, and a rig field knob shows the rig override, the value it rendered with.
- `host/py/tests/test_nuke_animation.py` checks the routes and the flags against the stand in `nuke` module.
- `plugins/nuke/tests/animation_check.py` keys Focus distance (mm) at frames 1 and 2 and the f-number at frames 3 and 4 in Nuke, renders each frame, and checks that the pictures differ and that the plugin's log (`LENSED_OFX_LOG`) shows each frame's value.

## Sources

| Sources | Emitters | Plugin |
|---|---|---|
| Plate | extracted from the Source input at the threshold | `sources` 0 |
| 3D | the lights of the stage of the node on the Scene input, seen through its camera | `sources` 1, `sceneLights` mapped by `lensed_scene_set_scene_lights` |
| Manual | one source dragged in the Viewer | `sources` 2, the plugin's manual source |
| Plate + 3D | the plate's sources and the scene's lights | `sources` 3, `sceneLights` added by `lensed_scene_add_scene_lights` |

- With Plate + 3D, a plate source within the tracking Match radius beyond a scene light's disk is that light and is dropped.
- Connecting a node to the Scene input while Sources is Plate sets Sources to 3D.
- With nothing on the Source input, the plugin renders on the black frame.

Plate:

| Plate choice | `sources.plateSqueeze` |
|---|---|
| Auto | squeezed for an input of pixel aspect above 1.01, read from the source clip; otherwise desqueezed |
| Spherical or desqueezed | desqueezed: the input is the desqueezed picture |
| Squeezed anamorphic | squeezed: one sensor pixel per plate pixel |

Scene lights:

- With Sources on 3D or Plate + 3D, the plugin's `sceneLights` holds `[python {__import__('lensed_nuke').scene_lights_text()}]`, which Nuke evaluates at each render frame.
- The call reads the stage of the node on the Scene input (`getStage`) with `lights_and_camera` of `usd.py` at the frame and returns it as JSON. `usd.py` is in the bundle as `Contents/Resources/python/usd.py`.
- The engine maps the lights to emitters against the rig (`sources.usd.lights`, `sources.usd.includeDome`), as the app maps a USD import.
- The Group keeps every light's choice by path in a hidden knob (`scene_light_sel`) and sets the plugin's `sceneLightSelection` to it. The plugin patches it into the rig.
- A light the Group has no choice for takes the rig file's, else on at gain 1.
- A camera a Nuke Camera node injects on the stage (`/<node>_Inject`) takes its focal length and apertures from that node's knobs at the frame.
- Reread scene makes the plugin evaluate its scene lights at the next render, clears the cache of mesh triangles `usd.py` keeps for occlusion, and rebuilds the Camera choices, the light rows, and the line under them.

Camera and sensor:

| Lens fit | `camera.fit` | Sensor width |
|---|---|---|
| Fit to camera | `camera` | the camera's horizontal aperture times the rig's across image scale (at 550 nm, the across efl at infinity focus) over the camera's focal length |
| Physical | `physical` | the camera's horizontal aperture over the lens's nominal squeeze |

- The plugin reads the aperture and focal length from the scene lights at each render frame (`lensed_scene_lights_camera`), converts them with `lensed_scene_camera_sensor_width`, and patches `sensor.width`.
- UsdGeomCamera authors the focal length and apertures in tenths of a scene unit. `usd.py` converts them to millimeters with the stage's `metersPerUnit` when authored, else the node's Scene unit (`lens_unit_mm`).
- A meters stage that does not author its unit, with Scene unit on Meters, reads a focal length of 0.32 as 32 mm.
- Scene unit is `camera.sceneUnitToMm` (the plugin's `sceneUnit`) for a stage that does not author `metersPerUnit`.
- The camera's focus distance is not taken.
- With Physical, the line under the knobs says when the camera's focal length differs from the lens's by more than 2 percent.

Occlusion:

- `light_visibility` of `usd.py` casts rays from sample points over the light's emitting area to the camera and tests them against the meshes, at each frame.
- Each light carries `visibleFraction` and `visiblePosition`. The emitter moves to the visible centroid and its solid angle scales by the fraction.
- A light with nothing visible gives no emitter.
- Invisible meshes, guide and proxy meshes, meshes under the light prim, and meshes whose path matches a pattern of Ignore (fnmatch, such as `*glass*`) do not block.
- Meshes that are not on the Scene input's stage do not block.
- Only meshes whose world bounds meet the box around the rays are read.
- Triangles and grids of a mesh whose points and transforms do not change are cached.

| Occlusion setting | Value |
|---|---|
| Samples on a disk light's disk, or a sphere light's disk facing the camera | 96 |
| Samples on a rect light | 10 by 10 grid |
| Samples on a distant light | 96, over its angular diameter from the camera |
| Triangles from which a mesh keeps a grid | 64 |
| Grid cells per axis, over the triangles' bounding spheres | 8 |

| The attic sample's night shot (524 lights, 1340 meshes) | Time per frame |
|---|---|
| With the grid | about 20 s |
| Without the grid | about 85 s |

## Open in Lensed

Opens the current frame of the Group in the app and applies the scene the app returns (`plugins/nuke/lensed_link.py`).

| File, in `<script name>_lensed/` beside the script | Holds |
|---|---|
| `<node>.plate.exr` | the current frame of the Group's input, 32 bit float, in the working space with no view transform |
| `<node>.depth<n>.exr` | each depth layer at the frame, nearest first: the layer's RGBA and its depth in `depth.Z`, 32 bit float |
| `<node>.lensedlink.json` | the link file, a scene document (`docs/SCENE.md`, Host links) |
| `<node>.lensedreturn.json` | the app's answer |
| `<node>.<hash>.rig.json` | a lens edited in the app, named by its content |
| `<node>.tracked.json` | the sources the plugin's tracker carries off the plate at the frame |

The files of an unsaved script go in the temp folder.

| Variable | Default | Does |
|---|---|---|
| `LENSED_APP` | the repository's release build, `app/src-tauri/target/release/lensed.exe` | Names the app executable, started with `--link <path>`. |
| `LENSED_URL` | `http://127.0.0.1:8190` | Names a running server to open in a browser when no executable is found. |

The link file carries:

- The Group's rig with its overrides, threshold, exposure, ghost resolution, flare tint, light choices, and layer switches and gains.
- Each row's switch written into the rig as its rig switches: a row that is off writes them off; a row that is on writes them on, or for Contamination, Edge scatter, Noise, Grain, and Sensor response keeps the rig's.
- `frame`, the Group's current frame, which the app moves to when it opens the scene.
- `inputs.plate.colorspace`, the plate's colorspace, which the app passes to every read of the EXR. The EXR's header attribute `lensedColorspace` names the same space.
- `link.sources`, the Sources choice (`plate`, `3d`, `manual`, `plate3d`).
- `link.sceneLights`, the scene's camera and lights at the frame, with Sources on 3D or Plate + 3D.
- `link.manualPx`, the manual source in the plate's pixels (`docs/SCENE.md`).
- `link.carried`, the carried sources, with Track sources on.
- `link.view`, the Viewer's display transform, with OCIO color management.
- `inputs.depth`, the depth layers that have an image and a depth, with Depth unit and Inverse depth (`docs/SCENE.md`).
- `camera.fit`, `camera.sceneUnitToMm` (in every Sources choice), `sources.plateSqueeze`, and the flicker section in the rig.

In the app:

- The top bar shows the node's name with Accept and Cancel. Either writes the return file and closes the window.
- The sources pane shows a From Nuke block for the node's Sources choice in place of its Input section.
- The quick panel (`host/web/panes/quickbar.js`) is the Quick tab of the left column's panel, beside the Sources tab, and the source map is beside the lens view at the top of the column.
- The app shows the node's Sources choice and does not change it.
- Accept sets each row with a rig section, Sensor response and Hood included, from the app's rig (`rowOn`). The Plate row takes the app's Plate row.
- The app sets the sensor width from `link.sceneLights`, as the plugin does.

In Nuke:

- The Group polls the return file every 500 ms.
- An accepted scene is applied as one undo step. A cancel is ignored.
- The watch ends after an answer, when the window closes without one, or when the node is deleted.
- While the app is open for a node, the button refuses to open a second window for it.
- Layer gains travel as stops in the scene and as linear gains on the Group (`2 ** stops`). A gain of 0 travels as -20 stops.
- A gain that comes back as Nuke sent it leaves the Group's gain as it is; another is set to six significant digits.
- Track sources travels as the rig's tracking switch.
- A returned `camera.sceneUnitToMm` that is one of the Scene unit choices sets Scene unit.
- An edited lens comes back as a rig file with a new path, and Nuke renders again. The Lens dropdown then reads Edited in Lensed.
- The rig comes back as the app's document holds it, a field of `"auto"` included, and every rig field knob follows the new rig file.
- A lens that was not edited keeps the Group's lens.
- The app's light choices come back into the light rows.

### Viewer transform

With OCIO color management, `link.view` names the script's OCIO config (`OCIOConfigPath`, or the custom config path), the working space as the input colorspace, the display and view of the Viewer's `viewerProcess` (`<view> (<display>)`), and the plate's colorspace.

| Item | Value |
|---|---|
| LUT the app's sidecar builds from the config | 64 points per axis, 3D |
| Shaper | log2, 2^-12 to 2^10 |
| Endpoint | `GET /api/link/view` (`lensed_host.color.display_view_lut`) |
| Difference from Nuke's OCIODisplay on `aces_1.2` sRGB (ACES) | within 5e-6 |
| Kernel | `fsDisplayLut` in `kernels/composite.wgsl` |

- The viewport converts its working space to the plate's colorspace first (`conversionMatrix` in `core/color.js`).
- The viewport's host view button switches the transform off.
- While the transform is on, the browser engine draws, and the sensor response image keeps its own display.

## Many nodes in one script

Every Lensed node of a Nuke process renders on the process's engine pool (`docs/PLUGINS.md`, Engine pool).

| Item | Value |
|---|---|
| GPU engines of the process | `LENSED_ENGINES`, 1 to 64; 2 when unset |
| Engine made | at a node's first render, not when the script loads |
| A node's render when nothing it reads changed | returns its last output without the GPU |
| A node's render on an engine another node used last | packs its scene from its own pack cache and uploads it |
| Kept per node after a render | its inputs, pack cache, tracker history, and the output layer |
| A purge of the plugin's caches (`kOfxActionPurgeCaches`) | drops the GPU engines no render holds and each node's last output |

`LENSED_ENGINES` is read once, when the first node renders; Nuke takes it from the environment it starts in.

Each GPU engine of the pool holds about 1 GB of GPU memory at 1280 by 720 (`docs/PLUGINS.md`, Engine pool). A batch render of Writes renders one node at a time, where 1 engine renders as fast as 2 or 4 with the least GPU memory; the default of 2 leaves room for two nodes rendering at once.

Without a code change:

| Action | Does |
|---|---|
| Render each Lensed node to EXR once with a Write, and read the EXR back in the comp | The comp holds Read nodes and makes no engine. |
| Render each Write in its own Nuke process, one process after another (`Nuke -x -X <Write> script.nk 1-1`, or one farm task per Write) | Each process holds the engines of one node; processes that run at once each have a device of their own. |
| Delete Lensed nodes that are done rather than disabling them | Deleting releases the node's engine; a disabled node keeps what it rendered. |
| Lower Nuke's cache memory | Leaves memory to the plugin, whose memory Nuke's cache limit does not count. |
| Switch off sections a shot does not need | A section that is off allocates nothing and is not read back. |
| Lower Ghost resolution, `render.patternScale`, Grid size, or Max sources | Makes the ghost and pattern layers, the readback, and the trace buffers smaller; changes the result. |
| Keep Track sources off on stills | A tracked node reads every frame of its source. |

### Measuring many nodes

`plugins/nuke/tests/many_nodes/` measures a script of N Lensed nodes on N stills.

| File | Does |
|---|---|
| `run_many_nodes.ps1` | Builds the script for each N in one Nuke process, renders it in another, and writes `summary.csv`. |
| `many_nodes.py` | Builds the script (`build`), renders it and records memory at each phase (`measure`), and compares two render folders (`compare`). |
| `vram_sampler.ps1` | Records the measured process's GPU memory and private bytes, and stops it at the memory limits. |
| `run_many_ofx.ps1` | Runs the same steps on the OpenFX test host, without Nuke. |
| `compare_outputs.py` | Compares the outputs of two test host runs. |

| Parameter of `run_many_nodes.ps1` | Default | Does |
|---|---|---|
| `-Nuke` | `NUKE_EXE` | Names the Nuke executable. |
| `-Repo` | the repository of the script | Names the repository whose plugin is loaded. |
| `-Bundle` | `plugins\ofx\build\cmake` of the repository | Names the folder that holds `lensed.ofx.bundle`. |
| `-Out` | `out\many_nodes\baseline` of the repository | Names the folder of the run. |
| `-SafeCounts` | 1, 5, 10 | Lists the node counts that always run. |
| `-PredictedCounts` | 25, 50 | Lists the node counts that run when the earlier peaks predict they fit the limits. |
| `-Width`, `-Height` | 1280, 720 | Set the size of the stills. |
| `-Engines` | unset | Sets `LENSED_ENGINES` for the measured process. |
| `-MaxDedicatedGB` | 11 | Stops the run when the process's dedicated GPU memory passes it. |
| `-MinFreeGB` | 8 | Stops the run when the machine's available memory falls under it. |
| `-StepSeconds` | 1200 | Stops a Nuke process that runs longer. |
| `-CompareWith` | none | Names an earlier run whose renders each step is compared with. |

The Nuke run has not been checked in Nuke; the test host run is the source of the numbers in `docs/PLUGINS.md`, Engine pool.
