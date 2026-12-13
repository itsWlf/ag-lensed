# animation

Gives numeric fields of the rig a value per frame, from keys or from an input of the host. `engine/lensed-core/src/animation.rs`, `core/animation.js`.

The section is optional. A rig without it has the same values at every frame.

## animation.channels

Lists the animated fields, one channel per field.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `path` | none | the path of a numeric field of the rig | Names the field the channel sets, such as `sensor.focusDistanceMm`, `iris.fNumber`, `lens.zoom.position`, or `lens.surfaces[3].thickness`. |
| `enabled` | true | boolean | Switches the channel on. |
| `source` | none | `"keys"`, `"input"` | Selects the channel's own keys or an input of the host. |
| `keys` | none | list of keys, frames rising | Lists the keys of a `"keys"` channel. |
| `keys[].frame` | none | finite | Sets the frame of the key. |
| `keys[].value` | none | finite | Sets the field's value at the key. |
| `keys[].interpolation` | `"linear"` | `"linear"`, `"smooth"`, `"hold"` | Sets how the value runs from this key to the next. |
| `input` | none | a name | Names the host input an `"input"` channel reads. |
| `scale` | 1 | finite | Multiplies the input. |
| `offset` | 0 | finite | Adds to the scaled input. |
| `solve` | none | `"focalLength"`, on `lens.zoom.position` only | Takes the channel's value as a focal length in mm and sets the zoom position at which the lens has that effective focal length. |

- A channel's value at a frame is written into the document at its path, and the document is then normalized. The moving groups of `lens.zoom` and `lens.focus`, the sensor plane of `sensor.z` `"auto"`, and the iris opening are solved from the values of the frame (`docs/schema/motion.md`).
- The field's own value in the document is the value of a rig whose channel is off, has no keys, or reads an input the host does not give.
- Before the first key a channel holds the first key's value, and after the last key the last key's.
- `"hold"` keeps the key's value until the next key. `"linear"` runs a straight line to the next key.
- `"smooth"` runs a cubic Hermite segment to the next key. The tangent at a key is the slope between the keys on either side of it, and 0 at the first and the last key.
- A path through a list (`lens.surfaces[3].thickness`) needs the list and the item in the document. A path to a field that is not a number is an error.
- Two channels cannot name the same path, and a channel cannot name a field of this section.

## Inputs

A host gives its inputs as numbers by name. These names are the camera values a host reads at the frame it renders.

| Name | Unit | Holds |
|---|---|---|
| `focalLength` | mm | The focal length of the host's camera. |
| `focusDistance` | mm | The focus distance of the host's camera. |
| `fNumber` | none | The f-number of the host's camera. |

- A session takes the inputs of the camera of the scene lights it is given (`lensed_scene_set_scene_lights`, `lensed_scene_add_scene_lights`): the camera's focal length, its focus distance times the stage's millimeters per unit, and its f-number, each when the camera authors it above 0.
- A Nuke Camera node behind the Scene input gives its `focal_point` and `fstop` knobs at the frame.
- A host may give inputs under other names, and inputs that take the place of the camera's. `lensed_scene_set_inputs` sets them in a session.
- The zoom position for a focal length is found by false position with the Illinois step (Dowell and Jarratt 1971) over positions 0 to 1, to 1e-9 mm, on the effective focal length at 550 nm of the prescription as `lens.zoom` moves it (`docs/schema/motion.md`); a focal length past the range's ends gives the nearer end.

## When the prescription is solved again

A session keeps the animated values written into its rig. Setting a frame or the inputs evaluates the channels, and the rig is normalized again only when a value differs from the ones it holds (`lensed_scene_set_frame`, `lensed_scene_set_inputs`).
