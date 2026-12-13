# starburst

Draws the Fraunhofer diffraction pattern of the iris (Hullin 2011 section 6), one billboard per emitter, into the pattern layer.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | true | boolean | Switches the starburst on. |
| `gain` | 0.1 | finite | Sets the share of the source's light drawn as the diffraction pattern. At 1 the pattern carries all of it and the disk none. |
| `size` | 1 | > 0 | Scales the pattern on the sensor. 1 is the physical scale. |
| `falloff` | 5.3 | >= 0 | Sets the exponent p of the radial window `(1 - rho^2)^p`, rho the distance from the center over the texture half width. |
| `fieldDependent` | false | boolean | Draws each emitter with the pattern of its vignetted pupil. |

Implemented in `core/starburst.js`, `kernels/starburst.wgsl`, `engine/lensed-pack/src/stages/starburst.rs`, and `engine/lensed-gpu/src/stages/starburst.rs`.

- The billboard is centered on the emitter's direct path chief ray hit.
- The pattern is the power spectrum of the iris mask rasterized at 512 by 512 over twice the iris diameter.
- At wavelength lambda one texel is `lambda * efl / (4 * irisRadiusMm)` on the sensor down and that times `abs(eflX / efl)` across (`starburstAnamorphicRatio`). The energy per texel is divided by the ratio. On a 2x anamorphic 50mm the pattern's width over its height is 0.52.
- The mip level is chosen on the finer axis.
- Each wavelength sample stands for a band, with edges at the midpoints between samples and the outer edges half a spacing beyond the outer samples (`starburstBands`). Its pattern is the mean of the pattern stretched over sub steps across the band, at most `STARBURST_BAND_STEPS` (32), enough that it moves at most about 2 texels at the texture edge between steps.
- Wavelength patterns are summed with the CIE weights of `render.wavelengths` for a flat spectrum and scaled per channel by the emitter radiance.
- The part of the pattern inside the primary image footprint is faded out by `1 - exp(-(r / r0)^2)`, r0 the radius of the source's image (at least one pixel's), and the energy the fade takes is drawn there as `exp(-(r / r0)^2)`, the core fill, with the pattern's color. The quad reaches at least 3 r0 (`CORE_FILL_REACH`).
- A billboard carries `gain` times the energy the source's direct path delivers (`direct_share_at` in lensed-pack, the share the disk is drawn with) times the pattern's energy, which is 1 less what the falloff window takes.
- A source that draws no disk (a scene light, or a plate source while the plate is the primary image) draws no core fill. A plate source while the plate is the primary image carries its whole energy, taken from the plate after the lens.
- Each sub step's stretched pattern is scaled to the energy of the reference texels it maps inside the texture (`stretchedEnergy`), which bilinear resampling of a sharp core does not keep.
- The disk the renderer draws for an emitter has gain 1 less the starburst gain and the glare's `gain * (fraction + veil)`, at least 0 (`drawnPrimaryGain` in `core/energy.js`, `drawn_primary_gain` in lensed-core). The plate is never scaled.
- Most lens rigs in `lenses/` carry `size` 40.
- An even blade count gives as many rays as blades, an odd count twice as many.
- The `real` quality of the Draft panel turns `fieldDependent` on (`real_rig` in `engine/lensed-pack/src/draft.rs`).

## With the wave image

An emitter the wave stage draws (`PackOptions::wave`, `engine/lensed-pack/src/stages/wave.rs`) has its core and near diffraction in its wave image. Its billboard draws only the far field the wave image leaves out.

- The far field is that of the emitter's traced pupil: the outline of the pupil its wave plan traced at the middle wavelength (`WavePlan::outline` in `engine/lensed-core/src/wave.rs`), in the pupil plane at the distance d from the sensor.
- The outline is the iris polygon taken from the stop to the pupil plane by the affine map that fits the traced rays (one point per corner for straight blades, 24 per blade for rounded ones, 96 for a round iris), cut by each edge of the hood, a rim, or a wall that cuts the beam. A cut edge is the zero set of a quadratic fit of that aperture's margin over the pupil point, from the rays near it.
- Each edge of the outline sends along its normal a line of strength L lambda d / ((2 pi r)^2 A) across it at the distance r, L its length and A the outline's area (`farField` in `kernels/starburst.wgsl`). Light from different parts of the outline interferes in fringes finer than a pixel at these distances, so the lines add.
- A piece of a curved edge (a rounded blade, a round iris, or a cut) spreads its line over the directions of its normals, which gives rho lambda d / ((2 pi)^2 r^3 A) for a curve of radius rho, the stationary phase limit of a curved edge (Keller 1962).
- Across, each line spreads over the traced image's footprint, a disc of radius R holding 95 percent of the traced rays and at least half a pixel, with the disc's chord profile 2 sqrt(R^2 - t^2) / (pi R^2), so out of focus each spike is a band as wide as the image. Along r the footprint takes r^2 to r^2 + R^2.
- The pattern is drawn per channel at 610, 550, and 465 nm as a density with integral 1, times 1 - K(u)^2.
- K(u) = 3 (sin u - u cos u) / u^3 is the frequency response of the wave image's smoothstep edge, and u the edge's fade times the distance on the sensor. The wave image holds K(u)^2 of the pattern and the billboard the rest.
- The billboard is centered on the traced image's centroid and carries the delivered light at gain 1, and it reaches the whole frame. It draws no core fill, and `gain`, `size`, `falloff`, the texture, and `fieldDependent` do not apply to it.
- The direct image of such an emitter is not reduced by the starburst's share; the glare's share still applies.
- Departures: the far field takes the pupil's amplitude as even and its phase as flat, and each edge's light as starting from the traced image's footprint about its centroid, so near the core of a strongly aberrated image it departs from the wave image's own pattern.

| Check | Measured |
|---|---|
| Double Gauss f/8, in focus: far field added to the wave image's light | 0.19 percent |
| Double Gauss f/8: wave image with its far field against the meshes with the starburst | 1.014 |
| Edge sum against the Fraunhofer pattern of the outline averaged over each pixel, 2 to 20 pixels from the core (Canon 50 mm f/1.2 wide open, 40 percent of the field) | within 10 percent |
| Outline area against the area of the plan's inside triangles, Double Gauss f/2.8 at 15 degrees, with and without the hood of `wave_apertures.rs` | 1.04 and 1.02 |

With `fieldDependent` false one pattern, from the iris as seen on axis, serves the whole frame and carries `gain` times the delivered light at every field. With it true:

- The pattern of a field bucket is the power spectrum of the iris raster times the coverage of the direct path's surviving pupil in stop UV.
- The direct path's field probe and its fit at the iris opening (`probeFieldGeometry`, `fitField`) bound the surviving region on the entrance plane. It is traced again on a 360 by 360 grid (`STARBURST_CUT_GRID`) with the stop's semi diameter doubled (`STARBURST_CUT_STOP_WIDEN`).
- The grid quads whose four corners live are rasterized at their stop UV into the 512 by 512 iris raster with 4 by 4 subsamples per texel (`starburstCutGrid`, `starburstCutMask`).
- A bucket whose coverage is 1 on every texel the iris covers draws the iris pattern.
- Radial buckets are the field table's, `FIELD_STEP_DEG` (1 degree) apart, traced for a tilt along +x and rotated to the emitter's azimuth. The field table takes the lens as rotationally symmetric. The field patterns of an anamorphic lens are those of its x z section.
- Each radial bucket k has 1 + ceil(k pi / blades) azimuth buckets over the folded azimuth [0, pi / blades] relative to `iris.rotation`, the ends included (`starburstAzimuthCount`). Neighboring buckets lie at most 1 degree apart on the sky.
- The fold uses the polygon's rotation by 2 pi / blades and its mirror across a line through a vertex, and the cut's mirror across its tilt. A round iris (fewer than 3 blades, or roundness 1) has one azimuth bucket.
- An emitter draws one billboard per bucket of the bilinear blend of the two radial buckets around its field angle and, in each, the two azimuth buckets around its folded azimuth (`starburstFieldPlace`), each sampled through the emitter's transform (the billboard's `transform`, `P(f) = P_b(T f)` in `kernels/starburst.wgsl`).
- Each bucket's billboard carries the emitter's share of the light times the blend weight times the bucket's share, the vignetted pupil area over the full pupil area, `A_cut / A_iris` (the sums of the cut mask and of the iris raster), over the sum of those products.
- The disk drawn for the emitter is traced through the same vignetted pupil.
- The patterns are cached per bucket, keyed by the lens geometry without coatings, the sensor plane, the iris, the wavelengths, the falloff, and the lens contamination.
- The page builds them in Workers (`host/web/gpu/wasmProbeWorker.js`), draws the iris pattern for a bucket that has not arrived, and draws again when it arrives. `settled()` and an export wait for them.
- Natively, lensed-pack builds the buckets a frame needs on threads when it packs the scene.
- Lens contamination multiplies the cut mask as it multiplies the iris. The fold rotates and mirrors its diffraction with the pattern.

| Measurement | Result |
|---|---|
| Total variation distance between the on axis pattern and the cut pupil's, wide open, `lenses/dgauss.50mm.json` at 10 and 20 degrees | 0.15 and 0.41 |
| The same, `lenses/masterprime-2004.50mm.json` at 10 degrees | 0.19 |
| The same at f/4 and smaller, inside the frame | at most 0.04 |
| Blend of neighboring radial buckets against the pattern traced at the midpoint, 9 wavelengths, double Gauss wide open, 4 to 21 degrees | 0.0002 to 0.0020 |
| The same, Master Prime 50 | 0.0004 to 0.0060 |
| The nearer radial bucket alone | 0.0055 to 0.0373 |
| Blend of azimuth buckets, double Gauss | within 0.0006 |
| The nearer azimuth bucket rotated to the emitter's azimuth | 0.0055 to 0.0113 |
| Bucket share `A_cut / A_iris`, double Gauss wide open, on axis, at 10, and at 20 degrees | 0.9992, 0.80, 0.39 |
| Static frame at the `real` quality, 1920 by 1280, double Gauss, one source, one pattern and field patterns | 56 ms both |
| The same, a 2x anamorphic 50mm, 512 sources, ghosts off | 273 and 287 ms |
| First build of the patterns in the browser's workers, one source (4 patterns), double Gauss and a 2x anamorphic 50mm | 0.4 and 1.2 s |
| The same, 512 sources (91 and 88 patterns) | 8.7 and 6.9 s |
| lensed-pack, double Gauss starburst with 512 sources, field patterns against one pattern | 2.9 s against 0.3 s |
