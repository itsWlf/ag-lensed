# Coatings

`surface.coating` takes one of five forms, and any surface may carry any coating. Cemented interfaces are uncoated in the presets in `lenses/`.

| Form | Does |
|---|---|
| `{"type": "none"}` | Leaves bare Fresnel reflection. |
| `{"type": "quarterwave", "n": 1.38, "lambda": 550}` | Sets a single layer of index n with an optical thickness of a quarter wave at `lambda` (default 550). |
| `{"type": "stack", "layers": [{"material": "MgF2", "thicknessNm": 99.66}, {"n": 1.7, "thicknessNm": 80}]}` | Sets a lossless multilayer, listed from the outer medium to the substrate. |
| `{"type": "preset", "name": "multicoat-1970s"}` | Names a preset of `COATING_PRESETS`. `normalizeRig` resolves it to `{"type": "stack", "preset": name, "layers": [...]}`. |
| `{"type": "table", "wavelengthsNm": [400, 550, 700], "reflectance": [0.02, 0.004, 0.03], "source": "datasheet"}` | Sets a measured reflectance curve in air against wavelength. |

- `quarterwave`: reflectance follows the two beam model of Hullin 2011 section 4.2 with the transmission factor `1 - r01^2` and phase `pi * (lambda0 / lambda) * cos(theta1)`. It matches the exact single layer within 0.002 in reflectance from 0 to 60 degrees and 400 to 700 nm (`tests/coatings.test.js`).
- `stack`: at most `MAX_COATING_LAYERS` (16) layers. An empty list is bare glass. An optional `preset` string names the preset the stack came from.
- The substrate of a stack is the medium after the surface (`surface.glass`) unless that is air, and then the medium in front of it. The same layer list reads air side first on the front and the back of an element.
- Each layer has exactly one of `material` (a name in `MATERIALS`) or `n` (a constant index >= 1), and `thicknessNm` (physical thickness, >= 0).
- Stack reflectance is the characteristic matrix method (Macleod, Thin-Film Optical Filters, 4th ed., chapter 2) per s and p polarization with tilted admittances, at the ray's angle and wavelength, averaged for unpolarized light, with T = 1 - R. Layers past their critical angle carry evanescent fields in the same matrices.
- Absorption is not modeled.

Fields of a `table` coating:

| Field | Type | Range | Unit |
|---|---|---|---|
| `wavelengthsNm` | array of numbers, one or more, strictly increasing | > 0 | nm |
| `reflectance` | array of numbers, one per wavelength | 0 to 0.99 | fraction |
| `source` | string, optional | free text | |
| `anglesDeg` | reserved | a table that has it is rejected | |

- Reflectance is linear in wavelength between the points and holds its end values outside them. A table of one point is flat.
- Each wavelength traces as one equivalent quarter wave layer on the substrate (the substrate of a stack, above), derived in air from the reflectance R at that wavelength (Macleod, Thin-Film Optical Filters, 4th ed., chapter 2):

| Quantity | Value |
|---|---|
| normal incidence reflectance of a quarter wave layer of index n_e from air onto index ns | R = ((ns - n_e^2) / (ns + n_e^2))^2 |
| layer index | n_e^2 = ns (1 + sqrt(R)) / (1 - sqrt(R)) |
| layer thickness | d = lambda / (4 n_e) |

- The layer index is the root at or above the square root of the substrate index.
- The layer reproduces R at normal incidence from air, and the stack method above gives its s and p reflectance at the ray's angle, with T = 1 - R per polarization.
- The equivalent layer is derived in air and placed between the media of the surface.
- The rig panel's import reads a CSV file of two columns, wavelength in nm and reflectance, separated by commas, semicolons, or tabs. With semicolons a decimal comma is read as a point. An optional first row is a header; a header containing `%`, or any reflectance above 1, means percent. Rows are sorted by wavelength; a repeated wavelength or a row that is not two numbers is rejected with its row number, a header with numeric angle columns is rejected, and a file with a wavelength below 100 is rejected as not in nm. After an import the status bar shows the number of points, the wavelength range, and the reflectance range in percent.

Coating presets (`core/coatings.js`, layers air side first, residual reflectance at normal incidence on N-BK7):

| Preset | Layers | R at 550 nm | Stands for |
|---|---|---|---|
| `uncoated` | none | 4.24 % | bare glass |
| `single-mgf2` | MgF2 quarter wave at 550 nm | 1.25 % | single layer coatings, 1940s to 1960s (Smakula, DE 685767) |
| `v-coat` | MgF2 and Al2O3 quarter waves at 550 nm | 0.01 % | two layer V coat (Macleod section 4.3) |
| `qhq-broadband` | MgF2 quarter, ZrO2 half, Al2O3 quarter wave at 550 nm | 0.01 % | quarter half quarter broadband (Lockhart and King 1947) |
| `multicoat-1970s` | seven layers of MgF2, ZrO2, Al2O3 from quarter wave multiples at 510 nm | 0.07 % | approximate, 1970s multicoatings (Pentax SMC, Zeiss T*, Canon SSC, Nikon NIC lines); not fitted to a measured curve |
| `broadband-modern` | eight layers of MgF2, Ta2O5, SiO2 | 0.19 % | current broadband coatings, below 0.25 % from 410 to 690 nm |
| `vintage-amber-single` | MgF2 quarter wave at 450 nm | 1.50 % | amber residual, amber ghosts |
| `vintage-amber-double` | V coat at 460 nm | 1.13 % | strong amber ghosts |
| `vintage-magenta-single` | MgF2 quarter wave at 515 nm | 1.28 % | magenta residual |
| `vintage-magenta-double` | V coat at 515 nm | 0.19 % | saturated magenta ghosts |
| `nanostructure-graded` | twelve sublayers of a quintic index profile from 1.02 to 1.52 over 450 nm (Southwell 1983) | 0.01 % | approximate, subwavelength structure coatings (Canon SWC, Nikon Nano Crystal, Sony Nano AR lines) |

Each preset carries `label`, `era`, `notes`, `source`, and a `target` that `tests/coatings.test.js` checks.

Coating materials (`MATERIALS` in `core/coatings.js`, each with its refractiveindex.info entry):

| Material | Source | Form |
|---|---|---|
| MgF2 | Dodge 1984 | ordinary ray Sellmeier |
| SiO2 | Malitson 1965 | Sellmeier |
| HfO2 | Al-Kuhaili 2004 | Cauchy |
| Al2O3 | Boidin 2016, tabulated film data | one term Sellmeier fit with a constant over 380 to 750 nm, residual 9e-5 |
| ZrO2 | Synowicki 2004, bulk cubic | the same fit, residual 5e-5 |
| TiO2 | Siefke 2016, ALD film | the same fit, residual 2.6e-3 |
| Ta2O5 | Gao 2012 | the same fit, residual 1.3e-5 |

`ERA_PRESET` in `core/coatings.js` maps each `meta.tags.coatingEra` value to a preset:

| `coatingEra` | Preset |
|---|---|
| `uncoated` | `uncoated` |
| `single` | `single-mgf2` |
| `multi` | `multicoat-1970s` |
| `modern` | `broadband-modern` |
| `nano` | `broadband-modern`, or `nanostructure-graded` when the title names a structured coating (SWC, ASC, Nano, ARNEO) |
