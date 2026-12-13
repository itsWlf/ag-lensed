# render

Sets the spectral sampling, the layers drawn, and the working space.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `wavelengths` | 9 | integer in [1, 256] (`MAX_WAVELENGTHS`) | Sets the number of spectral samples, spaced evenly over 400 to 700 nm. |
| `exposure` | 0 | finite, stops | Scales the primary, ghost, and pattern layers by `2^exposure`. |
| `primary` | true | boolean | Draws the primary layer. |
| `ghosts` | true | boolean | Draws the reflection ghosts. |
| `ghostScale` | 0.25 | [1/16, 1] | Sets the resolution of the ghost layer relative to the sensor. |
| `patternScale` | 1 | [1/16, 1] | Sets the resolution of the pattern layer relative to the sensor. |
| `flareOutput` | 1 | 1, 1/2, 1/4, 1/8 | Sets the resolution the ghost and pattern layers are drawn at, as a fraction of their own, before they are upsampled to it. |
| `plateEffectsOutput` | 1 | 1, 1/2, 1/4, 1/8 | Sets the resolution the relensed plate, the lens blur, and the depth of field are computed at before they are upsampled to the sensor's. |
| `outputFilter` | `hermite` | `hermite`, `cubic` | Selects the filter that upsamples a layer drawn at a reduced resolution. |
| `primarySource` | `none` | `none`, `emitters`, `relensed` | Selects what the primary layer shows on top of the plate layer. |
| `colorspace` | `rec709` | `rec709`, `acescg` | Selects the working space colors are accumulated and composited in. |
| `flareTint.enabled` | false | boolean | Switches the flare tint on. |
| `flareTint.color` | `[1, 1, 1]` | three numbers >= 0 | Multiplies the ghost and pattern layers where they are composited. |
| `waveImage` | false | boolean | Draws each source's direct image as its wave image in place of the direct path's meshes. |

`wavelengths`:

- Colors are integrated with the CIE 1931 2 degree observer to XYZ and converted to the working space.
- The `real` quality of the Draft panel draws at 13 or more (`realWavelengths`).

| Measurement, one source of radiance 300 at 12 degrees | 3 | 5 | 7 | 9 | 13 samples |
|---|---|---|---|---|---|
| Ghost layer sum, a 2x anamorphic 50mm, no culling | 902 | 616 | 415 | 461 | 456 |
| Ghost layer sum, `lenses/dgauss.50mm.json`, no culling | 141 | 50 | 51 | 46 | 45 |
| Frame time, double Gauss | | 9.4 ms | | 14.4 ms | 19.0 ms |
| Frame time, a 2x anamorphic 50mm | | 33.5 ms | | 49.1 ms | 65.1 ms |
| Frame time, 512 sources on a spiral (radiance 4), double Gauss | | 3.4 s | | 5.4 s | 7.6 s |
| Frame time, 512 sources, a 2x anamorphic 50mm | | 5.0 s | | 9.0 s | 13.0 s |

Frame times are from the browser engine at 1920 by 1280 with the lens rigs as saved. At the default culling, the ghost energy at 13 samples is 1.4 percent (a 2x anamorphic 50mm) and 2.1 percent (double Gauss) below that at 9, and 17 samples move it by under 1 percent more. Without culling, 5 samples overstate the ghost energy by 10 to 35 percent. The primary layer moves by a few percent over these counts.

Negative values:

- No layer the tracer draws holds a negative value.
- The color of a spectral band outside the working space is moved toward its luminance until no channel is negative before the weights are normalized (`spectralRGBWeights`). The band around 475 nm has a negative red component in Rec. 709.
- An emitter's spectrum (`rgbToSpectrumWeights`) is never negative: a color whose smooth three term spectrum would dip below 0 is mixed toward the non-negative least squares fit of its color over the samples (Lawson and Hanson 1974, Solving Least Squares Problems, chapter 23) by the least amount that lifts every sample to 0 or more.
- A pure Rec. 709 primary traced and integrated back has a largest channel error of 0.49, 0.14, 0.11, and 0.07 at 3, 5, 9, and 13 samples. At 9, red gains 0.11 blue. At 5, green gains 0.14 red.
- The sensor response clips its recorded values at 0. The difference layers `response`, `noise`, and `grain` are signed.

`colorspace`:

- `core/color.js` `spectrumToRGB`, `spectralRGBWeights`, `rgbToSpectrumWeights`, and `luminance` take the space as an optional trailing argument, default `rec709`.
- `acescg` uses `XYZ_TO_ACESCG` (AP1 primaries, D60 white, Academy S-2014-004) and `ACESCG_LUMA`, the Y row of the inverse matrix.
- The sidecar routes emitter and plate extraction (`host/py/lensed_host/sources.py` `working_space(rig)`, `to_working`, `luminance(rgb, working)`) and `color.py`'s OCIO conversion (`to_scene_linear`, `from_scene_linear`, with a `working` argument naming the OCIO color space, `Linear Rec.709 (sRGB)` or `ACEScg`) through this field.
- With `acescg` the engine (`host/web/gpu/`) applies the AP1 to Rec. 709 matrix before the sRGB encode of the composite display transform, and writes an `acescg` chromaticities header (the AP1 primaries and the D60 white point) on exports.
- The field does not change how `kernels/` accumulate light, only which primaries the accumulated values are expressed in.

`waveImage`:

- Each source's direct image is the diffraction pattern of a pupil built from rays traced through the prescription (`engine/lensed-core/src/wave.rs`), and the starburst draws the far field of that pupil's outline (starburst.md, With the wave image), so `starburst.gain`, `size`, `falloff`, and `fieldDependent` do not apply to it.
- The fast and normal draft qualities draw the direct path's meshes instead (`draft_rig` in `engine/lensed-pack/src/draft.rs`).
- `PackOptions::wave` turns it on for a pack as well.

`flareTint`:

- In the app the tint applies to the ghost layer (ghosts and barrel) and the pattern layer (starburst, glare, lens contamination, edge scatter) in `kernels/composite.wgsl` and in the sensor response sum (`kernels/response.wgsl`, `FlareTint::factor` in lensed-core `rig.rs`).
- In lensed-session it applies to the same six layers of the composite (`TINTED_LAYERS`).
- The primary layer, which holds bloom and halation, and the plate are not tinted. The exported layers other than the beauty frame are untinted.

`ghostScale` and `patternScale`:

- Ghosts render into `round(sensor.cols * ghostScale)` by `round(sensor.rows * ghostScale)` pixels and are upsampled bilinearly in the composite. The primary image renders at full resolution.
- The starburst, the glare, and the lens contamination patterns render into the pattern layer at `patternScale`. The composite and the sensor response read it at any size, the playback cache keeps each post layer at the size it was drawn at (`docs/RENDERING.md`, Sequence playback), and exports write the starburst and glare layers at it.
- The pattern layer carries the ghost layer's pre-scale on the float16 path, takes the ghost view gain in the composite, readback, and sensor response, is multiplied by the sensor dust gain map, and is not read by bloom or halation.
- The `fast` quality of the Draft panel uses `patternScale` 0.25.

| `patternScale`, 512 sources on `lenses/dgauss.50mm.json`, starburst, glare, and contamination on, browser | 1 | 0.5 | 0.25 |
|---|---|---|---|
| Frame time | 1155 ms | 357 ms | 170 ms |
| Glare energy | exact | exact | exact |
| Starburst energy at `size` 40 | | 9 percent high | 38 percent high |

The pattern energy stays within 3 percent over these scales.

`flareOutput`, `plateEffectsOutput`, and `outputFilter`:

- The rig panel's Render group and the plugins' Render section show them as Flare output and Plate effects output, with the options Full, 1/2, 1/4, and 1/8. `outputFilter` has no control.
- The ghost layer (the reflection ghosts and the wall paths) and the pattern layer (starburst, glare, lens contamination, edge scatter) are drawn at `ghostScale` and `patternScale` of `round(sensor.cols * flareOutput)` by `round(sensor.rows * flareOutput)`, each step rounded and at least 1, and upsampled to their own sizes after the edge scatter stage.
- The ghost meshes take one pixel of the drawn ghost layer as their footprint and for the grid of `ghosts.cellPixels`, and the starburst, glare, contamination, and edge scatter tables are built for the drawn pattern layer.
- While the plate is relensed (`primarySource` `relensed`), blurred (`lensBlur.enabled`), or drawn through the depth of field (`depthOfField.enabled`), the plate stage, the lens blur, and the depth of field draw at `round(sensor.cols * plateEffectsOutput)` by `round(sensor.rows * plateEffectsOutput)`, and the layer that takes them is upsampled to the sensor size before the direct path's disks are added. With none of them on, the plate is drawn at the sensor size.
- The lens blur atlas, the relensing maps (half the plate effects' size, as at the sensor size), and the depth of field frame are built for the plate effects' size. Their pixel settings (`lensBlur.maxRadiusPx`, the `depthOfField` fields in pixels) are read in its pixels, as in draft.
- The primary layer (the direct path's disks and the wave images), bloom, halation, the sensor dust, and the sensor response (noise and grain) are computed at the sensor size at any setting, from the upsampled layers.
- Source extraction reads the plate at its own size at any setting.
- At 1 a layer is drawn at its own size and nothing is upsampled.
- Implemented in `engine/lensed-core/src/resample.rs` and `core/resample.js` (sizes and the CPU reference of the filter), `engine/lensed-gpu/src/stages/resample.rs` and `kernels/resample.wgsl` (the upsampling), and `engine/lensed-gpu/src/engine.rs` (which textures are drawn reduced).

- The starburst is drawn at the drawn pattern size, so its energy follows that size as it follows `patternScale` (the `patternScale` table above); the ghost layer and the glare keep theirs.

Energy against Full, 1920 by 1080, a night plate with 14 small sources (radiance 200 to 2500), native engine, `cubic`, measured 2026-12-02:

| Lens, layer | 1/2 | 1/4 | 1/8 |
|---|---|---|---|
| `dgauss.50mm`, ghost layer | 0.9992 | 0.9960 | 0.9848 |
| `dgauss.50mm`, starburst | 1.0442 | 1.0343 | 0.8379 |
| `dgauss.50mm`, glare | 1.0000 | 0.9999 | 1.0010 |
| `masterprime-2004.50mm`, ghost layer | 0.9999 | 0.9988 | 0.9941 |
| `masterprime-2004.50mm`, starburst | 1.0351 | 1.0231 | 0.8005 |
| `masterprime-2004.50mm`, glare | 1.0000 | 1.0000 | 1.0004 |

Relensed and lens blurred plate (the primary layer of an export) against Full on a detailed plate: 1.0007, 1.0027, and 0.9948 (`dgauss.50mm`), 1.0005, 1.0024, and 0.9938 (`masterprime-2004.50mm`) at 1/2, 1/4, and 1/8.

`hermite`, the default:

- Each output pixel sums 4 by 4 pixels of the drawn layer with the filter's weights in x and y, centered at `(i + 0.5) * drawn / output - 0.5`, reading the nearest edge pixel past the edge.
- The cubic Hermite with zero end slopes, `2|x|^3 - 3x^2 + 1` for `|x|` below 1 and 0 beyond: the filter of Mitchell and Netravali with B = 0 and C = 0.
- It interpolates: an output pixel centered on a drawn pixel takes its value. Its weights are never negative and sum to 1 at every offset: a uniform layer stays uniform, no value becomes negative, and at an integer factor every pixel two or more pixels from the edge keeps its total.
- Foundry's documentation of the Nuke filters names Cubic as the default with "some smoothing" and gives no kernel, so whether it is this filter is not established here.

`cubic`:

- The cubic B-spline, the filter of Mitchell and Netravali with B = 1 and C = 0 (Mitchell and Netravali, "Reconstruction Filters in Computer Graphics", SIGGRAPH 1988).
- Its weights are never negative and sum to 1 at every offset, with the properties listed for `hermite`. It smooths and does not interpolate.

Relative change of the mean from the drawn layer to the upsampled one, CPU reference (`tests/outputscale.test.js`), layers of values in [0, 1] with 3 percent of them at up to 1000:

| Filter, layer | factor 2 | factor 4 | factor 8 |
|---|---|---|---|
| `hermite`, 40 by 24, light two or more pixels from the edge | 2.4e-9 | -1.1e-10 | -4.1e-10 |
| `hermite`, 240 by 135, light over the whole layer | 3.9e-11 | -5.0e-11 | 3.1e-11 |
| `cubic`, 40 by 24, light two or more pixels from the edge | -1.9e-10 | 5.5e-11 | 1.9e-10 |
| `cubic`, 240 by 135, light over the whole layer | 1.7e-6 | 7.8e-7 | -1.5e-5 |

Plate layer and `primarySource`:

- The loaded plate is its own layer, a linear float texture at its own resolution stretched over the sensor as `core/sources.js` maps plate pixels. Each sensor pixel takes the mean of bilinear samples over its footprint.
- The viewport composites the plate with its own view gain and on or off state (`host/web/panes/layers.js`), never `render.exposure`.
- `none` draws nothing in the primary layer beyond emitters without plate pixels.
- `relensed` draws the plate warped through the lens: per channel, the chromatic distort STMap at 650, 550, or 450 nm (STMaps) gives the ideal pixel each lensed pixel shows. The maps are computed at half the sensor resolution and interpolated. Vignetting is not applied.
- In `relensed` the viewport, readback, and playback draw the relensed plate into the plate layer in place of the unlensed plate. An export draws it into the primary layer, and its `plate` layer is the unlensed plate.
- `emitters` draws every emitter as a disk through the direct path.
- In `none` and `relensed`, emitters from the plate (`pixelCount` above 0, or carried by the tracker) draw no disk. Emitters without plate pixels (the manual test emitter, USD lights) draw their disk in every mode. With no plate loaded every mode draws all disks.
- Ghosts, starburst, glare, and halation are drawn per emitter in every mode.
- Bloom and halation threshold the sum of the plate layer and the primary layer, whatever the viewport's plate toggle is.
- Implemented in `host/web/gpu/plate.js` and `kernels/plate.wgsl`.
