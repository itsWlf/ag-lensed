# depthOfField

Images a layered plate through the lens with the defocus, occlusion, and bokeh the prescription gives at each frame's focus, iris, and zoom.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the stage on for scenes that carry a layered plate. |
| `useDepth` | true | boolean | Reads each pixel's depth from the layered plate; false images the plate as one flat layer at `flatDepthMm` (Flat plate). |
| `flatDepthMm` | 3000 | > 0 | Sets the distance in mm of the flat layer from the plate camera center while `useDepth` is false. |
| `quality` | `"medium"` | `"preview"`, `"low"`, `"medium"`, `"high"`, `"full"`, `"custom"` | Sets `mode` and the sample fields to a rung (Quality); `"custom"` keeps them as set. |
| `mode` | `"draft"` | `"draft"`, `"full"` | Sets the method: draft convolves every pixel with interpolated kernels; full also traces the brightest pixels one by one. |
| `bandPx` | 2 | > 0 | Sets the depth band step in output pixels of blur radius. |
| `nodePx` | 384 | integer in [16, 1024] | Sets the largest spacing of the field nodes whose kernels are traced, in output pixels. |
| `pupilSamples` | 48 | integer in [16, 512] | Sets the rays per axis of the pupil grid of each kernel and each exact pixel. |
| `maxConvRadiusPx` | 32 | integer in [16, 1024] | Sets the largest kernel margin (1.25 times the blur radius plus 6 pixels) convolved at full resolution, in convolution pixels. |
| `exactThreshold` | 4 | > 0 | Sets the luminance where full mode starts to trace a pixel on its own. |
| `exactBlurPx` | 1 | >= 0 | Sets the kernel radius in output pixels where full mode starts to trace a bright pixel on its own; 0 traces every pixel over `exactThreshold`. |
| `plateOverscan` | 0 | [0, 1] | Sets how far the plate extends past each edge of the frame, as a share of the frame's width and height. |
| `extendEdges` | true | boolean | Repeats the plate's edge pixels past its edges as far as the blur reaches (Plate). |
| `plateFocalMm` | 0 | >= 0 | Sets the horizontal focal length of the plate's pinhole camera in mm; 0 takes the lens's x z section efl at 550 nm focused at infinity. |
| `compensateVignetting` | false | boolean | Divides the frame by the lens's relative illumination at the focus distance (Vignetting compensation). |
| `compensateDistortion` | false | boolean | Places each plate pixel at the scene point whose 550 nm chief ray at the focus distance lands on its frame position (Distortion compensation). |
| `fill` | false | boolean | Adds a fill layer behind the foreground edges of a one layer plate (Fill). |

Implemented in `engine/lensed-pack/src/stages/depth_of_field.rs` (the frame's values), `engine/lensed-gpu/src/dof.rs` with `kernels/dof.wgsl`, `kernels/dof_conv.wgsl`, and `kernels/dof_fft.wgsl` (the render), and `engine/lensed-gpu/src/stages/depth_of_field.rs` (the engine stage).
The CPU reference is `engine/lensed-pack/src/stages/dof_reference.rs`: every plate pixel with light traced through its own pupil grid at every wavelength with a visibility walk per ray. `engine/lensed-gpu/tests/dof_parity.rs` compares the GPU with it, and `engine/lensed-gpu/tests/dof_color.rs` checks that an in focus gray plate keeps its value in every channel at the frame center over an iris rack.
The same module holds the CPU form of full mode's kernel extent table (`kernel_extent`, `extent_table`), which `engine/lensed-gpu/tests/dof_infocus.rs` compares with the GPU's.
It also holds the CPU form of the flat field of `compensateVignetting` (`flat_field`), which `engine/lensed-gpu/tests/dof_vignetting.rs` compares with the GPU's.
The direction map of `compensateDistortion` and the packed plate it makes (`dof_distortion`, `distort_plate`) are in `engine/lensed-pack/src/stages/depth_of_field.rs`, and the CPU reference and the GPU image that packed plate.

The defaults of `mode` and the sample fields are those of the rung `medium`.

## Quality

`quality` names a rung that sets `mode`, `bandPx`, `nodePx`, `pupilSamples`, `maxConvRadiusPx`, `exactThreshold`, and `exactBlurPx` when the rig is normalized (`DEPTH_OF_FIELD_RUNGS` in `engine/lensed-core/src/rig.rs`, `core/rig.js`).

| Rung | `mode` | `bandPx` | `nodePx` | `pupilSamples` | `maxConvRadiusPx` | `exactThreshold` | `exactBlurPx` |
|---|---|---|---|---|---|---|---|
| `preview` | draft | 4 | 1024 | 48 | 16 | 4 | 1 |
| `low` | draft | 2 | 384 | 48 | 32 | 4 | 1 |
| `medium` | draft | 1 | 256 | 64 | 64 | 4 | 1 |
| `high` | draft | 1 | 192 | 128 | 64 | 4 | 1 |
| `full` | full | 1 | 192 | 128 | 64 | 4 | 1 |

- `"custom"` keeps the fields as set. An edit of one of the fields in the app's rig panel, the Nuke node, or the OpenFX plugin sets `"custom"`, and the plugins show a rung's values while Quality names one (`docs/PLUGINS.md`, Rig fields).
- A rig whose document has no `depthOfField` section takes `"medium"`. A section that names no `quality` takes `"custom"`, and the fields it leaves out take the values of `high`.
- Every rung runs the same method with fewer samples; the CPU reference reads the same fields.
- `nodePx` is capped at a sixth of the output's shorter side (`node_spacing`): every rung spaces its nodes 180 pixels apart at 1920 by 1080, and `preview` and `low` 360 pixels apart at 3840 by 2160.
- While a control is dragged, the viewport's draft (`lensed_pack::draft::draft_rig`) draws at `preview`.

Times per rung are in Measured.

## Plate

- The scene's layered plate (`DepthPlateImage` of lensed-pack) holds one to three layers, nearest first. Each pixel holds premultiplied linear RGBA in the working space and its depth along the optical axis from the plate camera center in mm.
- A depth that is not finite or not positive lies at infinity. A pixel with neither light nor coverage holds nothing. Every pixel with light or coverage needs its depth.
- Premultiplied RGB is light the pixel sends toward the lens whatever its alpha. Alpha is the share of the light from behind the pixel that it blocks.
- The plate is a pinhole image covering the frame plus `plateOverscan` on each side, with the frame's pixel aspect in angle. With `compensateDistortion` the plate holds the frame's geometry instead, and the packed plate is its pinhole image (Distortion compensation).
- The plate camera's center is the 550 nm paraxial entrance pupil of the lens focused at infinity with its iris open. That lens state leaves out `lens.walls`, `lens.barrel`, and `lens.hood`, which take no part in its paraxial values. It keeps its distance in front of the sensor plane as the focus changes, so the scene stays fixed to the camera body and breathing and parallax come from the lens.
- The plate camera's horizontal focal length is `plateFocalMm`, else the x z section efl of that state. Its vertical focal length is the horizontal one times the lens squeeze (`lensSqueeze`, `sensor.md`), so the plate maps a direction (tan x, tan y) to plate pixels with `fx` = horizontal focal length times plate columns over `sensor.width` (1 + 2 `plateOverscan`) across and `fy` = vertical focal length times plate rows over `sensor.height` (1 + 2 `plateOverscan`) down (`dof_frame`). Both hold over a focus or iris rack; a zoom rack needs `plateFocalMm`.
- For an anamorphic lens the plate is a desqueezed spherical render with square pixels whose horizontal field is the lens's: a desqueezed frame (`sources.plateSqueeze` `desqueezed`, `height = width * rows / cols * squeeze`) gives `fy` = `fx`. A squeezed plate on a squeezed frame (`squeezed`, square pixels on the sensor) gives `fy` = squeeze times `fx`. A spherical lens has squeeze 1.
- With `extendEdges` the packed plate extends past each edge by the edge reach plus 1.25 times the largest thin lens blur radius of its depths at the frame's focus, in plate pixels of the axis whose pixels are narrower in angle, plus 6, rounded up to a power of two and at most the plate's larger side (`dof_edge_extension`).
- The edge reach is how far past the plate's edges lie the plate points whose 550 nm chief rays, traced without clipping, land on the edge nodes of the flat field (Vignetting compensation), at the plate's nearest and farthest depths (`dof_edge_reach`). It is above 0 for a lens that images a wider field than the plate camera, as a barrel distorting lens does. Each new pixel takes the color, coverage, and depth of the nearest edge pixel of its layer, in every layer (`extend_plate`), after the fill. The plate camera keeps its center and focal length.
- With `compensateDistortion` the packed plate is extended by the same pixels, and each takes the plate through the direction map (Distortion compensation).
- Without `extendEdges` a pixel within a blur radius of the plate's edge takes no light from beyond it, and the frame darkens toward its edges when the plate does not extend past the frame by the blur.
- A plate with fewer pixels than the output covers is replicated before it is imaged, each pixel into k by k pixels of its value, so each pixel is imaged as the uniform patch it covers. k is the smallest integer that gives 2 plate pixels per output pixel, at most 32 (`plate_replication` in `engine/lensed-gpu/src/dof.rs`).

### Flat plate

With `useDepth` false the stage images one layer at `flatDepthMm` along the optical axis from the plate camera center (`flat_plate` in `engine/lensed-pack/src/stages/depth_of_field.rs`).

- The layer is the plate's layers composited premultiplied front over back, nearest first, so a plate of one layer keeps its pixels.
- A scene without a layered plate takes its plate as the layer, every pixel opaque.
- `fill` does nothing while `useDepth` is false.
- `extendEdges` extends the layer as it extends a layered plate, with `flatDepthMm` as the only depth of the plate. `engine/lensed-pack/tests/dof_extend_edges.rs` checks a plate without depth layers at `plateOverscan` 0.
- The kernels, focus, iris, bokeh, quality rungs, `compensateVignetting`, and `compensateDistortion` are those of a layered plate. Only the packed plate changes: an edit of `useDepth` or `flatDepthMm` makes it again and keeps the frame's lens tables.
- `engine/lensed-pack/tests/dof_use_depth.rs` checks that the CPU reference of a plate whose depth varies from 0.4 m to 40 m with `useDepth` false equals that of the same plate at a constant depth of `flatDepthMm`. `engine/lensed-gpu/tests/dof_use_depth_gpu.rs` compares the GPU with that reference.

### Fill

With `fill`, a plate of one layer takes a second layer behind its foreground edges before it is imaged (`engine/lensed-pack/src/stages/depth_fill.rs`). A plate of two or three layers is imaged as it is.

- The blur slope is the 550 nm paraxial entrance pupil radius at the rig's iris times the efl, of the plate camera's lens state, in plate pixels across per unit of inverse depth, the larger of the lens's two sections (Thin lens blur, `dof_fill_slope`). A pixel's blur offset is the slope times its inverse depth.
- An edge is a pair of 4 neighbors whose blur offsets differ by more than `FILL_EDGE_PX`. The ring is the pixels on both sides of every edge.
- A ring pixel is split into a near part on the first layer, at the depth of the clean near pixel whose color it takes (the nearest depth of its 3 by 3 pixels when its clean near or far pixel is farther than `FILL_LONELY_PX`), and a far part on the fill layer, at the depth of its nearest clean far pixel. The near part's alpha projects the pixel's color onto the line between its nearest clean near and far colors in linear light. The two parts composited give the plate's color: the part of the color the projection leaves out goes to both parts, and for a thin structure (below) to the near part alone, except a channel the near part would hold below 0.
- The band is the clean near side of each edge out to the blur difference between the band pixel and its fill's source. The source is the nearest clean pixel beside a far edge pixel whose blur offset is under the band pixel's by more than `FILL_EDGE_PX`, found by vector propagation (Danielsson 1980, Computer Graphics and Image Processing 14, 227) in which each pixel carries `FILL_LAYER_SLOTS` seeds, each farther than the one before.
- A band pixel's fill takes its source's color and inverse depth, interpolated linearly in distance with those of the first clean pixel farther than it on the line from its source through it, when the band pixel lies within the blur difference to that pixel too. A compact highlight is replaced by its surround.
- Each band pixel's fill is then the mean of the band's fill along its row and then its column, out to `FILL_SMOOTH` times its distance to its source on each side, over the band pixels whose fill lies within `FILL_EDGE_PX` of blur of its own.
- A fill pixel lies at least `FILL_EDGE_PX` of blur behind the first layer's pixel in front of it, in a farther band than that pixel.
- The fill is made again when the plate, the lens, the iris, the sensor width, the frame or plate size, or `plateOverscan` changes; the focus does not change it.

| Constant | Value | Does |
|---|---|---|
| `FILL_EDGE_PX` | 1 | Blur offset difference in plate pixels of an edge, and the least blur difference of a fill pixel behind the first layer. |
| `FILL_LAYER_SLOTS` | 3 | Seeds each pixel carries in the search for the nearest source farther than it. |
| `FILL_SMOOTH` | 0.5 | Half width of a band pixel's mean, as a share of its distance to its source. |
| `FILL_NEAR_SLACK_PX`, `FILL_FAR_SLACK_PX` | 0.75, 1.75 | Blur offset tolerance of a ring pixel's clean near and far colors. |
| `FILL_SPLIT_REACH_PX` | 6 | Search radius of the clean near and far colors. |
| `FILL_LONELY_PX` | 3 | A ring pixel with no clean near or far color this close takes the side its depth gives. |
| `FILL_THIN_REACH_PX` | 2 | Search radius of the near color of a thin structure: the darkest near side ring pixel, or the lightest when all are brighter than `FILL_SPLIT_BRIGHT` times their own far colors. |
| `FILL_SPLIT_TAU` | 0.001 | Share of the ring's median squared color that regularizes the projection toward the pixel's own side. |
| `FILL_SPLIT_BRIGHT` | 2 | A ring pixel brighter than this multiple of both colors goes to the fill layer whole. |
| `FILL_SPLIT_OUTSIDE` | 0.25 | A ring pixel projecting farther than this outside the line takes the side its depth gives. |
| `FILL_MIN_ALPHA` | 0.001 | A near part with a lower alpha is left out. |
| `FILL_OPAQUE_ALPHA` | 0.999 | A plate pixel with a lower alpha is not split and holds no fill. |
| `FILL_HIGHLIGHT_LOCAL`, `FILL_HIGHLIGHT_GLOBAL` | 4, 4 | A compact highlight is brighter than these multiples of its 11 by 11 median and of the plate's median. |
| `FILL_HIGHLIGHT_MAX_AREA` | 25 | Most pixels of a compact highlight. |
| `FILL_SURROUND_REACH_PX` | 8 | Search radius of a highlight's surround. |

`engine/lensed-pack/tests/dof_fill.rs` draws scenes as true layers at 4 by 4 samples per pixel, flattens each to one layer whose pixels carry the nearest depth of any covered sample, and renders the true layers, the flat layer, and the flat layer with its fill through the CPU reference. Double Gauss at f/2, blur slope 12.5 output pixels per unit of inverse depth, foreground 1 m and background 10 m, 240 by 135 pixels, `render.wavelengths` 3, pupil grid 24, 2026-12-08. The difference is the channel mean of the displayed value (exposure 0.5 over the 90th percentile of the plate's luminance, x / (1 + x), sRGB, 0 to 255) against the true layers, over the pixels within 12 pixels of an edge. The light is the frame's sum over that of the true layers.

| Scene | Focus | Flat, mean / 99th percentile | Fill, mean / 99th percentile | Flat light | Fill light |
|---|---|---|---|---|---|
| Disc and bar over stripes | 1 m | 4.86 / 24.2 | 1.06 / 7.9 | 0.966 | 1.001 |
| Disc and bar over stripes | 10 m | 4.36 / 37.4 | 2.00 / 18.8 | 0.969 | 1.001 |
| Post over far lights | 1 m | 3.09 / 24.0 | 1.24 / 21.0 | 0.866 | 0.868 |
| Post over far lights | 10 m | 3.44 / 24.8 | 0.66 / 11.1 | 0.867 | 0.870 |
| Wire of 1.5 pixels over stripes and lights | 1 m | 9.65 / 68.2 | 5.33 / 34.7 | 0.916 | 0.923 |
| Wire of 1.5 pixels over stripes and lights | 10 m | 9.69 / 89.0 | 2.36 / 40.2 | 0.922 | 0.929 |
| Ball and box over a receding floor | 1 m | 2.60 / 20.3 | 0.46 / 6.7 | 0.991 | 1.004 |
| Ball and box over a receding floor | 10 m | 2.97 / 31.7 | 0.74 / 11.7 | 0.992 | 1.004 |

The fill of the timing plate of `dof_fill.rs` (a disc, a bar, and thin lines over stripes, with 3.9 and 1.9 percent of its pixels in the ring and 17 percent in the band) takes 0.30 s at 1920 by 1080 and 1.2 s at 3840 by 2160 on 24 CPU threads, the fastest of 3, 2026-12-08. The two seed searches run side by side, and the opposite sources and the band's means run on every available thread.

### Inputs

| Host | Takes the layers from |
|---|---|
| Scene document | `inputs.depth` (`docs/SCENE.md`): EXR files read by `read_depth_plate` in `engine/lensed-pack/src/plate.rs`. |
| `lensed render` | `--depth-layer <file.exr>` once per layer, nearest first, with `--depth-channel`, `--depth`, `--depth-unit`, and `--depth-inverse`, read as Depth from `custom`. |
| Desktop app | The Depth layers section of the sources pane with its Depth from dropdown (`docs/SCENE.md`, Depth from), read by the shell's native engine; the browser engine does not render the stage. An EXR plate with a depth channel fills the FG layer (Plate with depth). |
| C ABI | `lensed_scene_set_depth_plate` (`docs/PLUGINS.md`). |
| OpenFX plugin | The FG, MG, and BG clips with the FG depth, MG depth, and BG depth clips, whose first channel holds the depth, and the Depth unit and Inverse depth parameters. |
| After Effects plugin | The layer it is applied to, with the Depth channel of the Depth layer as its depth, and the Depth unit and Inverse depth parameters (`docs/PLUGINS.md`, Depth layer). |
| Nuke node | The Source input with the Depth input or the Source's `depth.Z` channel, or with Separate layers on the Layer1, Layer1_depth, and following inputs, wired to the plugin's depth clips (`docs/NUKE.md`, DoF tab). |

With `useDepth` false a host that gives no layered plate has its plate imaged as one flat layer (Flat plate): the Source clip of the OpenFX plugin and the Nuke node, the layer of the After Effects plugin, the desktop app's plate or footage, and a scene document's `inputs.plate`.

With `enabled` and `useDepth` on and no layered plate the stage images nothing. The desktop app then shows "no depth" in the quick panel's Depth of field row, the rig panel's Depth of field group header, and a note in the Depth layers section (`depthMissing` in `host/web/panes/sourcesDepth.js`). Depth layers whose read failed in the native viewport show the same notes with the error (`docs/APP.md`, Frame request).

### Plate with depth

`host/web/panes/sourcesDepth.js` fills the FG layer from an EXR plate or sequence that has a depth channel.

- The channel is found as the layers find it (`docs/SCENE.md`, Depth channel and Depth from), `<layer>` being the plate's color layer, else the first layer with R, G, and B when the file has no bare color channels.
- The layer is filled while no layer is set: when the plate or the frame changes, and when a depth channel is chosen. A chosen channel is the only channel looked for.
- The layer holds the plate's path (its frame pattern for a sequence), its color layer, the channel chosen (under Custom, else the channel found), and the section's Depth from, depth unit, inverse depth, and normalized depth fields.
- A replaced or closed plate replaces or removes the layer it filled while the layers are as it filled them. Layers the user set or edited stay.
- The fill is not an undo step, as no change of the layers is.

The depth channel rule takes, in order: the named channel, `<layer>.Z`, the first of `Z`, `depth.Z`, `depth`, `Depth.Z`, `Pz`, and `z`, a depth layer channel beside the color layer, then one anywhere. It never takes a color, position, normal, motion, or mist channel. It finds these renderers' depth channels (sources in `docs/SCENE.md`, Depth channel):

| Renderer | Depth channel |
|---|---|
| Blender (Cycles, Eevee), multilayer EXR | `<view layer>.Depth.Z` |
| Nuke | `depth.Z` |
| Arnold | `Z` |
| Houdini Karma (CPU and XPU) | `depth`, `depth.z` |
| Houdini Mantra | `Pz` |
| RenderMan | `__depth.r` |
| V-Ray | `VRayZDepth.R` |
| Octane | `Z-depth.Y` |
| Unreal Movie Render Queue | `FinalImageMovieRenderQueue_WorldDepth.R` |

The rule finds a channel by name only. Depth from (`docs/SCENE.md`) sets how it is read: Auto reads the renderer's convention from the EXR header, the channel name, and the channel's values, and shows what it chose beside the dropdown.

| Renderer | Header stamp | Depth channel | Encoding | Unit | Lensed reads under Auto |
|---|---|---|---|---|---|
| Blender | `Software` starting `Blender` | `<view layer>.Depth.Z` | distance | m | Blender, m |
| Arnold | `arnold/...` | `Z` | distance | scene unit | Arnold, `depthUnit` |
| Houdini Karma | none | `depth` | distance | scene unit | an unconfirmed distance |
| Redshift | `rs/...` | the Depth AOV | distance (Depth Mode Z) | scene unit | Redshift, `depthUnit` |
| V-Ray | none | `VRayZDepth.R` | normalized between zdepth min and max | near and far | V-Ray, normalized, after near and far are entered |
| Unreal Movie Render Queue | `unreal/...` | `FinalImageMovieRenderQueue_WorldDepth.R` | distance | cm | Unreal, cm |
| Nuke | none | `depth.Z` | inverse | scene unit | an unconfirmed distance |

Sources and the full rule are in `docs/SCENE.md`, Depth from.
- The fill leaves `enabled` as it is. The section holds `enabled`, `plateFocalMm`, and `sensor.width`, the fields the rig panel edits.
- When the loaded EXR's header gives a focal length, the section offers `plateFocalMm`, the plate camera's horizontal focal length, as that focal length times `sensor.width` times (1 + 2 `plateOverscan`) over the header's horizontal aperture, or the focal length alone without an aperture. The button applies it. A plate the user opens while `plateFocalMm` is 0 applies it as well when `FIRST_LOOK.fitToPlate` (`core/switches.js`) is true; a plate a scene file, a startup scene, or a host link opens does not.

The header attributes are read by `camera_metadata` (`host/py/lensed_host/exr.py`, and its copy in `engine/lensed-session/src/api/footage.rs`), matched without case after an `exr/` prefix is removed, first match in this order:

| Field | Attributes |
|---|---|
| Focal length (mm) | `cameraFocalLength`, `focalLength`, `camera:focalLength`, `camera:focal`, `cameraFocal`, `focal` |
| Horizontal aperture (mm) | `cameraAperture`, `horizontalAperture`, `camera:horizontalAperture`, `camera:aperture`, `cameraFilmWidth`, `haperture` |
| Horizontal field of view (degrees) | `cameraFov`, `camera:fov`, `fov`; with one of the two above it gives the other |

## Focus picker

A button beside the focus distance of the quick panel and of the rig panel's Depth of field group sets `sensor.focusDistanceMm` from the depth under a click in the viewport (`host/web/panes/focusPick.js`, `core/focuspick.js`).

| Depth source, first available | Read from |
|---|---|
| The depth layers (`inputs.depth`) | the nearest layer whose alpha is above 0 at the pixel, read as the stage reads it (`read_depth_plate`) |
| A depth channel of the loaded EXR plate | the channel lookup of the layers, with the Depth layers section's Depth from, depth unit, inverse depth, and normalized depth, alpha not consulted |
| A position pass of the loaded EXR with a camera to world matrix | the distance along the camera's view axis, the matrix of the camera row or the EXR header |

- Without a source the button is dimmed, and a click on it shows in the status line what the picker needs. A USD stage is not a source.
- `POST /api/depth/sample` reads the depth at full resolution: `sample_depth` of `engine/lensed-pack/src/plate.rs` in the desktop shell for the layers and the plate, and `lensed_host.depth` in the sidecar for every source.
- The depth is the median of the 3 by 3 pixels around the pixel (`DEPTH_SAMPLE_RADIUS`), of the chosen layer's covered pixels for the layers. A depth that is not finite or not positive sorts as infinity, and the lower of the two middle samples is taken for an even count.
- A pixel no layer covers leaves the focus as it is.
- A depth at infinity or at `FOCUS_INFINITY_MM` (1e9 mm, the default of `sensor.focusDistanceMm`) or beyond sets the focus to 1e9 mm.
- The frame point maps to the plate point of the same direction from the plate camera: across the frame plus `plateOverscan` on each side, scaled across by the plate's horizontal focal length over the lens's eflX and down by its vertical focal length over eflY, focused at infinity, for the layers; one to one for a plate (`frameToPlate`). Distortion and focus breathing are not applied, so the pixel sampled is that of the undistorted plate. With `compensateDistortion` the layers hold the frame's geometry, and the frame point maps to the layer point at the same place across the frame plus `plateOverscan` on each side (`host/web/panes/focusPick.js`).
- The depth is from the plate camera center (Plate), and `sensor.focusDistanceMm` from the first surface vertex. The focus distance is solved so that the plane in focus, `focusDistanceMm + (sensor z - anchor) - first vertex z` as `dof_frame` computes it, lies at the depth, by fixed point steps (`focusForDepth`, at most 16, to a relative change of 1e-9), with `sensor.z` as `"auto"`.
- A pick sets a numeric `sensor.z` to `"auto"`, as every edit of the focus distance does (`setAnimated`).
- A pick is one undo step and sets the key of the current frame while the focus distance has keys. A focus the lens cannot reach is not set, and the status line gives the reason.

| Input | Does |
|---|---|
| Click or Enter on the button | Arms the picker, or disarms it while armed. |
| Pointer over the viewport while armed | Shows the depth under it in meters in the status line. |
| Click in the viewport while armed | Sets the focus and disarms. |
| Shift click in the viewport while armed | Sets the focus and stays armed. |
| Escape | Disarms. |
| Alt drag, middle drag | Pan, as when the picker is not armed. |

## Method

- Wavelengths are the `render.wavelengths` samples of `render.md`. Every trace runs at each of them, and each wavelength's light goes to the channels with the weights of `spectralRGBWeights`. Each plate channel is imaged with the lens's spectral response over that channel's band; light that crosses between channels in the plate's own spectrum is not modeled.
- A plate pixel sends through each pupil cell the flux of its patch: the cell's area times cos(theta_c) cos^3(theta_r) times (z / (z + dz))^2. theta_c is the pixel's angle at the plate camera, theta_r the ray's angle to the axis, z the pixel's depth, and dz the distance from the plate camera center to the entrance pupil plane. Which rays pass the rims and the iris is traced, so vignetting, the cat's eye, and the brightness change of distortion come from the lens.
- The frame is normalized so that a point on the axis in focus keeps its plate value: the kernels and the exact splat are divided by the sum of an on axis kernel traced at the focus distance with a pupil grid of 128 rays per axis (or `pupilSamples` when finer, fewer when the mesh buffers hold fewer rays at the traced wavelengths), per channel, and multiplied by the output area of one plate pixel's in focus image at the frame center (the Jacobian of the chief ray map at the focus distance).
- A chief ray map at 550 nm (129 by 73 nodes over the plate, extended linearly past its edges) gives where the chief ray from each plate point at infinity lands. The chief ray crosses x = 0 at the 550 nm paraxial entrance pupil of the x z section and y = 0 at that of the y z section, the ray through the entrance pupil center for a lens whose sections agree (`chief_open`, `chiefBuild`).
- The chief ray of a plate point at inverse depth q has the slope of the point at infinity times 1 / (1 + dz q): it lands at the map's point scaled about the plate center by that factor (`chiefAtQ` in `kernels/dof.wgsl`).
- The chief ray places every pixel's light at the pixel's depth and centers every kernel's window at the band's depth. A kernel's offset from it carries lateral color and the aberrations; parallax and focus breathing move the light, not the kernels.

### Thin lens blur

The thin lens blur radius bounds the band step, the convolution's resolution, and the plate extension (`dof_frame`).

- Each section's rate per unit of inverse depth is its 550 nm paraxial entrance pupil radius at the rig's iris times its efl times d / (d - efl), d the focus depth, over 1000. The x z section's is in output pixels across. The y z section's is taken to its angle by its efl and to output pixels across by eflX.
- The blur rate (`blur_slope`) is the larger of the two. The band step uses the same rates of the lens focused at infinity with its iris open.
- A spherical lens has one section, so the two rates agree.

### Pupil window

Each pupil grid (the kernels, the exact splat, the kernel extent table, and the flat field) spans the pupil window of its source point at its wavelength: a box on the entrance pupil plane around the rays that reach the stop inside the iris (`pupil_window` in `dof_reference.rs`, `pupilWindowGroup` in `kernels/dof.wgsl`).

- The seed is the traceable point nearest the stop center among the axis point and an 8 by 8 lattice over an axis centered square of half width 1.6 times the entrance pupil radius, else among that lattice scaled by 2, 4, then 8.
- From the seed a march in stop coordinates goes to the stop center, then from there toward 16 points of the circle about the iris. A march first tries the whole way. Each step is solved by quasi Newton steps on rays traced without clipping, from the Jacobian of the step's start with Broyden's rank one update after each step (Broyden 1965), and a step that fails is halved, down to 1/64 of the way.
- The Jacobian is taken by one sided differences of a hundredth of the entrance pupil radius, toward +x and +y, or toward -x or -y where the ray of the + side does not trace.
- The window is the bounding box of the points the marches reach, its half widths divided by cos(pi / 16).
- Without a seed the window is the axis centered square of half width 1.6 times the entrance pupil radius.

| Constant | Value | Does |
|---|---|---|
| `DOF_PUPIL_REACH` | 1.6 | Half width of the seed lattice's first square and of the window without a seed, in entrance pupil radii. |
| `DOF_WINDOW_SEED` | 8 | Seed lattice points per axis. |
| `DOF_WINDOW_POINTS` | 16 | Points of the iris circle the marches go toward. |
| `DOF_WINDOW_STEPS` | 12 | Newton steps per march step. |
| `DOF_WINDOW_TOL` | 1e-4 | Distance from the target on the stop, in stop units, that counts as solved. |
| `DOF_WINDOW_MIN_STEP` | 1/64 | Smallest march step as a share of the way. |

### Convolution

- Each pixel's light and coverage (alpha) are binned into depth bands on a fixed grid of inverse depth anchored at infinity. The step is `bandPx` divided by the thin lens blur rate of the lens open and focused at infinity, so a pixel keeps its band weights over a focus rack. A pixel a share f of the way from its farther band to its nearer gives the nearer band f of its light and the farther band 1 - f, and its whole coverage (alpha) to the nearer of the two bands.
- A pixel's light and coverage are spread by area over the conv pixels under an axis aligned box between the chief ray images of its edge midpoints at its depth (`bandSplat`). The boxes of neighboring pixels abut, and a uniform plate fills the conv grid evenly at any magnification.
- Per band, kernels are traced at field nodes every `nodePx` output pixels about the frame center, at most a sixth of the output's shorter side apart and at least 16 (`node_spacing`), from the plate point whose chief ray at the band's depth lands on the node, at that depth (10 km for the band at infinity). A node outside the frame takes the kernel of its own point, from the plate point nearest its chief ray.
- A kernel is the `pupilSamples` by `pupilSamples` grid of rays over its pupil window (Pupil window), meshed into triangles. A triangle's light is its cell's flux, spread over its image as that flux over the image area at each corner, and cut by the rims and the iris through a ramp as wide as the finer of one pixel and one pupil cell. A triangle under four pixels goes to the 4 by 4 pixels around its centroid by cubic B-spline weights. A triangle whose image has no area at float32 resolution, as in the sharply focused kernels of a small iris, goes there too, with the ramps of its pupil cell. A triangle with a corner whose ray misses a surface or reflects totally sends a third of its light from each other corner that passes the rims and the iris, to the 4 by 4 pixels around that corner's landing.
- The kernels interpolate across the field by bilinear weights over the nodes (Nagy and O'Leary 1998, SIAM J. Sci. Comput. 19(4), 1063): each node's share of the band's light is convolved with its own kernels by FFT.
- A node's share is cut into square blocks, each convolved on a transform of 128, 256, 512, or 1024 samples with the kernel margin plus 8 convolution pixels free on each side. A block runs only where a 128 pixel activity cell under it holds the band's light. Each band pass takes the transform side whose blocks cost the least to transform.
- A band pass's kernel margin is the larger of 1.25 times the blur radius plus 6 pixels and the reach of its kernels plus 2 convolution pixels. A kernel's reach is the largest distance from its chief ray image of a landing of the coarse vertex lattice the mesh traces first (at least 16 cells across) at every traced wavelength, rays that pass the rims and the iris (`kernelReach` in `kernels/dof.wgsl`). A band pass's kernel takes the pupil windows this trace found at its plate point and depth. A renderer keeps the reaches and pupil windows of its last frame, and the next frame takes those of the points it shares with it while the Dof uniform values, the lens tables, and the chief map are the same (`ReachCache` in `engine/lensed-gpu/src/dof.rs`, checked by `engine/lensed-gpu/tests/dof_held_reaches.rs`). A band pass whose margin fits no transform side stops the render with an error.
- A band whose thin lens margin (1.25 times its blur radius plus 6 pixels) exceeds `maxConvRadiusPx` runs at the largest power of two resolution that keeps it under, down to 1/8. Over the top quarter of each octave it also runs at twice that resolution, and the two are weighted so the change is continuous with the focus.
- A band's resolution is also held a quarter octave under the one at which the largest reach of its kernels plus 2 convolution pixels fills the largest kernel margin a transform holds (487 convolution pixels at 1024 samples). The reach is taken at the field nodes of full resolution whose hat reaches the band's light, which do not depend on the band's resolution.
- The red and green kernels of a node share one transform and are separated by the symmetry of real transforms; the blue light and the coverage share another, the coverage convolved with the green kernel over its sum, so a full coverage stays 1. A block's coverage enters that transform times the power of two nearest the ratio of the root sum of squares of the block's blue light to that of its coverage, and is divided by it after the transform (`blockScale` in `kernels/dof_conv.wgsl`). The hideable green (Compositing) takes a third, convolved with the green kernel, in a block whose activity cells hold a pixel with green light and a hideable share below 1; another block takes its convolved green as its hideable green.

### Compositing

- A pixel's coverage is splatted as the share of each output pixel its box covers, so abutting pixels of full coverage give 1.
- Each band's convolved light and coverage are taken to the output by bilinear interpolation over the conv pixels of each resolution it ran at (the band image).
- The bands are composited from the nearest to the farthest, as layered depth of field composites its depth slices (Kraus and Strengert 2007, "Depth-of-Field Rendering by Pyramidal Image Processing", Computer Graphics Forum 26(3), 645-654): a band's light adds to the frame less the share the bands at least two steps of the band grid nearer hide, the lesser of the sum of their coverage and the band's hideable share.
- A plate pixel's parallax is its inverse depth times the 550 nm paraxial entrance pupil radius at the rig's iris times the larger of the plate's focal lengths in pixels (`parallax_rate` in `engine/lensed-gpu/src/dof.rs`). A ray from a pixel through the pupil crosses the depth of a nearer pixel at most the difference of their parallaxes away, in plate pixels.
- A pixel's hideable share is 1 where a nearer pixel of another layer lies at its plate position. Else it is the greatest parallax less distance over the nearest pixels of the other plate positions, less its own parallax, plus half a pixel, clamped to [0, 1] (`dof_hideable`, 5 by 5 chamfer distances). A surface whose parallax changes by under half a pixel per pixel, as a floor or a wall seen from in front of its plane does, takes 0.
- Each pixel's green light times its hideable share is splatted into a fifth channel of its bands (the hideable green). A band's hideable share at an output pixel is its hideable green over its green, 1 where its green is not above 0.
- The next nearer band does not hide a band, so a pixel whose light lies in two neighboring bands does not hide its own farther part; content within one band step of blur hides nothing behind it within that step.
- Coverages add, as the pixels of a plate and the parts the fill splits a pixel into partition the plate camera's view.
- The layers of a plate and the fill layer go to the same bands. A pixel's light and coverage are first taken times what the other layers' pixels at its plate position, nearer than it by less than two band steps, leave open: one less the sum of their coverage, at least 0 (`layerOpen` in `kernels/dof.wgsl`); the band composite hides what lies further behind.
- The composite goes to the frame with the exact splat of full mode.

### Full mode

- A pixel's light moves to the exact splat linearly in luminance from `exactThreshold` to twice it, times linearly in its kernel radius from `exactBlurPx` to twice it (`dof_exact_share`). The convolution takes the rest of its light and all of its coverage. With `exactBlurPx` 0 the luminance share alone applies.
- The kernel radius comes from a table over the depth bands that hold a pixel over `exactThreshold` and 17 by n nodes over the plate, n following its aspect ratio (`exactExtent` in `kernels/dof.wgsl`, `dof_extent_nodes`). Each entry traces the band's kernel at the node's plate point: 16 by 16 rays over its pupil window at every traced wavelength, each ray weighted by cos^3 of its slope and its wavelength's luminance.
- The radius is sqrt(2) times the weighted rms distance of the landings from the centroid of their own wavelength, the radius of a uniform disc with the same second moment. Defocus, spherical aberration, coma, and astigmatism count; lateral color, which the kernels carry as an offset per wavelength, does not.
- A pixel's radius is the table bilinear across the nodes and linear across the bands in inverse depth, so it changes continuously across the plate and with the focus.
- The exact splat traces the pixel's own pupil grid at every wavelength with a visibility walk through the plate per ray, so partial occlusion of the pupil, the clipped bokeh behind an edge, and the kernel at the pixel's own field point are exact. A Hi-Z pyramid of the plate's inverse depth (5 levels) skips the walk's steps that pass no content.
- Its mesh is rastered as the kernels' with a vertex stride whose cells stay under 1.5 output pixels, with at least 32 cells across the pupil grid.

### Vignetting compensation

With `compensateVignetting` on, the frame is divided by the frame's relative illumination: the image of a uniform plate at the focus distance over its value at the frame center.
The defocus, occlusion, and bokeh stay, and a plate in focus keeps its value across the frame.

- The flat field has 33 nodes across the output, 17 with `quality` `preview` (the viewport's draft), and rows by its aspect ratio, at least 2, at the edges and evenly between (`dof_flat_nodes`, `DOF_FLAT_NODES_X`, `DOF_FLAT_NODES_PREVIEW`).
- Each node takes the plate point whose chief ray at the focus distance lands on it: Newton steps on the chief ray map at infinity from the frame center, moved to the focus distance about the plate center by 1 + dz q (`dof_flat_points`).
- A node's light is the sum of the kernel at that plate point and the focus distance at every traced wavelength, traced as the band passes trace it, times cos(theta_c) (`flat_field` in `engine/lensed-gpu/src/dof.rs`).
- A node's area is the Jacobian determinant of the chief ray map at its plate point, by central differences of 1/128 of the plate width, over that at the plate center.
- A node's relative illumination per channel is its light over the center's, over its area. A node without a plate point has illumination 0.
- The illumination at each output pixel is Catmull-Rom across the nodes, extended past the edge nodes along the line through the two nodes at each edge (`DofFlatField`).
- The gain is 1 over the interpolated illumination. Where the interpolated illumination is not above 0, no light of a uniform plate reaches the pixel, and the frame holds 0 there.
- The gain multiplies the frame read back.
- Dust and scratches (`dof_dust`) are not in the flat field.
- The CPU reference traces each node's light as a 128 by 128 grid of rays over its pupil window at every traced wavelength, each ray that passes the rims and the iris weighted by cos^3 of its slope (`flat_light`, `DOF_FLAT_PUPIL`), and the chief rays without clipping (`trace_apertures`).

### Distortion compensation

With `compensateDistortion` on, each plate pixel is placed at the scene point whose 550 nm chief ray, at the focus distance, lands on that pixel's position in the frame.
A plate in focus keeps its geometry, and the defocus, occlusion, bokeh, and vignetting stay those of the lens.

- The plate covers the frame plus `plateOverscan` on each side as the frame's pixels do, for a spherical and an anamorphic lens alike.
- The chief ray is the ray through the stop center traced back from the sensor point at 550 nm without clipping, in the frame's lens state: `chief_ray_from_sensor` in `engine/lensed-pack/src/stmap.rs`, the chief ray of the STMaps (`render.md`). Its scene point is where it crosses the plane in focus, `1 / focus_q` from the plate camera center (`dof_plate_direction`).
- The scene point's direction from the plate camera center, through the plate camera's `fx` and `fy` (Plate), places the pixel in the packed plate. The pixel keeps its depth, along that direction.
- The direction map holds the plate point of each node's direction at 33 nodes across the packed plate and rows by its aspect ratio, at least 2, at the edges and evenly between (`dof_distortion`, `dof_distortion_nodes`).
- A node is solved by Newton steps on `dof_plate_direction` with forward differences, from the solution of the node beside it toward the middle of its row; a row's middle node starts at its own point. A node without a solution takes the offset of the nearest node that has one.
- The plate point at each packed pixel is Catmull-Rom across the nodes, extended past the edge nodes along the line through the two nodes at each edge (`DofDistortion::source_at`).
- Each packed pixel takes, per layer, the color and coverage of the plate bilinear over the 2 by 2 pixels around its plate point, and the depth of the one of them with the largest weight that holds light or coverage (`distort_plate`).
- With `extendEdges` the packed plate is extended by the pixels of Plate, and a plate point past the plate's edges takes its nearest edge pixel. Without it the packed plate has the plate's size, and a pixel past the plate's edges holds nothing.
- The fill and the flat layer of `useDepth` false are made on the plate before the map.
- The section, the kernels, the chief map, the quality rungs, the draft and full modes, and the flat field of `compensateVignetting` are those of the pinhole plate: only the packed plate changes. The map is made again when the lens, the focus, the frame or plate size, `plateOverscan`, `plateFocalMm`, or the extension changes (`DistortionCache`).
- The switch is off by default, and switching the depth of field on in a plugin leaves it as it is (`docs/PLUGINS.md`).

| Constant | Value | Does |
|---|---|---|
| `DOF_DISTORTION_NODES_X` | 33 | Direction map nodes across the packed plate. |
| `DOF_DISTORTION_STEPS` | 16 | Most Newton steps of a node. |
| `DOF_DISTORTION_TOL` | 1e-4 | Distance in plate pixels from the node's direction that counts as solved. |
| `DOF_DISTORTION_STEP_PX` | 0.25 | Forward difference step of the Jacobian in plate pixels. |

## Rules

- While the scene carries a layered plate and the stage is on, the plate stage does not draw the plate and the lens blur does not run. The stage's frame goes to the plate layer, or to the primary layer for an export in relensed mode.
- The plate layer is exported when the stage draws it.

## Departures

- Kernels are interpolated across `nodePx` and between depth bands, and blurs over `maxConvRadiusPx` are convolved at lower resolution. In full mode the pixels over `exactThreshold` whose kernel radius is at least twice `exactBlurPx` are exact.
- The convolution spreads a pixel's light over an axis aligned box, which leaves out the shear and rotation of the pixel's image.
- The bands are composited in the image, not per ray through the pupil: a nearer band hides a farther one where its blurred coverage lies in the frame, up to the farther band's hideable share, the same for every part of the pupil. A lens sees past an edge with part of its pupil, so a defocused light just behind an edge is cut by the edge's shape (partial occlusion, occluder shaped bokeh); the composite leaves this out outside full mode's exact splat, as layered depth of field does (Kraus and Strengert 2007, Computer Graphics Forum 26(3), 645-654).
- Content of different plate pixels within one band, or within neighboring bands, is composited without hiding: within two band steps of blur, a nearer surface hides a farther one only at its own plate pixel (`layerOpen`), not across the blur of its edge.
- Coverages of different bands add, which holds for pixels that partition the view and overstates the hiding of semi transparent layers over each other.
- Thin in focus lines in front of a strongly blurred background pass less of the background's light than the CPU reference (`dof_reference.rs`). On the C50 plate with a 50 mm lookalike lens outside the public library focused on the foreground wires, 1920 pixels wide, the light in the wire window is 0.71 to 0.82 of the reference's, and the wires block 31 percent of the background's light against 8 percent in the reference.
- A band's hideable share is taken from its green channel for all three channels.
- Diffraction is not modeled.
- With `compensateDistortion`, a plate pixel at another depth than the focus lies along the direction of its point at the focus distance from the plate camera center, which leaves out the offset of the chief ray from the plate camera center. The packed plate is resampled bilinearly through the map.
- An anamorphic lens file without `lens.focus` focuses by moving the sensor, so the foci of the x z and y z sections part at close focus: focused that way, the 550 nm paraxial images of a point 425 mm in front of the Cooke Anamorphic/i Special Flare 50mm lookalike lie 3.53 mm apart. The files that focus by the element of US 9,341,827 B2 (`docs/schema/motion.md`) keep them within 0.15 mm. The thin lens blur takes one focus distance for both sections, and the traced kernels carry the difference.
- Fresnel losses at the surfaces are not applied.
- Light from surfaces the plate's layers do not hold is missing behind foreground edges. `fill` puts a band of the nearest farther pixels there for a one layer plate, which leaves out what the band does not reach and a light hidden by the edge.

## Measured

Stage times (`DofTimes`, seconds), the attic plates (1920 by 1080, one layer) at 1920 by 1080, wide open, focused on the foreground with `sensor.focusPlane` `"paraxial"`, `render.wavelengths` 9, the third of three renders in one process, each after `forget_reaches`, which traces every kernel point again, RTX 4080 SUPER, Vulkan, 2026-12-09. Held is the total of a fourth render of the same frame, which takes every kernel reach and pupil window from the third (`ReachCache`):

| Plate and lens | `quality` | `fill` | Setup | Convolution | Total | Held |
|---|---|---|---|---|---|---|
| C50, a 50 mm lookalike outside the public library | `preview` | on | 0.67 | 0.23 | 0.93 | 0.27 |
| C50, a 50 mm lookalike outside the public library | `preview` | off | 0.52 | 0.20 | 0.73 | 0.22 |
| C50, a 50 mm lookalike outside the public library | `low` | on | 0.94 | 0.47 | 1.42 | 0.50 |
| C50, a 50 mm lookalike outside the public library | `low` | off | 0.68 | 0.36 | 1.06 | 0.39 |
| C50, a 50 mm lookalike outside the public library | `medium` | on | 0.98 | 1.09 | 2.09 | 1.11 |
| C50, a 50 mm lookalike outside the public library | `medium` | off | 0.78 | 0.84 | 1.63 | 0.87 |
| C50, a 50 mm lookalike outside the public library | `high` | on | 0.98 | 2.34 | 3.35 | 2.55 |
| C50, a 50 mm lookalike outside the public library | `high` | off | 0.79 | 1.75 | 2.55 | 1.78 |
| D85, Canon Sumire 85mm lookalike | `preview` | on | 0.26 | 0.32 | 0.60 | 0.36 |
| D85, Canon Sumire 85mm lookalike | `preview` | off | 0.24 | 0.32 | 0.57 | 0.34 |
| D85, Canon Sumire 85mm lookalike | `low` | on | 0.33 | 0.45 | 0.81 | 0.49 |
| D85, Canon Sumire 85mm lookalike | `low` | off | 0.29 | 0.43 | 0.74 | 0.46 |
| D85, Canon Sumire 85mm lookalike | `medium` | on | 0.41 | 0.74 | 1.18 | 0.72 |
| D85, Canon Sumire 85mm lookalike | `medium` | off | 0.39 | 0.62 | 1.02 | 0.65 |
| D85, Canon Sumire 85mm lookalike | `high` | on | 0.41 | 1.11 | 1.55 | 1.17 |
| D85, Canon Sumire 85mm lookalike | `high` | off | 0.39 | 1.10 | 1.51 | 1.28 |

`dof_energy.rs`, a gray card of 0.18 at 2 m, Double Gauss at f/2, green channel, focus at 0.6 m, 2 m, and 1 km:

| Case | Frame mean | Middle fifth mean |
|---|---|---|
| 768 by 432 output, matched plate | 0.1143 to 0.1202 | 0.1719 to 0.1750 |
| 192 by 108 output, matched plate | 0.1144 to 0.1199 | 0.1716 to 0.1748 |
| 768 by 432 output, 96 by 54 plate | 0.1143 to 0.1202 | 0.1719 to 0.1750 |

CPU reference (`engine/lensed-pack/examples/dof_color.rs`), a 35 mm lookalike lens outside the public library, focused at 1000 km, gray plate of 0.18 at infinity, 64 by 36 pixels, `render.wavelengths` 9, pupil grid 48:

| f-number | Center R, G, B | Frame R, G, B (4 pixels in) |
|---|---|---|
| 2.358 | 0.1743, 0.1747, 0.1765 | 0.1421, 0.1424, 0.1440 |
| 2.8 | 0.1744, 0.1749, 0.1754 | 0.1377, 0.1380, 0.1383 |
| 5.6 | 0.1777, 0.1781, 0.1790 | 0.1686, 0.1691, 0.1697 |
| 11 | 0.1785, 0.1788, 0.1800 | 0.1708, 0.1714, 0.1720 |
| 22 | 0.1788, 0.1792, 0.1803 | 0.1709, 0.1716, 0.1722 |
| 36 | 0.1788, 0.1794, 0.1803 | 0.1700, 0.1711, 0.1720 |

The settings of `dof_color.rs` on a 35 mm lookalike lens outside the public library, focused at 1000 km, gray card of 0.18 at 5 m, 192 by 108 pixels, `render.wavelengths` 9, `pupilSamples` 128, center 4 by 4 pixels over the plate value, RTX 4080 SUPER, Vulkan, 2026-12-02 (the full column 2026-12-03):

| f-number | Draft R, G, B | Full R, G, B | Full with `exactBlurPx` 0, R, G, B |
|---|---|---|---|
| 2.8 | 0.971, 0.973, 0.977 | 0.971, 0.973, 0.977 | 0.988, 0.989, 0.991 |
| 11 | 0.995, 0.998, 1.003 | 0.995, 0.998, 1.003 | 0.996, 0.999, 1.004 |
| 22 | 0.996, 0.999, 1.003 | 0.996, 0.999, 1.003 | 0.997, 1.000, 1.005 |
| 36 | 0.996, 0.999, 1.003 | 0.996, 0.999, 1.003 | 0.997, 1.000, 1.005 |

The settings of `dof_infocus.rs` on a 35 mm lookalike lens outside the public library, two bright plate pixels 2 m away (frame center and 0.3 of the half width), 384 by 216 pixels, `render.wavelengths` 9, `pupilSamples` 64, 17 focus distances that take the thin lens blur radius from 0 to 4 pixels, `exactBlurPx` 1 against 0, RTX 4080 SUPER, Vulkan, 2026-12-03. The test holds the light to 2 percent, the centroid to 0.1 pixel, and the change of the light between neighboring frames to 0.5 percent over that with `exactBlurPx` 0.

| f-number | Largest light difference | Largest centroid difference | GPU kernel extents against the CPU's, over 0.02 pixel plus 1 percent |
|---|---|---|---|
| 2.8 | 1.5 percent (center, in focus) | 0.009 pixel | 0.001 |
| 8 | 0.11 percent | 0.001 pixel | 0.002 |

`dof_parity.rs`, 120 by 68 pixels, Double Gauss at f/2 focused at 0.8 m, two layers, 3 wavelengths, against the CPU reference, RTX 4080 SUPER, Vulkan, 2026-12-08. The draft's largest block differences lie along the near square's edge, where the square hides the far card from part of the pupil (Departures):

| Mode | Light per channel | Largest 6 by 6 block difference | Test bound on the block difference |
|---|---|---|---|
| Full (every pixel exact, `exactBlurPx` 0) | 0.995 to 0.996 | 0.063 | 0.1 |
| Draft (`nodePx` 16) | 0.991 to 0.992 | 0.358 | 0.4 |
| Full, `compensateVignetting` | 0.995 | 0.063 | 0.1 |
| Draft, `compensateVignetting` | 0.995 | 0.347 | 0.35 |

The draft without compensation has the bound 0.4: the band composite leaves out the hiding of part of the pupil by the near square, along whose edge its largest block differences lie (Departures).

`dof_resolution_light.rs`, a one layer gray floor of 0.18 whose inverse depth runs linearly from 1 / 30 m at the top row to 1 / 0.4 m at the bottom row, Double Gauss at f/1.4 focused at 3 m, `low`, 3 wavelengths, plate at the output's size, green mean inside a margin of 15 percent, RTX 4080 SUPER, Vulkan, 2026-12-08. The test holds each size within 1 percent of 240 by 135 and 240 by 135 within 2 percent of the CPU reference:

| Output | Mean over 240 by 135 | Mean over the CPU reference |
|---|---|---|
| 240 by 135 | 1 | 0.989 |
| 480 by 270 | 1.000 | |
| 960 by 540 | 1.000 | |
| 1920 by 1080 | 1.000 | |

`dof_layers_order.rs`, a bright opaque card 2.95 m away over a gray wall 3 m away (two layers that share a depth band where the card covers the wall), and the same behind a dark post 1.2 m away (three layers), 160 by 90 pixels, Double Gauss at f/2, `bandPx` 2, 3 wavelengths, against the CPU reference, RTX 4080 SUPER, Vulkan, 2026-12-08:

| Plate | Focus | Light | Card middle | Largest 8 by 8 block difference |
|---|---|---|---|---|
| Two layers | 3 m | 0.989 | 0.984 | 0.155 |
| Three layers | 3 m | 0.990 | 0.984 | 0.146 |
| Three layers | 1.2 m | 0.990 | 0.984 | 0.081 |

`dof_rack_stability.rs`, a one layer plate of 160 by 90 pixels (a textured wall 5 m away with five bright points, a wire 0.9 m away, an opaque card 0.6 m away), Double Gauss at f/2 racked over 14 focus distances from 0.6 m to 5 m, quality `low`, 3 wavelengths, green channel, 8 pixel tiles, 2026-12-08. The test holds the GPU to the reference's values plus 0.003 and plus 2 jumps:

| Rack | Largest second difference of the frame mean, over the mean | Isolated tile jumps |
|---|---|---|
| GPU | 0.00086 | 1 |
| CPU reference | 0.00099 | 4 |

`dof_coverage_precision.rs`, a plate of two layers of 320 by 180 pixels (a wall 0.8 m away of value 0.01 and full coverage with blue lamps of 2000 every 40 pixels, over a background 20 m away of value 50), Double Gauss at f/1.4 focused at 1 m, quality `low`, 3 wavelengths, largest difference of the green channel at the wall pixels 12 pixels or more from every lamp over the wall's own green, 9 runs and 5 runs, RTX 4080 SUPER, Vulkan, 2026-12-10. The test holds 1.5 times the largest values with the coverage scale:

| Case | Coverage scale | Coverage scale held at 1 |
|---|---|---|
| Two renders of the same frame | 1.0e-2 to 1.4e-2 | 4.0e-2 to 5.6e-2 |
| Focus distance times 1 + 1e-7 | 0.9e-2 to 2.0e-2 | 4.6e-2 to 7.5e-2 |

`dof_vignetting.rs`, Leitz THALIA 70mm lookalike focused at 323.05 mm, square frame 29.2966 mm wide, `plateFocalMm` 97.8651, gray plate of 0.18 at the focus distance, 192 by 192 pixels, `render.wavelengths` 9, `low`, RTX 4080 SUPER, Vulkan, 2026-12-07. Off is the frame against its center in stops, on the frame with `compensateVignetting` over the plate value, means of 8 by 8 pixels 2 pixels in from the edges, green channel:

| f-number | Edges, off | Corners, off | Center, on | Edges, on | Corners, on |
|---|---|---|---|---|---|
| 2.8 | -0.062 to -0.064 | -0.114 to -0.116 | 0.992 | 0.997 to 0.998 | 1.001 to 1.002 |
| 8 | -0.065 to -0.066 | -0.118 to -0.120 | 0.999 | 1.002 to 1.003 | 1.005 to 1.007 |

The GPU's gain at those patches is within 0.03 percent of the CPU's at f/2.8.

The flat field's trace and application (`DofTimes::flat`), the exact splat, and the frame (`flat_field_timing` in `dof_vignetting.rs`), the same Thalia lens at f/2.8 on a uniform plate in focus, `render.wavelengths` 9, RTX 4080 SUPER, Vulkan, 2026-12-07, the fastest of 4 renders after one. The flat field is traced again in every frame. The full mode plate has the value 9 in every channel, so every pixel is traced one by one:

| Output | `quality` | Flat field nodes | Flat field | Exact splat | Frame |
|---|---|---|---|---|---|
| 1920 by 1080 | `low` | 33 by 19 | 0.067 s | 0 | 0.112 s |
| 960 by 540 | `preview` | 17 by 10 | 0.021 s | 0 | 0.050 s |
| 480 by 270 | `full` | 33 by 19 | 0.338 s | 59.5 s | 59.9 s |

`dof_vignetting.rs`, the 20 mm f/1.46 of JP2019-117419 focused at 2 m, 36 mm frame, gray plate of 0.18 at the focus distance with `plateOverscan` 0.1, 192 by 108 pixels, `render.wavelengths` 9, `low`, RTX 4080 SUPER, Vulkan, 2026-12-07. Patches as above, against the center in stops, off without and on with `compensateVignetting`, green channel. The test holds every patch with the compensation within 0.03 stops and fails at the corners:

| Left, off / on | Right, off / on | Top, off / on | Top left, off / on | Top right, off / on | Bottom left, off / on | Bottom right, off / on |
|---|---|---|---|---|---|---|
| -1.351 / -0.019 | -1.351 / -0.020 | -0.181 / -0.010 | -2.296 / +0.043 | -2.302 / +0.036 | -2.293 / +0.047 | -2.299 / +0.039 |

A Karma render with its depth (2000 by 2000, one layer) through the same lens focused at 323.05 mm, f/2.453, `low`, RTX A6000, Vulkan, 2026-12-03. The gain is the frame with `compensateVignetting` over the frame without it, median over 80 by 80 pixels 48 pixels in from the edges. Times are the stage's total (`DofTimes`) over 4 renders after one.

| Case | Value |
|---|---|
| Gain at the middle of each edge | +0.075 stops |
| Gain at each corner | +0.137 to +0.138 stops |
| Frame without it | 0.272 to 0.302 s |
| Frame with it | 0.295 to 0.299 s |
| Flat field (`DofTimes::flat`) | 0.023 to 0.025 s |

`dof_distortion.rs` of lensed-pack, the direction map of `compensateDistortion` at 1920 by 1080 (the wide lens, 36 by 20.25 mm) and 1440 by 1080 (the anamorphic, 24 by 18 mm, `plateOverscan` 0.05), the packed plate extended 16 pixels, 17 by 9 frame points 2 percent and more in from the edges, in output pixels, 2026-12-11. Map is the largest distance between a point's direction and that of its interpolated plate point (`dof_plate_direction`). Landing is the largest distance between the 550 nm light centroid of the pinhole point at the focus distance and the frame position of its plate point. Pinhole is the largest distance between that centroid and the pinhole point's own frame position. The test holds the map under 0.01 and the landing under 0.06 at f/5.6 and f/8. The map takes 0.004 to 0.005 s on 24 CPU threads.

| Lens | Focus | f-number | Map | Landing | Pinhole |
|---|---|---|---|---|---|
| 20 mm f/1.46 of JP2019-117419 | 2 m | 8 | 0.0014 | 0.032 | 17.7 |
| 20 mm f/1.46 of JP2019-117419, `plateOverscan` 0.1 | 0.6 m | 8 | 0.0027 | 0.026 | 16.4 |
| 20 mm f/1.46 of JP2019-117419 | 1e9 mm | 8 | 0.0015 | 0.033 | 17.9 |
| 20 mm f/1.46 of JP2019-117419 | 2 m | 1.46 | 0.0014 | 0.524 | 17.4 |
| 42 mm 2x anamorphic of US 9,341,827 B2 | 1.5 m | 5.6 | 0.0032 | 0.046 | 90.8 |
| 42 mm 2x anamorphic of US 9,341,827 B2 | 10 m | 5.6 | 0.0031 | 0.040 | 78.8 |
| 42 mm 2x anamorphic of US 9,341,827 B2 | 1.5 m | 2.4 | 0.0032 | 0.200 | 90.7 |

Wide open the landing also holds the lens's coma.

`dof_distortion.rs` of lensed-gpu, the 20 mm f/1.46 of JP2019-117419 at f/8 focused at 2 m, 36 by 20.25 mm frame, 480 by 270 pixels, a black plate on the plane in focus with 9 by 5 white dots of 2 by 2 pixels from 8 to 92 percent of the frame, `extendEdges`, `low`, `render.wavelengths` 3, RTX 4080 SUPER, Vulkan, 2026-12-11. The displacement is the distance from each dot's green centroid over 20 by 20 pixels to its plate position, in output pixels. The test holds it under 0.06 with the switch on:

| Case | Largest | Mean |
|---|---|---|
| Off | 3.604 | 1.034 |
| `compensateDistortion` | 0.038 | 0.014 |
| `compensateDistortion` and `compensateVignetting` | 0.037 | 0.014 |

Processes that compile `meshRaster` of `kernels/dof.wgsl` with a constant no earlier process used, then render the `dof_color.rs` frames (draft at f/2.8, full mode at f/11), NVIDIA driver 621.01, RTX 4080 SUPER, Vulkan, 2026-12-02. A stopped process ended with exception 0xC000001D (illegal instruction) in `nvgpucomp64.dll`, the driver's shader compiler, on a driver thread.

| `meshRaster` | Processes | Stopped |
|---|---|---|
| a `splatSpline` call at each of its 8 sites | 20 | 1 |
| one `splatSpline` call after both triangles | 20 | 0 |
| a `splatSpline` call at each of its 8 sites, the pipeline in the driver's shader cache | 30 | 0 |

The stage's pipelines in a process whose driver shader cache holds none of them (a constant of `kernels/dof.wgsl` no earlier process used) and in the process after it, compile times in ms (`dof.compile.*` of `LENSED_PROFILE`), `compile_threads` 4, NVIDIA driver 621.01, RTX 4080 SUPER, Vulkan, 2026-12-10. The three entries that call `pupilWindowGroup` compile at once on three of the threads.

| `pupilWindowGroup` | `meshWindow` | `kernelReach` | `exactExtent` | All pipelines | All pipelines, next process |
|---|---|---|---|---|---|
| a `windowStop` call at each of 11 sites, one thread | 10801 | 12395 | 13403 | 37517 | 26 |
| one `windowMarch` call and one `windowStop` call in `windowSolve`, 5 sites | 2858 | 4122 | 4131 | 4132 | 10 |
