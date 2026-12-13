# contamination

Places dust, scratches, smudges, haze, and water drops on the front and rear elements as a complex transmission screen over stop UV, and draws the light they scatter. `core/contamination.js`, `kernels/contamination.wgsl`, `engine/lensed-pack/src/stages/contamination.rs`, `engine/lensed-pack/src/stages/disks.rs`, `engine/lensed-gpu/src/stages/dust.rs`.

Hullin 2011 section 6 places dust and scratch textures on the aperture before the starburst FFT. Ritschel, Ihrke, Frisvad, Coppens, Myszkowski, Seidel, "Temporal glare: real-time dynamic simulation of the scattering in the human eye", Computer Graphics Forum 28(2), 2009, model scatter with pupil plane textures and particles.

| Field | Default | Range | Does |
|---|---|---|---|
| `enabled` | true | boolean | Switches every component at once and leaves each component's own `enabled` as it is. |
| `gain` | 1 | >= 0 | Scales the contamination layer: dust halos, scratch streaks, and smudge and haze scatter. |
| `minValue` | 1e-5 | >= 0 | Sets the smallest displayed value a scratch streak is drawn down to. 0 draws every streak to `SCRATCH_ZEROS` (16) zeros. |

`front` and `rear` hold the same components. The front drops seed is 4; the rear seeds are 11, 12, 13, and 14.

| Field | Default | Range | Does |
|---|---|---|---|
| `dust.enabled` | false | boolean | Switches dust on. |
| `dust.level` | 2000 | > 1 | Sets the IEST-STD-CC1246E cleanliness level L. |
| `dust.minSizeUm` | 50 | >= 1 | Sets the smallest particle drawn. |
| `dust.diffuse` | 0 | [0, 1] | Sets the share of the light a speck blocks that it sends on into the lens as diffuse light. |
| `dust.seed` | 1 | integer in [0, 2^32 - 1] | Seeds the particle positions (mulberry32). |
| `scratches.enabled` | false | boolean | Switches scratches on. |
| `scratches.count` | 60 | integer in [0, 10000] (`MAX_CONTAMINATION_COUNT`) | Sets the number of scratches. |
| `scratches.lengthMm` | 15 | > 0 | Sets the scratch length. |
| `scratches.widthUm` | 4 | > 0 | Sets the scratch width. |
| `scratches.widthVariation` | 0.4 | >= 0 | Sets the standard deviation of the natural log of the width. |
| `scratches.angle` | 30 | finite, degrees from +u | Sets the mean direction. |
| `scratches.angleSpread` | 8 | finite, degrees | Sets the range of directions around `angle`. |
| `scratches.arcRadiusMm` | 150 | >= 0 | Sets the arc radius of curved scratches. 0 draws straight scratches. |
| `scratches.strength` | 0.8 | [0, 1] | Sets the amplitude transmission inside a scratch to `1 - strength`. |
| `scratches.seed` | 2 | integer in [0, 2^32 - 1] | Seeds the scratch positions. |
| `smudge.enabled` | false | boolean | Switches the smudge on. |
| `smudge.radiusMm` | 12 | > 0 | Sets the radius R of the oil film patch. |
| `smudge.thicknessNm` | 400 | >= 0 | Sets the film thickness at the center. |
| `smudge.rmsNm` | 60 | >= 0 | Sets the rms thickness of the fine streak structure. |
| `smudge.streakWidthUm` | 8 | > 0 | Sets the correlation length across the wipe. |
| `smudge.streakLengthUm` | 400 | > 0 | Sets the correlation length along the wipe. |
| `smudge.wipeAngle` | 0 | finite, degrees from +u | Sets the wipe direction. |
| `smudge.wipeRadiusMm` | 15 | >= 0 | Sets the distance from the smudge center to the center of a circular wipe. 0 is a straight wipe. |
| `smudge.tailExponent` | 2 | 0, or > 1 | Sets the exponent C of the K-correlation spectrum. 0 gives a Gaussian correlation. |
| `smudge.ridgeCount` | 40 | integer in [0, 10000] | Sets the number of dominant wipe ridges. |
| `smudge.ridgeThicknessNm` | 300 | >= 0 | Sets the ridge thickness. |
| `smudge.ridgeWidthUm` | 30 | > 0 | Sets the ridge width. |
| `smudge.index` | 1.48 | >= 1 | Sets the refractive index of the film. |
| `smudge.seed` | 3 | integer in [0, 2^32 - 1] | Seeds the smudge center and ridges. |
| `haze.enabled` | false | boolean | Switches haze on. |
| `haze.rmsNm` | 10 | >= 0 | Sets the rms thickness of the fine structure. |
| `haze.correlationUm` | 2 | > 0 | Sets the isotropic correlation length. |
| `haze.index` | 1.5 | >= 1 | Sets the refractive index. |
| `drops.enabled` | false | boolean | Switches water drops on. |
| `drops.coverage` | 0.05 | [0, 0.9] | Sets the fraction of the element's clear aperture the drops cover. |
| `drops.radiusMinMm` | 0.2 | > 0 | Sets the smallest drop radius. |
| `drops.radiusMaxMm` | 1.5 | >= `radiusMinMm` | Sets the largest drop radius. |
| `drops.contactAngle` | 40 | degrees in (0, 90] | Sets the contact angle of the drops on the glass. |
| `drops.seed` | 4 | integer in [0, 2^32 - 1] | Seeds the drop sizes and positions. |
| `texture` (dust, scratches, smudge, haze) | `""` | string | Names an image, relative to the repository root, in place of the procedural pattern. |

`contamination.pane`: a pane of glass in front of the lens, such as a filter, a window, or a matte box glass, with dust and drops on its front face.

| Field | Default | Range | Description |
|---|---|---|---|
| `distanceMm` | 100 | > 0 | Sets the distance of the pane in front of the first surface's vertex. |
| `index` | 1.52 | >= 1 | Sets the refractive index of the pane. |
| `drops.enabled` | false | boolean | Switches water drops on the pane on. |
| `drops.coverage` | 0.05 | [0, 0.9] | Sets the fraction of the pane the drops cover. |
| `drops.radiusMinMm` | 0.2 | > 0 | Sets the smallest drop radius. |
| `drops.radiusMaxMm` | 1.5 | >= `radiusMinMm` | Sets the largest drop radius. |
| `drops.contactAngle` | 40 | degrees in (0, 90] | Sets the contact angle of the drops on the glass. |
| `drops.seed` | 24 | integer in [0, 2^32 - 1] | Seeds the drop sizes and positions. |
| `dust.enabled` | false | boolean | Switches dust on the pane on. |
| `dust.level` | 2000 | > 1 | Sets the cleanliness level (IEST-STD-CC1246E). |
| `dust.minSizeUm` | 50 | >= 1 | Sets the smallest particle drawn. |
| `dust.diffuse` | 0 | [0, 1] | Sets the share of the light a speck blocks that it sends on as a Lambertian lobe. |
| `dust.seed` | 21 | integer in [0, 2^32 - 1] | Seeds the particle sizes and positions. |

`contamination.inner`: dust on one lens surface ahead of the stop, on its air side.

| Field | Default | Range | Description |
|---|---|---|---|
| `surface` | 1 | integer >= 1 | Sets the index into lens.surfaces of the surface that carries the dust. |
| `dust.enabled` | false | boolean | Switches the inner dust on. |
| `dust.level` | 2000 | > 1 | Sets the cleanliness level (IEST-STD-CC1246E). |
| `dust.minSizeUm` | 50 | >= 1 | Sets the smallest particle drawn. |
| `dust.diffuse` | 0 | [0, 1] | Sets the share of the light a speck blocks that it sends on as a Lambertian lobe. |
| `dust.seed` | 31 | integer in [0, 2^32 - 1] | Seeds the particle sizes and positions. |

A surface at or after the stop, the first surface, or a surface with glass on both sides carries no inner dust.

- A texture covers stop UV [-1, 1], column 0 at u = -1, row 0 at v = 1, and is read as Rec. 709 luma of its stored values over 255.
- A dust or scratch texture is the intensity transmission. A smudge texture replaces `m`. A haze texture is its coverage.
- The app loads a texture when the rig names it and leaves the component out until it has loaded. The desktop app's native render reads it from the folder the app's files are in. The Nuke, OpenFX, After Effects, and command line hosts refuse a rig that names a texture.
- The contamination layer is drawn whenever a component is on, whether or not the starburst and the glare are.
- The contamination screen dims the direct path, every ghost, the starburst texture, and the glare, whatever `gain` is.
- `minValue` is in pixel value units after the source's color, the largest of its fractions, and `2^render.exposure`. Past its first zeros a streak is at most its fringe envelope `k pi / (2 sqrt 2) / (2 pi^2 a^2)` times the peak `1 / (sqrt(2 pi) sb)` of its profile across, and it is cut at the distance `a` where that bound reaches `minValue` (`streakReach`).
- With 512 sources and every section on, `minValue` 1e-5 draws a frame in 1.4 s against 12 s at 0. On one source at 20000 it changes the display by less than 0.1 code value at 8 stops over.

Mapping:

- Front element millimeters map to stop UV through the paraxial entrance pupil radius.
- Rear element millimeters map through the radius of the axial image cone at the rear vertex, `D * exitPupilRadius / (sensor.z - exitPupilZ)`, with `D` the distance from the rear vertex to the sensor.
- The screen of the iris, starburst, and ghosts is the axial footprint's, as are dust and haze for every source.

Footprints of scratches and smudges (`footprintCenter` and `sourceFractions` in `core/contamination.js`):

- On the front element the beam of a source at field tangent t crosses the front vertex plane centered at `t (zEP - zF)`, with zEP the paraxial entrance pupil and zF the front vertex.
- On the rear element the cone toward image point x crosses the rear vertex plane centered at `x (zR - zXP) / (zS - zXP)`, with zXP the exit pupil, zR the rear vertex, and zS the sensor (Smith, Modern Optical Engineering, chapter 6).
- The footprint is the iris outline at `irisScale` about that center, sampled on a 64 by 64 grid for a smudge's fraction and at 64 points along a scratch for its length inside.
- A source lights the scratches, the smudge ridges, the part of a smudge, and the dust specks its footprint covers.
- Each source's smudge and scratch patterns take fraction components of their own after the haze components. A pattern with fraction 0 is not drawn.
- The shift is taken from the y section for both axes. An anamorphic lens's x section is approximated.

`dust`:

- Opaque discs are placed uniformly over stop UV [-1, 1].
- Sizes follow the cleanliness level law of IEST-STD-CC1246E, `log10 N(x) = 0.926 (log10^2 L - log10^2 x)`, N the count per 0.1 m^2 of size x micrometers or larger.
- An element holds at most 16384 particles (`MAX_PARTICLES`). Beyond that the smallest size is raised.

`scratches`:

- Centers are uniform over the element's clear aperture (its surface's semi diameter in stop UV, at least the unit disk).
- With `arcRadiusMm` above 0 a scratch is an arc of radius `arcRadiusMm` times 0.5 to 1.5 and a side drawn from `seed`, its chord along the drawn direction through the center, turning at most pi.
- An arc is cut into straight pieces of at most 5 degrees of turn (at most 16). Each piece diffracts its own streak perpendicular to itself, spread over its turn.
- Each piece draws its own width `widthUm exp(widthVariation z)`, z standard normal (Box and Muller 1958), from a second random stream seeded with `seed` xor 0x5bd1e995.

`smudge`:

- The film profile is `m = (1 - (rho / R)^2)^2`, centered at a point drawn from `seed` over the element's clear aperture.
- Its low frequency phase is `2 pi (index - 1) thicknessNm m / lambda`.
- Its fine streak structure has rms thickness `rmsNm m`.
- With `wipeRadiusMm` above 0 the wipe center lies `wipeRadiusMm` from the smudge center across `wipeAngle`, and the streaks run along circles about it.
- A source's smudge scatter is split by the direction across the streaks, over the part of the smudge its footprint covers, into 12 bins over [0, pi). Each bin is drawn across its middle direction and spread over the bin's width (`spreadOf(pi / 12)`). A straight wipe has one bin with no spread.
- Each ridge is an arc about the wipe center (a line along `wipeAngle` for a straight wipe) through a point drawn uniformly over the smudge disc, of length 0.3 to 1.2 times the smudge radius, thickness `ridgeThicknessNm` times `exp(0.75 z)` times the smudge profile there, and width `ridgeWidthUm` times `exp(0.4 z)`.
- Ridges are drawn from a stream seeded with `seed` xor 0x27d4eb2f and cut into straight pieces as a curved scratch is.
- A ridge piece is a phase strip. Over the length L inside a source's footprint it covers `c = 2 hw L / A` and scatters `4 c (1 - c) sin^2(p / 2)` of the light, p its phase at the ridge thickness, into a scratch's streak in the contamination layer.
- Ridges are not drawn into the iris screen; the mask gain takes their specular share.

`haze`: the smudge's fine structure over the whole element, isotropic.

Scatter of a fine structure:

- A fine structure of rms phase `p = 2 pi (index - 1) h / lambda` scatters `TIS = 1 - exp(-p^2)` out of the image (Bennett and Porteus 1961, JOSA 51, 123, with the optical path difference of a film). Its screen amplitude is `exp(-p^2 / 2)`.
- Its scatter has the power spectrum of a Gaussian correlated screen (Goodman, Statistical Optics, section 8.5) and lands on the sensor as a Gaussian of standard deviation `L lambda / (sqrt(2) pi l)` along each axis.
- A smudge with `tailExponent` C above 1 has the K-correlation spectrum `(1 + (2 pi)^2 (l_a^2 f_a^2 + l_b^2 f_b^2))^(-(C + 1) / 2)` (Church, Takacs, and Leonard 1989, Proc. SPIE 1165, 136; C = 2 is an exponential correlation).
- It lands as `(C - 1) / (2 pi s_a s_b) (1 + a^2 / s_a^2 + b^2 / s_b^2)^(-(C + 1) / 2)` with scales `s = L lambda / (2 pi l)`, which integrates to 1 and falls as distance to the power `-(C + 1)`.
- It is evaluated as its marginal along the axis, `kcorrShape(C)[0] / s_a (1 + a^2 / s_a^2)^(-C / 2)` with `Gamma(C / 2) / (sqrt(pi) Gamma((C - 1) / 2))` (lnGamma, Lanczos, Numerical Recipes section 6.1), times its conditional across it, a scaled Student t of scale `s_b sqrt(1 + a^2 / s_a^2)`. A smudge bin's spread widens that scale in quadrature.
- The Gaussian smudge and haze patterns are the product of their two Gaussians in the same way.
- The K-correlation pattern is drawn out to the sensor corner farthest from its center, or to the radius that holds the energy a Gaussian holds at 4 standard deviations when that is nearer.
- Every width adds in quadrature the pixel filter and the standard deviation of the source's image, `efl tan(a) / 2` for an emitter of angular radius a.
- The scatter is drawn per emitter into the contamination layer, with the fraction averaged over the open iris at each wavelength.

Specular and scattered light (Goodman, Statistical Optics, section 8.2; `Shares`, `screenShares`):

- A structure of mean amplitude `<t>` and mean intensity transmission `<|t|^2>` keeps the specular share `|<t>|^2` in the image and scatters `<|t|^2> - |<t>|^2`.
- The shares are taken over the axial iris at 550 nm.

| Structure | Specular share | Scattered share | Transmitted share |
|---|---|---|---|
| Dust leaving the fraction `u` uncovered | `u^2` | `u (1 - u)` | `u` |
| Drops and specks of an element leaving `u` uncovered, with `diffuse` d | `u^2` | `u (1 - u)`, plus the drops' part of `1 - u` times the cone's share and the specks' part times d, drawn as disks or rear cones and veils | `u`, plus the same |
| Scratch piece covering `c`, strength `s` | `(1 - s c)^2` | `s^2 c (1 - c)` | `1 - c s (2 - s)` |
| Ridge piece covering `c`, phase `p` | `1 - 4 c (1 - c) sin^2(p / 2)` | `4 c (1 - c) sin^2(p / 2)` | 1 |
| Smudge or haze fine structure, rms phase `p` | mean of `exp(-p^2)` | `TIS` | 1 |
| Dust or scratch texture of transmission `T` | `<sqrt T>^2` | `<T> - <sqrt T>^2` | `<T>` |

- `u` is the mean over the axial iris of the dust's intensity transmission as the iris mask draws it (`discCoverage` at the mask's texel, 2 / 512). Drops and specks share `1 - u` in proportion to the fraction each covers alone (`coveredSplit`).
- The iris mask is the local intensity transmission times the mask gain: for the dust, the scratches, and the textures their specular share over their transmitted share, and the ridges' specular share (`maskGain`). The direct path and the ghosts carry the specular light, and their radiance cap takes the specular share of the whole screen.
- Each component's patterns carry its scattered share times the specular share of the other components. Light scattered twice is not drawn.
- The glare halos and veil carry the transmitted share of the whole screen, and the patterns lose the glare's share `glare.gain * (fraction + veil)` (`glare_share`), as the disk does.

`drops`:

- Circles are placed uniformly over the element's clear aperture until their summed area reaches `coverage` of it, at most 4096 per element (`MAX_DROPS`), with radii log uniform between `radiusMinMm` and `radiusMaxMm`; overlapping drops are not merged.
- A drop enters the screen as an opaque disc, so the direct path, the ghosts, and the starburst lose its area and its edge diffracts into a halo as a dust speck does.
- Its area sends the light on into a cone about the incident direction. A spherical cap of contact angle c and water index 1.333 (Hale and Querry 1973, Applied Optics 12, 555) turns a ray that crosses the cap where its normal is tilted by beta to the deviation delta: `sin(delta) = n sin(beta - asin(sin(beta) / n))` on the front element (air, cap, flat face into the glass, given as the equivalent air direction) and `sin(beta + delta) = n sin(beta)` on the rear element (glass, flat face, cap into air), with the Fresnel transmissions of both faces (`dropCone`, Born and Wolf section 1.5.3).
- A ray at cap radius `R sin(beta)` carries `2 sin(beta) cos(beta) d(beta) / sin^2(c)` of the light on the contact circle. The cone is gathered over 65536 tilts into 256 bins of deviation (`DROP_CONE_TEXELS`), per steradian per unit of that light, at normal incidence for every drop.

| Contact angle (degrees) | Front cone half angle (degrees) | Share sent on, glass index 1.52 |
|---|---|---|
| 20 | 6.9 | 0.97 |
| 40 | 15.0 | 0.97 |
| 60 | 26.4 | 0.97 |
| 90 | 61.8 | 0.93 |

Diffuse dust: with `diffuse` above 0 each speck sends that share of the light it blocks into the Lambertian lobe `cos(theta) / pi` per steradian about the element's axis (Lambert 1760).

Defocused disks of the front element (`disks.rs`, `fsDropSource` and `fsDisks`):

- A particle on the front element is out of focus: the light it sends in the directions whose rays from it pass the iris and every rim lands on the sensor as a disk of the iris shape, cut to a cat's eye where rims clip. A filter in the prescription in front of the lens is its first surface, and the disks follow from it.
- The pass table traces, without clipping, the ray from each point of a 64 by 64 grid over a plane at the least sag of the first surface (`diskPlane`) in each of 64 field tangents from the axis to the sensor corner, and keeps its stop UV and its margin, the least of `1 - r / semiDiameter` over every surface but the stop (`diskTable`, `DISK_PUPIL_NODES`, `DISK_FIELD_NODES`). The grid's half width is the first surface's semi diameter plus its sag range times the largest field tangent. A node whose ray misses a surface or is totally reflected takes the stop UV that the traced nodes beside it continue to and the margin -1 (`fillDiskTable`), so the change of stop UV over the element stays that of the traced rays.
- A particle at height h in front of the plane (behind it for a particle on a curved first surface) sends the ray toward a pixel through the plane at its own point plus h times the pixel's field tangent, so the front element's particles and a pane's particles read the same table.
- The table is traced once per color channel, at the mean of the rig's wavelength samples weighted by the positive part of the channel's Rec. 709 weight (`diskWavelengths`), and each channel of the disk takes its own table, so the lens's lateral and axial color move the channels' edges apart.
- The pixel at sensor point x takes the field tangent `|x| / efl` along its own azimuth. Each particle is turned into that azimuth's frame and read from the table (rgba16float, bilinear in the point, linear between field nodes), and passes where its stop UV is inside the iris and the stop rim and its margin is above 0.
- A particle is a disc of its radius on the element, and its pass is the share of the disc whose rays pass (`edgePass`): the image of an out of focus object is the object's shape convolved with the disk. Each edge is taken as a circle across the disc, the iris edge as the arc about the stop center through it and the rim as the circle of margin 0, scaled by the change of stop UV and margin over the element (one table cell); the pixel's extent across the edge joins the disc as one disc of the same second moment. A drop of radius a softens the disk's edge over about `2 a efl / d`, d the distance from the element to the entrance pupil.
- The iris edge also spreads by its diffraction: a particle's light leaves the lens nearly parallel, so the iris casts its shadow in the near field, and a knife edge rises over about `sqrt(M lambda B)` on the sensor, with M the disk's magnification of the stop and B the element of the ray matrix from the stop to the sensor (`diskStop`, `irisDiffraction`; Born and Wolf section 8.7, Collins 1970). Per channel at its wavelength; about 0.26 mm for the Double Gauss at f/8 and 0.13 mm for the Distagon 28 at f/8.
- The pixel value is `cos^3(theta) / efl^2` times the drops' summed pass weights times the sum over sources of their cone at `atan(|x - x_s| / efl)` from the source's image, plus the specks' summed pass weights times the summed irradiance times `cos(theta) / pi`, each speck's weight also times the sum over point sources of the source's irradiance times its speckle term.
- A particle's weight is its area for a drop and its area times `diffuse` for a speck; the first surface's margin cuts the part of a drop beyond its semi diameter. Per kind the weights are scaled down so that those inside the axial iris cover no more than the screen takes for that kind (`coveredSplit`). The 256 particles of largest weight are drawn one by one and the others are gathered per cell of a 24 by 24 grid at their weighted centroid (`DISK_KEPT`, `DISK_CELLS`).
- A source's irradiance on the element is its entering energy over the open area of the entrance pupil, times `contamination.gain`, the axial delivered share, the glare's share, and the specular share of the other components. Every particle on the clear aperture is lit, also outside the source's beam, so with particles outside the beam the frame can hold more light than without them.
- A cone's edge is blurred over a box `sqrt(12)` times hypot(source sigma, half a pixel) wide.
- A speck's diffuse light from a point source carries speckle (`speckleTerm`): a field of mean 1 with the negative exponential statistics of fully developed speckle (Goodman 1976, "Some fundamental properties of speckle", J. Opt. Soc. Am. 66, 1145) and a grain of `lambda / (2 a)` radians for a speck of radius a, read at the direction tangent `(x - x_s) / b` from the source's image. The field is taken to scale with the wavelength about the source's direction, as the far field of a thin screen does (an assumption: no source measured the speckle of dust on a lens). Each channel averages 4 wavelengths across its band, the spacing of the channels' wavelengths (`SPECKLE_BAND_SAMPLES`), so the grains draw out along the direction from the source. The source and the pixel blur the field over the same box as a cone's edge, of angular width w: the lattice cell is `sqrt(grain^2 + w^2)` and the contrast is grain over cell. A cell of gathered specks, whose speckle averages out, carries none. The field is a lattice of complex Gaussian amplitudes from a hash of the node and the particle's index (`pcgHash`; O'Neill 2014, "PCG: a family of simple fast space-efficient statistically good algorithms for random number generation"), linear between nodes. Drops carry no speckle.
- While the plate is the primary image (a plate loaded and `render.primarySource` not `emitters`), the sources the plate holds are left out and the plate lights the drops and the specks as 32 columns of cells (`PLATE_LIGHT_COLS`), each a source with its summed energy and an edge of its cell's diagonal; the cells are wide sources and carry no speckle. The JavaScript reference takes every source as traced.

Pane (`paneParticles`): drops are placed as on an element over a disc of radius e and dust over the square of half width e, where e is the table grid's half width plus the pane's height above the table plane times the largest field tangent; no ray from beyond reaches the lens. A pane particle at distance D draws a disk of about `efl` times the entrance pupil's diameter over its distance to the entrance pupil, so particles at different distances draw disks of different sizes. The pane's drops have their own cone (the pane's contact angle and index) and the disk pass keeps a light texture layer per cone class. The particles' summed area over their area is the pane's optical depth p: the direct path, the ghosts, the patterns, and the light reaching the elements keep `exp(-p)` (`paneOpen`, in the mask gain, the specular and transmitted shares), and the pane's own disks carry the source's irradiance before the pane and the specular share of the screen behind it.

Inner surface (`innerParticles`, `innerTable`): the specks lie on surface j's air side, so their light crosses the surfaces from j + 1 (air after j) or from j (air before j). Their pass table is traced from a plane at surface j's least sag through those surfaces, and a ray from plane point P with direction tangent tau lands at about `a P + b tau`, a and b the paraxial ray matrix of those surfaces (`rayMatrix`); the front table is the case a = 0, b = efl. A pixel x takes, per speck, the direction `(x - a P) / b`. Each speck's Lambertian lobe and the solid angle per mm^2 of its direction give it the factor `(1 + tau^2)^-2 / (pi b^2)`, and its irradiance is the front element's times `(h0 / hj)^2`, the axial parallel ray's height at the front over its height at the surface. The specks dim the beam by their optical depth, as the pane's particles do; drops are not placed on inner surfaces.

Rear element: its drops' cone and its specks' Lambertian veil are drawn as halo rows at the rear distance D, `f(delta) cos^3(delta) / D^2` per mm^2 with `tan(delta) = r / D`, centered on the source's image, at the axial covered shares of drops and specks (`rearRows`).

| Check | Measured |
|---|---|
| Disk energy, pass table against a trace of every pixel's ray from 32 points over every particle (Double Gauss f/8 and f/2, Distagon 28 f/8, 240 by 160) | -1.1 to +2.7 percent |
| Pass of one drop (radius 1.2 mm, Double Gauss f/8) against a trace over its disc, along a line across the disk | within 0.06 |
| Edge of each channel's disk against a trace at the channel's wavelength (Nikon 135 f/8) | within 0.03 mm; red and blue edges 0.075 mm apart |
| Irradiance across the disk of a particle at the axis, rays traced to the sensor against `efl` times the field tangent (Double Gauss f/8 and open, Summicron open, Distagon 28 f/8, Nikon 135 f/8) | within 2 percent; no bright rim or core from aberrations |
| GPU disks against the CPU reference of the same tables | energy within 1e-4, at most 0.01 percent of values beyond 2 percent of the peak |
| Landing point of a defocused ray against `efl` times its field tangent | 1 to 3 percent of its distance from the axis |

Not modeled: incidence off the cap's axis (every drop and source takes the normal incidence cone), the tilt of the front surface under a particle, a spread of contact angles, dispersion of the water, the angular structure of a speck's own scatter (speckle, ridges), and the shadows of the rear element's contamination inside the disks.

Starburst: the iris raster of `core/starburst.js` is multiplied by the specular screen at the shortest wavelength before the FFT (`starburstScreenAt`), and the texture is normalized by the energy of the clean iris (Parseval). The procedural dust, scratches, and ridges enter as their uniform mean amplitude; smudges, hazes, and textures enter with their local amplitude and phase. A texture's scatter is drawn only in the starburst texture.

Diffraction of the procedural dust and scratches (Babinet's principle, Born and Wolf section 8.3.2):

- Every procedural dust disc of radius a inside the iris diffracts its area into the Airy pattern `(pi a^2 / lambda^2) [2 J1(x) / x]^2` per steradian, `x = 2 pi a theta / lambda`.
- The discs are gathered in 48 logarithmic radius bins between the element's smallest and largest speck, each averaged over 8 radii across the bin, into an RGB radial kernel per bin with 512 logarithmic texels out to the sensor diagonal.
- Each source's halo is the sum of the bin kernels weighted by the area of its element's specks inside its own footprint, scaled to the scattered share `u (1 - u)` (`dustHaloRows`), one kernel row per halo.
- Each halo row is convolved with a 2D Gaussian of the source's image and the pixel filter, of combined standard deviation sigma, by its radial form `integral of rho f(rho) / sigma^2 exp(-(r - rho)^2 / (2 sigma^2)) I0e(r rho / sigma^2) d rho` over 6 sigma, out to the texel whose spacing reaches sigma / 4, and scaled back to its energy.
- Every procedural scratch piece of width w, strength s, and length l inside the source's footprint covers `c = w l / A` (A the open iris area) and diffracts `s^2 c (1 - c)` into a streak perpendicular to it: `sinc^2(w q / (L lambda))` across the scratch, cut at 16 zeros, and a Gaussian of equivalent width `L lambda / (l sqrt(2 pi))` along it.
- A pattern's directions spread over a range t of angles (a piece of an arc turning through t, or a smudge bin t wide) have the standard deviation `spreadOf(t) = t / sqrt(12)`. The Gaussian's standard deviation at distance `q` along the streak adds that times `q` in quadrature.
- A scratch with `widthVariation` s averages the sinc^2 over the widths `w exp(s z)` at the normal quantiles z of 1/8, 3/8, 5/8, and 7/8, each cut at its own 16 zeros.
- The source's image and the pixel filter, of combined standard deviation sigma, add sigma in quadrature to the Gaussian, and blend the sinc^2 toward its mean over a fringe, `1 / (2 pi^2 x^2)` capped at 1 and scaled by `pi / (2 sqrt 2)` to unit area, by `1 - exp(-2 pi^2 sigma^2 / k^2)` (k = L lambda / w).
- Halos and streaks are drawn per emitter into the contamination layer and scaled by `contamination.gain`.
- J1 uses Abramowitz and Stegun 9.4.4 and 9.4.6.

Sensor distance:

- Front element angles land at `efl tan(theta)` and rear element angles at `D tan(theta)`, centered on the direct path chief ray hit. A source whose chief ray misses the sensor draws no pattern.
- Patterns of both elements carry the energy the direct path delivers: the emitter energy times the throughput weighted share of a parallel beam that passes the iris and every rim, counted on a 48 by 48 grid over twice the iris radius on the entrance pupil plane about the chief ray's crossing (`direct_share_at`, `DIRECT_SHARE_GRID`; the crossing found by `direct_center` on 129 points across the plane, `DIRECT_CENTER_SCAN`), over the rays an axial beam passes without losses, interpolated between whole degrees of field angle. A plate source while the plate is the primary image carries its whole energy, taken from the plate after the lens.
- Every Gaussian width has half a layer pixel added in quadrature. Gaussians are cut at 4 standard deviations.

Defocused highlights and ghosts:

- The iris mask texture is multiplied by the screen's intensity transmission at 550 nm times the mask gain (`fsIrisScreen`, evaluated per texel with area conserving coverage of particles and lines below the texel size).
- User textures are composed into one 512 by 512 transmission image the pass samples.

## contamination presets

Set the main contamination fields of both elements from a named look. `core/contaminationpresets.js`, the preset menu of the rig panel's Contamination group and the Nuke node's Contamination section.

- The presets are `clean` (every component off), `lightDust`, `dusty`, `fingerprint`, `scratched`, `hazy`, `dirty`, and `wet`.
- A preset sets the fields of `CONTAMINATION_PRESET_FIELDS` on both elements and switches `contamination.enabled` on. The seeds, textures, and indices stay as the rig has them.
- The menu reads `custom` when the fields match no preset (`contaminationPresetOf`).
- Every value is an assumption chosen for its look, not a measured lens.

| Component | Fields a preset sets |
|---|---|
| `dust` | `enabled`, `level`, `minSizeUm` |
| `drops` | `enabled`, `coverage`, `radiusMinMm`, `radiusMaxMm`, `contactAngle` |
| `scratches` | `enabled`, `count`, `lengthMm`, `widthUm`, `angle`, `angleSpread`, `arcRadiusMm`, `strength` |
| `smudge` | `enabled`, `radiusMm`, `thicknessNm`, `rmsNm`, `wipeAngle`, `ridgeCount` |
| `haze` | `enabled`, `rmsNm`, `correlationUm` |

- The wear levels of the Condition group set the dust, scratches, smudge, and haze of both elements (`docs/schema/surfaces.md`, condition presets). This menu keeps its looks, `wet` among them.
