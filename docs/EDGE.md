# Edge flaring

Reports what the Double Gauss rig does with a bright source at or beyond the frame edge, and describes the plate edge rule and the ghost grid placement.

## Setup

Every number below uses this setup, traced with `core/trace.js`.

| Quantity | Value |
|---|---|
| Lens | `lenses/dgauss.50mm.json` |
| Wavelength | 550 nm |
| Efl | 50.25 mm |
| Iris | f/2 (open f-number 2.02, iris radius 1 in stop UV units) |
| Entrance pupil | z = 19.96 mm, radius 12.42 mm |
| Sensor | 36 by 24 mm at z = 68.05 mm |
| Half field of view | 19.7 degrees horizontal, 13.4 degrees vertical, 23.3 degrees diagonal |
| Emitter | one, at infinity, moved along +x unless stated otherwise |

Pupil quantities are measured on the entrance plane (z = entranceZ) with parallel rays, as the ghost grid uses it (Hullin et al. 2011, section 5).

## Mechanical vignetting of the direct path

Surviving pupil area at a field angle over the on axis area:

| Field (deg) | f/2 | f/4 | f/8 | f/2 radial extent (mm) | f/2 tangential half (mm) |
|---|---|---|---|---|---|
| 0 | 1.000 | 1.00 | 1.00 | -12.33 to 12.33 | 12.33 |
| 5 | 0.902 | 1.00 | 0.99 | -11.02 to 11.57 | 12.33 |
| 10 | 0.739 | 1.00 | 1.01 | -9.50 to 9.98 | 12.33 |
| 15 | 0.557 | 1.01 | 1.01 | -7.93 to 7.74 | 11.61 |
| 19.7 | 0.372 | 0.98 | 1.02 | -6.40 to 5.29 | 10.71 |
| 23.3 | 0.224 | 0.71 | 1.02 | -5.16 to 2.96 | 9.45 |
| 25 | 0.155 | 0.54 | 0.98 | -4.55 to 1.63 | 8.55 |
| 27 | 0.078 | 0.30 | 0.71 | -3.81 to 0.01 | 6.75 |
| 28 | 0.043 | 0.17 | 0.47 | -3.43 to -1.01 | 5.85 |
| 29 | 0.014 | 0.057 | 0.20 | -3.04 to -2.03 | 4.05 |
| 29.5 | 0.004 | 0.018 | 0.071 | -2.85 to -2.44 | 2.43 |

- Sampling: 140 by 70 rays over the upper half of the pupil. Values near 1 at f/4 and f/8 scatter by about 2 percent.
- The fraction decreases monotonically at f/2.
- The direct path is fully cut at 29.8 degrees at every aperture, the angle at which the two rim images meet.

The surviving region is a cat's eye. The front group rims (surfaces 0 to 4) set its lower radial edge and the rear group rims (surfaces 6 to 10) its upper radial edge. At 25 degrees:

| Clips removed | Lower radial edge (mm) | Upper radial edge (mm) | Fraction |
|---|---|---|---|
| none | -4.55 | 1.63 | 0.155 |
| rear group rims | -4.55 | 9.41 | 0.50 |
| front group rims | -10.18 | | 0.42 |

| Field (deg) | Region, radial by tangential (mm) |
|---|---|
| 25 | 6.2 by 17.1 |
| 28 | 2.4 by 11.7 |

A ghost of an off axis source is the iris image cut by two rim images, a lens or crescent shape on the sensor.

The primary image of the source leaves the sensor at about 19.9 degrees (image x = 17.79 mm at 19.7 degrees, 21.62 mm at 23.65 degrees). Between 19.9 and 29.8 degrees the lens passes direct light that lands outside the frame.

## Ghosts

The lens has 45 two reflection ghosts. Ghosts that pass the lens (alive) and that put light on the sensor (on sensor), from a 160 by 160 pupil grid per path:

| Field (deg) | Alive | On sensor |
|---|---|---|
| 0 | 45 | 45 |
| 10 | 45 | 45 |
| 15 | 43 | 43 |
| 19.8 | 37 | 35 |
| 23.65 | 33 | 26 |
| 25 | 31 | 21 |
| 28 | 20 | 15 |
| 30 | 14 | 12 |
| 34 | 9 | 9 |
| 40 | 7 | 6 |
| 50 | 4 | 3 |
| 60 | 3 | 3 |
| 70 | 1 | 1 |
| 75 | 0 | 0 |

- At 1.2 times the horizontal half field (23.65 degrees) the primary is off the sensor and 26 ghosts reach it.
- The last path to survive is ghost 0-1, up to 73 degrees.
- The lens model in this setup has no barrel or hood, and the surface semi diameters alone set the cutoff.

For a source along +x every ghost centroid lands on y = 0, the line through the image center and the source's image, and moves along it with the angle:

| Ghost | x at 23.65 degrees (mm) | x at 40 degrees (mm) |
|---|---|---|
| 6-8 | 19.8 (source side, partly off the sensor) | |
| 2-4 | 16.4 | |
| 0-4 | 9.9 | 1.4 |
| 2-6 | -18.4 (opposite side) | |
| 1-2 | | 11.0 |

Ghost 0-4, throughput times pupil area:

| Field (deg) | mm^2 |
|---|---|
| 0 | 1.85e-3 |
| 40 | 4.62e-2 (about 25 times the on axis value) |
| 45 | 1.43e-2 |
| near 48 | 0 (the path dies) |

Its reflections at the front surfaces approach grazing incidence, where Fresnel reflectance rises.

Total ghost throughput on the sensor (throughput times pupil area, summed over ghosts, 100 by 50 rays over the upper pupil half):

| Field (deg) | mm^2 |
|---|---|
| 12.5 | 7.19e-2 |
| 15 | 6.26e-2 |
| 19.5 | 3.58e-2 |
| 20 | 3.16e-2 |
| 24 | 1.36e-2 |
| 27.5 | 8.31e-3 |
| 30 | 7.98e-3 |
| 34 | 8.92e-3 |

- It changes by at most 17 percent between angles 0.5 degrees apart from 12 to 34 degrees.
- The largest step, at 24 degrees, is ghost 6-8, a compact ghost, crossing the sensor edge. Halving the angle step splits it into 5 and 13 percent.
- Ghost throughput is computed per path and does not depend on the direct path.
- A ghost that spills past the sensor edge, such as 1-2, loses the part that lands off the sensor as it moves.

## Two probe fit

A two probe fit probes each path at two field angles (the axis and the diagonal field edge, 23.3 degrees) and fits a grid center proportional to the field slope and one square half size.
The renderer places its grids with `GridPlacer` (Field placement, below).

Share of a path's surviving flux that the fitted square covers:

| Path | Field (deg) | Covered share |
|---|---|---|
| 3-7 | 5 | 0.61 |
| 3-7 | 10 | 0 |
| 0-7 | 10 | 0.58 |
| 0-7 | 19.8 | 0 |
| 3-6 | 28 | 0.96 |
| 3-6 | 34 | 0.59 |
| 3-6 | 36 | 0 |
| all paths | 33.7 | 0.97 |
| all paths | 55.5 | 0.074 |
| all paths | 68.5 | 0 |

Surviving pupil area over grid area, summed over paths:

| Field (deg) | Area ratio |
|---|---|
| 0 | 0.65 |
| 10.5 | 0.52 |
| 19.9 | 0.28 |
| 23.65 | 0.14 |
| 29.3 | 0.041 |
| 33.7 | 0.025 |

- A ghost that dies before the diagonal edge gets center slope 0 and keeps its on axis square: ghosts 0-7, 1-7, 3-7, and 6-7.
- Past the diagonal edge the center is extrapolated linearly.
- An emitter whose paths are all vignetted is traced.

## Field placement

`core/cutoff.js` probes each path at field angles 1 degree apart (`FIELD_STEP_DEG`), lazily, for parallel rays tilted along +x. A probe is rotated to any azimuth about the lens axis.

| Pass | Rays |
|---|---|
| Coarse line | 96 on the meridional plane (`COARSE_LINE`) |
| Coarse block | 16 by 8 over the upper half (`COARSE_RADIAL`, `COARSE_TANGENTIAL`) |
| Fine block | 20 by 10 over the coarse survivors (`FINE_RADIAL`, `FINE_TANGENTIAL`), grown while survivors touch its border |

The coarse pass covers every ray that can clear the first surface.
`fitField` fits, for an iris opening, the radial extent and tangential half of the survivors plus one fine spacing.

`GridPlacer` in `engine/lensed-pack/src/bounds.rs` places one rectangle per (emitter, path), with its radial side along the emitter's slope direction and its tangential side across it.
For an emitter between probed angles k and k + 1, at fraction w of the way, the rectangle blends the union of the fits at k - 1, k, and k + 1 with the union at k, k + 1, and k + 2 by w.
Both unions contain the fits at k and k + 1, and at a probed angle both sides take the same union: the rectangle is continuous as an emitter moves (`tests/edge.test.js`).
A path seen only by the probes on one side takes that side's union.

Measured against independent 100 by 100 sampling at off probe angles and two azimuths, with the union of the fits at k and k + 1 alone:

| Field (deg) | Surviving area over grid area |
|---|---|
| 0 | 0.68 |
| 19.9 | 0.61 |
| 23.65 | 0.54 |
| 29.3 | 0.62 |
| 40.2 | 0.62 |
| 47.5 | 0.59 |
| 62.5 | 0.48 |

- The rectangle covers all surviving flux (coverage 1.000) at every tested angle from 0 to 72.5 degrees.
- A probed field angle costs about 45 ms for the 46 paths of this lens.
- A plate whose emitters span 0 to 24 degrees probes 25 angles once per lens.

`fieldReach(table, dir, options)` tests vignetting for one direction. It returns:

| Field | Holds |
|---|---|
| `vignetted` | true when no tested path survives the lens |
| `onSensor` | true when a surviving ray of a tested path lands on the sensor |
| `paths` | per tested path, `{index, survives, onSensor}` |
| `pupilFraction` | the direct path's surviving entrance plane area over its on axis area, or null without a direct path |

| Option | Default | Does |
|---|---|---|
| `irisRadius` | 1 | Sets the iris opening in stop UV units. |
| `sensor` | the table's sensor | Sets the sensor rectangle `{width, height}` in mm. |
| `marginMm` | 0 | Grows the sensor rectangle by a margin. |
| `pathIndices` | every path | Limits the test to these paths. |

- A path survives when any of the probes at k - 1, k, k + 1, and k + 2 has survivors (`fieldWindow`), and lands when the survivors of any of them do.
- The mesh's ray trace decides how much of a path reaches the sensor.
- The placer skips an emitter for which no enabled path lands on the sensor.
- The table assumes a parallel bundle. For an emitter close to the lens it describes the bundle from infinity in the same direction.

## Off frame emitters

| Field | Default | Range | Does |
|---|---|---|---|
| `sources.overscan` | 0.5 | >= 0, fraction of the frame width and height per side | Sets the border around the frame where the sources pane shows emitters, places the manual source, and bounds the edge estimate. |

Emitters carry `inFrame`: whether the image of their direction at the rig's image scale lies on the sensor (`fieldPosition` and `imageScale` in `core/sources.js`). `fieldPosition` also returns `inOverscan`.
Position and USD emitters keep their measured directions. The lens alone clips them by field angle, through `fieldReach`.

## Plate edge rule

A luminance component that touches the plate edge is marked `edge: true` and is treated as a disk clipped by the plate (`edgeEstimate` in `core/sources.js`):

1. A circle is fitted by algebraic least squares (Kasa 1976) to the centers of the component's outline pixels: those with a 4 neighbor inside the plate and outside the component.
2. On each axis where the component touches exactly one edge, the emitter center moves to the fitted center, clamped to lie no further inside than the visible centroid and no further outside than `sources.overscan` times the plate size. On other axes it stays at the visible centroid. The radius is the smaller of the fitted radius and the distance from that center to the farthest outline pixel, plus half a pixel.
3. The solid angle is the visible one times the disk area over the visible pixel count, with the disk area at least the visible pixel count. `hiddenFraction` is 1 minus visible pixels over disk area.
4. A component whose outline no circle fits (fewer than three outline pixels, or all on one line) is not emitted. With `sources.track` on, the source's track carries it on from its last measured frame.
5. Radiance is ring weighted: each pixel's solid angle is divided by the fraction of its ring (around the estimated center, at its distance, 90 samples per ring) that lies inside the plate.

Emitter flux (luminance times solid angle) on a 360 by 240 plate, relative to the same source when it first touches the edge:

| Source | Hidden | Flux |
|---|---|---|
| Uniform disk, radius 8 px, leaving through the right edge | up to 87 percent | within 8 percent, center within 0.3 px |
| | 89 percent | 0.63 |
| Uniform disk, radius 20 px | up to 75 percent | within 4 percent |
| | 90 percent | 0.93 |
| | 94 percent | 0.89 |
| Disk with a bright core (Gaussian, sigma one third of the radius, peak 17 times the rim) | center inside the plate | within 3 percent |
| | 58 percent | 0.92 |
| | 65 percent | 0.76 |
| | 80 percent | 0.48 |
| | 89 percent | 0.19 |
| Uniform disk, radius 20 px, leaving diagonally through a corner | up to 45 percent | within 5 percent |
| | 73 percent (center on the corner) | 0.89 |
| | 80 percent | 0.78 |
| | 90 percent | 0.49 |

The sidecar's `sources.py` applies the same rule to EXR plates, and `host/py/tests/test_crosscheck_core.py` compares both on blobs that touch the edge.
It maps pixels through the image scale the page sends as `imageScaleMm`, and `host/py/tests/test_crosscheck_image_scale.py` compares both at close focus and for an anamorphic lens.

## Known limits

- The rule assumes a round source. A streak, window, or other elongated shape touching the edge gets a center and size from the circle that best fits its outline.
- Brightness in rings that are entirely hidden is not measured. The flux of a source with a bright core is underestimated once its center passes the edge.
- With few visible pixels (a sliver a pixel or two wide) the fit is poorly conditioned. The clamps bound the result and the estimate is coarse.
- A source entirely outside the plate gives no emitter in luminance mode. Position and USD modes and a manually placed off frame emitter stay continuous as a source leaves the frame.

## Sources

- Hullin, Eisemann, Seidel, Lee, "Physically-Based Real-Time Lens Flare Rendering", SIGGRAPH 2011.
- I. Kasa, "A circle fitting procedure and its error analysis", IEEE Transactions on Instrumentation and Measurement 25(1), 1976.
