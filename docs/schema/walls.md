# lens.walls

Lists coaxial cylinders that reflect and block light between elements and behind the last surface. Optional, absent by default.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `radiusMm` | required | > 0, above the semi diameters of the surfaces around its gap | Sets the cylinder radius. |
| `zStartMm` | required | at or behind the first surface vertex | Sets where the wall starts in the lens frame. |
| `zEndMm` | required | above `zStartMm`, at most the next vertex z (the sensor z in the last gap) | Sets where the wall ends. |
| `reflectance` | 0.053 | [0, 1) | Sets the normal incidence reflectance R0 of the wall. |
| `roughnessNm` | 55 | >= 0 | Sets the rms roughness sigma that attenuates the specular reflection. |
| `finish` | absent (`none`) | `none`, `ground`, `inked`, `anodized` | Sets the diffuse finish the edge scatter reads. |
| `wavinessRad` | 0 | [0, 0.5] | Sets the rms slope of the wall's waviness along the axis. |
| `wavinessMm` | 2 | > 0 | Sets the cell length L of the waviness. |
| `grooveMm` | 0.1 | > 0 | Sets the pitch of the turning marks. |
| `grooveDepthUm` | 0 | >= 0 | Sets the sinusoidal height amplitude a of the turning marks. |
| `grooveOrders` | 6 | integer in [0, 64] (`MAX_GROOVE_ORDERS`) | Sets the highest diffraction order traced on each side of order 0. |
| `seed` | 1 | integer in [0, 2^31 - 1] | Seeds the waviness. |

The defaults are `WALL_DEFAULTS` in `core/rig.js` and `WALL_SURFACE_DEFAULTS` in `core/wallsurface.js`.

- A wall lies in the air gap that begins at the last surface vertex at or before `zStartMm` (`wallGap` in `core/rig.js`). The gap after the last surface reaches the sensor. The medium of the gap must be air.
- Each wall adds one wall path `"w-n"` after every other ghost: the direct path with one specular reflection off wall n, `{wallAt: n}`.
- The wall encounter has index surface count + 1 + n and follows the surface that begins its gap (`encounterSurface` in `core/trace.js`).
- The ray meets the cylinder from inside at the root where it leaves it (`intersectWall`), dies when that point lies outside the wall's z range, and reflects about the inward radial normal.
- The reflectances `wallReflectanceSP` are the Fresnel s and p reflectances of a smooth dielectric of index `n = (1 + sqrt(R0)) / (1 - sqrt(R0))` (Born and Wolf, Principles of Optics, section 1.5) times the specular attenuation of a rough surface with Gaussian heights, `exp(-(4 pi sigma cos(theta) / lambda)^2)` (Davies 1954, Proc. IEE 101, 209; Bennett and Porteus 1961, JOSA 51, 123).
- Black anodized surfaces are reported as diffuse at small angles of incidence with a specular component at high angles (Photon Engineering, "Modeling scatter from anodized surfaces", FRED knowledge base).
- On every path a ray dies when a leg between two encounters, or the leg from its last hit to the sensor plane, reaches beyond a wall's radius inside its z range (`wallLegRatio`).
- The GPU grid trace records the hit's distance from the middle of the z range over half its length, and the leg radius over the wall radius, in `relRadius` and cuts them per fragment.
- A wall path crosses the stop once. Its stop UV and mesh are those of the direct path, it is drawn by the ghost machinery, and its iris edge blur is 0 (`ghostIrisBlur`).
- A path holds one wall bounce. Light that would reach a second wall, or the same wall again, leaves the path.
- `lens.barrel.enabled` false switches off every wall, the barrel's and the rig's own list. A wall list in the rig, even an empty one, overrides an enabled barrel. A wall list with no barrel section is drawn as it is.
- `tools/walls.mjs <rig> [--clearance mm]` prints the derived wall list as a rig patch, with an optional mount throat from `--throat-diameter` and `--flange`.
- The rig panel's add button puts a wall in the air gap after the selected surface, or in the last gap with no surface selected, 1 mm outside the larger rim of the gap, from vertex to vertex, with `WALL_DEFAULTS` and no finish.
- Removing the last wall in the rig panel keeps the empty list. The reset button drops the list.
- `docFromRig` in `host/web/app.js` drops a wall list that equals the barrel's derived walls apart from the seed (`wallsAreBarrels` in `core/rig.js`).
- The walls join the field probe geometry key of the browser engine.
- In `kernels/trace.wgsl` a wall is a `Surface` entry of kind 6 after the sensor plane entry (`packSurfaces`), and word 11 of `LensInfo` holds the wall count.

| Default | Source |
|---|---|
| `reflectance` 0.053 | Normal incidence reflectance of a dielectric of index 1.6, about that of an anodic aluminum oxide film. |
| `roughnessNm` 55 | Rms of a Gaussian surface with the Ra of 44.1 nm reported for black anodized 6061 aluminum (Wang, Yuan, Tan, Zheng, Acta Optica Sinica 40(21), 2129002, 2020, table only; rms = Ra sqrt(pi / 2)). |

Both are assumptions, not measurements of a lens barrel.

| Angle of incidence | Wall reflectance at 550 nm with the defaults |
|---|---|
| 0 degrees | 1.1 percent |
| 60 degrees | 7.1 percent |
| 80 degrees | 38 percent |

## Wall surface

Gives a wall waviness and turning marks. `core/wallsurface.js`, with the same functions in `kernels/trace.wgsl` and `engine/lensed-core/src/wallsurface.rs`.

Waviness:

- The wall is r = R - H(z, s) with s the arc length and H = A h(z / L, theta N / (2 pi)).
- h is a value noise on an integer lattice with smoothstep interpolation, periodic around the wall over N = round(2 pi R / L) cells (`wallCells`, computed on the CPU and packed).
- The lattice values come from u32 integer mixing of the lattice point and the seed (`latticeValue`), with the top 24 bits as the fraction.
- L = `wavinessMm` and A = `wavinessRad` L / sqrt(26 / 175). sqrt(26 / 175) is the rms of dh/du (`NOISE_SLOPE_RMS`: var(b - a) = 1 / 6, the mean of s'(t)^2 is 6 / 5, the mean of (1 - s)^2 + s^2 is 26 / 35). The rms slope along the axis is `wavinessRad`.
- `wallSlopes` returns the field's slopes at a hit, (H_z, H_s) in radians.
- `wallTiltedNormal` returns the inward normal tilted by a slope pair (tz, ts): n0 - tz e_z - ts e_theta, normalized.
- The trace reflects off the smooth cylinder, off the normal tilted by a given pair (`options.wallTilt` of `traceRay` in `core/trace.js`, `TraceOptions::wall_tilt`, the `wallTilt` argument of `traceRay` in `kernels/trace.wgsl`), or off the field's slopes at each ray's own hit (`options.wallFacets`, `TraceOptions::wall_facets`).
- The reflection, the Fresnel factors, and the roughness attenuation use the tilted normal.

Grooves:

- Circumferential turning marks of pitch `grooveMm` and sinusoidal height amplitude a = `grooveDepthUm` diffract as a thin phase grating (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.4.4).
- Order m carries J_m(phi)^2 of the reflected light, phi = 4 pi a cos(theta) / lambda, with theta the incidence angle at the wavy normal.
- The z component of the reflected direction moves by m lambda / `grooveMm` (the grating equation). The angular component is kept and the radial component is turned inward to unit length.
- An order whose direction cannot be unit length is evanescent and its light is lost (`grooveOrder`).
- J_m is the midpoint rule with 48 points (`BESSEL_SAMPLES`) on (1 / pi) int_0^pi cos(m t - x sin t) dt (Watson, A Treatise on the Theory of Bessel Functions, section 2.2).
- For deep marks at steep incidence the envelope of the orders is the geometric spread of the marks' slopes, 2 x 2 pi a / pitch.
- A grooved wall has one wall path per order from -`grooveOrders` to `grooveOrders`, each traced and drawn per wavelength as any wall path.
- The order rides on the wall encounter (`encounterSequence`) and in bits 20 to 30 of its code as an 11 bit two's complement integer (`encodeEncounters`), 0 for every other encounter.
- The peak to valley height of turning marks is about f^2 / (8 r) for feed f and tool nose radius r (the kinematic roughness of turning): 3.1 um for f 0.1 mm and r 0.4 mm. An amplitude of 0.3 to 1.5 um is the range of a bare turned bore.
- Every default other than 0 is an assumption, not a measurement of a lens barrel.

Packing: in `kernels/trace.wgsl` a wall's `Surface` entry carries `wavinessRad`, `wavinessMm`, `grooveMm`, and `grooveDepthUm` in words 12 to 15 (`terms0`), its seed in word 22 (`coatingIndex`), and N in word 23 (`pad0`).

| Lens and source | Wall surface | Result |
|---|---|---|
| A 35 mm lookalike outside the public library, source at (24, 5) degrees | 0.02 rad over 1 mm | The arc breaks into braided strands. |
| A 35 mm lookalike outside the public library, source at (24, 5) degrees | 0.08 rad over 0.8 mm | The arc sprays into a fan of dispersed streaks. |
| 30 to 50 mm from the wall to the sensor | slope of 0.01 rad | The light moves about 40 pixels. |

## Facet cells

Draw the wall path of a wavy wall as one flat facet per grid cell.

- A wall path off a wall with `wavinessRad` above 0 is flagged in the path table (`PATH_WAVY`, word 3; `engine/lensed-pack/src/pack.rs`).
- Its meshes take twice the rig's grid (`buildMeshes`, `path_meshes`). The chunk buffers are sized for the largest span.
- The grid is laid out as (g / 2)^2 cells of four unshared corners, 4 entries per cell in the order (i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1) (`kernels/ghost_grid.wgsl`).
- Each corner's ray is traced off the smooth wall to its hit (`TraceResult.wallHit` and `wallSurface` in `trace.wgsl`). The field's slopes there are the corner's tilt (`facetTilt`, `wallSlopes`), and the corner is traced again with that tilt.
- The source Jacobian of an extended emitter is taken with the corner's tilt.
- `kernels/ghost_quads.wgsl` reads a cell's entries through `cellCorners` for either layout (`cellsPerSide`, `isFacet`). A facet cell's corners take the density of their own cell.
- A facet cell is drawn as a tent splat with its live corners' mean attributes (`facetSplat`), in both pipelines and for every emitter kernel. It is drawn with any live corner (`facetLive`) and carries its live corners' share of the energy of its four shared layout cells.
- The splat's axes are the live corners' long axis and its perpendicular, with half extents equal to their spread along each. The tent integrates to the product of its half extents.
- Each half extent is at least the footprint side (one layer pixel) and, for an extended emitter, the radius of the source's image through the path at that cell (the square root of the largest determinant of the live corners' source maps).
- The vertex density pass binds the path table for the layout.
- The field probes of such a path trace the cone of each sample (`coneTilts` in `core/cutoff.js`, `cone_tilts`): the smooth wall and one rms slope each way along the axis and around the circumference. A sample lives when any member lives, its throughput is the members' mean, and the fit's landing extremes take every member's.
- A wavy wall path costs two traces per grid entry at four times the entries, about eight times a smooth wall path.
- The model is one surface traced per facet, not the slope distribution's average (Beckmann and Spizzichino, The Scattering of Electromagnetic Waves from Rough Surfaces, 1963, chapter 5): a lit patch of a few millimeters holds tens of 0.8 mm facets, and the average correlates 0.3 to 0.4 with the references below.

`tests/parity.js` compares the drawn image with the same surface traced ray by ray on the CPU (`cpuPathImage`, `wallFacets`).

| Check | Limit |
|---|---|
| Correlation of the two images after a blur | at least `ROUGH_WALL_CORRELATION` (0.85) |
| GPU wall path energy over the direct path's, against the CPU trace's | within `ROUGH_WALL_TOLERANCE` (0.2) |
| Largest pixel over its window mean | at most `ROUGH_WALL_DOT_LIMIT` (3) |

Measured on a 35 mm lookalike lens outside the public library with a source at (24, 5) degrees, against references of 100000 to 300000 landed rays, blurred by 6 pixels:

| Barrel | Correlation at `ghosts.gridSize` 128 | At 256 |
|---|---|---|
| `vintage` preset (0.02 rad over 1 mm) | 0.96 | 0.99 |
| `rough` preset (0.08 rad over 0.8 mm) | 0.89 | 0.96 |
| `rough` preset at 0.0014 mm clearance, plate shot | 0.56 | 0.68 |

The wall path's energy over the direct path's is within 13 percent of the reference's on the first two rows.
