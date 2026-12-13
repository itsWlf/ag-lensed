# meta

Describes where a lens comes from. No renderer reads it. `normalizeRig` passes it, and any top level field it does not know, through unchanged.

| Field | Does |
|---|---|
| `source` | Names the patent or citation, with its URL. |
| `designer` | Names the designer. |
| `year` | Gives the priority or filing year. |
| `type` | Names the design type. |
| `nominalEflMm`, `nominalFNumber` | Give the stated focal length and f-number. |
| `format` | Names the image format the design was made for. |
| `notes` | Holds free text. |
| `category` | Sorts the lens in the library: `cinema`, `anamorphic`, `photography`, `classic`, or `reference`. |
| `maker` | Names the manufacturer, or the collection the prescription comes from. |
| `requires` | Lists surface types the design needs that the renderer does not support. |
| `tags` | Holds the library filter fields (Tag schema). |
| `migrations` | Lists what `migrateRig` changed. |
| `file` | Names the file the app loaded the lens from: a library path from the repository root, an opened file's path, or its name when the page has no path (`docs/SCENE.md`, Lens presets). |
| `writtenBy` | Names the host and the version of the build that wrote the file (Schema version). |

`docs/LENSES.md` lists the presets in `lenses/`.

## Tag schema (meta.tags)

`meta.tags` holds the fields the library filter (`host/web/panes/library.js`) reads, computed by `core/tags.js` `deriveTags` from a rig's prescription and its title. A field that cannot be determined is left out.

| Field | Type or values | Derived from |
|---|---|---|
| `brand` | string, the maker as sold | The alias table `BRAND_ALIASES`, matched against the title first and `meta.maker` second. |
| `line` | string, a product line name | Known cine and stills line name patterns in the title. |
| `focalMm` | number, a prime | The traced paraxial efl at 550 nm when the rig normalizes, else a number parsed from the title. |
| `focalRangeMm` | [min, max], a zoom | A title pattern like `80-200mm`. |
| `kind` | `prime`, `zoom` | The same title pattern as the focal length. |
| `aperture` | `{fNumber, tStop}`, either optional | `fNumber` from `rig.iris.fNumber`, `meta.nominalFNumber`, or a title pattern (`f/1.4`, `F1.4`); `tStop` from a title pattern (`T1.3`). |
| `use` | `cinema`, `photo`, `both` | `cinema` when the title or `meta.type` carries a T stop, the words cine or cinema, "PL mount", or a known cine line name, or when `meta.category` is `cinema`; else `photo`. `both` is set by hand. |
| `projection` | `spherical`, or `{type: "anamorphic", squeeze}` | Anamorphic when the title or `meta.type` says so, `meta.category` is `anamorphic`, or the lens has a cylinder or a biconic with two different radii; `squeeze` from a title pattern like `1.33x anamorphic`. |
| `specialty` | list of `macro`, `fisheye`, `tilt-shift`, `soft-focus`, `mirror`, `apochromatic`, `teleconverter` | Keywords in the title and `meta.type`. |
| `format` | `16mm`, `super35`, `fullframe`, `apsc`, `mft`, `mediumformat`, `largeformat`, `65mm`, `1inch` | A keyword in `meta.format` or the title (`FORMAT_TEXT_PATTERNS`), else the "Image height N mm" of `meta.format` against `FORMAT_IMAGE_HEIGHT_TABLE`. |
| `year` | number | `meta.year`, else the publication year of the patent in `meta.source` (`yearFromPatent`). |
| `era` | string | The decade of `year` (`pre-1930`, `1930s`, ...). |
| `coatingEra` | `uncoated`, `single`, `multi`, `modern`, `nano` | `year`: uncoated before 1940, single layer from 1940, multi-layer from 1970, modern broadband from 2000, nano from 2015. |
| `structure` | `{elements, groups, aspheres, cylinders, biconics, cementedGroups}` | Counts over `lens.surfaces`. |
| `source` | `patent`, `p2p`, `solved`, `cutaway`, `synthetic` | Words in `meta.source`, `meta.notes`, `meta.maker`, and the title. |
| `designer` | string | `meta.designer`. |
| `alsoCinema` | string list | The cinema lines a stills rig's optical formula is also sold as. |
| `basis` | object | How each field was obtained. |

- `basis` values are `prescription` (computed from the surfaces or the paraxial trace), `title` (parsed from the rig name or `meta.type`), `meta` (read from a meta field such as `meta.category`, `meta.maker`, or `meta.year`), `patent` (`basis.year`), and `imageHeight` (`basis.format`).
- `brand` aliases cover Asahi/Pentax/Ricoh, Nippon Kogaku/Nikon, Carl Zeiss/Zeiss Jena/Contax, Leitz/Leica, Tokyo Kogaku/Topcon, Konica, Minolta, Olympus, Canon, Fujifilm/Fujinon, Sigma, Tamron, Tokina, Samyang/Rokinon, Voigtlander/Cosina, Schneider, Rodenstock, Angenieux, Cooke/Taylor Hobson, Kowa, LOMO/GOI, Meyer-Optik, Kilfitt, Hasselblad, Mamiya, Laowa/Venus, 7Artisans, TTArtisan, Yongnuo, Viltrox, Sony, Panasonic, Sirui, and ARRI.
- A zoom rig holds one zoom position, and its `focalRangeMm` comes from the title.
- `format`: a cinema "large format" (ARRI LPL mount, Alexa LF, VistaVision) maps to `fullframe`.
- `format` image height bands, as the covered image circle's full diagonal: 1 inch sensor 15.86 mm, Four Thirds 21.63 mm, APS-C 26.8 to 28.4 mm, Super 35 31.1 mm, 35 mm full frame 43.2 mm, 65 mm five perforation cine 57.4 mm, medium format about 55 to 100 mm, large format above that. The medium format and 65 mm bands overlap.
- `yearFromPatent`: JP, WO, KR, and US application numbers carry the year, a US grant number takes the year of the USPTO table of the first utility patent number issued each year from 1880 through 2026 (USPTO, "Issue Years and Patent Numbers"), and CN numbers use a table of publication number prefixes by year. DE, GB, CH, FR, EP, and RU numbers are not read.
- The 1970, 2000, and 2015 boundaries of `coatingEra` are round numbers without a source.
- `structure.elements` counts the surfaces whose medium after them is glass. `groups` counts each run of consecutive glass surfaces (a singlet or a cemented group) as one. `cementedGroups` counts the runs of two or more.
- `source` is `p2p` when `meta.source` names PhotonsToPhotos, `solved` when `meta.source` or the title says "solved", `cutaway` when `meta.source` or `meta.notes` says "cutaway" or "digitized", `synthetic` when `meta.source` or `meta.maker` names pbrt, and `patent` otherwise when `meta.source` is present.
- `alsoCinema` is `["Sigma Cine FF High Speed"]` for the Sigma Art DG HSM primes at 20, 24, 28, 35, 50, 85, and 105 mm, matched by brand, line, the word HSM in the title, and the traced efl within 3 percent of one of those focal lengths.
