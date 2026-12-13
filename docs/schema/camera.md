# camera

Maps a 3D scene's camera to the lens.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `sceneUnitToMm` | 10 | > 0 | Scales world positions of a position pass and of USD lights to millimeters. |
| `fit` | `camera` | `camera`, `physical` | Selects how a CG or 3D camera sets `sensor.width`. |

- `fit` `camera` sets the width to the aperture times the rig's across image scale for a source at `sources.assumedDistanceMm` over the camera's focal length (`rigCameraSensorWidth` in `core/sensor.js`, `rig_camera_sensor_width` in lensed-core, `lensed_scene_camera_sensor_width` in lensed-ffi). The frame then maps the camera's field through a pinhole of that image scale (`fieldPosition`), at the rig's focus.
- The image scale is the paraxial chief ray's height on the sensor plane per unit field slope (`image_scale` in lensed-core): the across efl at infinity focus with the sensor on the paraxial image, and larger as the sensor moves behind it.
- It matches the paraxial field only. The renderer moves each light so its direct path image lands where the camera puts it, which includes the lens's distortion (`docs/schema/sources.md`, Placement on the plate).
- The app sets the width when a USD camera is chosen, when the lens fit is chosen, when a lens is loaded with a camera in use, and when a host scene with a camera loads. The OpenFX and After Effects plugins set it for every frame they render.
- `fit` `physical` sets the width to the aperture over the lens's nominal squeeze (`nominalSqueeze`, `docs/schema/sensor.md`) and ignores the camera's focal length. Lights keep the direction the camera gives them.
- Without a camera focal length both give the aperture over the nominal squeeze. `cameraSensorWidth` in `core/sensor.js` (`camera_sensor_width` in lensed-core) gives the width of a lens alone, with the x z section efl in place of the image scale.
- For a USD stage that authors `metersPerUnit`, `/api/usd/emitters` uses `metersPerUnit * 1000` in place of `sceneUnitToMm` and reports the value used.
- A position pass whose EXR header has no camera matrix takes `cameraToWorld` from the request. The sources pane lets it be pasted or read from a USD camera (`/api/usd/camera`).
