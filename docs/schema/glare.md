# glare

Draws veiling glare: a halo per emitter plus a uniform veil, into a glare layer at sensor resolution that is added to the pattern layer.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | true | boolean | Switches the glare on. |
| `gain` | 1.0 | finite | Scales the halo and the veil. |
| `fraction` | 0.002 | [0, 1] | Sets the share of the emitter's energy inside the halo's support. |
| `exponent` | 2.5 | > 0 | Sets the exponent n of the halo profile. |
| `thetaZero` | 0.05 | > 0, degrees | Sets the core angle theta0 of the halo profile. |
| `veil` | 0.00025 | [0, 1] | Sets the fraction of the summed energy of all emitters, in or out of frame, spread evenly over the sensor. |

Implemented in `core/glare.js`, `kernels/glare.wgsl`, `engine/lensed-pack/src/stages/glare.rs`, and `engine/lensed-gpu/src/stages/glare.rs`.

- The halo profile is `1 / (theta^2 + theta0^2)^(n / 2)` (a Moffat profile, Moffat 1969, A&A 3, 455; power law PSF wings from scattering: Racine 1996, PASP 108, 699; camera veiling glare: Talvala et al. 2007, ACM TOG 26(3)), with `theta = atan(r / efl)` for a sensor distance r.
- `exponent` is 2 to 3 for clean modern lenses and lower for old or dirty ones.
- The halo is centered on the direct path image (`chiefRayImage` in `core/starburst.js`, `chief_ray_image` in lensed-pack), as the starburst and the halation.
- `chiefRayImage` returns the hit of the ray through the stop center, found by Newton iteration on its entrance pupil crossing. When the rims cut that ray while the rest of the beam passes, it returns the throughput weighted centroid of the rays of a 32 by 32 grid over twice the entrance pupil radius that reach the sensor, with their mean throughput. When no ray of the direct path reaches the sensor, the halo is centered on the image at the image scale for a source at `sources.assumedDistanceMm` (across d.x / d.z, down d.y / d.z, `imageScale` in `core/sources.js`).
- The manual source is placed through the same image: the rig panel's drag gives the direction whose direct path image lands on the pixel (`imageDirection`, Newton iteration on the direction's slopes from the pinhole guess), to under 0.001 pixel wherever a direct image exists.
- A host's manual source takes the same direction: `add_manual_source` in lensed-session uses `image_direction` in lensed-pack, the port of `imageDirection`, and a host link converts its pixel with `imageDirection` and back with `chiefRayImage` (`hostManualFromPixels` and `hostManualToPixels`, `docs/SCENE.md`).
- The halo's support is a disk of radius equal to the sensor diagonal, with a raised cosine window over the outer quarter. It is normalized to hold `fraction` of the emitter's energy `L * omega * cos(theta) * efl^2` times the share its direct path delivers (`direct_share_at` in lensed-pack, the share the disk is drawn with). A plate source while the plate is the primary image takes its whole energy, which was taken from the plate after the lens. The veil takes the energy entering the lens, which includes the light the rims and the iris stop.
- With lens contamination the halos and the veil carry the share of the light the contamination screen lets through, specular and scattered (`Shares::transmitted`, `transmittedShare` in `core/contamination.js`).
- The part outside the frame is lost, and the kernel is not renormalized to the visible part.
- The kernel is convolved with a Gaussian of half a glare layer pixel, and pixel center samples sum to `fraction`.
- The disks drawn for emitters are reduced by the scattered share (`drawnPrimaryGain`, see `starburst`). The plate is not.
