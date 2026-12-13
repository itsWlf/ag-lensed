# Edge finish and edgeScatter

Scatter the light that dies at an element rim or meets a wall as diffuse light. `core/edgescatter.js`, lensed-core `edgescatter.rs`.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `lens.edgeFinish` | absent (`none`) | `none`, `ground`, `inked`, `anodized` | Sets the finish of every element rim. |
| `surface.edgeFinish` | absent | the same values | Sets the finish of one rim over the lens value. |
| `lens.walls[n].finish` | absent (`none`) | the same values | Sets the finish of one wall. |
| `edgeScatter.enabled` | true | boolean | Switches the scatter off whatever the finishes say. |
| `edgeScatter.gain` | 1 | >= 0 | Scales the `edgeScatter` layer. |
| `edgeScatter.pupilSamples` | 64 | integer in [8, 512] | Sets the rays per axis of the entrance plane grid each emitter traces. |
| `edgeScatter.maxSamples` | 4096 | integer in [1, 1000000] | Caps the scattered samples of one emitter. |
| `edgeScatter.splatPixels` | 2 | > 0 | Sets the width, in pattern layer pixels, added to every footprint. |
| `edgeScatter.neighbors` | 16 | integer in [1, 64] | Sets k, the nearest landed samples that size a sample's footprint. |

| Finish | Hemispherical reflectance rho | Source |
|---|---|---|
| `ground` | `1 - (1 - r_e) / n^2`, with r_e the cosine weighted hemispherical Fresnel reflectance from the air side and n the index of the medium the ray travels in (`groundReflectance`): 0.596 at n 1.5, 0 in air | Derived from the Fresnel equations: the diffuse internal reflectance of a smooth interface between the medium and air. |
| `inked` | 0.10 | The reflection at a ground glass and ink interface in US 4,989,960 (Thomas, ITT, 1990: "will rise from 4% to approximately 10%"). |
| `anodized` | 0.05 | One less the solar absorptance 0.95 reported for a black anodic film (SAE technical paper 932123, 1993). |

All three are assumptions for a lens. No source measured a lens rim or barrel, and the patent figure is a specular normal incidence reflection taken as a diffuse reflectance. Each finish is a Lambertian reflector.

Ledger:

- The scatter runs only while a rim or wall has a finish other than `none` (`edgeScatterActive`).
- The build qualities of the Condition group set `lens.edgeFinish` (`docs/schema/surfaces.md`, condition presets).
- Per emitter and wavelength the direct path is traced on a `pupilSamples` by `pupilSamples` grid over the entrance plane window of the field probes, on the lens without its walls, with the iris applied at the stop crossing.
- Where a ray dies, and the throughput arriving there, come from `traceRay` (`rim` and `rimThroughput`, Rim loss ledger).
- A ray that leaves the semi diameter of surface k (k >= 1) and reaches the vertex plane of surface k outside it dies at the rim of k. Its flux is the grid cell area times the throughput arriving there, in the flux units of the ghost meshes, `omega cos(theta) efl^2 / A` per unit radiance and area.
- A ray that crosses the vertex plane inside the semi diameter and meets the surface outside it is in the field probes' ledger and is not scattered.
- A ray that meets a wall of its air gap within the wall's z range first, or meets the mount throat on the way to the sensor, dies at the wall. The wall's ledger is that flux times one less the wall's specular reflectance (`wallReflectanceSP`).
- The field probes count every rim per field bucket over a mirrored half window (`rimLoss`). The edge scatter counts, per emitter, the rims and walls that have a finish, over the full window, and keeps the place of each death.

Redistribution:

- The ledger times rho is redistributed, following Peterson 1999 ("Stray light calculation methods with optical ray trace software", Breault Research Organization, SPIE Annual Meeting, read as the preprint).
- Each scattering point scores its samples on the clear aperture of the next surface the scattered light meets: the disk of surface k for a rim point (at radius `semiDiameter`, with the inward radial normal), the next surface for a wall point (started `WALL_INSET`, 1e-9 of the radius, inside the wall), and the sensor rectangle for a mount throat.
- The samples are cosine weighted directions about the point's normal (`lambertDirection`: a Vogel point of the unit disk lifted to the hemisphere, Malley's method, Pharr, Jakob, Humphreys, Physically Based Rendering, 3rd ed., section 13.6.3), each carrying 1 / m of the point's flux.
- The samples that travel toward +z and meet the target are traced through the rest of the direct path with Fresnel throughput and the iris to the sensor plane.
- The directions of all samples of one emitter and wavelength form one Vogel set, visited in the order g times 7919 modulo its size (`SAMPLE_STRIDE`).
- A ray whose leg to surface k already lies outside the rim radius meets the flat face beyond the rim. Its light is in the ledger and redistributed but not sampled.
- Scattered light that leaves toward anything other than that aperture is not followed.
- The samples of one emitter and wavelength share `maxSamples / render.wavelengths` (at least 1). With more scattering points than that, every stride-th point carries the light of stride points.

Footprints:

- Every sample that lands on the sensor plane is drawn over a footprint, a variable kernel estimate of the scattered irradiance (Breiman, Meisel, Purcell, "Variable kernel estimates of multivariate densities", Technometrics 19(2), 1977; Silverman, Density Estimation for Statistics and Data Analysis, 1986, section 5.3; the k nearest photons of Jensen, "Global illumination using photon maps", Eurographics Rendering Workshop 1996).
- With d the distance from the sample to its k-th nearest other landed sample of the same emitter over every wavelength (k = `neighbors`, at most the samples less one), and W the number of wavelengths that land a sample, the footprint is the Gaussian with the peak of a uniform disk of area pi d^2 W: variance d^2 W / 2, plus the variance of `splatPixels` pattern layer pixels (`sampleSigmas`, `kthNeighborDistances`).
- One wavelength's drawn irradiance has a relative noise of about 1 / sqrt(k) at any sample count.
- No footprint is narrower than the sample's ray differential footprint (Igehy, "Tracing ray differentials", SIGGRAPH 1999): the derivatives of its landing point over the unit disk point of its direction, by a step of `DIFFERENTIAL_STEP` (1e-4) toward the disk's center, map its share of the disk, pi over the number of directions, onto a patch of area A = abs(a x b) pi / m (abs(a)^2 pi / m when only one derivative lands), of variance A / (2 pi).
- The footprint is cut to the square of 3 standard deviations and divided by its mass there, erf(3 / sqrt(2))^2 (`splatDensity`, `kernels/edgescatter.wgsl`; erf after Abramowitz and Stegun, Handbook of Mathematical Functions, 7.1.26, in both engines).
- Footprints are drawn additively, at `edgeScatter.gain`, into the pattern layer and the `edgeScatter` export layer (`engine/lensed-gpu/src/stages/edge_scatter.rs`, stage `edgeScatter` after the lens contamination in `host/web/gpu/artifacts/registry.js`). The part of a footprint beyond the frame edge is not drawn.
- The splats are built on the main thread when the lens, sensor, iris, wavelengths, color space, edge scatter settings, emitters, or the size of the pattern layer change. lensed-pack builds the same splats (`stages/edge_scatter.rs`) and lensed-gpu draws them.
- The playback cache draws the scatter into a cached `edgeScatter` layer at gain 1 and scales it by `edgeScatter.gain` when it composites.

Accounting (`renderer.stats.edgeScatter.accounting`, rgb in the mesh flux units), each at most the one before:

| Field | Holds |
|---|---|
| `ledger` | The flux that dies at rims and walls with a finish. |
| `redistributed` | The ledger times rho. |
| `sampled` | The part the samples carry toward the next aperture. |
| `landed` | The part that reaches the sensor plane. |
| `inFrame` | The part of the footprints inside the frame (`frameFraction`). |

| Check or measurement | Result |
|---|---|
| Parity page: scatter drawn on the GPU over the direct path, against `inFrame` over the CPU direct path | within 1 percent |
| Parity page: largest pixel of each channel of the scatter layer over the mean of the 15 pixel window around it (pixels of at least 1 percent of the channel's peak) | under 3 |
| A 24 mm lookalike lens outside the public library, inked rims and a mount throat, one source at (19, 13) degrees, pattern layer at 0.25, 4096 and 65536 samples: largest pixel over its 15 by 15 window mean | 1.0 to 1.1 |
| A 35 mm lookalike lens outside the public library, ground rims, a lamp 94 mm away: peak of a sample that lands alone | 3.5e-4 |
