# Lens library

Lists the lens files in `lenses/` and the source of each group.

| Group | Folder | Files | Source |
|---|---|---|---|
| Patent and reference prescriptions | `lenses/` | 29 JSON rigs | Each file cites its patent or source in `meta.source`. |
| Flare lookalikes | `lenses/lookalike/<set>/` | 55 | Flare lookalikes of cinema lens sets: not the makers' prescriptions; each file's notes name the design it was made from. |
| Anamorphic patent examples | `lenses/patents/anamorphic/` | 9 | Transcribed from the patent documents; each file cites its patent in `meta.source`. |
| Photographic patent examples | `lenses/patents/photo/` | 178 | Converted from the transcriptions of the PhotonsToPhotos Optical Bench (Bill Claff); each file cites its patent in `meta.source`. |

The rig schema is in `docs/ARCHITECTURE.md` and `docs/schema/`, and the `meta` object in `docs/schema/meta.md`.
The app also opens pbrt lens files (`.txt`, `.dat`) and Zemax prescriptions (`.zmx`).

## Rules for a lens file

`tests/lenses.test.js` checks every JSON rig in `lenses/` and its subfolders, linked folders excepted.

| Rule | Value |
|---|---|
| Stop surfaces | exactly 1 |
| Paraxial efl and back focal length at 587.56 nm | above 0 |
| Sensor plane | behind the last surface |
| Axial ray at half the entrance pupil radius, 550 nm | passes the lens |
| Required `meta` fields | `source`, `designer`, `year`, `type`, `nominalEflMm`, `nominalFNumber`, `format`, `notes` |
| `meta.year`, `meta.nominalEflMm`, `meta.nominalFNumber` | numbers |
| `meta` | passes through `normalizeRig` unchanged |
| Paraxial efl at 587.56 nm against `meta.nominalEflMm` | within 3 percent |
| Entrance pupil diameter against `nominalEflMm / nominalFNumber` | within 10 percent |
| Coating of an air to glass surface | the preset `presetFor` of `core/coatings.js` gives for `meta.tags.coatingEra` |
| Coating of a cemented interface and of the stop | none |
| Coating of a surface listed in `meta.variant.surfaces` | `meta.variant.coating` |
| Glass given as `{n, v}` | no catalog glass of `core/glass.js` within 0.002 in nd and 1.0 in vd |

`dgauss.50mm.json` is exempt from the `meta` and tolerance rules.

A file is named `<lens>-<year>.<focal length>mm.json`; a file of a set is `<set>/<set>.<focal length>mm.json`.

### Coating presets by era

| `meta.tags.coatingEra` | Year | Preset |
|---|---|---|
| `uncoated` | before 1940 | `uncoated` |
| `single` | 1940 to 1969 | `single-mgf2` |
| `multi` | 1970 to 1999 | `multicoat-1970s` |
| `modern` | 2000 to 2014 | `broadband-modern` |
| `nano` | from 2015 | `broadband-modern`, or `nanostructure-graded` when the title names SWC, ASC, Nano, or ARNEO |

### Transcription rules

- Surfaces run from the scene side to the sensor side.
- Radii use the sign convention of `docs/ARCHITECTURE.md`. Radii a patent signs by shape (plus for convex, minus for concave) are converted.
- A table given for unit focal length or f = 100 is scaled to a production focal length. `meta.notes` states the scale.
- Glass is the Schott catalog name in `core/glass.js` when the patent's nd and vd match one within 0.002 and 1.0, otherwise `{n, v}` as printed.
- Where a patent gives two indices (for example nD and nG') and no Abbe number, v is derived from them with the two term Cauchy model of `core/glass.js`.
- Semi diameters are the patent's when it states them.
- Other semi diameters are the paraxial marginal ray height at the full aperture plus a weighted chief ray height for the stated field, reduced where a lens edge would have negative thickness, and never smaller than the full aperture marginal ray height.
- The stop semi diameter gives an entrance pupil diameter of efl / N.
- Where a patent gives no stop position, the stop sits where its drawing shows the iris, and `meta.notes` says so.

## Patent and reference prescriptions

Ghost pairs counts every pair of refractive surfaces, N (N - 1) / 2.

| File | Lens | Type | Year | efl (mm) | f number | Source | Air to glass surfaces, ghost pairs | Visual character |
|---|---|---|---|---|---|---|---|---|
| `dagor-1893.240mm.json` | Goerz Dagor 240mm | Symmetric cemented triplet anastigmat | 1893 | 240 | 8 | [US 528,155](https://patents.google.com/patent/US528155A/en) | 4, 28 | Uncoated, four air to glass surfaces: few ghosts. |
| `cooke-1895.100mm.json` | Cooke triplet 100mm | Triplet | 1895 | 100 | 3.7 | [US 568,052](https://patents.google.com/patent/US568052A/en) | 6, 15 | Uncoated, six air to glass surfaces: few ghosts, each bright and low contrast flare. |
| `heliar-1901.100mm.json` | Voigtlander Heliar 100mm | Symmetric five element anastigmat | 1901 | 100 | 4 | [US 716,035](https://patents.google.com/patent/US716035A/en) | 6, 28 | Uncoated, two cemented doublets, six air to glass surfaces. |
| `tessar-1902.50mm.json` | Zeiss Tessar 50mm | Four elements, three groups | 1902 | 50 | 5.5 | [US 721,240](https://patents.google.com/patent/US721240A/en) | 6, 21 | Uncoated, six air to glass surfaces, slow aperture. |
| `sonnar-1931.50mm.json` | Zeiss Sonnar 50mm | Sonnar, three groups | 1931 | 50 | 2 | [US 1,998,704](https://patents.google.com/patent/US1998704A/en) | 6, 36 | Uncoated, six air to glass surfaces, fewer than a Gauss lens of the same period. |
| `speedpanchro-1931.50mm.json` | Cooke Speed Panchro 50mm | Double Gauss, six elements | 1931 | 50 | 2 | [US 1,955,591](https://patents.google.com/patent/US1955591A/en) | 8, 45 | Uncoated cine Gauss for 35 mm Academy; strong veiling flare and ghosts. |
| `retrofocus-1950.35mm.json` | Angenieux Retrofocus 35mm | Retrofocus wide angle | 1950 | 35 | 2.5 | [US 2,649,022](https://patents.google.com/patent/US2649022A/en) | 10, 55 | Large negative front element; its ghosts spread widely across the frame. |
| `biogon-1951.21mm.json` | Zeiss Biogon 21mm | Near symmetric wide angle | 1951 | 21 | 4.5 | [US 2,721,499](https://patents.google.com/patent/US2721499A/en) | 10, 78 | Short back focus and near symmetric layout; low distortion for its field. |
| `cinexenon-1957.25mm.json` | Schneider Cine-Xenon 25mm | Gaussian dual objective, seven elements | 1957 | 25 | 1.4 | [US 3,005,379](https://patents.google.com/patent/US3005379A/en) | 8, 55 | Coated 1950s 16mm cine lens with three cemented doublets. |
| `nikkor-s-1964.50mm.json` | Nikkor-S Auto 50mm | Double Gauss, seven elements | 1964 | 50 | 1.4 | [US 3,560,079](https://patents.google.com/patent/US3560079A/en) | 10, 66 | Fast SLR Gauss; ten coated air to glass surfaces. |
| `nikkor-o-1965.35mm.json` | Nikkor-O Auto 35mm | Retrofocus wide angle | 1965 | 35 | 2 | [US 3,507,558](https://patents.google.com/patent/US3507558A/en) | 12, 91 | Fast retrofocus; twelve air to glass surfaces. |
| `hologon-1967.15mm.json` | Zeiss Hologon 15mm | Three elements, fixed f/8 | 1967 | 15 | 8 | [US 3,661,447](https://patents.google.com/patent/US3661447A/en) | 6, 15 | Stop inside the middle element; strong natural vignetting toward the corners; few ghosts. |
| `fisheye-nikkor-1970.6mm.json` | Fisheye-Nikkor 6mm | Fisheye, 220 degree field | 1970 | 6.3 | 2.8 | [US 3,737,214](https://patents.google.com/patent/US3737214A/en) | 20, 253 | Circular image; the large front meniscus reflects sources from well outside the frame. |
| `zuiko-1971.55mm.json` | Olympus OM Zuiko 55mm f/1.2 | Modified Gauss, seven elements, one cemented doublet | 1971 | 55 | 1.2 | [US 3,743,387](https://patents.google.com/patent/US3743387A/en) | 12, 78 | Early OM fast standard lens with a strongly concave cemented doublet; heavy glow wide open. |
| `planar-1973.85mm.json` | Zeiss Planar 85mm | Gauss type, six elements, five groups | 1973 | 85 | 1.4 | [US 3,948,584](https://patents.google.com/patent/US3948584A/en) | 10, 55 | Portrait lens; ten coated air to glass surfaces. |
| `distagon-1973.28mm.json` | Zeiss Distagon T* 2/28 (Glatzel patent, Example 4) | Retrofocus wide angle, 7 elements, one cemented doublet | 1973 | 28 | 2.1 | [US 3,958,864](https://patents.google.com/patent/US3958864A/en) | 14, 105 | Still lens patent for the design the CP.2 28mm T2.1 is based on. |
| `superspeed-1975.35mm.json` | Zeiss Super Speed 35mm | Spherical cine prime, eight elements, one asphere | 1975 | 35 | 1.24 | [US 4,089,591](https://patents.google.com/patent/US4089591A/en) | 12, 91 | 1970s fast cine Gauss derivative; low contrast and soft rendering wide open. |
| `varisoft-1975.85mm.json` | Minolta MD 85mm Varisoft Rokkor | Variable soft focus, six elements, one cemented doublet | 1975 | 85 | 2.8 | [US 4,124,276](https://patents.google.com/patent/US4124276A/en) | 10, 55 | Portrait soft focus lens; a movable meniscus air space sets the spherical aberration. |
| `summicron-1976.50mm.json` | Leica Summicron 50mm (M, v4) | Double Gauss, six elements, two planar cemented doublets | 1976 | 50 | 2 | [US 4,123,144](https://patents.google.com/patent/US4123144A/en) | 8, 45 | Leica M standard lens; high contrast, gentle out of focus rendering. |
| `zuiko-1976.50mm.json` | Olympus OM Zuiko 50mm f/1.2 | Double Gauss, seven elements, one cemented doublet | 1976 | 50 | 1.2 | [US 4,099,843](https://patents.google.com/patent/US4099843A/en) | 12, 78 | Compact fast SLR 50; long back focus, soft glow wide open. |
| `nikon-e-tele-1979.135mm.json` | Nikon Series E 135mm | Telephoto, four elements | 1979 | 135 | 2.8 | [US 4,303,314](https://patents.google.com/patent/US4303314A/en) | 8, 28 | Four air spaced singlets; ghosts cluster near the source in a narrow field. |
| `zoom-nikkor-1981.80mm.json` | Zoom-Nikkor 80-200mm at 80mm | Four group zoom, wide end | 1981 | 80 | 4 | [US 4,452,513](https://patents.google.com/patent/US4452513A/en) | 18, 231 | Thirteen elements; many faint ghosts. |
| `nikkor-ais-1982.52mm.json` | Nikon Ai-S Nikkor 50mm f/1.2 | Modified Gauss, seven elements, floating focus, one cemented doublet | 1982 | 51.61 | 1.2 | [US 4,621,909](https://patents.google.com/patent/US4621909A/en) | 12, 78 | Manual focus 50 with floating elements for close focus; soft glow wide open. |
| `masterprime-2004.50mm.json` | ARRI/Zeiss Master Prime 50mm | Spherical cine prime, twelve elements, one asphere | 2004 | 49.99 | 1.3 | [US 2007/0236805 A1](https://patents.google.com/patent/US20070236805A1/en) | 22, 253 | Modern coated cine prime; many faint, evenly spread ghosts and low breathing. |
| `cooke-anamorphic-zoom-2013.40mm.json` | Cooke Anamorphic/i zoom 40-125mm at 40mm | Anamorphic zoom, front cylinder group (five X and eight Y cylinders), 30 elements | 2013 | 40.01 (Y), 20.57 (X) | 3.1 | [US 9,239,449 B2](https://patents.google.com/patent/US9239449B2/en), Table 1 at Z1, F1, read from the page images of US 2016/0103302 A1 | 52, 1540 | Long 2x anamorphic zoom; many faint ghosts, stretched horizontally by the cylinder group in front of the stop. |
| `sirui-2019.35mm.json` | Sirui 35mm 1.33x Anamorphic | Anamorphic, three front cylinder elements, nine spherical | 2019 | 35 | 1.8 | [US 10,831,002 B1](https://patents.google.com/patent/US10831002B1/en) | 16, 190 | Front anamorphic for mirrorless cameras; oval bokeh and horizontal streak flare. |
| `azu-anamorphic-2020.24mm.json` | AZU 24mm 1.33x Anamorphic | Anamorphic, four front cylinder elements (crossed), nine spherical | 2020 | 24.4 | 2.8 | [US 10,969,568 B1](https://patents.google.com/patent/US10969568B1/en) | 20, 253 | 1.33x anamorphic with an internal focus group; strong horizontal flare from the large front cylinders. |
| `signature-solved.47mm.json` | ARRI Signature Prime 47mm T1.8 (solved) | Spherical cine prime, internal floating focus, one asphere | 2020 | 47 | 1.8 | A design solved from `masterprime-2004.50mm.json` against the published data of the lens (ARRI Signature Prime manual p. 24, brochure p. 17); not an ARRI prescription | 22, 253 | |
| `dgauss.50mm.json` | Double Gauss 50mm | Double Gauss | | 50 | 2 | [pbrt-v4 scenes repository](https://github.com/mmp/pbrt-v4-scenes/tree/master/lenses), `lenses/dgauss.50mm.dat`, which cites US 2,673,491 (Tronnier) and Modern Lens Design, p. 312 | 8, 45 | |

## Patent examples

`lenses/patents/` holds worked examples of lens patents as rigs, each named after its patent number and example.

| Folder | Holds | Prescription data |
|---|---|---|
| `lenses/patents/anamorphic/` | Examples of anamorphic lens patents | Transcribed from the patent documents; `meta.notes` records how each table was read. |
| `lenses/patents/photo/` | Examples of photographic lens patents | Converted from the transcriptions of the PhotonsToPhotos Optical Bench; `meta.designer` and `meta.type` are taken from the patent, and `meta.year` is the patent year, or the launch year of the product where the patent is later than the product. |

The photographic examples are converted from the prescription transcriptions of the PhotonsToPhotos Optical Bench by Bill Claff ([photonstophotos.net](https://www.photonstophotos.net/)).
Each rig carries the coating preset of its era, and its glasses carry the catalog name where one matches (Transcription rules).

| File | Lens | Year | efl Y (mm) | Squeeze | `lens.squeeze` | f number | Source |
|---|---|---|---|---|---|---|---|
| `US6512636_Example01.json` | Schneider anamorphic projection lens, Example 1 | 2003 | 71.42 | 1.515 | 1.5 | 3 | US 6,512,636, Example 1 |
| `US6512636_Example02.json` | Schneider anamorphic projection lens, Example 2 | 2003 | 71.42 | 1.942 | 2 | 3 | US 6,512,636, Example 2 |
| `US20160103302A1_Example01.json` | Cooke anamorphic zoom lens, 40 mm position | 2016 | 40.01 | 1.946 | 2 | 3.1 | [US 2016/0103302 A1](https://patents.google.com/patent/US20160103302A1/en), Example 1 |
| `US9341827_Example01.json` | Cooke anamorphic prime lens, 42 mm | 2016 | 42.47 | 1.978 | 2 | 2.4 | [US 9,341,827](https://patents.google.com/patent/US9341827B2/en), Example 1 |
| `WO2022006926A1_Example01.json` | Sirui and AZU anamorphic wide angle lens, 24 mm | 2022 | 24.4 | 1.333 | 1.33 | 2.8 | [WO 2022/006926 A1](https://patents.google.com/patent/WO2022006926A1/en), Example 1 |
| `US20240053589A1_Example01.json` | Atlas anamorphic prime lens, Example 1 | 2024 | 41.84 | 1.487 | 1.5 | 2.8 | [US 2024/0053589 A1](https://patents.google.com/patent/US20240053589A1/en), Example 1 |
| `US20240053589A1_Example02.json` | Atlas anamorphic prime lens, Example 2 | 2024 | 41.92 | 1.499 | 1.5 | 2.8 | [US 2024/0053589 A1](https://patents.google.com/patent/US20240053589A1/en), Example 2 |
| `US3990785_Example01.json` | Canon anamorphic zoom lens, 25 mm position | 1976 | 49.18 | 1.875 | 2 | 2.8 | [US 3,990,785](https://patents.google.com/patent/US3990785A/en), Example 1 |
| `US3990785_Example02.json` | Canon anamorphic zoom lens, 125 mm position | 1976 | 246 | 1.873 | 2 | 2.8 | [US 3,990,785](https://patents.google.com/patent/US3990785A/en), Example 1 |

- `lens.squeeze` (`docs/schema/sensor.md`) is the squeeze the patent states as a label, else the standard squeeze (1.25, 1.3, 1.33, 1.5, 1.65, 1.8, 2) nearest the traced one.
- It is absent where the next nearest standard squeeze lies less than twice as far from the traced one, and where the trace and the patent's anamorphic factor round to different standard squeezes.
- A lens of the library sold as a product and a lookalike states the squeeze of its name or `meta.format`.

`lenses/patents/photo/`:

| File | Lens | Year | efl (mm) | f number | Patent and example |
|---|---|---|---|---|---|
| `CN107272156_Example01P.json` | Zhong Yi SpeedMaster 35mm F0.95 II | 2017 | 35 | 0.95 | CN 107272156, Example 1 |
| `CN108535851_Example01P.json` | Venus Laowa 10-18mm f4.5-5.6 Zoom | 2018 | 10.4 | 4.6 | CN 108535851, Example 1 |
| `CN120386081_Example01P.json` | Sigma 28-45mm F1.8 DG DN A | 2025 | 28.84 | 1.86 | CN 120386081 A, Example 1 |
| `CN205720849_Example02P.json` | Venus Laowa 12mm f2.8 Zero-D | 2016 | 12.5 | 2.87 | CN 205720849 U, Example 2 |
| `CN210573001_Example01P.json` | Venus Laowa 24mm f14 2X Macro Probe | 2019 | 23.71 | 14 | CN 210573001, Example 1 |
| `DE00401630_Example03P.json` | Meyer Optik Gorlitz 100mm F2 Kino Plasmat | 1924 | 100 | 2 | DE 401 630 C, Example 3 |
| `DE01250153_Example02P.json` | Zeiss Distagon T f2.8 25mm Contax | 1967 | 25 | 2.8 | DE 1 250 153, Example 2 |
| `DE02222892_Example03P.json` | Leica Summicron-C 40mm F2 | 1973 | 40 | 2 | DE 2222892, Example 3 |
| `DE102012014955_Example01P.json` | Schneider Video-Xenon T2.1 / 75 | 2013 | 75 | 2.1 | DE 10 2012 014955, Example 1 |
| `GB0850117_Example01P.json` | Zeiss Pancolar 50mm F2 | 1960 | 50 | 2 | GB 850 117, Example 1 |
| `GB0978797_Example01P.json` | Zeiss Flektogon 20mm F4 | 1964 | 20 | 4 | GB 978,797, Example 1 |
| `JP1976-062037_Example01P.json` | Konica Minolta 135mm F2.8 MD Tele Rokkor | 1976 | 135 | 2.8 | JP 1976-062037, Example 1 |
| `JP1978-133028_Example01P.json` | Canon New FD100mm f2 | 1978 | 100 | 2 | JP 1978-133028, Example 1 |
| `JP1979-030821_Example01P.json` | Konica Minolta Hexanon 40mm F1.8 | 1979 | 40 | 1.8 | JP 1979-030821, Example 1 |
| `JP1981-159613_Example01P.json` | Canon New FD300mm f2.8L | 1981 | 300 | 2.8 | JP 1981-159613, Example 1 |
| `JP1982-064716_Example01P.json` | Canon New FD14mm f2.8L | 1982 | 14 | 2.8 | JP 1982-064716, Example 1 |
| `JP1984-121015_Example04_Tale59.json` | Nikon AI Nikkor 105mm f/1.8S | 1984 | 105 | 1.8 | Nikon AI Nikkor 105mm f/1.8S (JP1984-121015, Example 4) |
| `JP1987-087922_Example01P.json` | Canon EF50mm f1.8 | 1987 | 51.6 | 1.85 | JP 1987-087922, Example 1 |
| `JP1987-108218_Example03P.json` | Nikon AF Zoom-Nikkor 80-200mm f/2.8D ED | 1987 | 80 | 2.88 | JP 1987-108218, Example 3 |
| `JP1987-244010_Example01P.json` | Konica Minolta AF 85mm F1.4 | 1987 | 85 | 1.4 | JP 1987-244010, Example 1 |
| `JP1988-017421_Example03P.json` | Canon EF15mm f2.8 Fisheye | 1988 | 15.3 | 2.8 | JP 1988-017421, Example 3 |
| `JP1989-102413_Example01P.json` | Canon EF200mm f1.8L USM | 1989 | 200 | 1.86 | JP 1989-102413, Example 1 |
| `JP1993-027163_Example02P.json` | Canon EF200mm f2.8L II USM | 1993 | 195.2 | 2.8 | JP 1993-027163, Example 2 |
| `JP1993-157964_Example01P.json` | Canon EF85mm f1.8 USM | 1993 | 85 | 1.8 | JP 1993-157964, Example 1 |
| `JP1994-082698_Example01P.json` | Konica Minolta AF 28-70mm F2.8 G | 1994 | 28.7 | 2.87 | JP 1994-082698, Example 1 |
| `JP1994-230285_Example01P.json` | Canon EF28-105mm f3.5-4.5 USM | 1992 | 29 | 3.5 | JP 1994-230285, Example 1 |
| `JP1994-242370_Example02P.json` | Canon EF50mm F1.4 USM | 1993 | 52.7 | 1.4 | JP 1994-242370, Example 2 |
| `JP1999-160615_Example01P.json` | Konica Minolta Hexanon 60mm F1.2 (1999) | 1999 | 58.26 | 1.24 | JP 1999-160615, Example 1 |
| `JP1999-211978_Example01P.json` | Canon EF35mm f1.4L USM | 1998 | 34.3 | 1.45 | JP 1999-211978, Example 1 |
| `JP1999-281892_Example06P.json` | Canon MP-E65mm f2.8 1-5X Macro Photo | 1999 | 65.78 | 2.89 | JP1999-281892, Example 6 |
| `JP1999-326756_Example03P.json` | Cosina Super Wide-Heliar 15mm F4.5 Aspherical SL | 1999 | 15.3 | 4.55 | JP 1999-326756, Example 3 |
| `JP2000-284174_Example02P.json` | Canon EF70-200mm f4L USM | 1999 | 72.04 | 4.1 | JP 2000-284174, Example 2 |
| `JP2001-083421_Example01P.json` | Nikon AF-S Zoom-Nikkor 17-35mm f/2.8D IF-ED | 2001 | 17.5 | 2.9 | JP2001-083421, Example 1 |
| `JP2004-101880_Example02P.json` | Cosina Voigtlander Nokton 35mm F1.2 Aspherical | 2003 | 35.8 | 1.24 | JP 2004-101880, Example 2 |
| `JP2008-151949_Example02P.json` | Nikon PC-E Nikkor 24mm f/3.5D ED | 2008 | 24.64 | 3.6 | JP 2008-151949, Example 2 |
| `JP2014-041222_Example02P.json` | Canon EF16-35mm f2.8L II USM | 2014 | 16.6 | 2.91 | JP 2014-041222, Example 2 |
| `JP2014-048488_Example03P.json` | Sigma 35mm F1.4 DG HSM Art | 2012 | 34 | 1.45 | JP 2014-048488, Example 3 |
| `JP2015-041012_Example01P.json` | Sony Sonnar T* FE 35mm F2.8 ZA | 2013 | 36.06 | 2.88 | JP 2015-041012, Example 1 |
| `JP2015-114366_Example01P.json` | Sigma 50mm F1.4 DG HSM Art | 2014 | 49.58 | 1.46 | JP 2015-114366, Example 1 |
| `JP2015-166834_Example01P.json` | Sony Vario-Tessar T FE 16-35mm F4 ZA OSS | 2014 | 16.48 | 4.07 | JP 2015-166834, Example 1 |
| `JP2016-012034_Example01P.json` | Sigma 24mm F1.4 DG HSM Art | 2015 | 24.65 | 1.47 | JP 2016-012034, Example 1 |
| `JP2016-021011_Example04P.json` | Nikon AF-S Nikkor 20mm f/1.8G ED | 2014 | 20.6 | 1.86 | JP 2016-021011, Example 4 |
| `JP2016-184136_Example07P.json` | Olympus M.Zuiko ED 8mm F1.8 Fisheye | 2016 | 7.9 | 1.82 | JP 2016-184136, Example 7 |
| `JP2016-188967_Example01P.json` | Zeiss Batis 2.8 / 18 | 2016 | 18.54 | 2.88 | JP 2016-188967, Example 1 |
| `JP2017-156719_Example01P.json` | Sigma 24-70mm F2.8 DG OS HSM A | 2017 | 24.84 | 2.93 | JP 2017-156719, Example 1 |
| `JP2018-005099_Example04P.json` | Sigma 85mm F1.4 DG HSM A | 2016 | 83.44 | 1.46 | JP 2018-005099, Example 4 |
| `JP2018-049102_Example01P.json` | Canon EF135mm f2L USM | 2018 | 133.5 | 2.06 | JP 2018-049102, Example 1 |
| `JP2018-205474_Example01P.json` | Canon TS-E90mm f2.8L Macro | 2017 | 88.13 | 2.91 | JP 2018-205474, Example 1 |
| `JP2019-117419_Example01P.json` | Sigma 20mm F1.4 DG HSM Art | 2019 | 20.69 | 1.46 | JP 2019-117419, Example 1 |
| `JP2019-144477_Example01P.json` | Sigma 105mm F1.4 DG HSM Art | 2018 | 101.8 | 1.46 | JP 2019-144477, Example 1 |
| `JP2019-219472_Example06P.json` | Sigma 28mm F1.4 DG HSM A | 2019 | 28.7 | 1.46 | JP 2019-219472, Example 6 |
| `JP2020-118775_ExampleMLP.json` | Canon EF24-105mm F4L IS USM | 2005 | 24.93 | 4.12 | JP 2020-118775, Example ML |
| `JP2020-177057_Example01P.json` | Nikon AF-S Nikkor 120-300mm f/2.8E FL ED SR VR | 2020 | 123.6 | 2.91 | JP 2020-177057, Example 1 |
| `JP2020-190696_Example01MLP.json` | Canon EF17-40mm f4L USM | 2003 | 17.49 | 4.1 | JP 2020-190696 Example 1 ML (Canon EF17-40mm f4L USM) |
| `JP2021-043375_Example01P.json` | Tamron 70-180mm F/2.8 Di III VXD | 2020 | 72.1 | 2.91 | JP 2021-043375, Example 1 |
| `JP2021-189351_Example04P.json` | Nikon Nikkor Z 40mm f/2 | 2021 | 41.19 | 2.04 | JP 2021-189351, Example 4 |
| `JP2023-029039_Example02P.json` | Fujifilm Fujinon XF56mm F1.2 R WR | 2022 | 54.45 | 1.24 | JP 2023-029039, Example 2 |
| `JP2023-039817_Example02P.json` | Sony FE 70-200mm F2.8 GM OSS II | 2021 | 72.14 | 2.88 | JP2023-039817, Example 2 |
| `JP2023-063766_Example01P.json` | Cosina Voigtlander Nokton 50mm F1.0 Aspherical | 2022 | 50 | 1 | JP2023-063766, Example 1 |
| `JP2025-052870_Example01P.json` | Nikon Nikkor Z 35mm f/1.2 S | 2025 | 34.4 | 1.23 | JP2025-052870, Example 1 |
| `KR1020150155317_Example01P.json` | Samyang 135mm F2.0 ED UMC | 2015 | 130 | 2.07 | KR 10-2015-0155317, Example 1 |
| `KR1020170053557_Example01P.json` | Samyang AF 14mm F2.8 FE/RF | 2017 | 14.54 | 2.87 | KR 10-2017-0053557, Example 1 |
| `US001786916_Example02P.json` | Zeiss Biotar 50mm f1.4 | 1930 | 50 | 1.4 | US 1,786,916, Example 2 |
| `US002084309_Example01P.json` | Zeiss Biogon 35mm F2.8 [pre-war] | 1937 | 35 | 2.8 | US 2,084,309, Example 1 |
| `US002186621_Example01P.json` | Zeiss Sonnar 50mm F1.5 Opton Contax | 1940 | 50 | 1.5 | US 2,186,621, Example 1 |
| `US002645973_Example01P.json` | Canon Serenar 85mm f1.5 | 1953 | 85 | 1.5 | US 2,645,973, Example 1 |
| `US002724994_Example02P.json` | Zeiss Planar 2.8/80 | 1955 | 80 | 2.8 | US 2,724,994, Example 2 |
| `US002779239_Example01P.json` | Canon 28mm f2.8 | 1957 | 28 | 2.8 | US 2,779,239, Example 1 |
| `US002828671_Example01.json` | Nikon Nikkor-N 5cm f/1.1 | 1956 | 50 | 1.1 | US 2,828,671, Example 1 |
| `US002836102_Example02P.json` | Canon 50mm f1.2 | 1958 | 50 | 1.2 | US 2,836,102, Example 2 |
| `US002846923_Example02P.json` | Farrand Super-Farron 76mm f0.87 | 1958 | 76 | 0.866 | US 2,846,923, Example 2 |
| `US002896506_Example01.json` | Nikon W-Nikkor 3.5cm f/1.8 | 1959 | 35 | 1.8 | US 2,896,506, Example 1 |
| `US002975673_Example01P.json` | Leica Summicron-M 35mm F1.4 | 1961 | 35 | 1.41 | US 2,975,673, Example 1 |
| `US002995980_Example01P.json` | Leica Elmarit 90mm F2.8 | 1961 | 90 | 2.8 | US 2,995,980, Example 1 |
| `US003037426_Example03P.json` | Kinoptik Super-Tegea 1.9mm f/1.9 Fisheye | 1962 | 1.98 | 1.9 | US 3,037,426, Example 3 |
| `US003291553_Example01P.json` | Leica Summilux 50mm F1.4 | 1966 | 50 | 1.4 | US 3,291,553, Example 1 |
| `US003459469_Example01P.json` | Ricoh Pentax Super-Takumar 135mm f2.5 | 1969 | 135 | 2.5 | US 3,459,469, Example 1 |
| `US003506336_Example01P.json` | Ricoh Pentax Super-Takumar 35mm f2 | 1970 | 35 | 2 | US 3,506,336, Example 1 |
| `US003506339_Example01P.json` | Ricoh Pentax Super-Takumar 28mm f3.5 | 1970 | 28 | 3.5 | US 3,506,339, Example 1 |
| `US003512874_Example03P.json` | Leica Super-Angulon-R 21mm F4 | 1970 | 21 | 4 | US 3,512,874, Example 3 |
| `US003524697_Example01P.json` | Nikon Fisheye-Nikkor 6mm f/5.6 | 1970 | 6.2 | 5.6 | US 3,524,697, Example 1 |
| `US003536379_Example01P.json` | Leica Telyt-S 800mm f/6.3 | 1970 | 800 | 5.9 | US 3,536,379, Example 1 |
| `US003552833_Example01P.json` | Leica Macro-Elmarit-R 60mm F2.8 | 1971 | 60 | 2.8 | US 3,552,833, Example 1 |
| `US003576360_Example01.json` | Nikon AI Nikkor 35mm f/1.4S | 1971 | 35 | 1.4 | US 3,576,360, Example 1 |
| `US003615125_Example01P.json` | Nikon Auto Zoom-Nikkor 80-200mm f/4.5 | 1970 | 80 | 4.5 | US 3,615,125, Example 1 |
| `US003622227_Example01.json` | Nikon Nikkor-N Auto 24mm f/2.8 | 1967 | 24 | 2.8 | US 3,622,227, Example 1 |
| `US003663095_Example02P.json` | Nikon Nikkor-PD Auto 15mm f/5.6 | 1972 | 15.4 | 5.6 | US 3,663,095, Example 2 |
| `US003736049_Example01P.json` | Nikon Nikkor-N Auto 28mm f/2 | 1973 | 28.6 | 2 | US 3,736,049, Example 1 |
| `US003740120_Example03P.json` | Leica Elmarit-R 28mm F2.8 | 1973 | 28 | 2.8 | US 3,740,120, Example 3 |
| `US003748021_Example01P.json` | Canon FD17mm f4 | 1973 | 17.5 | 4 | US 3,748,021, Example 1 |
| `US003748022_Example01P.json` | Canon FD35mm f2 | 1973 | 35 | 2 | US 3,748,022, Example 1 |
| `US003817603_Example01P.json` | Ricoh smc Pentax-M 50mm F1.7 | 1974 | 51.6 | 1.7 | US 3,817,603, Example 1 |
| `US003830559_Example01P.json` | Olympus 24mm f2 J Zuiko Auto-W | 1974 | 24 | 2 | US 3,830,559, Example 1 |
| `US003844640_Example01P.json` | Olympus 35mm f2 H Zuiko Auto-W | 1974 | 35 | 2 | US 3,844,640, Example 1 |
| `US003848972_Example01P.json` | Olympus F.Zuiko Auto-T 85mm F2 | 1974 | 84.99 | 2 | US 3,848,972, Example 1 |
| `US003874771_Example05P.json` | Zeiss Planar T f1.4 50mm | 1975 | 50 | 1.4 | US 3,874,771, Example 5 |
| `US003884556_Example03P.json` | Olympus 21mm f3.5 G Zuiko Auto-W | 1975 | 21 | 3.5 | US 3,884,556, Example 3 |
| `US003912373_Example01P.json` | Schneider TV-Variogon 2.1-6.6 / 20-600 | 1975 | 20 | 2.1 | US 3,912,373, Example 1 |
| `US003915558_Example08P.json` | Zeiss Distagon T f1.4 35mm Contax | 1975 | 35 | 1.4 | US 3,915,558, Example 8 |
| `US003938883_Example01P.json` | Ricoh smc Pentax 24mm F2.8 | 1976 | 24 | 2.8 | US 3,938,883, Example 1 |
| `US003992085_Example01P.json` | Canon FD24mm f1.4 SSC Aspherical | 1975 | 24.5 | 1.4 | US 3,992,085, Example 1 |
| `US004046459_Example02P.json` | Canon FD28mm f2.8 SC | 1977 | 28 | 2.8 | US 4,046,459, Example 2 |
| `US004062630_Example05.json` | Nikon AI Nikkor 135mm f/2 | 1977 | 135 | 2 | US 4,062,630, Example 5 |
| `US004154509_Example01P.json` | Ricoh smc Pentax-M 40mm F2.8 | 1979 | 40 | 2.8 | US 4,154,509, Example 1 |
| `US004176913_Example02.json` | Nikon AI Nikkor 200mm f/2S IF-ED | 1979 | 200 | 2 | US 4,176,913, Example 2 |
| `US004182550_Example02P.json` | Konica Minolta 50mm F1.4 MD | 1980 | 50 | 1.4 | US 4,182,550, Example 2 |
| `US004260223_Example01P.json` | Nikon Micro-Nikkor 55mm f/2.8 | 1981 | 55 | 2.8 | US 4,260,223, Example 1 |
| `US004364644_Example01P.json` | Canon FD50mm f/1.2L | 1982 | 50 | 1.2 | US 4,364,644, Example 1 |
| `US004396256_Example01P.json` | Nikon AI Nikkor 85mm f/1.4S | 1983 | 85 | 1.4 | US 4,396,256, Example 1 |
| `US004435049_Example05P.json` | Olympus Zuiko Auto-T 100mm F2 | 1984 | 100 | 2 | US 4,435,049, Example 5 |
| `US004523814_Example05P.json` | Ricoh smc Pentax-A 28-135mm F4 | 1985 | 28.82 | 4.1 | US 4,523,814, Example 5 |
| `US004786152_Example03P.json` | Konica Minolta AF 200mm F2.8 APO | 1988 | 200 | 2.8 | US 4,786,152, Example 3 |
| `US004806003_Example02P.json` | Konica Minolta AF 35mm F1.4 | 1987 | 35 | 1.45 | US 4,806,003, Example 2 |
| `US004908639_Example02.json` | Nikon AI AF DC Nikkor 135mm f/2S | 1990 | 135 | 2 | US 4,908,639, Example 2 |
| `US004948236_Example03P.json` | Ricoh smc Pentax 6x7 120mm f3.5 Soft | 1990 | 120 | 3.5 | US 4,948,236, Example 3 |
| `US005161060_Example01P.json` | Leica Summilux-M 35mm F1.4 Asph v1 | 1992 | 35 | 1.4 | US005161060, Example 1 |
| `US005267086_Example01P.json` | Ricoh smc Pentax-F 85mm F2.8 Soft | 1993 | 85.36 | 2.8 | US 5,267,086, Example 1 |
| `US005315441_Example01.json` | Nikon AI Nikkor 28mm f/1.4D | 1994 | 28.62 | 1.41 | US 5,315,441, Example 1 |
| `US005537259_Example01P.json` | Canon EF70-200mm f2.8L USM | 1995 | 72.1 | 2.92 | US 5,537,259, Example 1 |
| `US005640277_Example01.json` | Nikon AF Nikkor 85mm f/1.4D IF | 1995 | 85 | 1.43 | US 5,640,277, Example 1 |
| `US005745306_Example02P.json` | Nikon AF-S Nikkor 500mm f/4D IF-ED II | 1998 | 490 | 4.08 | US 5,745,306, Example 2 |
| `US005917663_Example02.json` | Nikon AI Nikkor 28mm f/2.8S | 1981 | 28.61 | 2.89 | US 5,917,663, Example 2 |
| `US006115188_Example25P.json` | Canon EF400mm f2.8L IS USM | 2000 | 392.1 | 2.9 | US 6,115,188, Example 25 |
| `US006560042_Example03P.json` | Ricoh smc Pentax-FA 31mm F1.8 AL Limited | 2003 | 31.8 | 1.8 | US 6,560,042, Example 3 |
| `US007075731_Example01P.json` | Tamron SP AF28-75mm F/2.8 XR Di LD Aspherical (Model A09) | 2006 | 28.87 | 2.91 | US 7,075,731, Example 1 |
| `US007280284_Example03P.json` | Olympus Zuiko Digital ED 7-14mm F4.0 | 2005 | 7.1 | 4 | US 7,280,284, Example 3 |
| `US007359125_Example01P.json` | Nikon AF-S Nikkor 14-24mm f/2.8G ED | 2007 | 14.4 | 2.88 | US 7,359,125, Example 1 |
| `US007508592_Example02P.json` | Nikon AF-S Nikkor 24-70mm f/2.8G ED | 2007 | 24.78 | 2.91 | US 7,508,592, Example 2 |
| `US007715117_Example01P.json` | Canon EF24mm f1.4L II USM | 2008 | 24.55 | 1.45 | US 7,715,117, Example 1 |
| `US007864451_Example01P.json` | Canon EF100mm f2.8L Macro IS USM | 2009 | 100 | 2.92 | US 7,864,451, Example 1 |
| `US007898744_Example02P.json` | Nikon AF-S Micro-Nikkor 60mm f/2.8G ED | 2008 | 58 | 2.88 | US 7,898,744, Example 2 |
| `US008416506_Example06P.json` | Nikon AF-S Nikkor 70-200mm f/2.8G ED VR II | 2009 | 71.4 | 2.89 | US 8,416,506, Example 6 |
| `US008416512_Example03P.json` | Nikon AF-S Nikkor 24mm f/1.4G ED | 2010 | 24.68 | 1.43 | US 8,416,512, Example 3 |
| `US008508864_Example02P.json` | Leica Summilux C 40mm T1.4 | 2013 | 40 | 1.3 | US 8,508,864, Example 2 |
| `US008508864_Example03P.json` | Leica Summilux C 100mm T1.4 | 2013 | 100 | 1.3 | US 8,508,864, Example 3 |
| `US008736971_Example03P.json` | Canon EF24-70mm f2.8L II USM | 2012 | 24.7 | 2.91 | US 8,736,971, Example 3 |
| `US008767319_Example01P.json` | Nikon AF-S Nikkor 85mm f/1.4G | 2010 | 85 | 1.45 | US 8,767,319, Example 1 |
| `US008970966_Example02P.json` | Canon EF40mm f2.8 STM | 2012 | 39 | 2.8 | US 8,970,966, Example 2 |
| `US010191254_Example10P.json` | Sony FE 28mm F2 | 2015 | 28.2 | 2.06 | US 10,191,254, Example 10 |
| `US20070236805_Example04P.json` | Arri Zeiss Master Prime T1.3 100mm | 2007 | 99.8 | 1.24 | US 2007/0236805, Example 4 |
| `US20090296231_Example02P.json` | Canon EF70-200mm f2.8L IS II USM | 2009 | 72.14 | 2.9 | US 2009/0296231, Example 2 |
| `US20100238560_Example01P.json` | Nikon AF-S Nikkor 16-35mm f4G ED VR | 2010 | 16.48 | 4.1 | US 2010/0238560, Example 1 |
| `US20150092100_Example01P.json` | Sony Sonnar T* FE 55mm F1.8 ZA | 2013 | 53.61 | 1.86 | US 2015/0092100, Example 1 |
| `US20150146085_Example01P.json` | Canon EF11-24mm f4L USM | 2015 | 11.33 | 4.12 | US 2015/0146085, Example 1 |
| `US20160070086_Example01P.json` | Leica Summilux-M 28mm F1.4 Asph | 2014 | 28 | 1.4 | US 2016/0070086, Example 1 |
| `US20170307860_Example01P.json` | Zeiss Ultra Prime Sonnar T 135mm T1.9 | 2017 | 135 | 1.8 | US 2017/0307860, Example 1 |
| `US20180100988_Example01P.json` | Fujifilm Fujinon GF110mm F2 R LM WR | 2017 | 108.5 | 2.06 | US 2018/0100988, Example 1 |
| `US20190086648_Example02P.json` | TH Swiss Irix 11mm f/4.0 | 2019 | 11.48 | 4.01 | US 2019/0086648, Example 2 |
| `US20190265441_Example02P.json` | Canon RF50mm F1.2 L USM | 2018 | 51.1 | 1.25 | US 2019/0265441, Example 2 |
| `US20190278068_Example02P.json` | Canon RF24-105mm F4.0 L IS USM | 2018 | 24.72 | 4.12 | US 2019/0278068, Example 2 |
| `US20190278068_Example05P.json` | Canon RF24-70mm F2.8 L IS USM | 2019 | 24.72 | 2.91 | US 2019/0278068, Example 5 |
| `US20190369371_Example04P.json` | Sony FE C 16-35mm T3.1 | 2019 | 16.5 | 2.88 | US 2019/0369371, Example 4 |
| `US20200012073_Example01P.json` | Canon RF85mm F1.2 L USM (DS) | 2019 | 86.53 | 1.24 | US 2020/0012073, Example 1 |
| `US20200073096_Example03P.json` | Fujifilm Fujinon XF16mm F2.8 R WR | 2019 | 16.48 | 2.88 | US 2020/0073096, Example 3 |
| `US20210055531_Example01P.json` | Panasonic Lumix S Pro 24-70mm F2.8 | 2019 | 24.84 | 2.93 | US 2021/0055531, Example 1 |
| `US20210263286_Example01P.json` | Canon RF50mm F1.8 STM | 2020 | 49.57 | 1.85 | US 2021/0263286, Example 1 |
| `US20220066176_Example01P.json` | Leica APO-Summicron-M 35mm f/2 Asph | 2022 | 35 | 2 | US 2022/0066176, Example 1 |
| `US20220221688_Example02P.json` | Canon RF5.2mm F2.8 L Dual Fisheye | 2021 | 5.13 | 2.91 | US 2022/0221688, Example 2 |
| `US20230213745_Example04P.json` | Canon RF135mm F1.8L IS USM | 2023 | 130.9 | 1.86 | US 2023/0213745, Example 4 |
| `US20250251576_Example01P.json` | Canon RF50mm F1.4L VCM | 2024 | 48.5 | 1.46 | US 2025/0251576, Example 1 |
| `WO2019-073744_Example01P.json` | Sony FE 24mm F1.4 GM | 2018 | 23.66 | 1.44 | WO 2019/073744, Example 1 |
| `WO2019-116563_Example03P.json` | Nikon AF-S Nikkor 105mm f/1.4E ED | 2016 | 102.1 | 1.45 | WO 2019/116563, Example 3 |
| `WO2019-131992_Example01TCP.json` | Nikon AF-S Zoom-Nikkor 180-400mm f/4E TC1.4 FL ED VR with TC | 2018 | 257.2 | 5.72 | WO 2019/131992, Example 1TC |
| `WO2019-187633_Example01P.json` | Sony FE 135mm F1.8 GM | 2019 | 130.9 | 1.85 | WO 2019/187633, Example 1 |
| `WO2019-220618_Example09P.json` | Nikon Nikkor Z 50mm f/1.8 S | 2018 | 51.6 | 1.85 | WO 2019/220618, Example 9 |
| `WO2019-229849_Example01P.json` | Nikon Nikkor Z 58mm f/0.95 S Noct | 2019 | 59.62 | 0.98 | WO 2019/229849, Example 1 |
| `WO2020-105104_Example01P.json` | Nikon Nikkor Z 70-200mm f/2.8 VR S | 2020 | 71.5 | 2.88 | WO 2020/105104, Example 1 |
| `WO2020-136749_Example01P.json` | Nikon Nikkor Z 24-70mm f/2.8 S | 2019 | 24.8 | 2.92 | WO 2020/136749, Example 1 |
| `WO2020-157904_Example01P.json` | Nikon Nikkor Z 24-200mm f/4-6.3 VR | 2020 | 24.72 | 4.12 | WO 2020/157904, Example 1 |
| `WO2020-213337_Example02P.json` | Sony FE 20mm F1.8 G | 2020 | 19.5 | 1.85 | WO 2020/213337, Example 2 |
| `WO2020-230915_Example01P.json` | Samyang AF 24mm F2.8 FE | 2020 | 25 | 2.89 | WO 2020/230915, Example 1 |
| `WO2021-199923_Example01P.json` | Sony FE 14mm F1.8 GM | 2021 | 14.42 | 1.85 | WO 2021/199923, Example 1 |
| `WO2022-259649_Example05P.json` | Nikon Nikkor Z 24-120mm f/4 S | 2022 | 24.7 | 4 | WO 2022/259649, Example 5 |
| `WO2023-181666_Example04P.json` | Sony FE 24-70mm F2.8 GM II | 2022 | 24.72 | 2.91 | WO 2023/181666, Example 4 |
| `WO2024-135126_Example01P.json` | Sony FE 16-35mm F2.8 GM II | 2023 | 16.49 | 2.91 | WO2024-135126, Example 1 |
| `WO2024-147268_Example01P.json` | Nikon Nikkor Z 135mm F1.8 S Plena | 2023 | 132.3 | 1.85 | WO2024-147268, Example 1 |
| `WO2025-239028_Example02P.json` | Sony FE 85 mm F1.4 GM II | 2024 | 82.45 | 1.46 | WO 2025/239028, Example 2 |
| `WO2025-263124_Example01P.json` | Sony FE 28-70mm F2 GM | 2024 | 28.86 | 2.06 | WO 2025/263124, Example 1 |

## Flare lookalikes

`lenses/lookalike/<set>/` holds flare lookalikes of cinema lens sets. They are not the makers' prescriptions. Each file's `meta.notes` says what it was made from.
The lookalike lenses are not made, endorsed, or licensed by the makers they name.

| Folder | Files |
|---|---|
| `arri-signature` | 2 |
| `arri-zeiss-master-anamorphic` | 4 |
| `atlas-lens-co-orion-series-anamorphic` | 1 |
| `canon-fd-rehoused-by-gl-optics` | 2 |
| `canon-k35-rehoused-by-tls` | 2 |
| `canon-sumire` | 2 |
| `cineovision-anamorphic` | 4 |
| `cooke-anamorphic-i-special-flare` | 4 |
| `elite-anamorphic-mk4` | 4 |
| `hawk-v-lite-vintage-74-anamorphic` | 4 |
| `kowa-cine-prominar-anamorphic` | 4 |
| `leica-r-rehoused-by-gl-optics` | 2 |
| `leitz-thalia` | 2 |
| `lomo-round-front-anamorphic` | 2 |
| `nikon-ai-s-rehoused-by-zero-optik` | 3 |
| `panavision-auto-panatar-anamorphic` | 3 |
| `rokinon-xeen` | 1 |
| `schneider-xenon` | 2 |
| `sigma-cine-ff-classic` | 1 |
| `todd-ao-anamorphic` | 1 |
| `todd-ao-high-speed-anamorphic` | 1 |
| `tribe7-blackwing7-binaries` | 2 |
| `zeiss-cp-2` | 1 |
| `zeiss-cp-3` | 1 |

## Not included

| Lens | Source | What the source lacks |
|---|---|---|
| Petzval portrait lens | M. von Rohr, Theorie und Geschichte des photographischen Objektivs (1899) | No patent with a complete table was found; von Rohr's table uses thicknesses he chose and unsigned radii. |
| Sonnar 50mm f/1.5 | US 1,975,678 | The printed table gives an efl of 96.96 against the stated 100 (3.2 percent off), outside the 3 percent tolerance. The library holds the f/2 Sonnar. |
| Taylor's first triplet | US 540,122 | It gives no air spaces. The library holds the follow up patent, US 568,052. |
| Kinoptik Tegea | US 3,037,426 | The Espacenet OCR reflows the radii, thicknesses, and a parabola parameter out of their rows, and no family member carries a cleaner text layer. The library holds Example 3 from the Optical Bench transcription (`US003037426_Example03P.json`). |
| Front anamorphic objective lens system | US 11,287,618 B2 (published as US 2020/0264412 A1) | Table 1 traces to a negative efl in both sections; details below. |

US 11,287,618 B2, Table 1:

- The efl is -36.7 mm (Y) and -279 mm (X) at 546.1 nm, with the X and Y radius columns read as printed, swapped, or by the surface labels.
- The stated focal lengths are 50 mm (Y) and 25 mm (X). With S10 negative the system is still not near them.
- Table 1 prints S10 as +41.527 and Table 2 as -41.527. FIG. 3A shows S10 convex toward the image (negative).
- Tables 1 and 2 print S7 as -138.368 and -139.348, S14 as T9065 and 79.058, and the L1 glass code as 547238 and 847238.
- S1, S5, and S19 carry X and Y radii that differ in the last digits only (700.562 and 700.002).
- Several glass codes do not match their names.
- The rear rows of Table 2 give different X and Y radii on spherical surfaces.
- The labels "X Cyl" on S7 to S12 sit on rows with Y radii only.
