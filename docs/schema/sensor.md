# sensor

Describes the sensor, the plates in front of it, and how it records light.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `width` | 36 | > 0 | Sets the sensor width in mm. |
| `height` | 24 | > 0 | Sets the sensor height in mm. |
| `cols` | 1920 | integer >= 1 | Sets the frame width in pixels. |
| `rows` | 1280 | integer >= 1 | Sets the frame height in pixels. |
| `z` | `"auto"` | `"auto"` or finite | Sets the sensor plane z in mm. `"auto"` focuses at `focusDistanceMm` at 550 nm on the plane of `focusPlane`. |
| `focusDistanceMm` | 1e9 | > 0 | Sets the focus distance from the first surface vertex. |
| `focusPlane` | `"best"` | `"best"`, `"paraxial"` | Sets the plane `"auto"` focuses on: least RMS spot through the iris, or the paraxial image. |
| `reflectance` | 0.04 | [0, 1] | Sets the reflectance of the sensor behind its filters, flat over wavelength and angle. |

## Auto focus

`sensor.z` `"auto"` places the sensor on the image of an axial point at `focusDistanceMm`, at 550 nm (`normalize_rig_value` in lensed-core `rig.rs`).

- `"best"`: the plane of least RMS spot radius (`best_focus_z` in lensed-core `sensor.rs`, `bestFocusZ` in `core/sensor.js` with the stop wide open).
- The rays leave the point over the region the lens passes, found by bisection along x and along y, aimed at the cell centers inside the unit disc of a 32 by 32 grid scaled to that region. Each carries its cell's solid angle, or an equal share for a point at infinity.
- Each ray passes every semi diameter and the iris at the rig's f-number (its scale, rotation, and roundness, or those of the iris mechanism), as the trace applies them.
- Behind the last surface each ray is a line x = a + b z, so the spot variance is quadratic in z and its least lies at z = -(Cov(a_x, b_x) + Cov(a_y, b_y)) / (Var(b_x) + Var(b_y)).
- `"paraxial"`: the paraxial image of the y z section (`focusZ` in `core/sensor.js`).
- The two differ by the longitudinal spherical aberration of the lens at the rig's iris. The image scale of a source (`image_scale`) follows the sensor's distance from the paraxial image.

| Lens, focus, f-number | Best minus paraxial | Kernel radius at the focus distance, paraxial | Kernel radius, best |
|---|---|---|---|
| ARRI/Zeiss Master Prime 50mm, 355 mm, f/1.3 | -0.246 mm | 8.9 px | 3.4 px |
| ARRI/Zeiss Master Prime 50mm, 5936 mm, f/1.3 | -0.008 mm | 0.6 px | 0.6 px |
| A 50 mm lookalike lens outside the public library, 389 mm, f/1.415 | -0.518 mm | 16.0 px | 3.0 px |
| Canon Sumire 85mm lookalike, 470 mm, f/1.226 | -0.652 mm | 20.1 px | 6.7 px |
| Canon Sumire 85mm lookalike, 470 mm, f/4 | -0.085 mm | 0.7 px | 0.2 px |

The kernel radius is sqrt(2) times the RMS spot radius on the sensor of the axial point at the focus distance, 550 nm, 20.955 mm wide frame of 1920 pixels, with the CPU tracer, 2026-12-08.

- Pixels are square on the sensor when `height = width * rows / cols`. Every layer maps sensor millimeters to pixels on each axis separately.
- A loaded plate, or a host's frame (`lensed_scene_set_sensor_size`), sets `cols` and `rows` to its resolution and `height` through `frameSensorHeight` (`core/sensor.js`, `frame_sensor_height` in lensed-core): square pixels for a squeezed plate or no plate, and `height = width * rows / cols * squeeze` for a desqueezed plate (`sources.plateSqueeze`).
- In the app, an edit of `width` under a loaded plate sets `height` the same way (`followPlateWidth` in `host/web/app.js`).
- The squeeze is the lens's nominal squeeze (`nominalSqueeze`, lens.squeeze).
- The height does not change with `focusDistanceMm`.
- Bloom and halation radii (`radiusPx`) are counted in frame pixels on both axes.
- `reflectance` 0.04 is the normal incidence Fresnel reflectance `((n - 1) / (n + 1))^2` of uncoated glass of index 1.5 (Born and Wolf, Principles of Optics, section 1.5).
- The sensor plane is a flat mirror at `sensor.z` for ghost paths (`ghosts.overrides`). It has no edge unless `sensor.activeArea` is on.
- `normalizeRig` attaches `lens.sensorPlane = {z, reflectance, irCut, activeArea}`, a non enumerable property that never serializes into a rig document.

## lens.squeeze

Gives the squeeze the lens is sold and desqueezed at.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `lens.squeeze` | absent | > 0 | Gives the squeeze the plate is desqueezed at; absent, the traced squeeze applies. |

- The nominal squeeze (`nominalSqueeze` in `core/sensor.js`, `nominal_squeeze` in lensed-core) is `lens.squeeze` when the rig has it.
- Without it, the nominal squeeze is `lens.focus.squeeze`, the squeeze of the prescription at its zoom position without focus travel (`docs/schema/motion.md`), or `lensSqueeze(lens)` for a lens without `lens.focus`.
- `lensSqueeze` is abs(eflY / eflX) at 587.56 nm, 1 when the sections agree within 1e-3.
- The nominal squeeze sets the sensor height of a desqueezed plate or a host's frame, the sensor width of a physical camera fit (`docs/schema/camera.md`), and the viewer's desqueeze.
- The trace, the depth of field's plate camera (`plateSqueeze` of `engine/lensed-pack/src/stages/depth_of_field.rs`), and the focus pick (`core/focuspick.js`) take the traced squeeze of the prescription.
- Every anamorphic lens of `lenses/` states it, except three patent examples whose nearest standard squeeze is not clear (`docs/LENSES.md`).

## sensor.irCut

Places a dichroic IR cut filter at the sensor plane.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the filter on. |
| `edgeNm` | 650 | > 0 | Sets the wavelength at which the filter reflects half its maximum. |
| `widthNm` | 10 | > 0 | Sets the width of the edge. |
| `reflectance` | 0.9 | [0, 1] | Sets the maximum reflectance. |

- `Rir = reflectance / (1 + exp(-(lambda - edgeNm) / widthNm))`, rising from 10 to 90 percent of its maximum over 4.39 `widthNm`.
- The sensor plane reflects `Rir + (1 - Rir)^2 * sensor.reflectance` (`sensorReflectance` in `core/trace.js`): the filter's reflection plus the sensor's seen through the filter twice, added incoherently. Bounces between the two are not modeled.
- The edge, width, and reflectance are estimates.
- Measured on a 2x anamorphic 100mm with the filter on: the red energy in the lower right corner, where the sensor ghosts s-24 and s-26 land, rises from 2851 to 7226 (render units), and the sensor ghost s-8 forms a red horizontal line.

## sensor.stack

Lists flat plates in front of the sensor, scene side first: cover glass, IR cut filter, optical low pass filter. At most `SENSOR_STACK_MAX_PLATES` (8).

| Field | New plate (`defaultPlate`) | Range or values | Does |
|---|---|---|---|
| `thicknessMm` | 1 | > 0, required | Sets the plate thickness. |
| `glass` | `"N-BK7"` | any `surface.glass` value but air, required | Sets the plate's glass. |
| `coating` | `{"type": "none"}` | any `surface.coating` value | Sets the coating of both faces. |
| `gapMm` | 0.5 | >= 0, required | Sets the air gap behind the plate, to the next plate or the sensor. |
| `semiDiameterMm` | null | > 0, or null for half the sensor diagonal | Sets the semi diameter of both faces. |

- `normalizeRig` lays the plates out from the sensor toward the lens (`stack_surfaces` in lensed-core `rig.rs`): the last plate's back face lies its gap in front of `sensor.z`, and each plate's back face its gap in front of the next plate's front face.
- Each plate becomes two flat surfaces appended to `lens.surfaces`, its front face (the plate's glass after it) and its back face (air after it), each marked `plate` with the plate's index.
- The last lens surface's `thickness` in the normalized lens is the distance to the first plate. The rig document keeps its own.
- Normalizing a normalized rig drops the marked surfaces and lays them out again.
- The plates are refracting surfaces in every engine. The sensor plane's encounter index is the surface count with the plates, and the enumerator pairs the plate faces like any surface (`i-j` and `s-i` ghosts).
- On the double Gauss, whose surfaces are 0 to 10, a two plate stack adds faces 11 to 14, the ghosts `i-j` with j from 11 to 14, and `s-11` to `s-14`.
- With `sensor.z` `"auto"` the focus includes the plates: the focus is found with the plates laid out in front of the lens's own focus and then once more in front of that focus, on the plane of `focusPlane`. A plane parallel plate of thickness t and index n moves the paraxial image by `t (1 - 1 / n)`.
- A stack that does not fit between the last lens vertex and the sensor is an error naming both lengths.
- The contamination's rear element is the last lens surface, not a plate.
- The values of a new plate are assumptions, not measurements.

| Camera | Stack thickness | Source |
|---|---|---|
| Leica M bodies (the UV and IR cut filter is fused to the sensor) | about 0.8 mm in total | |
| Panasonic S1R | about 1.45 mm of two removable UV and IR cut glasses over a bonded clear sensor window of about 0.8 to 1 mm, about 2.4 mm in total | Kolari Vision, "The Panasonic S1R disassembly and teardown"; Lloyd Chambers, "Sensor cover glass thickness for various cameras", diglloyd.com, 2021 |
| Nikon Z7 | about 2.1 mm | Chambers 2021 |
| Nikon D850 | about 2.5 mm | Chambers 2021 |
| ARRI FSND filters | one thickness, compensated by a shim of a third of the glass thickness | Film and Digital Times, "ARRI Alexa Internal Filter Module", 2013 |

## sensor.activeArea

Limits the part of the sensor plane that reflects to a rectangle.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches the edge on. |
| `widthMm` | null | > 0, or null for `sensor.width` | Sets the rectangle's width. |
| `heightMm` | null | > 0, or null for `sensor.height` | Sets the rectangle's height. |
| `offsetXMm`, `offsetYMm` | 0 | finite | Set the rectangle's center. |

- With it on, light that lands outside the rectangle at a sensor reflection dies there, and the rim loss ledger counts it at the sensor plane.
- `normalizeRig` attaches it as `lens.sensorPlane.activeArea`, `{halfWidth, halfHeight, x, y}` or null (`activeArea` in `core/rig.js`).
- In `kernels/trace.wgsl` it is words 12 to 15 of `LensInfo` (half width, half height, center x and y; half width 0 for no edge). With clipping on a ray outside it dies. Without clipping its relative size `max(abs(x - cx) / hw, abs(y - cy) / hh)` joins `relRadius`.
- The direct path ends at the sensor plane and is not cut by it.

Measured on a 2x anamorphic 50 mm lens outside the public library with a two plate stack (1.45 mm and 0.8 mm of N-BK7, gaps of 0.5 mm, both faces `broadband-modern`), one source of radiance 300, ghosts only:

| Case | Result |
|---|---|
| Source at 12 degrees, with the plates against without | ghost layer 1222 to 1312 (7.4 percent), peak 3.1 times, paths 378 to 496, frame 85 to 112 ms (1.3x) |
| The same with uncoated plates | 4.8 times the ghost energy, 219 times the peak |
| Source at 20 degrees, active area at the sensor's size, with the plates | removes 0.03 percent of the ghost layer |
| The same without the plates | removes 0.002 percent of the ghost layer |

## sensor.bloom

Spreads the excess of bright pixels of the light that reaches the sensor, as charge spill and filter stack scatter.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | true | boolean | Switches bloom on. |
| `gain` | 0.02 | >= 0 | Scales the bloom layer. |
| `radiusPx` | 3 | > 0 | Sets three core scales at the threshold, in sensor pixels. |
| `threshold` | 1.0 | >= 0 | Sets the pixel value above which light is spread. |
| `tailFraction` | 0.3 | [0, 1] | Sets the share f of the power law tail. |
| `tailExponent` | 3 | > 2 | Sets the exponent n of the tail. |

- Per pixel and channel the excess `e = max(0, v - threshold)` of the light on the sensor is spread with a point spread function that integrates to 1. The bloom layer integrates to `gain` times the summed excess.
- The light on the sensor is the primary layer (the plate, the relensed plate, or the emitter disks, `render.primarySource`) plus the ghost layer and the pattern layer (starburst, glare, lens contamination, edge scatter), each at unit gain, the last two with `render.flareTint` (`fsLensLight` in `kernels/sensor.wgsl`). The view gains and `render.exposure` do not enter.
- `P(r) = (1 - f) exp(-r / a) / (2 pi a^2) + f (n - 1) (n - 2) (1 + r / a)^(-n) / (2 pi a^2)`.
- The exponential core stands for charge diffusion and crosstalk (Seib 1974, IEEE Trans. Electron Devices 21(3), 210; Agranov, Berezin, Tsai 2003, IEEE Trans. Electron Devices 50(1), 4; Janesick 2001, Scientific Charge-Coupled Devices, SPIE Press).
- The power law tail stands for scatter in the microlens, filter, and cover glass stack (Racine 1996, PASP 108, 699; McCann and Rizzi 2007, J. Soc. Inf. Display 15(9), 721; Talvala et al. 2007, ACM TOG 26(3)).
- `a = radiusPx * X / 3` sensor pixels with `X = 1 + log2(1 + E / T)`, E the Rec. 709 luminance of the pixel excess and T the threshold (1 when the threshold is 0).
- The core is cut at 10 a and the tail at 32 a, each renormalized to its support.
- The excess is gathered in square tiles of 2, 4, 8, 16, or 32 pixels on a side. A pixel goes to the largest tile that does not exceed its own a (the smallest when a is below 2). Each tile is spread from its centroid weighted by excess luminance, with X averaged by the same weights.
- The core is drawn at sensor resolution and the tail at a quarter of it on each axis and upsampled bilinearly. Each layer pixel takes the mean of P over its area from midpoint samples.
- Bloom that falls outside the frame is lost.
- Implemented in `core/sensorstage.js` (`bloomLayer`, the CPU reference), `kernels/sensor.wgsl`, `engine/lensed-pack/src/stages/sensor_stage.rs`, and `engine/lensed-gpu/src/stages/sensor_stage.rs`.

## sensor.halation

Adds film halation: light that passes the emulsion, reflects at the back of the film base, and returns into the red sensitive layer (Mees and James, The Theory of the Photographic Process, 3rd ed., 1966).

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches halation on. |
| `gain` | 0.01 | >= 0 | Scales the halation energy. |
| `radiusPx` | 12 | >= 2 (`HALATION_MIN_RADIUS_PX`) | Sets h in sensor pixels. |
| `tint` | `[1, 0.25, 0.1]` | three numbers >= 0 | Scales the energy per channel. |

- With the light leaving the emulsion taken as Lambertian and the back of the base, at depth t, as a mirror, the returning irradiance is `H(r) = h^2 / (pi (h^2 + r^2)^2)` with `h = 2 t` (cosine and inverse square laws from a virtual point at depth 2 t; McCluney, Introduction to Radiometry and Photometry, 1994). It integrates to 1, and half of it lies within r = h.
- At `radiusPx` 2 or more, pixel center samples sum to the integral within 0.1 percent.
- Per channel the halation energy is `gain * tint * s * k * L`, with s the share of the source's light on the sensor near its image: the share its direct path delivers (`direct_share_at` in lensed-pack) times the share the lens contamination lets through, or 1 for a source the plate holds.
- The ring that total internal reflection at the back of the base adds is not modeled.
- Splats are centered on the emitter's direct path chief ray hit and drawn only when that ray reaches the sensor and the emitter's image disk overlaps the frame.
- The kernel is convolved with the image disk of radius `efl * tan(angularRadius)` by a radial integral in closed form (`core/sensorstage.js`), cut at 16 h beyond the disk, and renormalized to that support.
- The primary image is not reduced by bloom or halation.
- Halation is drawn into a halation layer at sensor resolution and added to the primary layer, by the same modules as bloom.

## Sensor response

`sensor.photosite`, `olpf`, `mosaic`, `noise`, `grain`, and `highlights` set how the camera records the light that reaches the sensor.

- The stage reads the sum of the plate, primary (with bloom and halation), ghost, and pattern layers at sensor resolution, each at the gain the composite shows it with: the plate at its view gain only, the primary layer at its view gain, and the ghost and pattern layers at the ghost view gain, each of these three times `2^render.exposure`. A layered export sums at unit gains; a plugin render sums the plate at its composite gain and the primary, ghost, and pattern layers at `2^e` of the view exposure (`docs/PLUGINS.md`, composite); the app's PNG preview sums every layer at `2^render.exposure` (`docs/APP.md`, Native render).
- Order: low pass filter, color filter array, photosite noise, full well clip, demosaic, highlight desaturation, grain, shoulder, and a clip at 0.
- The stage is off unless one of `olpf`, `mosaic`, `noise`, `grain`, or `highlights` is enabled.
- Each frame is a pure function of the rig, the seeds, and the frame number.
- The response returns four layers: `image`, and the difference layers `response` (what the filter, mosaic, clip, desaturation, and shoulder change, without noise and grain), `noise`, and `grain`, with source + response + noise + grain = image. Noise is the difference with grain off, and grain is added on top of the noise, both through the same desaturation and shoulder.
- Implemented in `core/response.js` (`sensorResponse`, the CPU reference), `kernels/response.wgsl`, `engine/lensed-pack/src/stages/response.rs`, and `engine/lensed-gpu/src/stages/response.rs`.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `photosite.fullWellElectrons` | 30000 | > 0 | Sets the full well capacity of one photosite. |
| `photosite.electronsPerUnit` | 2000 | > 0 | Sets the electrons a linear value of 1 produces in one photosite. |
| `olpf.enabled` | false | boolean | Switches the low pass filter on. |
| `olpf.spacingPx` | 1 | [0, 4] | Sets the spot separation d in pixels. |
| `mosaic.enabled` | false | boolean | Switches the color filter array on. |
| `mosaic.pattern` | `rggb` | `rggb`, `bggr`, `grbg`, `gbrg` | Sets the 2 by 2 cell at column 0, row 0. |
| `mosaic.demosaic` | `malvar` | `bilinear`, `malvar`, `ahd` | Selects the demosaic method. |
| `noise.enabled` | false | boolean | Switches photosite noise on. |
| `noise.gain` | 1 | >= 0 | Scales the difference from the noise free count. |
| `noise.seed` | 0 | integer in [0, 2^32 - 1] | Seeds the noise. |
| `noise.shot` | true | boolean | Adds photon shot noise. |
| `noise.readElectrons` | 3 | >= 0 | Sets the read noise in electrons. |
| `noise.rowElectrons` | 0 | >= 0 | Sets the fixed offset per row in electrons. |
| `noise.columnElectrons` | 0 | >= 0 | Sets the fixed offset per column in electrons. |
| `noise.prnu` | 0 | [0, 1) | Sets the gain error per photosite. |
| `grain.enabled` | false | boolean | Switches film grain on. |
| `grain.gain` | 1 | >= 0 | Scales the grain. |
| `grain.seed` | 0 | integer in [0, 2^32 - 1] | Seeds the grain pattern with the frame number. |
| `grain.radiusUm` | `[0.12, 0.1, 0.16]` | three numbers > 0 | Sets the grain radius of the red, green, and blue layers in micrometers. |
| `grain.gamma` | 0.6 | > 0 | Sets the slope of the density curve. |
| `grain.fogDensity` | 0.1 | >= 0 | Sets the density at no exposure. |
| `grain.toe` | 0.01 | > 0 | Sets the toe of the density curve. |
| `highlights.enabled` | false | boolean | Switches the highlight section on. |
| `highlights.clip` | true | boolean | Clips each photosite at `fullWellElectrons` after the noise. |
| `highlights.desaturation` | 1 | [0, 1] | Sets how far a clipped pixel blends toward its largest channel. |
| `highlights.desaturationStart` | 0.8 | [0, 1) | Sets the fraction of the clip value at which desaturation starts. |
| `highlights.shoulder` | false | boolean | Switches the shoulder on. |
| `highlights.shoulderStart` | 4 | >= 0 | Sets the value s above which a channel rolls off. |
| `highlights.shoulderWhite` | 16 | > `shoulderStart` | Sets the value w the shoulder approaches. |

- `photosite`: one photosite is one pixel at `sensor.cols` by `sensor.rows`. The clip value is `fullWellElectrons / electronsPerUnit`, 15 with the defaults.
- `olpf`: the four spot birefringent low pass filter (Greivenkamp 1990, Applied Optics 29(5), 676). The image is replaced by the mean of four copies shifted by (+-d/2, +-d/2) pixels, each a bilinear sample with clamp to edge. `spacingPx` 1 puts the zero of the transfer `cos(pi d f)` at the Nyquist frequency.
- `mosaic`: a Bayer color filter array (Bayer 1976, US 3,971,065) whose filters are taken equal to the working primaries. Each photosite records its channel, and noise and clipping act per photosite.
- `demosaic` `malvar` is gradient corrected linear interpolation (Malvar, He, Cutler 2004, IEEE ICASSP, iii-485). Indices are reflected about the edge photosites (-1 is 1). All three methods reproduce a flat field of any color exactly.
- `demosaic` `ahd` is adaptive homogeneity directed interpolation (Hirakawa, Parks 2005, IEEE Transactions on Image Processing 14(3), 360), in the form of dcraw's `ahd_interpolate`: green is interpolated along the row and along the column, each clamped to its two green neighbors, red and blue follow from color differences, and each pixel takes the candidate whose CIELAB homogeneity summed over its 3 by 3 neighborhood is larger, the mean of the two on a tie.
- On the GPU, AHD adds two passes and three float textures at the sensor size.
- `noise`: the Poissonian Gaussian model (Foi et al. 2008, IEEE Trans. Image Processing 17(10), 1737; EMVA Standard 1288, release 4.0). With mu = v * `electronsPerUnit` and z standard normal: a gain error `1 + prnu z` per photosite, a Poisson count of mean max(mu, 0) (drawn exactly by inversion up to a mean of 32 and as mu + sqrt(mu) z above), read noise `readElectrons` z, and offsets `rowElectrons` z per row and `columnElectrons` z per column.
- The noise variance in electrons is mu + readElectrons^2 plus the fixed pattern terms.
- The fixed pattern (gain error, row, column) depends on `seed` only. Shot and read noise depend on the seed and the frame number.
- Negative values are kept, as in raw data with the black level subtracted.
- Noise is per pixel of the drawn layer.
- `grain`: the Boolean model of Newson, Delon, Galerne 2017 (Computer Graphics Forum 36(8), 684): opaque disks of radius `radiusUm[c]` with Poisson distributed centers.
- Exposure sets the density `D = fogDensity + gamma log10(1 + v / toe)`, and the grain count is proportional to D (Nutting 1913, Philosophical Magazine 26, 423).
- The pixel pitch on the film is the sensor pixel pitch, `1000 sqrt((width / cols) (height / rows))` micrometers.
- The pixel variance of the covered fraction and the correlation of adjacent pixels come from the Boolean model covariance `q^2 (q^-beta(tau) - 1)` (q = 10^-D, beta the overlap area of two disks at distance tau over pi r^2) integrated against the autocorrelation of the pixel box. This reduces to Selwyn's law (Selwyn 1935) for grains small against a pixel.
- They are tabulated at 65 densities from 0 to 4. Higher densities use the last entry.
- The grain is rendered as a Gaussian field with that variance and adjacent correlation (white noise filtered by a separable three tap kernel, correlation capped at 0.7) and carried back to the linear value through the density curve to first order. It has zero mean and standard deviation `gain (toe + v) F(D) / gamma`, F^2 the pixel variance over q^2.
- Higher moments of the Boolean model are not reproduced.
- With the defaults the RMS density granularity at D = 1 over a 48 micrometer square aperture is 0.0040, 0.0033, and 0.0054 (red, green, blue). At a 13 micrometer pitch the green grain at v = 0.18 has a standard deviation of 4.4 percent of the value.
- `highlights.desaturation` blends a pixel toward its largest channel with weight `desaturation * smoothstep(desaturationStart, 1, max / clip)`, as highlight clipping in raw converters (dcraw option `-H 0`).
- `highlights.shoulder`: each channel above s rolls off as `s + (w - s) (1 - exp(-(v - s) / (w - s)))`, with slope 1 at s. The output stays linear scene referred.

## Sensor presets

Sets the noise or grain fields from published measurements of a sensor or a film stock (`core/sensorpresets.json`, `core/sensorpresets.js`).

- The rig panel has a preset menu in the noise rows and one in the grain rows of the sensor response group. A menu shows custom when the fields match no preset.
- A grain preset sets `grain.radiusUm` and switches grain on. A noise preset sets `photosite.fullWellElectrons`, `photosite.electronsPerUnit`, `noise.shot`, `noise.readElectrons`, `noise.rowElectrons`, `noise.columnElectrons`, and `noise.prnu`, and switches noise on. No other field changes, the sensor size included.
- Each record of the data file holds the published inputs, the derived rig values, the conditions of the measurement, and its sources with the date they were read.
- Product names are trademarks of their owners and identify the products whose published data the values are derived from.

### Film grain

- Film makers publish diffuse RMS granularity: 1000 times the standard deviation of density at density 1.0, read with a 48 micrometer aperture (Kodak and Fujifilm technical data). Fujifilm states the aperture as 48 micrometers in diameter.
- `radiusUm` of a layer is the radius whose granularity at D = 1 equals the published value over 1000, with `sigma_D = F / ln 10` and F from `grainMoments` of `core/response.js` over a square of side `24 sqrt(pi)` (42.54) micrometers, the area of the circular aperture. For grains small against the aperture the variance depends on its area only (Selwyn 1935).
- The radius is found by bisection and stored to four significant digits. Computed back, every preset is within 0.2 percent of its published value (`tests/sensorpresets.test.js`).
- The published density is taken as the model density D. Kodak black and white sheets state net density, above base plus fog; the fog density of the stocks is not published. At D = 1.1 the model granularity is 9 percent higher than at D = 1.
- A black and white stock sets the same radius in the three layers. The layers are drawn independently, so the grain differs between channels.
- The Vision3 values are read from the Diffuse rms Granularity Curves of the Kodak sheets, which plot each layer's density and granularity against log relative exposure. The curves are vector paths in the PDF. Each layer's granularity is read at the log exposure where its density is 1.0 above its minimum density, by the reading the sheets describe. Kodak notes that these curves come from modified measuring techniques.
- Granularity does not depend on `gamma`, `fogDensity`, or `toe`, which keep their values.
- Grain is set in micrometers on the film, and the pixel pitch is the rig's. The Gauges column lists the formats a stock is made in.

| Preset | Kind | Gauges | Granularity R, G, B | Read from | `radiusUm` R, G, B | Source |
|---|---|---|---|---|---|---|
| Tri-X 400 | black and white negative | 135, 120 | 17, 17, 17 | table | 0.4526, 0.4526, 0.4526 | F-4017, Revised 10-21 (maker) |
| Tri-X 320 | black and white negative | sheet | 16, 16, 16 | table | 0.4258, 0.4258, 0.4258 | F-4017, Revised 10-21 (maker) |
| T-Max 100 | black and white negative | not listed on the sheet | 8, 8, 8 | table | 0.2124, 0.2124, 0.2124 | F-4016, Revised 6-18 |
| T-Max 400 | black and white negative | not listed on the sheet | 10, 10, 10 | table | 0.2656, 0.2656, 0.2656 | F-4043, Revised 2-16 |
| T-Max P3200 | black and white negative | not listed on the sheet | 18, 18, 18 | table | 0.4793, 0.4793, 0.4793 | F-4001, Revised 04-19 |
| Plus-X 125 | black and white negative | 135, 120, 220 | 10, 10, 10 | table | 0.2656, 0.2656, 0.2656 | F-4018, Revised 5-07 |
| Double-X 5222 | black and white negative | 35 mm (5222), 16 mm (7222) | 14, 14, 14 | table | 0.3723, 0.3723, 0.3723 | H-1-5222, Revised 3-22 (maker) |
| Acros 100 | black and white negative | 135, 120 | 7, 7, 7 | table | 0.1858, 0.1858, 0.1858 | AF3-095E |
| Vision3 50D | color negative, motion picture | 65 mm, 35 mm (5203), 16 mm (7203) | 4.6, 4.4, 8.4 | chart | 0.122, 0.1167, 0.223 | H-1-5203t, Revised 7-15 (maker) |
| Vision3 200T | color negative, motion picture | 65 mm, 35 mm (5213), 16 mm (7213), Super 8 | 5.2, 6.4, 15.4 | chart | 0.1379, 0.1698, 0.4098 | H-1-5213t, May 2010 |
| Vision3 250D | color negative, motion picture | 65 mm, 35 mm (5207), 16 mm (7207) | 5.4, 6.3, 13.4 | chart | 0.1432, 0.1672, 0.3563 | H-1-5207t, April 2009 |
| Vision3 500T | color negative, motion picture | 65 mm, 35 mm (5219), 16 mm (7219), Super 8 | 6.4, 7.1, 19.2 | chart | 0.1698, 0.1884, 0.5115 | H-1-5219t, Revised 7-15 (maker) |

Vision3 readings:

| Preset | Minimum density R, G, B | Log relative exposure at 1.0 above the minimum, R, G, B |
|---|---|---|
| Vision3 50D | 0.178, 0.615, 0.905 | 2.925, 2.766, 2.707 |
| Vision3 200T | 0.194, 0.61, 0.898 | 3.123, 2.929, 2.897 |
| Vision3 250D | 0.228, 0.593, 1.006 | 3.126, 2.847, 2.865 |
| Vision3 500T | 0.21, 0.596, 0.892 | 3.023, 2.747, 2.778 |

Sources, read 2026-12-01 ("(maker)" marks a document at its maker's URL; a publication with no URL is cited by its title and number):

| Publication | URL |
|---|---|
| Kodak Professional Tri-X 320 and 400 Films, technical data, F-4017 | https://kodakprofessional.com/sites/default/files/wysiwyg/film/f4017_trix_320400.pdf |
| Kodak Professional T-Max 100 Film, technical data, F-4016 | none |
| Kodak Professional T-Max 400 Film, technical data, F-4043 | none |
| Kodak Professional T-Max P3200 Film, technical data, F-4001 | none |
| Kodak Professional Plus-X 125 Film, technical data, F-4018 | none |
| Eastman Double-X Negative Film 5222 / 7222, technical data, H-1-5222 | https://www.kodak.com/content/products-brochures/Film/DOUBLEX-Technical-Data-EN.pdf |
| Fujifilm Neopan 100 Acros, data sheet, AF3-095E | none |
| Kodak Vision3 50D Color Negative Film 5203 / 7203, technical data, H-1-5203t | https://www.kodak.com/content/products-brochures/Film/VISION3-50D-Color-Negative-Film-7203-TECHNICAL-DATA.pdf |
| Kodak Vision3 200T Color Negative Film 5213 / 7213, technical data, H-1-5213t | none |
| Kodak Vision3 250D Color Negative Film 5207 / 7207, technical data, H-1-5207t | none |
| Kodak Vision3 500T Color Negative Film 5219 / 7219, technical data, H-1-5219t | https://www.kodak.com/content/products-brochures/Film/VISION3-500T-Color-Negative-Film-7219-TECHNICAL-DATA.pdf |

### Sensor noise

- Each sensor preset holds the EMVA 1288 values a camera maker publishes for one camera, the color model unless the table says otherwise. The reports do not state the gain setting.
- `fullWellElectrons` is the saturation capacity and `readElectrons` the temporal dark noise.
- `electronsPerUnit` is the saturation capacity over sqrt(2), which puts saturation at linear sqrt(2): the ISO 12232 saturation based speed places an 18 percent gray at 18 / sqrt(2) = 12.7 percent of saturation, with the gray at linear 0.18.
- `prnu` is the published PRNU over 100, and 0 where the report gives none. `rowElectrons` and `columnElectrons` are 0, since no report gives row or column noise. DSNU, an offset per photosite, has no field and is not represented.
- The values belong to one photosite at the camera's pixel pitch; the rig's pixel pitch is not changed.
- The data file holds a list of settings per sensor, one per gain or ISO, and a sensor with several settings has one menu entry per setting. Every sensor here has one.
- The GMAX3265 was measured without an IR cut filter. The CMV12000 values are those of the monochrome model, whose page also lists a full well of 13500 e-.

| Preset | Camera measured | Pitch (micrometers) | Saturation (e-) | Dark noise (e-) | PRNU (percent) | `electronsPerUnit` |
|---|---|---|---|---|---|---|
| IMX226 | Teledyne FLIR Blackfly S BFS-U3-120S4C | 1.85 | 10630 | 5.55 | not published | 7516.55 |
| IMX178 | Teledyne FLIR Blackfly S BFS-U3-63S4C | 2.4 | 13950 | 2.48 | not published | 9864.14 |
| IMX183 | LUCID Triton2 TRT200S-C | 2.4 | 14734 | 3.14 | 0.51 | 10418.51 |
| IMX540 | Teledyne FLIR Blackfly S BFS-U3-244S8C | 2.74 | 9623 | 2.33 | not published | 6804.49 |
| GMAX3265 | LUCID Atlas10 ATX650G-CT2 | 3.2 | 11148 | 5.6 | 1.72 | 7882.83 |
| IMX264 | LUCID Triton TRI050S-C | 3.45 | 10587 | 2.13 | 0.68 | 7486.14 |
| IMX304 | Teledyne FLIR Blackfly S BFS-U3-122S6C | 3.45 | 10951 | 2.23 | not published | 7743.53 |
| IMX253 | Teledyne FLIR Blackfly S BFS-U3-123S6C | 3.45 | 11391 | 5 | not published | 8054.65 |
| CMV12000 | XIMEA xiB CB120MU-CM (monochrome) | 5.5 | 10195.6 | 13.4 | not published | 7209.38 |
| IMX249 | Teledyne FLIR Blackfly S BFS-U3-23S6C | 5.86 | 33279 | 10.25 | not published | 23531.81 |
| IMX287 | Teledyne FLIR Blackfly S BFS-U3-04S2C | 6.9 | 22436 | 3.8 | not published | 15864.65 |

Sources, read 2026-12-01:

| Preset | URL |
|---|---|
| IMX226 | https://softwareservices.flir.com/BFS-U3-120S4/latest/EMVA/EMVA.html |
| IMX178 | https://softwareservices.flir.com/BFS-U3-63S4/latest/EMVA/EMVA.html |
| IMX183 | https://thinklucid.com/product/triton2-20-mp-imx183/ |
| IMX540 | https://softwareservices.flir.com/BFS-U3-244S8/latest/EMVA/EMVA.html |
| GMAX3265 | https://thinklucid.com/product/atlas10-65-mp-gmax3265/ |
| IMX264 | https://thinklucid.com/product/triton-5-mp-imx264/ |
| IMX304 | https://softwareservices.flir.com/BFS-U3-122S6/latest/EMVA/EMVA.html |
| IMX253 | https://softwareservices.flir.com/BFS-U3-123S6/latest/EMVA/EMVA.html |
| CMV12000 | https://www.ximea.com/en/products/application-specific-oem-and-custom/pci-express-high-speed-cameras-xib/cb120mu-cm |
| IMX249 | https://softwareservices.flir.com/BFS-U3-23S6/latest/EMVA/EMVA.html |
| IMX287 | https://softwareservices.flir.com/BFS-U3-04S2/latest/EMVA/EMVA.html |

## sensor.dust

Draws the shadows of dust on the filter stack as a gain map at sensor resolution. `kernels/sensordust.wgsl`, `engine/lensed-pack/src/stages/sensor_dust.rs`, `engine/lensed-gpu/src/stages/sensor_dust.rs`.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches sensor dust on. |
| `gain` | 1 | >= 0 | Scales the blocked fraction. |
| `level` | 600 | > 1 | Sets the IEST-STD-CC1246E cleanliness level. |
| `minSizeUm` | 30 | >= 1 | Sets the smallest particle drawn. |
| `distanceMm` | 1 | > 0 | Sets the distance t of the dust plane in front of the sensor. |
| `seed` | 1 | integer in [0, 2^32 - 1] | Seeds the particle positions. |
| `texture` | `""` | string | Names an image of the intensity transmission at the dust plane. |
| `display` | `apply` | `apply`, `map` | Multiplies the layers by the map, or writes the map into the primary layer. |

- Particles are discs placed uniformly over the sensor.
- A sensor point receives the cone from the exit pupil, of radius `rho = t R / P` at the dust plane, with `R = exitPupilRadius * irisScale` and `P = sensor.z - exitPupilZ` (paraxial, 550 nm), centered at `x (P - t) / P`.
- With uniform pupil irradiance a disc of radius a blocks the overlap area of the circles of radii a and rho over `pi rho^2`. The gain is `1 - gain * blocked`, at least 0, and overlapping particles multiply.
- A shadow reaches `(a + rho) P / (P - t)` from its projected center. A particle smaller than rho blocks at most `(a / rho)^2`.
- The stack's refraction, the iris polygon, and vignetting of the cone are not modeled.
- `texture` covers the sensor (column 0 at x = width / 2, row 0 at y = -height / 2) and is averaged over the cone with 64 samples on a Vogel spiral. It replaces the particles, is read as Rec. 709 luma of its stored values over 255, and is named relative to the repository root.
- The app loads a texture when the rig names it and draws no dust until it has loaded. The desktop app's native render reads it from the folder the app's files are in. The Nuke, OpenFX, After Effects, and command line hosts refuse a rig that names a texture.
- `apply` multiplies the primary, ghost, pattern, and plate layers by the map before the sensor stage, so the bloom reads the shadowed light; the bloom and halation layers are not shadowed.
- `map` writes the map into the primary layer after the sensor stage.
