# lens.zoom and lens.focus

Move groups of the lens by setting the thickness of air gaps, so zoom and focus change the prescription that every stage traces. `engine/lensed-core/src/rig.rs` (`move_groups`).

Normalization sets the gaps before it lays out `vertexZ`. The surface list of a normalized rig holds the thicknesses of the state as set, and the lens section, the paraxial model, and every trace read that list.

## lens.zoom

Sets the air gaps of a zoom lens at a zoom position.

| Field | Default | Range | Does |
|---|---|---|---|
| `position` | 0 | [0, 1] | Sets the zoom position between the first and the last tabulated state. |
| `gaps` | none | list of at least one gap | Lists the air gaps that change with the zoom position. |
| `gaps[].surface` | none | index of a surface followed by air, before the last | Names the surface whose thickness is the gap. |
| `gaps[].values` | none | at least two thicknesses >= 0, in mm | Lists the gap at the tabulated states, at equal steps of `position`. |
| `compensator.grow` | none | a surface of `gaps` | Names the gap that takes the solved shift. |
| `compensator.shrink` | none | another surface of `gaps` | Names the gap that takes the opposite of the shift. |
| `shift` | derived | mm | Holds the solved shift of the compensator. |

- A gap's thickness is read linearly between its tabulated values.
- With a compensator, the thickness of `grow` takes a shift and that of `shrink` its opposite. The shift is solved so the image of an axial point at infinity, at 550 nm on the plane of `sensor.focusPlane` through the iris at that position's wide open f-number, lies as far behind the last surface as at position 0.
- A lens file lists the states its source tabulates. The Zoom-Nikkor of US 4,452,513 lists the two ends of its range.
- The zoom lenses of `lenses/patents/photo/` list the zoom states at infinity focus that their source tabulates, and have `sensor.z` `"auto"`. The Cooke Anamorphic/i zoom lists the five zoom positions of Table 1 of US 9,239,449 B2 at focus F1.
- The stop keeps its semi diameter at every zoom position, the one of the first state.

## lens.focus

Focuses by moving groups in place of the sensor plane.

| Field | Default | Range | Does |
|---|---|---|---|
| `gaps` | none | list of at least one gap | Lists the air gaps that change with the focus travel. |
| `gaps[].surface` | none | index of a surface followed by air, before the last | Names the surface whose thickness is the gap. |
| `gaps[].rate` | none | finite, not 0 | Sets the change of the gap per mm of travel. |
| `gaps[].rest` | derived | >= 0, mm | Holds the gap without travel, for a gap that `lens.zoom` does not set. |
| `travel` | derived | mm | Holds the solved travel. |
| `openFNumber` | derived | > 0 | Holds the wide open f-number of the prescription without travel. |
| `squeeze` | derived | > 0 | Holds the anamorphic squeeze of the prescription without travel (`lensSqueeze`), 1 for a spherical lens. |
| `clamp` | derived | `{requestedMm, closestMm}` | Holds the focus distance asked for and the closest focus, in mm, while the asked distance lies closer than the full travel reaches. |

- Each gap takes its thickness without travel plus `rate` times the travel.
- The travel is solved so the image of an axial point at `sensor.focusDistanceMm`, at 550 nm on the plane of `sensor.focusPlane` (`docs/schema/sensor.md`, Auto focus), lies on the sensor.
- With `sensor.z` `"auto"` the sensor lies as far behind the last surface as the image of infinity without travel, so the sensor stays in place while the groups move.
- A set `sensor.z` is a plane of the prescription as moved, measured from the first vertex.
- The travel runs from 0 to where a closing gap shuts.
- A focus distance closer than the full travel reaches renders at the closest focus: the full travel, `sensor.focusDistanceMm` set to the distance it focuses on, and `clamp` set (`closest_focus`, the Illinois form of regula falsi in inverse distance). The rig warnings list it as `sensor.focusDistanceMm: <asked> mm is closer than the closest focus; rendered at <closest> mm`.
- A rig normalized again keeps `clamp` while `sensor.focusDistanceMm` holds its `closestMm`, and drops it when the distance is in reach.
- Any other focus distance out of reach is an error.
- The shift and the travel are each found first for the paraxial image, as the root nearest the stored value: the search steps from it toward each end of the range in 400 steps, the last step ending on the end, and bisects the first change of sign (`motion_root` in `engine/lensed-core/src/rig.rs`).
- From that root, the root for the plane of `sensor.focusPlane` is the first change of sign met stepping outward to both sides at once in the same steps, refined by the Illinois form of regula falsi (Dowell and Jarratt 1971) (`nearest_root`). A stored value that already solves it is kept.
- A closing gap limits the travel where the edges of its two surfaces meet: its thickness plus the sag of the surface behind it less the sag of the surface in front, at the smaller of their semi diameters and the least over the x and y directions, stays at least 0 (`edge_offsets`). A focus distance past that renders at the closest focus.
- A lens without `lens.focus` focuses by its sensor plane (`docs/schema/sensor.md`).
- The 2x anamorphic files built on US 9,341,827 B2 (the patent's rig and the lookalikes made from designs on it) move item 2 of the patent's Table 1 toward the object: surfaces 2 and 3, gap 1 at rate -1 and gap 3 at rate 1, or surfaces 4 and 5 with gaps 3 and 5 for the Cineovision Anamorphic 25mm and Hawk V-Lite Vintage 74 Anamorphic 28mm lookalikes, whose front group has one element more. The ARRI Zeiss Master Anamorphic 100mm lookalike focuses by the sensor plane: its gap closes before 740 mm. The patent's Certificate of Correction tabulates these two gaps at three focus positions, the closest at 740 mm. The closest focus of each file is in Measured.

One gap with rate 1 in front of the moving group is a group that moves toward the object. Two gaps with rates 1 and -1 around a group move it between its neighbors. Rates in another ratio move two groups at different speeds.

## What follows the motion

| Quantity | Source |
|---|---|
| Focal length, pupils, back focal distance | The paraxial trace of the surface list as moved. |
| Iris opening | `iris.fNumber` applied to the wide open f-number of the prescription at its zoom position without focus travel, which normalization writes to `lens.focus.openFNumber`: the stop keeps its opening while the lens focuses, and takes the opening of each zoom position (`docs/schema/iris.md`). |
| Sensor height of a frame | `lens.squeeze`, else the squeeze of the prescription at its zoom position without focus travel, `lens.focus.squeeze` (`docs/schema/sensor.md`, lens.squeeze). |
| Walls of `lens.barrel` | Rebuilt from the surface list as moved. |
| Walls of `lens.walls` | Kept at their own `zStartMm` and `zEndMm`. |

| Check | Measured |
|---|---|
| Zoom-Nikkor, position 1, solved d11 against the patent's 1.366 mm | 1.337 mm |
| Zoom-Nikkor, position 1, solved d14 against the patent's 6.198 mm | 6.227 mm |
| Zoom-Nikkor, position 1, focal length against the patent's 195.2 mm | 195.26 mm |
| Cooke Anamorphic/i zoom, positions 0 to 1, y section focal length against Table 1 (40.01 to 125.01 mm) | within 0.13 percent |
| Zoom lenses of `lenses/patents/photo/`, every tabulated state, focal length at the d line against the source | within 0.91 percent, except WO 2019/131992 Example 1 at 1.12 and 2.38 percent |
| US 9,341,827 B2, object 1588 mm (F2), travel of item 2 against the patent's 10.215 mm | 10.27 mm |
| US 9,341,827 B2, object 740 mm (F3), travel of item 2 against the patent's 20.261 mm | 20.62 mm |
| US 9,341,827 B2, F2 and F3, eflY and eflX at the d line against Table 2 (41.13, 20.59; 39.94, 19.81 mm) | within 0.5 percent |
| Files of US 9,341,827 B2 above, infinity to 740 mm (800 mm for the 75mm lookalikes), distance between the 550 nm paraxial images of the x z and y z sections | at most 0.115 mm; the sensor plane alone gives 0.58 to 4.37 mm at the closest distance |
| Closest focus distance, where the edges meet: US 9,341,827 B2; Kowa 40, 50mm; Elite MK4 40mm; Cooke Special Flare 50mm | 441; 429, 520; 429; 488 mm |
