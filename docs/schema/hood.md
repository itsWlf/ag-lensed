# lens.hood

Places an absorbing lens hood in front of the first surface. Optional, absent by default.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the hood on. |
| `lengthMm` | 50 | > 0 | Sets the distance from the first surface vertex to the hood's front opening. |
| `openingRadiusMm` | `"auto"` | `"auto"` or > 0 | Sets the radius of the front opening. |
| `marginDeg` | 2 | [0, 45) | Sets the angle the `"auto"` opening clears beyond the frame corner's field. |

The defaults are `HOOD_DEFAULTS` in `core/rig.js`, assumptions and not a measured hood.

- While enabled, `normalizeRig` attaches `lens.hoodAperture` (not enumerable; `hood_aperture` in lensed-core): the opening's z and radius, and the entrance pupil's z and radius at the rig's f-number.
- The opening is at z = the first surface's vertex z minus `lengthMm`.
- The `"auto"` radius is the first surface's semi diameter plus `lengthMm` tan(theta + `marginDeg`), with tan(theta) = hypot(half width / abs(eflX), half height / abs(efl)), paraxial at 550 nm.
- The trace cuts every ray outside the opening: `core/trace.js` before the first encounter; `trace.wgsl`, with `clip` false, puts the radius over the opening radius into `relRadius`; lensed-core `trace_sequence`.
- The layers that are not traced take the share of each emitter's light the hood passes (`hoodPassFraction`): among the rays of a 32 by 32 grid (`HOOD_PASS_SAMPLES`) over the entrance pupil disk that cross the first surface's vertex plane inside its semi diameter, the share that also crosses the opening inside its radius. When no ray reaches the rim, it is the share of the whole grid that crosses the opening.
- The stage context's emitters carry that share as a factor on their radiance (`hoodScaledEmitters`; lensed-pack `stages_with`) for the glare, the starburst, the lens contamination, and the halation.
- The edge scatter, the field dependent starburst, and the wave image (lensed_core::wave, which takes the hood's opening as one of its apertures) trace through the hood and take the emitters unscaled.
- In `LensInfo` (`kernels/trace.wgsl`) words 20 and 21 hold the opening's z and radius, a radius of 0 for no hood. The packed scene format is version 5 (`PACKED_VERSION`).
- The opening joins the browser engine's probe and lens buffer keys and travels to the probe workers with the other non enumerable fields.

Measured on the Nikon E 135 with the auto hood (the frame corner is at 9.1 degrees):

| Source | Result |
|---|---|
| 1 to 10 degrees off axis | pass share 1 |
| 15 degrees | pass share 0.90 |
| 20 degrees | pass share 0.64 |
| 30 degrees and beyond | pass share 0 |
| (20, 5) degrees, `anodized` barrel at 0.25 mm | the frame's sum falls by 39 percent |
| (8, 4) degrees, same barrel | the frame's sum does not change |
