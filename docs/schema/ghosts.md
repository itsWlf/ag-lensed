# ghosts

Sets which ghost paths are traced and how finely.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `maxReflections` | 2 | 0, 2, 4, 6 | Sets the most reflections of a ghost path. 0 removes every ghost path: lens, sensor, iris face, and wall paths. 4 and 6 add cavity ghosts. |
| `minEnergy` | 1e-5 | >= 0 | Sets the smallest peak value an (emitter, ghost) pair may have in the displayed ghost layer. 0 draws every ghost that lands on the sensor. |
| `cullPeakFraction` | 0.9 | (0, 1] | Sets the flux fraction that defines the peak `minEnergy` compares with. |
| `gridSize` | 128 | integer in [2, 512] (`MAX_GRID_SIZE`) | Sets the grid of rays over the entrance pupil for each kept pair and for the direct path. |
| `culledGridSize` | 8 | 0, or integer in [2, 512] | Sets the grid the pairs `minEnergy` culls are traced at. 0 drops them. |
| `cullFadeStops` | 1 | >= 0 | Sets the range above `minEnergy`, in stops of the peak, over which a pair fades from the culled grid to its own. |
| `cellPixels` | 1 | >= 0 | Sets the largest extent, in ghost layer pixels, a grid cell of a point source's kept pair may span; 0 traces every kept pair at `gridSize`. |
| `edgeDiffraction` | true | boolean | Softens the iris edge of each ghost by its Fresnel diffraction blur. |
| `overrides` | `{}` | `{<ghost id>: {enabled, gain, tint}}` | Sets a switch, a gain, and an RGB tint per ghost. |

Ghost ids:

| Id | Path | Does |
|---|---|---|
| `"i-j"`, i < j | `{reflectAt: [j, i]}` | Passes forward to surface j, reflects back to surface i, reflects forward, and continues to the sensor. |
| `"s-i"` | `{reflectAt: [N, i]}`, N the surface count | Passes every surface, reflects at the sensor plane with `sensor.reflectance`, reflects at surface i, and returns to the sensor. |
| `"i-jxn"` | `{reflectAt: [j, i, j, i, ...]}` | Bounces n times between a pair i < j of anamorphic surfaces (cylinders, and biconics with different radii), n from 2 to `maxReflections` / 2. |
| `"f-i"` | `{reflectAt: [stop, i]}` | Reflects at the front face of the iris blades (`iris.faceReflectance`) and then at surface i in front of the stop. |
| `"w-n"` | `{wallAt: n}` | Follows the direct path with one reflection off wall n of `lens.walls`. |
| `"w-n:+m"`, `"w-n:-m"` | `{wallAt: n, order: m}` | Follows the wall path of a grooved wall in groove order m other than 0. |

- Adding, removing, or moving a surface or a wall in the rig panel carries the overrides across (`remapGhostOverrides` in `core/ghosts.js`): ids follow the moved indices, and the ids of a removed surface or wall are dropped. Loading another lens or prescription clears them.
- The two reflection ghosts between cylinders are focused in one section only and draw the anamorphic streak. Its strength follows the cylinder coatings.
- On the Sirui 1.33x and a 2x anamorphic 50mm with every surface uncoated, `maxReflections` 4 and 6 add under 0.1 percent to the ghost layer.

`minEnergy` and `cullPeakFraction`:

- `minEnergy` is in pixel value units after the emitter radiance, the ghost gain and largest tint channel, and `2^render.exposure`.
- The peak is estimated from the ghost's transfer (peak sensor irradiance over entrance pupil irradiance) on the probe of the field table, times the emitter's Rec. 709 luminance times `omega * cos(theta) * efl^2 / A` (`engine/lensed-pack/src/meshes.rs`).
- The probe's peak is the cell irradiance below which `cullPeakFraction` of the ghost's flux lies.
- Measured on one off axis source at the default `minEnergy`: the drawn ghost energy is 74 percent of the unculled total on a 2x anamorphic 50mm, 91 percent on a 1.33x anamorphic 50mm, and 91 percent on the Sirui 1.33x.

`culledGridSize` and `cullFadeStops`:

- Each drawn ghost path keeps its own range of kept meshes at `gridSize`. Every path's culled meshes follow as one coarse range at the end of the mesh table, resolved through the radiance cap once.
- `culledGridSize` is capped at `gridSize`.
- A pair at peak p draws its meshes at its own grid with weight `log2(p / minEnergy) / cullFadeStops`, clamped to [0, 1], and its culled meshes with the rest of the weight (`cullFade` in `core/ghosts.js`). A pair in the range is traced on both grids. `cullFadeStops` 0 switches at the threshold.

Measured with one source of radiance 300 at 1920 by 1280, as drawn ghost energy over the unculled total and frame time:

| Lens | Culled pairs dropped | Grid 4 | Grid 8 | Unculled |
|---|---|---|---|---|
| A 2x anamorphic 50mm | 53 percent, 15 ms | 87 percent, 19 ms | 98 percent, 23 ms | 100 percent, 106 ms |
| Master Prime 50 | 53 percent, 9 ms | 83 percent, 13 ms | 99 percent, 20 ms | 100 percent, 83 ms |

`gridSize` and `cellPixels`:

- A wavy wall path takes twice the grid.
- A pair's grid is the smallest of `gridSize` and its cells per side halved (rounded up) repeatedly whose cells meet `cellPixels`, from the pair's extent on the sensor (`lodGridSize` in `core/ghosts.js`, `lod_grid_size` in lensed-core).
- The extent is the longer side of the bounding box of the surviving landing points of the field table probe (`bucket_extent` in `engine/lensed-pack/src/meshes.rs`), the larger of the two probed angles around the emitter, over the ghost layer pixel pitch. A pair whose field has no probe keeps `gridSize`.
- A kept pair of an extended source (a disc or a plate kernel) takes as its cell allowance the larger of `cellPixels` and `SOURCE_LOD_FRACTION` (0.25) of the radius of the source's image through the path, capped at `SOURCE_LOD_SPAN` (1/16) of its extent: its grid keeps at least 16 cells per side. A point source keeps `cellPixels`.
- The source's image radius is its angular radius along its narrowest axis times the path's source map scale, over the ghost layer pixel pitch. A disc's angular radius is its own. A plate kernel's is twice the root of the least eigenvalue of its texels' luminance weighted covariance, times `cos^2(theta) / efl`, at most its equal area radius.
- The source map scale, in sensor mm per radian, is the first quartile over a probe's surviving samples of the smaller singular value of the map from source direction to landing point (`source_map_scale`). The radial column is the landing point's change between the probes of two neighboring field angles at the same entrance plane point. The sagittal column follows from rotational symmetry as `(J x - (dx/dq) J q) / sin(theta)`, with `J` the quarter turn. The smaller scale of the two probed angles around the emitter is used.
- The meshes of one path are ordered finest grid first. Each grid size is one span of the path's range (`spans` of a mesh range, `[start, end, gridSize]`), drawn as its own chunk. The radiance cap is resolved once per path.
- The stop UV is interpolated linearly inside a cell.

Measured on the double Gauss at 1920 by 1280:

| Case | Result |
|---|---|
| One source of radiance 300 at 12 degrees, no culling, 20 kept meshes at 128, 65, and 33 (5, 10, and 5) | 4.2 ms against 5.1 ms all at 128; no pixel off by more than 2.1 percent of the layer peak; energy within 0.03 percent |
| The same at `cellPixels` 1 | all 20 meshes at 128 |
| The same at `cellPixels` 2 | largest difference 1.0 percent of the peak |
| The same at `cellPixels` 8 | largest difference 5.2 percent of the peak |
| 512 sources at the default culling, `cellPixels` 1, 1380 kept meshes at 128, 65, 33, and 17 (75, 300, 675, and 330) | about 1 s a frame, with or without the smaller grids |
| 512 sources with the culled pairs dropped | 133 ms at 128 everywhere, 4.7 ms at `cellPixels` 4 |

Extended sources on the double Gauss at 1920 by 1280, `render.ghostScale` 0.25, Vulkan on an RTX A6000, render time of `lensed render` with the ghost layer only, against the same scene with every kept pair on its `cellPixels` grid:

| Case | Without the source rule | With it | Ghost layer |
|---|---|---|---|
| One disc of radius 2 degrees and radiance 300 at 12 degrees | 631 ms | 277 ms | energy within 0.13 percent; no pixel off by more than 2.5 percent of the peak |
| The same with the cell allowance at 0.5 and at 1 of the image radius | | 196 and 162 ms | largest difference 5.3 and 11.3 percent of the peak, with cell edges visible |
| A plate of 2000 by 2000 with bright areas of value 1 to 6, 512 sources extracted at threshold 1.0 (equal area radii up to 2.1 mm) | 20.0 s | 5.9 s | energy within 0.1 percent; largest difference 12 percent of the peak, along a straight crease of the fine grid that the coarser grid does not draw |
| The same plate with the culled pairs dropped | 16.1 s | 1.7 s | |
| The same plate with no floor of 16 cells per side (grids down to 2) | | | 5 to 11 percent of the ghost energy lost |
| 512 point sources, and one point source at 12 degrees | 2.50 s, 146 ms | 2.51 s, 142 ms | identical |
| 512 sources of radius 0.3 degrees on the `many` spiral | 8.5 s | 8.3 s | largest difference 0.09 percent of the peak |

- On the plate the culled pairs hold 64 percent of the ghost energy, and their 243,000 meshes at `culledGridSize` 8 take about 4.2 s of the 5.9 s.

`edgeDiffraction`:

- Each ghost samples the iris mask box filtered over its iris edge blur: the Fresnel scale `sqrt(lambda L)` of a straight edge at distance `L` from the screen (Born and Wolf, Principles of Optics, section 8.7) over the radius of the stop's image on the sensor, in stop UV (`ghostIrisBlur` in `core/ghosts.js`, `ghost_iris_blur` in lensed-core).
- The stop is imaged through every encounter after the path's first stop crossing by a paraxial trace of two rays from the stop plane (a reflection as a refraction into the negated index, the sensor plane as a flat mirror). `L` is the distance from the sensor to that image. The blur is capped at 1 and evaluated at `AUTO_FOCUS_LAMBDA_NM`.
- The engine builds mip levels of the iris mask, each the 2 by 2 box average of the one before (`fsIrisMip` in `kernels/iris.wgsl`). A ghost's quads sample the level `log2(blur * irisSize / 2)` (`irisLodOf` in `ghost_quads.wgsl`, word 2 of the path table).
- Each fragment samples the larger of that level and the level whose box filter spans the pixel's own footprint in the mask, from the fine stop UV derivatives (`irisLod`; `dpdxFine` and `dpdyFine`). The direct path's disks get the same.
- The mesh samples the mask only inside the stop's rim. The mass the filter carries past the rim is not drawn, and the ghost is not renormalized.
- The direct path has blur 0.
- With `edgeDiffraction` false every ghost samples level 0.

| Measurement | Result |
|---|---|
| Double Gauss wide open, one source at 12 degrees: energy kept by a ghost at blur 0.05, 0.16, 0.67 | 100, 97, 81 percent |
| The same: energy kept by the ghost layer | 99.96 percent |
| Parity page: ghost layer energy | within 1 percent |
| Double Gauss ghost blurs in stop UV | 0.0017 to 0.67, median 0.011, about 9 pixels at 1920 wide |
| Master Prime 50 and a 2x anamorphic 50mm median blur | 19 and 23 pixels |
