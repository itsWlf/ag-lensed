# lens.barrel

Derives the wall list for the whole lens from the semi diameters and a clearance. Optional, absent by default.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the walls on. |
| `gain` | 1 | >= 0 | Scales the barrel layer, which holds every wall path. |
| `clearanceMm` | 1 | > 0 | Sets the distance from the larger rim of a gap to its wall. |
| `reflectance` | 0.053 | [0, 1) | Sets `reflectance` of every derived wall. |
| `roughnessNm` | 55 | >= 0 | Sets `roughnessNm` of every derived wall. |
| `finish` | `none` | `none`, `ground`, `inked`, `anodized` | Sets `finish` of every derived wall. |
| `wavinessRad`, `wavinessMm`, `grooveMm`, `grooveDepthUm`, `grooveOrders` | 0, 2, 0.1, 0, 6 | as `lens.walls` | Set the wall surface of every derived wall. |
| `seed` | 1 | integer in [0, 2^31 - 1] | Seeds the waviness. Wall n takes the seed plus n. |
| `throat` | see `lens.barrel.throat` | object | Holds the mount throat's own fields. |

The defaults are `BARREL_DEFAULTS` in `core/rig.js`.

- While `enabled` is true and the rig has no `lens.walls` list, `normalizeRig` sets the normalized lens's `lens.walls` to the derived walls (`barrelWalls`). The native engine derives the same walls from the same document.
- Each air gap between two surfaces (the sensor stack plates included) gets one wall. Its radius is the larger semi diameter of the two plus `clearanceMm`.
- The wall runs from the rim of the first surface to the rim of the second, each rim at its vertex z plus its sag at the semi diameter in the y z plane, clamped to the gap's vertex planes.
- Lengths are written to 1e-4 mm, starts rounded up and ends rounded down. A gap whose rims leave no length gets no wall.
- The mount throat runs from the rim of the last surface to the sensor plane. Its radius is the larger of the last semi diameter and the frame's half diagonal, plus `clearanceMm`.
- The derived walls are checked as an explicit list is.
- The derived walls are part of the normalized lens and join every key the walls join: the field probe geometry and lens buffer keys of the browser engine and the playback cache keys.
- The wall paths (`"w-n"` and its groove orders, `isWallGhostId` in `core/ghosts.js`) take `gain` on top of their `ghosts.overrides` gain (`barrelGain` in `core/rig.js`, `Lens::barrel_gain` in lensed-core). A wall list with no `lens.barrel` draws at gain 1.
- The wall paths are drawn whenever the lens has walls. `render.ghosts` switches the reflection ghosts alone.
- In a frame the wall paths share the ghost layer with the reflection ghosts. An export (`renderLayers`, lensed-gpu `read_layers`) draws them into the `barrel` layer, and the `ghosts` layer then holds the reflection ghosts alone.
- The playback cache keeps the wall paths in its ghosts layer, and `lens.barrel.gain` joins that layer's key.
- `clearanceMm` 1 is an assumption.

Measured wall path light against `clearanceMm`:

| Lens | Result |
|---|---|
| Double Gauss | No wall path light reaches the frame at 0.8 mm and above. From 0.7 mm down it does, up to 0.12 of a far source's direct light at 0.25 mm and below. |
| Master Prime 50, a 2x anamorphic 50mm | No wall path light reaches the frame down to 0.01 mm. |
| Nikon E 135 at (12, 5) degrees; Planar 85, Speed Panchro 50, Zoom Nikkor 80 at the startup emitter | At 0.25 mm the wall paths carry 18 to 2000 times the ghost energy without the barrel. |

## lens.barrel.throat

Gives the mount throat, the wall from the last surface to the sensor, its own fields.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | false | boolean | Makes the throat take these fields in place of the barrel's. |
| `clearanceMm` | 1 | > 0 | Sets the throat's clearance. |
| `reflectance` | 0.053 | [0, 1) | Sets the throat's reflectance. |
| `roughnessNm` | 55 | >= 0 | Sets the throat's roughness. |
| `finish` | `none` | `none`, `ground`, `inked`, `anodized` | Sets the throat's finish. |
| `wavinessRad`, `wavinessMm`, `grooveMm`, `grooveDepthUm`, `grooveOrders` | 0, 2, 0.1, 0, 6 | as `lens.walls` | Set the throat's wall surface. |

- The fields are `THROAT_FIELDS` and the defaults `THROAT_DEFAULTS` in `core/rig.js`. Normalization fills them.
- With `enabled` true the throat's radius is the larger of the last semi diameter and the frame's half diagonal, plus `throat.clearanceMm`.
- The throat's seed is the barrel's seed plus its index.
- Presets leave the throat as the rig has it, and `barrelPresetOf` does not read it.
- The Nuke node's Mount throat section and the rig panel's throat switch fill each field the throat does not set with the barrel's value when they turn it on.

## lens.barrel presets

Set the barrel's fields from a named look. `core/barrels.js`, the preset menu of the rig panel's Barrel and hood group, and Barrel preset on the Nuke node's Barrel and hood tab.

| Preset | Label | `clearanceMm` | `reflectance` | `roughnessNm` | Waviness (rad over mm) | Grooves (um at mm pitch) | `grooveOrders` |
|---|---|---|---|---|---|---|---|
| `off` | off | | | | | | |
| `blackened` | blackened modern | 1 | 0.02 | 80 | 0 over 2 | 0 at 0.1 | 6 |
| `anodized` | machined, anodized | 0.5 | 0.053 | 55 | 0.004 over 2 | 0.3 at 0.1 | 6 |
| `bare` | bare turned bore | 0.3 | 0.3 | 20 | 0.002 over 3 | 0.8 at 0.1 | 8 |
| `vintage` | vintage, worn | 0.3 | 0.1 | 40 | 0.02 over 1 | 0.4 at 0.1 | 6 |
| `rough` | rough cast | 0.3 | 0.08 | 40 | 0.08 over 0.8 | 0 at 0.1 | 6 |
| `sweetSpot` | sweet spot | 0.1 | 0.3 | 40 | 0.01 over 0.1 | 0.6 at 1 | 15 |

- A preset sets `enabled`, `clearanceMm`, `reflectance`, `roughnessNm`, and the surface fields (`BARREL_PRESET_FIELDS`). The seed and the finish stay as the rig has them.
- The menu reads `custom` when the fields match no preset (`barrelPresetOf`).
- Every value is an assumption chosen for its look, not a measured barrel.
