# lens.surfaces

Lists the surfaces of the lens, scene side first.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `type` | `sphere` when `radius` is nonzero, else `flat` | `sphere`, `flat`, `stop`, `asphere`, `cylinder`, `biconic` | Selects the surface shape. |
| `radius` | 0 for `flat`, `stop`, `biconic` | nonzero for `sphere` and `cylinder`; 0 for `flat`, `stop`, `biconic` | Sets the radius of curvature in mm. |
| `thickness` | required | >= 0 | Sets the distance to the next vertex in mm. |
| `glass` | `"air"` | see Glass | Names the medium after the surface. |
| `semiDiameter` | required | > 0; at most `abs(radius)` for `sphere` and `cylinder` | Sets the clear radius in mm. |
| `coating` | `{"type": "none"}` | see Coatings | Sets the coating of the surface. |
| `edgeFinish` | absent | `none`, `ground`, `inked`, `anodized` | Sets the rim finish of this surface over `lens.edgeFinish`. |
| `conic` | 0 | finite | Sets the conic constant k of an `asphere`. |
| `coefficients` | `[0, 0, 0, 0]` | up to 10 finite numbers | Lists the even asphere terms `[A4, A6, ..., A22]`. |
| `oddCoefficients` | absent | up to 10 finite numbers | Lists the odd asphere terms `[A3, A5, ..., A21]`. |
| `a2` | absent | finite | Sets the asphere term A2 of r^2. |
| `axis` | 0 | finite, radians | Rotates the power direction of a `cylinder` or the frame of a `biconic` from +x. |
| `radiusX`, `radiusY` | required for `biconic` | finite, at least one nonzero; 0 is flat in that section | Set the section radii of a `biconic` in mm. |
| `conicX`, `conicY` | 0 | finite | Set the section conics of a `biconic`. |
| `figure` | absent | object | Adds a figure error to the surface's height: concentric ripple and random irregularity. |

- A lens has exactly one stop. Its `semiDiameter` is the maximum iris opening, and `iris.fNumber` scales the iris inside it.
- The only reflection at the stop is at the front face of the iris blades (`iris.faceReflectance`).

`asphere`: an asphere, rotationally symmetric about the axis.

- Sag from the vertex at radial height r: `z(r) = c r^2 / (1 + sqrt(1 - (1 + k) c^2 r^2)) + A2 r^2 + A3 r^3 + A4 r^4 + A5 r^5 + ... + A21 r^21 + A22 r^22` (ISO 10110-12 and the Zemax OpticStudio Even Asphere surface for the even terms from A4; the Zemax OpticStudio Odd Asphere surface for A2 and the odd terms).
- `radius` is 1 / c with the sphere sign convention, 0 for a flat base. A flat base can carry every term.
- `conic` k: 0 sphere, -1 paraboloid, below -1 hyperboloid, between -1 and 0 prolate ellipsoid, above 0 oblate ellipsoid.
- `coefficients` entry j is the coefficient of r^(2j + 4) in mm^(-2j - 3). A4 is in mm^-3.
- `oddCoefficients` entry j is the coefficient of r^(2j + 3) in mm^(-2j - 2). A3 is in mm^-2.
- `a2` is the coefficient of r^2 in mm^-1.
- Arrays of `coefficients` shorter than 4 are padded with zeros to `[A4, A6, A8, A10]`. Arrays of 5 to 10 entries are kept as given. Holes are zeros. More than 10 entries are rejected.
- `oddCoefficients` is kept as given, with holes as zeros. More than 10 entries are rejected. Normalization adds neither `oddCoefficients` nor `a2` to a surface without them.
- `1 - (1 + k) c^2 r^2` must be positive out to `semiDiameter`.
- The paraxial solver uses the vertex curvature 1 / radius + 2 a2 (2 a2 on a flat base). The conic and the terms from A3 do not enter it.
- Intersection is Newton iteration on `z(r(t)) - z(t)` along the ray, from the hit on the vertex sphere (the vertex plane when the base is flat or the sphere misses).
- The normal is the normalized gradient `(2 z'(rho) x, 2 z'(rho) y, -1)` with rho = r^2.
- The even polynomial is evaluated by Horner's rule in the normalized height t = rho / semiDiameter^2 with the terms B(2j + 4) = A(2j + 4) semiDiameter^(2j + 4) in mm (`asphereTerms` and `asphereRhoScale` in `core/trace.js`), in `core/trace.js` and `kernels/trace.wgsl`. B(2j + 4) is the sag of that term at the semi diameter.
- The odd polynomial is `sqrt(t) t` times the Horner sum of C(2j + 3) t^j with C(2j + 3) = A(2j + 3) semiDiameter^(2j + 3) in mm (`asphereOddTerms`), and the A2 term is B2 t with B2 = A2 semiDiameter^2 in mm (`asphereA2Term`).
- With rho = r^2, the derivative of the sag with respect to rho gains A2 + the sum over j of (j + 1.5) A(2j + 3) rho^(j + 0.5).

| Constant | `core/trace.js` | `kernels/trace.wgsl` |
|---|---|---|
| `ASPHERE_TOLERANCE_MM`, the Newton step at which iteration stops | 1e-12 mm | 1e-5 mm |
| `ASPHERE_MAX_ITERATIONS`, the steps after which the ray misses | 20 | 20 |
| `ASPHERE_MAX_COEFFICIENTS` | 10 | 10 |
| `ASPHERE_MAX_ODD_COEFFICIENTS` | 10 | 10 |

On a 60 mm semi diameter paraboloid with every term from A4 to A22, the float32 sag differs from the float64 sag by at most 1.4e-6 mm out to the rim, and with the odd terms from A3 to A21 and an A2 term added by at most 1.2e-6 mm (`tests/parity.html`).

`cylinder`: a circular cylinder whose axis lies in the x y plane.

- `radius` follows the sphere sign convention.
- `axis` is the angle of the power direction from +x. 0 puts the cylinder axis along y and the power in x. pi / 2 puts the power in y.
- With u = x cos(axis) + y sin(axis), the surface is `u^2 + (z - vertexZ - radius)^2 = radius^2` on the vertex side, intersected in closed form with the hemisphere rule of a sphere.
- The normal has no component along the cylinder axis.
- The paraxial solver uses curvature `cos^2(axis) / radius` in the x z section and `sin^2(axis) / radius` in the y z section. This is exact when every cylinder axis is along x or y.

`biconic`: a surface with its own radius and conic in two perpendicular sections.

- With u = x cos(axis) + y sin(axis), v = -x sin(axis) + y cos(axis), cx = 1 / radiusX, cy = 1 / radiusY, the sag is `z = (cx u^2 + cy v^2) / (1 + sqrt(1 - (1 + kx) cx^2 u^2 - (1 + ky) cy^2 v^2))` (the Biconic surface of Zemax OpticStudio, the base of the CODE V anamorphic asphere AAS).
- Equal radii and conics give the sphere or conic of revolution. `radiusY` 0 with `conicX` 0 gives the cylinder of radius `radiusX` and the same `axis` (`tests/biconic.test.js`).
- It agrees with a toroid (a circle swept about an axis) to second order in height and differs at fourth order.
- The square root argument must be positive out to `semiDiameter` in both sections.
- Intersection is Newton iteration on `z(x(t), y(t)) - z(t)` with the asphere tolerance and iteration limit, from the hit on the vertex sphere of the larger section curvature (the vertex plane when that sphere misses or its hit lies outside the surface).
- The normal is the normalized gradient `(dz/dx, dz/dy, -1)`.
- The paraxial solver uses `cx cos^2(axis) + cy sin^2(axis)` in the x z section and `cx sin^2(axis) + cy cos^2(axis)` in the y z section, exact when `axis` is a multiple of pi / 2.
- Anamorphic asphere terms (separate even coefficients in x and y) are not supported.

`figure`: the surface's departure from its design, a height h(x, y) in nanometers added to its sag.

| Field | Default | Range | Does |
|---|---|---|---|
| `ringsNm` | 0 | >= 0 | Sets the height amplitude of the concentric ripple. |
| `ringsPeriodMm` | 0.5 | > 0 | Sets the radial period of the concentric ripple. |
| `irregularityNm` | 0 | >= 0 | Sets the rms height of the irregularity. |
| `irregularityMm` | 2 | > 0 | Sets the cell length of the irregularity. |
| `seed` | 1 | integer in [0, 2^32 - 1] | Seeds the irregularity. |

- The ripple is h = `ringsNm` sin(2 pi r / `ringsPeriodMm`), r the distance from the axis, the turning or molding marks of an asphere.
- The irregularity is h = A N(x / L, y / L), L = `irregularityMm`, N the unit value noise of the walls' waviness (`wall_noise` in `engine/lensed-core/src/wallsurface.rs`, not repeating over a lens), and A = `irregularityNm` / 0.2144, the rms of N being sqrt(1 / 12) 26 / 35.
- The intersection is the design surface's. The normal is tilted by the gradient of h: with the design normal n, the normal is (n_x / -n_z + dh/dx, n_y / -n_z + dh/dy, -1) normalized (`surface_normal` in `engine/lensed-core/src/trace.rs`, `surfaceNormal` in `kernels/trace.wgsl`). This is the thin perturbation limit, valid while h is small against the ray's path through the surface.
- Every path that meets the surface takes the tilt: the direct path, its depth of field kernels, the reflection ghosts, and the wave image. A ghost reflecting at the surface is steered by twice the tilt, a refracted ray by (n2 - n1) times it.
- The rig panel's Condition group sets the figures from a build quality (condition presets below). The Surface figure table under its Advanced disclosure edits the figure of each surface but the stop, and its all row sets every surface at once, surface k taking the seed plus k.
- A ray grid must resolve the ripple to show it: at least 4 samples per period across the beam at the surface (`ghosts.gridSize`, `depthOfField.pupilSamples`).
- The surface packs its seed in word 35 and the ripple amplitude in mm, the ripple wavenumber 2 pi / period, the irregularity amplitude A in mm, and 1 / L in words 36 to 39 of its 160 byte Surface entry (`pack_surfaces` in `engine/lensed-pack/src/lens.rs`, `packSurfaces` in `host/web/gpu/lensBuffers.js`).

## condition presets

Set the build quality and the wear of a lens from two named levels and one seed. `core/conditionpresets.js`, the Condition group of the rig panel and the Condition section of the Quick tab.

- Build sets `figure` on every surface but the stop and a surface with air on both sides, and `lens.edgeFinish` with `edgeScatter.enabled` on. It removes every `surface.edgeFinish`.
- Wear sets `dust`, `scratches`, `smudge`, and `haze` of the front and rear elements and switches `contamination.enabled` on. Drops, the pane, and the inner dust stay as set.
- A menu reads `custom` when the fields match no level.
- Surface k takes the seed plus k. The dust, scratches, and smudge seeds are the seed plus 1, 2, and 3 on the front element and plus 11, 12, and 13 on the rear.
- A new seed writes a matching level again with that seed. Fields that match no level keep their values and take the new seeds.

Build:

| Level | Irregularity, peak to valley at 632.8 nm | Ripple on an asphere (nm) | Ripple period (mm) | `lens.edgeFinish` |
|---|---|---|---|---|
| `perfect` | 0 | 0 | | `none` |
| `precision` | 1/10 wave | 3 | 0.5 | `inked` |
| `standard` | 1/4 wave | 8 | 0.5 | `inked` |
| `commercial` | 1/2 wave | 20 | 0.5 | `ground` |
| `economy` | 1 wave | 40 | 1 | `ground` |

- `irregularityNm` is the peak to valley over 2 sqrt 3, the ratio of the defocus Zernike term, times a share drawn per surface from [0.4, 1].
- `ringsNm` is the level's ripple times its own share from [0.4, 1] on a surface of type `asphere`, and 0 on any other.
- `irregularityMm` is half the surface's semi diameter, at least 0.5 mm.
- The irregularity levels are the precision, standard, and commercial surface accuracy grades of optical shop tolerance charts (Optimax, "Optical Manufacturing Tolerance Chart"; Edmund Optics, "Understanding Optical Specifications"). The ripple amplitudes and the economy level are assumptions.

Wear (dust levels are IEST-STD-CC1246E cleanliness levels):

| Level | Front element | Rear element |
|---|---|---|
| `clean` | nothing | nothing |
| `used` | dust 600 | nothing |
| `worn` | dust 800, 12 scratches 10 mm by 2 um at strength 0.5 | dust 400 |
| `neglected` | dust 1000, 40 scratches 12 mm by 3 um at strength 0.6, a smudge of radius 10 mm and 200 nm, haze 4 nm rms | dust 600 |

- `clean` and `used` are the contamination presets `clean` and `lightDust`.

| Measurement: frame sum over the frame of `clean`, startup manual source, 1920 by 1280 | dgauss.50mm | summicron-1976.50mm |
|---|---|---|
| `used` | 0.998 | 0.998 |
| `worn` | 0.993 | 0.993 |
| `neglected` | 0.969 | 0.973 |
