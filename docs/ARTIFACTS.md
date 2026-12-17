# Lens artifacts

Lists the lens and sensor artifacts, the physical origin of each, its engine model, its status, and the layer it renders into.

## Classes

| Class | Does | Artifacts |
|---|---|---|
| Emitter artifacts | Adds light to the image per extracted emitter. | ghosts, starburst, glare, halation, defocused highlights, anamorphic streaks |
| Primary layer artifacts | Adds light computed from the primary layer (the plate, the relensed plate, or the emitter disks). | bloom |
| Field maps | Warps or scales the whole plate. | distortion, chromatic aberration, vignetting, sensor dust |

Distortion and chromatic aberration export as STMaps (`core/stmap.js`). Sensor dust exports as a gain layer.

## Status

| Artifact | Physical origin | Engine model | Status | Not modeled |
|---|---|---|---|---|
| Ghosts | Two reflections between lens surfaces | Ghost path enumeration, pupil ray grid, quad mesh with area ratio intensity, iris mask | Built | |
| Coating tint on ghosts | Wavelength dependent reflectance of thin film coatings | Per surface coating (single quarter wave layer or multilayer stack), spectral sampling | Built | |
| Starburst | Fraunhofer diffraction at the iris | FFT of the iris mask per wavelength, billboard per emitter | Built | |
| Mechanical vignetting and cat's eye | Rim clipping at front and rear elements | Per surface semi diameter clipping in the trace, surviving pupil tracked per field angle | Built | |
| In focus aberration blur | Spherical aberration, coma, astigmatism, field curvature, and longitudinal color at the focus plane | PSF atlas from a pupil ray grid per field node and wavelength, iris and cat's eye included, optional elliptical Airy diffraction, binned against the per channel STMap chief ray; applied to the relensed plate by an energy conserving interpolated gather (`lensBlur`) | Built | |
| Distortion | Non paraxial mapping of field angle to image height | Backward trace of the direct path per pixel, STMap export in both directions | Built | |
| Lateral and longitudinal chromatic aberration | Dispersion of the glass | Per wavelength tracing, chromatic STMap export, spectral ghosts | Built | |
| Natural vignetting | Solid angle falloff with field angle | Per pixel solid angle in source extraction and the area ratio in rendering | Built | |
| Defocused highlights (bokeh) | Out of focus imaging of a source through the full pupil | Direct path rendered with the pupil grid for emitters at finite distance; iris shape, cat's eye at the edges, and aberration structure (soap bubble, swirl, onion rings) come from the trace | Built for emitters at finite distance; not checked against reference photographs | |
| Veiling glare and haze | Scattering in glass, at coatings, from dust and polish marks; contrast loss across the frame | Power law (Moffat) halo per emitter centered on its chief ray image, normalized to a set fraction of its energy over one sensor diagonal, plus a uniform veil from the energy of all emitters in or out of frame; `glare` layer | Built | |
| Bloom | Sensor charge spill and filter stack scatter around bright pixels | Exponential core plus power law tail PSF applied to the excess of the primary layer (plate, relensed plate, or emitter disks) over `sensor.bloom.threshold`, with a scale that grows with the log of the excess; `bloom` layer | Built | |
| Halation | Film only: light reflected at the back of the film base back into the red sensitive layer | Lambertian mirror reflection kernel h^2 / (pi (h^2 + r^2)^2) per emitter with a red tint, convolved with the emitter's image disk; `halation` layer | Built | total internal reflection ring |
| Sensor noise | Photon shot noise, read noise, and fixed pattern noise of the photosites | Poissonian Gaussian model per photosite in electrons (Foi et al. 2008, EMVA 1288), optional Bayer mosaic with bilinear, Malvar, or AHD demosaic and a four spot low pass filter, seeded by frame; `noise` difference layer | Built | |
| Film grain | Developed grains in each emulsion layer | Boolean model of disks per layer (Newson et al. 2017) reduced to its pixel variance and adjacent correlation, grain size in micrometers on the film format, seeded by frame; `grain` difference layer | Built | |
| Highlight response | Full well clipping and the shoulder of the tone response | Clip at full well per photosite, desaturation of clipped highlights toward white, optional exponential shoulder, output kept linear; `response` difference layer | Built | |
| Sensor reflection ghosts | Light reflected from the sensor or filter stack back to a lens surface and again to the sensor | The sensor plane as a flat mirror with `sensor.reflectance`; ghost paths `s-i` reflect there and at surface i, and are rendered, overridden, and exported as ghosts | Built | microlens diffraction grid |
| Anamorphic streaks and oval bokeh | Cylindrical elements | Cylinder and biconic surface types in the tracer and WGSL | Built | |
| Aspheric signatures | Aspheric elements (onion ring bokeh, modern primes) | Conic plus even polynomial surface type with Newton iteration intersection | Built | |
| Iris diffraction from dust and scratches | Random phase and amplitude structure on the pupil | Complex screen of dust (IEST-STD-CC1246E sizes), scratches, smudges, and haze on the front and rear elements multiplied into the iris raster before the starburst FFT; Babinet diffraction of dust (Airy) and scratches (streaks perpendicular to them) beyond the texture, drawn into the `contamination` layer (`core/contamination.js`) | Built | footprint shift with field angle |
| Smudges and haze on the glass | Fine oil film and haze structure that scatters out of the image | Gaussian correlated phase screen: total integrated scatter from the rms phase, a Gaussian halo per emitter that smears perpendicular to the wipe, drawn into the `contamination` layer | Built | |
| Dust specks in defocused highlights and ghosts | Contamination imaged through the pupil | The screen's intensity transmission multiplied into the iris mask the direct path and every ghost sample | Built | |
| Defocused disks of drops and dust | Light that water drops on the glass refract and dust scatters, out of focus at the lens | Drops as spherical caps that refract into a cone (Fresnel, water index 1.333), dust as a Lambertian scatterer of a set share of the light it blocks; on the front element the pass of each particle's rays through the iris and every rim traced per field direction, drawn per pixel as iris shaped disks cut to a cat's eye; on the rear element a cone and a veil about the source's image; `contamination` layer (`engine/lensed-pack/src/stages/disks.rs`) | Built; not checked against reference photographs | incidence off the cap axis, spread of contact angles, dispersion, the angular structure inside a speck's disk |
| Sensor dust | Particles on the filter stack shadowing the cone from the exit pupil | Gain map from the overlap of each particle with the cone at the dust plane; shadows shrink and darken when stopping down; `dust` gain layer, applied to the plate in the viewport (`engine/lensed-pack/src/stages/sensor_dust.rs`) | Built | filter stack refraction |
| Barrel and mount reflections | Non sequential reflection from the inside of the barrel | Coaxial cylinder walls between elements and behind the last surface (`lens.barrel`, `lens.walls`), one reflection off a wall per wall path; `barrel` layer | Built | |
| Filter and protector ghosts | Reflections between a flat filter and the front element | Flat surfaces in the rig's prescription | Available by prescription | |
| Focus breathing | Change of field of view with focus distance | Sensor z from `sensor.focusDistanceMm` | Built in the rig model | per frame focus from a USD stage (`docs/INPUTS.md`, Known limits (USD)) |
| Multilayer coatings | Interference in multilayer stacks | Characteristic matrix (transfer matrix) method per polarization, angle, and wavelength, with dispersive layer materials and era presets from uncoated to graded index nanostructures (`core/coatings.js`); measured reflectance tables as an equivalent quarter wave layer per wavelength | Built | absorbing layers |

## Layers

Each layer renders on its own and exports as its own EXR layer (`host/web/gpu/artifacts/registry.js`). A layer with a switch or a gain has a row in the viewport's layer panel, except `ghost` and `response`.

| Layer | Role | Switch | Switch default | Gain | Gain default |
|---|---|---|---|---|---|
| `plate` | reference | | | | |
| `primary` | sum | `render.primary` | `true` | | |
| `ghosts` | sum | `render.ghosts` | `true` | | |
| `barrel` | sum | `lens.barrel.enabled` | `false` | `lens.barrel.gain` | 1 |
| `ghost` (one per ghost) | ghost | `ghosts.overrides[id].enabled` | | `ghosts.overrides[id].gain` | |
| `starburst` | sum | `starburst.enabled` | `true` | `starburst.gain` | 0.1 |
| `glare` | sum | `glare.enabled` | `true` | `glare.gain` | 1.0 |
| `contamination` | sum | `contamination.front` and `contamination.rear`, each of `dust`, `scratches`, `smudge`, `haze`, `drops` `.enabled` | `false` | `contamination.gain` | 1 |
| `edgeScatter` | sum | `edgeScatter.enabled` | `true` | `edgeScatter.gain` | 1 |
| `bloom` | sum | `sensor.bloom.enabled` | `true` | `sensor.bloom.gain` | 0.02 |
| `halation` | sum | `sensor.halation.enabled` | `false` | `sensor.halation.gain` | 0.01 |
| `dust` | gain | `sensor.dust.enabled` | `false` | `sensor.dust.gain` | 1 |
| `response` | difference | `sensor.olpf.enabled`, `sensor.mosaic.enabled`, `sensor.highlights.enabled` | `false` | | |
| `noise` | difference | `sensor.noise.enabled` | `false` | `sensor.noise.gain` | 1 |
| `grain` | difference | `sensor.grain.enabled` | `false` | `sensor.grain.gain` | 1 |

| Role | Does |
|---|---|
| sum | Adds to the beauty frame. |
| gain | Multiplies the beauty frame. |
| reference | Stays out of the sum. |
| difference | Adds up with the other layers to the beauty frame while a sensor response section is on. |
| ghost | Holds one ghost. |

- A ghost override carries `enabled`, `gain`, and `tint` (three numbers).
- Lens blur has no layer; `lensBlur.enabled` (default `false`) switches it.
- The `edgeScatter` layer draws only while a rim or wall has a finish (`lens.edgeFinish`).
- `contamination.enabled` (default `true`) set to `false` switches every contamination component off.

## Color

Emitter radiance and all rendering are linear.
`render.colorspace` (`rec709` or `acescg`, default `rec709`) names the working space.
The sidecar converts a plate from its primaries to the working space before extraction (`sources.py` `to_working`, `docs/INPUTS.md`).
