# lensBlur

Applies the in focus blur of the direct path to the relensed plate before the sensor stage. The blur is a point spread function that varies over the field.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the pass on. |
| `mix` | 1 | [0, 1] | Blends the result as `(1 - mix) * source + mix * blurred`. |
| `fieldSamples` | `[9, 7]` | two integers in [2, 33] | Sets the columns and rows of field nodes over the sensor. |
| `pupilSamples` | 64 | integer in [8, 512] | Sets the rays per axis of the pupil grid of each node. |
| `maxRadiusPx` | 16 | integer in [0, 22] | Caps the kernel radius in pixels. |
| `diffraction` | true | boolean | Convolves each spot with an Airy pattern. |
| `edge` | `"repeat"` | `"black"`, `"repeat"` | Sets what the pass reads outside the frame: nothing, or the nearest edge pixel. |

Implemented in `core/psf.js` (`buildPsfAtlas`, and `applyPsf`, the CPU reference), `kernels/psf.wgsl`, `engine/lensed-pack/src/stages/lens_blur.rs`, and `engine/lensed-gpu/src/stages/lens_blur.rs`.

- The first and last field nodes lie on the frame edges.
- At each node the 550 nm chief ray landing on the node is traced backward to its scene direction (`chiefRayFromSensor` in `core/stmap.js`).
- A `pupilSamples` by `pupilSamples` grid of rays from the object point on the plane `z = -sensor.focusDistanceMm` (a parallel beam at 1e15 mm or more) is traced through the direct path to `sensor.z` at each `render.wavelengths` sample.
- The ray grid covers the bounding box of the aims whose linearized stop hit lies within 1.1 times the iris outline and grows by 1.5 when a surviving ray reaches its border.
- A ray survives when it passes every semi diameter and its stop hit lies inside `irisEdgeRadius` of `core/starburst.js`.
- Each ray carries the flux of its aim cell (equal for a parallel beam, `dz / r^3` for a point source). Fresnel factors are not applied.
- Channel c is binned relative to the chief ray of the node direction at its STMap wavelength (650, 550, 450 nm), traced without clipping. Distortion and lateral color between channels stay with the relensed plate.
- Each wavelength spot is normalized to 1 and the channels are summed with the weights of `spectralRGBWeights`. Negative texels are set to 0 and each channel is normalized to 1. Vignetting stays with the plate.
- Rays are added bilinearly to the kernel texels around their offset in sensor pixels, which is the spot convolved with the pixel box twice.
- With `diffraction` each spot is convolved with the Airy pattern of the ellipse that has the second moments of the image space direction cosines of its rays (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.4.2), cut at the fourth dark ring and averaged over 4 by 4 points per texel. J1 follows Abramowitz and Stegun 9.4.4 and 9.4.6. The iris polygon's diffraction is the starburst's.
- The kernel radius is the largest ray offset plus the Airy support, at most `maxRadiusPx`. (2 R + 1)^2 taps must fit the 2048 texel depth of a 3D texture. Light beyond the radius is dropped and the kernel normalized again.
- A lens whose cylinders and biconics all have axes at multiples of pi / 2 is mirror symmetric in x and y. When the iris outline is mirror symmetric across an axis as well, the nodes on one side are mirrored and not traced.
- A node without a chief ray or surviving rays takes the kernel of the nearest valid node.
- The pass is a scatter written as a gather: each source pixel spreads its light with the bilinear interpolation of the four node kernels around it (interpolated PSF fields: Nagy and O'Leary 1998, SIAM J. Sci. Comput. 19(4), 1063). It conserves energy apart from light that leaves the frame.
- Outside the frame, `edge` `"black"` reads nothing and `"repeat"` reads the nearest edge pixel, with its value and its kernel. Light that leaves the frame is lost with either edge.
- Depth of field is not modeled. Every pixel is taken to lie on the focus plane.
