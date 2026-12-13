// Derives meta.tags from a rig's prescription and its title, for the library filter (docs/schema/meta.md, Tag schema).
// Pure module, no DOM, no fetch. deriveTags never mutates its arguments.

import { isAir } from './glass.js';
import { normalizeRig } from './rig.js';
import { paraxialTrace } from './sensor.js';

// Wavelength for the paraxial trace that backs focalMm and format, matching AUTO_FOCUS_LAMBDA_NM (docs/schema/sensor.md).
const TAG_LAMBDA_NM = 550;

// Brand aliases, most specific first within each entry, matched case-insensitively as whole words against the title.
// Each canonical name is the maker as sold.
const BRAND_ALIASES = [
  ['Pentax', ['asahi pentax', 'smc pentax', 'asahi', 'pentax', 'ricoh']],
  ['Nikon', ['nippon kogaku', 'nikon', 'nikkor']],
  ['Zeiss', ['carl zeiss', 'zeiss jena', 'contax zeiss', 'contax', 'zeiss']],
  ['Leica', ['leitz', 'leica']],
  ['Topcon', ['tokyo kogaku', 'topcon']],
  ['Konica', ['konica']],
  ['Minolta', ['minolta']],
  ['Olympus', ['olympus']],
  ['Canon', ['canon']],
  ['Fujifilm', ['fujinon', 'fujifilm', 'fuji']],
  ['Sigma', ['sigma']],
  ['Tamron', ['tamron']],
  ['Tokina', ['tokina']],
  ['Samyang', ['samyang', 'rokinon']],
  ['Voigtlander', ['cosina voigtlander', 'voigtlander', 'voigtländer', 'cosina']],
  ['Schneider', ['schneider']],
  ['Rodenstock', ['rodenstock']],
  ['Angenieux', ['angenieux', 'angénieux']],
  ['Cooke', ['taylor hobson', 'taylor, taylor and hobson', 'cooke']],
  ['Kowa', ['kowa']],
  ['LOMO', ['lomo', 'goi']],
  ['Meyer-Optik', ['meyer-optik', 'meyer optik', 'meyer gorlitz', 'meyer']],
  ['Kilfitt', ['kilfitt']],
  ['Hasselblad', ['hasselblad']],
  ['Mamiya', ['mamiya']],
  ['Laowa', ['venus optics', 'venus laowa', 'laowa', 'venus']],
  ['7Artisans', ['7artisans', '7 artisans']],
  ['TTArtisan', ['ttartisan', 'tt artisan']],
  ['Yongnuo', ['yongnuo']],
  ['Viltrox', ['viltrox']],
  ['Sony', ['sony']],
  ['Panasonic', ['panasonic']],
  ['Sirui', ['sirui']],
  ['ARRI', ['arri']],
];

// Known cine product lines.
// Matched case-insensitively against the title; order is not significant since each pattern is distinctive.
const CINE_LINES = [
  [/master\s*prime/i, 'Master Prime'],
  [/ultra\s*prime/i, 'Ultra Prime'],
  [/signature\s*prime/i, 'Signature Prime'],
  [/\bsupreme\b/i, 'Supreme'],
  [/\bcp\.?2\b/i, 'CP.2'],
  [/\bcp\.?3\b/i, 'CP.3'],
  [/cooke\s*s4/i, 'Cooke S4'],
  [/cine-xenon|cine\s*xenon/i, 'Cine-Xenon'],
  [/summilux-c|summilux\s*c/i, 'Summilux-C'],
  [/cinegon/i, 'Cinegon'],
  [/speed\s*panchro/i, 'Speed Panchro'],
  [/standard\s*speed/i, 'Standard Speed'],
  [/super\s*speed/i, 'Super Speed'],
];

// Stills product lines, matched case-insensitively against the title.
const STILLS_LINES = [
  [/\bart\b/i, 'Art'],
  [/\bcontemporary\b/i, 'Contemporary'],
  [/\bsport\b/i, 'Sport'],
  [/summicron/i, 'Summicron'],
  [/summilux/i, 'Summilux'],
  [/apo-summicron|apo\s*summicron/i, 'APO-Summicron'],
  [/elmarit/i, 'Elmarit'],
  [/\belmar\b/i, 'Elmar'],
  [/planar/i, 'Planar'],
  [/makro-planar|makro\s*planar/i, 'Makro-Planar'],
  [/distagon/i, 'Distagon'],
  [/sonnar/i, 'Sonnar'],
  [/biogon/i, 'Biogon'],
  [/hologon/i, 'Hologon'],
  [/\botus\b/i, 'Otus'],
  [/\bmilvus\b/i, 'Milvus'],
  [/\bloxia\b/i, 'Loxia'],
  [/\btouit\b/i, 'Touit'],
  [/g\s*master|\bgm\b/i, 'G Master'],
  [/\bzuiko\b/i, 'Zuiko'],
  [/heliar/i, 'Heliar'],
  [/\bdagor\b/i, 'Dagor'],
  [/\btessar\b/i, 'Tessar'],
];

// Mount and format hint tokens, read from the title, each mapped to what it implies.
// DC and DX mean an APS-C image circle, DG and FX mean full frame.
const MOUNT_FORMAT_HINTS = [
  [/\bdc\b/i, 'apsc'],
  [/\bdx\b/i, 'apsc'],
  [/\baps-?c\b/i, 'apsc'],
  [/\bdg\b/i, 'fullframe'],
  [/\bfx\b/i, 'fullframe'],
  [/full\s*frame/i, 'fullframe'],
  [/\bfe\b/i, 'fullframe'],
  [/\bdn\b/i, 'mirrorless'],
  [/\bef-s\b/i, 'apsc'],
  [/\brf\b/i, 'fullframe'],
  [/m4\/3|micro\s*four\s*thirds|\bmft\b/i, 'mft'],
  [/\bgf\b/i, 'mediumformat'],
  [/6x7|6x6|6x9|645/i, 'mediumformat'],
];

// Keyword format matches against a free text description (meta.format or a title), checked in this order, first match wins.
// Checked before the image height table below since a hand written description is more specific than a derived number.
const FORMAT_TEXT_PATTERNS = [
  [/micro\s*four\s*thirds|four\s*thirds|\bm4\/3\b|\bmft\b/i, 'mft'],
  [/\b1[\s-]?inch\b|\b1"\s*sensor\b/i, '1inch'],
  [/aps-?c|half\s*frame/i, 'apsc'],
  [/super\s*35/i, 'super35'],
  [/\b65\s*mm\b/i, '65mm'],
  [/16\s*mm\s*cine/i, '16mm'],
  [/academy|35\s*mm\s*(cine|academy)/i, 'super35'],
  [/35\s*mm\s*full\s*frame|36\s*x\s*24/i, 'fullframe'],
  // Cinema "large format" (ARRI LPL mount, Alexa LF, VistaVision) names a sensor near full frame coverage, not a large photographic film or plate format; checked before the photographic large format pattern below.
  [/\blpl\b|vista\s*vision|alexa\s*lf/i, 'fullframe'],
  [/medium\s*format|6x7|6x6|6x9|\b645\b/i, 'mediumformat'],
  [/large\s*format|sheet\s*film|\bplates?\b|4x5|8x10/i, 'largeformat'],
];

// Image height, the covered image circle's full diagonal in millimeters, for each format, used when no text keyword matches.
// Reference diagonals: 1 inch sensor 15.86 mm, Four Thirds 21.63 mm, APS-C 26.8 mm (Canon) to 28.4 mm (Nikon/Sony/Sigma DC), this repository's Super 35 rigs (masterprime, signature) 31.1 mm, 35 mm full frame 43.2 mm, medium format about 55 mm (Pentax 645) to 100 mm (6x9), 65 mm five perforation cine 57.4 mm, large format sheet film above 100 mm.
// Ranges overlap near the boundaries (medium format against 65mm, large format against medium format), so a numeric match here is weaker evidence than a keyword match above.
const FORMAT_IMAGE_HEIGHT_TABLE = [
  ['1inch', 15.9, 2.5],
  ['mft', 21.6, 2],
  ['apsc', 27.3, 2.5],
  ['super35', 31.1, 3],
  ['fullframe', 43.2, 4],
  ['65mm', 57.4, 6],
  ['mediumformat', 75, 35],
  ['largeformat', 160, 80],
];

// Specialty keyword patterns, each tested against the title and meta.type; any number may match.
const SPECIALTY_PATTERNS = [
  [/macro|makro/i, 'macro'],
  [/fish-?eye/i, 'fisheye'],
  [/tilt-?shift|\bpc-?e\b|\bt-?s\b|shift\b/i, 'tilt-shift'],
  [/soft-?focus|varisoft/i, 'soft-focus'],
  [/\bmirror\b|catadioptric|reflex-/i, 'mirror'],
  [/apochromatic|\bapo\b/i, 'apochromatic'],
  [/teleconverter|extender|with main lens|^tc-/i, 'teleconverter'],
];

// Cine detection: a T stop, the word cine or cinema, PL mount, or a known cine line.
const CINE_RE = /\bt\s?\d+(\.\d+)?\b|\bcine\b|cinema|\bpl\s*mount\b/i;

// Anamorphic squeeze factor, read from a pattern like "1.33x" or "2x anamorphic".
const SQUEEZE_RE = /(\d+(?:\.\d+)?)\s*x\s*anamorphic|anamorphic.*?(\d+(?:\.\d+)?)\s*x/i;

// Zoom focal range, read from a pattern like "80-200mm" or "18-70mm".
const ZOOM_RANGE_RE = /(\d+(?:\.\d+)?)\s*-\s*(\d+(?:\.\d+)?)\s*mm/i;

// A single focal length, read from a pattern like "50mm" or "24.4mm".
const PRIME_FOCAL_RE = /(\d+(?:\.\d+)?)\s*mm/i;

// An f number or T stop, read from a pattern like "f/1.4", "F1.4", or "T1.3".
const F_NUMBER_RE = /\bf\/?(\d+(?:\.\d+)?)\b/i;
const T_STOP_RE = /\bt\s?(\d+(?:\.\d+)?)\b/i;

// First US utility patent number issued in each year from 1880 (US_GRANT_FIRST_YEAR) through 2026, one entry per year.
// 1880 to 2021: USPTO Patent Technology Monitoring Team, "Issue Years and Patent Numbers" (https://www.uspto.gov/web/offices/ac/ido/oeip/taf/issuyear.htm).
// 2022 and 2023: the utility patent ranges by issue date in the Notices of Maintenance Fees Payable, Official Gazette 2025 week 2 and 2026 week 2.
// 2024 to 2026: the first number granted on the year's first issue date, from the grant dates of consecutive numbers on Google Patents (https://patents.google.com).
const US_GRANT_FIRST_YEAR = 1880;
const US_GRANT_FIRST_NUMBER = [
  223211, 236137, 251685, 269820, 291016, 310163, 333494, 355291, 375720, 395305,
  418665, 443987, 466315, 488976, 511744, 531619, 552502, 574369, 596467, 616871,
  640167, 664827, 690385, 717521, 748567, 778834, 808618, 839799, 875679, 908436,
  945010, 980178, 1013095, 1049326, 1083267, 1123212, 1166419, 1210389, 1251458, 1290027,
  1326899, 1364063, 1401948, 1440362, 1478996, 1521590, 1568040, 1612700, 1654521, 1696897,
  1742181, 1787424, 1839190, 1892663, 1941449, 1985878, 2026516, 2066309, 2104004, 2142080,
  2185170, 2227418, 2268540, 2307007, 2338081, 2366154, 2391856, 2413675, 2433824, 2457797,
  2492944, 2536016, 2580379, 2624046, 2664562, 2698434, 2728913, 2775762, 2818567, 2866973,
  2919443, 2966681, 3015103, 3070801, 3116487, 3163865, 3226729, 3295143, 3360800, 3419907,
  3487470, 3551909, 3631539, 3707729, 3781914, 3858241, 3930271, 4000520, 4065812, 4131952,
  4180867, 4242757, 4308622, 4366579, 4423523, 4490855, 4562596, 4633526, 4716594, 4794652,
  4890335, 4980927, 5077836, 5175886, 5274846, 5377359, 5479658, 5590420, 5704062, 5855021,
  6009555, 6167569, 6334220, 6502244, 6671884, 6836899, 6981282, 7155746, 7313829, 7472428,
  7640598, 7861317, 8087094, 8341762, 8621662, 8925112, 9226437, 9532496, 9854721, 10165721,
  10524402, 10881042, 11212952, 11540434, 11856881, 12185648, 12514139,
];

// First digits of Chinese publication numbers by year, approximate: invention applications (CN 1xx) and utility models (CN 2xx).
const CN_PREFIX_YEAR = {
  101: 2009, 102: 2011, 103: 2013, 104: 2015, 105: 2016, 106: 2017, 107: 2017, 108: 2018, 109: 2019, 110: 2019,
  111: 2020, 112: 2020, 113: 2021, 114: 2022, 115: 2022, 116: 2023, 117: 2024, 118: 2024, 119: 2025, 120: 2025, 121: 2026,
  201: 2008, 202: 2012, 203: 2013, 204: 2015, 205: 2016, 206: 2017, 207: 2018, 208: 2018, 209: 2019, 210: 2019,
  211: 2020, 212: 2021, 213: 2021, 214: 2021, 215: 2022, 216: 2022, 217: 2022, 218: 2023, 219: 2023, 220: 2024, 221: 2024, 222: 2025, 223: 2025,
};

// Publication year read from a patent identifier such as "US 3,883,229", "US20190094496", "US 2001/0006433", "JP 2014-048488", "WO 2014/007298", "KR 10-2014-0184971", or "CN 105807400 A".
// US grants use US_GRANT_FIRST_NUMBER, CN numbers use CN_PREFIX_YEAR, and JP, WO, KR, and US application numbers carry the year directly.
// Returns undefined for other offices (DE, GB, CH, FR, EP, RU) and unparsed identifiers.
export function yearFromPatent(text) {
  const t = String(text || '').replace(/,/g, '');
  let m = t.match(/\b(?:JP|WO|US)\s*((?:18|19|20)\d{2})[-/]\d+/);
  if (m) return Number(m[1]);
  m = t.match(/\bKR\s*10-((?:19|20)\d{2})-\d+/);
  if (m) return Number(m[1]);
  m = t.match(/\bUS\s*((?:19|20)\d{2})\d{7}\b/);
  if (m) return Number(m[1]);
  m = t.match(/\bUS\s*0*(\d{5,8})\b/);
  if (m) {
    const n = Number(m[1]);
    if (n < US_GRANT_FIRST_NUMBER[0]) return undefined;
    let i = US_GRANT_FIRST_NUMBER.length - 1;
    while (i > 0 && n < US_GRANT_FIRST_NUMBER[i]) i--;
    return US_GRANT_FIRST_YEAR + i;
  }
  m = t.match(/\bCN\s*(\d{3})\d{6}/);
  if (m) return CN_PREFIX_YEAR[Number(m[1])];
  return undefined;
}


// Decade era buckets. `eraOf(year)` returns one of these labels, or "pre-1930" below 1930.
function eraOf(year) {
  if (!Number.isFinite(year)) return undefined;
  if (year < 1930) return 'pre-1930';
  const decade = Math.floor(year / 10) * 10;
  return `${decade}s`;
}

// Suggests a coating era from the year alone, per the Transcription rules in docs/LENSES.md (none before 1940, single layer from 1940).
// 1970 and 2000 are round boundaries for multi-layer and digital era coatings, not sourced from a single citation.
function coatingEraOf(year) {
  if (!Number.isFinite(year)) return undefined;
  if (year < 1940) return 'uncoated';
  if (year < 1970) return 'single';
  if (year < 2000) return 'multi';
  if (year < 2015) return 'modern';
  return 'nano';
}

// Returns the canonical brand name found in text, or undefined.
function findBrand(text) {
  const lower = text.toLowerCase();
  for (const [canonical, aliases] of BRAND_ALIASES) {
    for (const alias of aliases) {
      const re = new RegExp(`\\b${alias.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'i');
      if (re.test(lower)) return canonical;
    }
  }
  return undefined;
}

// Returns the first matching line name from a pattern list, or undefined.
function findLine(text, patterns) {
  for (const [re, name] of patterns) if (re.test(text)) return name;
  return undefined;
}

// Returns the format tag from free text, or undefined.
function formatFromText(text) {
  for (const [re, tag] of FORMAT_TEXT_PATTERNS) if (re.test(text)) return tag;
  for (const [re, tag] of MOUNT_FORMAT_HINTS) if (re.test(text)) return tag;
  return undefined;
}

// Returns the format tag from an image height in millimeters, or undefined when it falls between every band.
function formatFromImageHeight(heightMm) {
  if (!Number.isFinite(heightMm)) return undefined;
  let best;
  let bestDelta = Infinity;
  for (const [tag, center, tolerance] of FORMAT_IMAGE_HEIGHT_TABLE) {
    const delta = Math.abs(heightMm - center);
    if (delta <= tolerance && delta < bestDelta) {
      best = tag;
      bestDelta = delta;
    }
  }
  return best;
}

// Parses "Image height 32 mm" out of a meta.format string.
function imageHeightFromFormatText(text) {
  const m = /image height\s+([\d.]+)\s*mm/i.exec(text || '');
  return m ? Number(m[1]) : undefined;
}

// Counts lens elements: one surface per element (cemented or air spaced), the surface whose medium after it is glass.
function countElements(surfaces) {
  return surfaces.filter((s) => !isAir(s.glass)).length;
}

// Counts groups: a run of consecutive glass surfaces with no air gap between them is one group (a singlet or a cemented group).
// A new group starts after an air gap (an air spaced surface, the stop, or a flat/stop surface) that is followed by another glass surface.
function countGroups(surfaces) {
  let groups = 0;
  let inGroup = false;
  for (const s of surfaces) {
    const isGlassAfter = !isAir(s.glass);
    if (isGlassAfter) {
      if (!inGroup) groups++;
      inGroup = true;
    } else {
      inGroup = false;
    }
  }
  return groups;
}

// Counts cemented groups: groups of two or more glass surfaces directly in a row, counted as in countGroups.
function countCementedGroups(surfaces) {
  let cemented = 0;
  let runLength = 0;
  for (const s of surfaces) {
    if (!isAir(s.glass)) {
      runLength++;
    } else {
      if (runLength >= 2) cemented++;
      runLength = 0;
    }
  }
  if (runLength >= 2) cemented++;
  return cemented;
}

// Derives meta.tags from a rig's prescription and its title.
// `rig` may be a raw (un-normalized) rig document; `title` defaults to rig.name.
// Returns a plain object; every field is omitted rather than null when it cannot be determined.
// `tags.basis` records, for a handful of fields, whether the value came from the prescription ("prescription"), was parsed from the title or free text ("title"), or was read from an existing meta field ("meta").
export function deriveTags(rig, title) {
  const text = String(title ?? rig?.name ?? '');
  const meta = rig?.meta && typeof rig.meta === 'object' ? rig.meta : {};
  const typeText = String(meta.type || '');
  const combinedText = `${text} ${typeText}`;

  const normalized = normalizeRig(rig);
  const surfaces = normalized.lens.surfaces;
  const paraxial = paraxialTrace(normalized.lens, TAG_LAMBDA_NM);

  const tags = {};
  const basis = {};

  const brand = findBrand(text) || findBrand(meta.maker || '');
  if (brand) {
    tags.brand = brand;
    basis.brand = findBrand(text) ? 'title' : 'meta';
  }

  const line = findLine(text, CINE_LINES) || findLine(text, STILLS_LINES);
  if (line) {
    tags.line = line;
    basis.line = 'title';
  }

  const zoomMatch = ZOOM_RANGE_RE.exec(text);
  if (zoomMatch) {
    tags.kind = 'zoom';
    tags.focalRangeMm = [Number(zoomMatch[1]), Number(zoomMatch[2])];
    basis.focal = 'title';
  } else {
    tags.kind = 'prime';
    const primeMatch = PRIME_FOCAL_RE.exec(text);
    tags.focalMm = Number.isFinite(paraxial.efl) ? Number(paraxial.efl.toFixed(3)) : (primeMatch ? Number(primeMatch[1]) : undefined);
    basis.focal = Number.isFinite(paraxial.efl) ? 'prescription' : 'title';
  }

  const fMatch = F_NUMBER_RE.exec(text);
  const tMatch = T_STOP_RE.exec(text);
  const fNumber = (normalized.iris && Number.isFinite(normalized.iris.fNumber)) ? normalized.iris.fNumber
    : (Number.isFinite(meta.nominalFNumber) ? meta.nominalFNumber : (fMatch ? Number(fMatch[1]) : undefined));
  if (Number.isFinite(fNumber) || tMatch) {
    tags.aperture = {};
    if (Number.isFinite(fNumber)) tags.aperture.fNumber = Number(fNumber.toFixed(3));
    if (tMatch) tags.aperture.tStop = Number(tMatch[1]);
    basis.aperture = (normalized.iris && Number.isFinite(normalized.iris.fNumber)) ? 'prescription' : 'title';
  }

  const metaCategory = String(meta.category || '').toLowerCase();
  const isCine = CINE_RE.test(combinedText) || findLine(text, CINE_LINES) !== undefined || metaCategory === 'cinema';
  tags.use = isCine ? 'cinema' : 'photo';
  basis.use = metaCategory ? 'meta' : 'title';

  const squeezeMatch = SQUEEZE_RE.exec(combinedText);
  const squeeze = squeezeMatch ? Number(squeezeMatch[1] || squeezeMatch[2]) : undefined;
  const isAnamorphic = /anamorphic/i.test(combinedText) || metaCategory === 'anamorphic' || surfaces.some((s) => s.type === 'cylinder' || (s.type === 'biconic' && s.radiusX !== s.radiusY));
  if (isAnamorphic) {
    tags.projection = 'anamorphic';
    if (Number.isFinite(squeeze)) tags.projection = { type: 'anamorphic', squeeze };
  } else {
    tags.projection = 'spherical';
  }
  basis.projection = squeezeMatch ? 'title' : 'prescription';

  const specialty = [];
  for (const [re, name] of SPECIALTY_PATTERNS) if (re.test(combinedText)) specialty.push(name);
  if (specialty.length) {
    tags.specialty = specialty;
    basis.specialty = 'title';
  }

  const formatText = formatFromText(`${meta.format || ''} ${text}`);
  const imageHeight = imageHeightFromFormatText(meta.format);
  const format = formatText || formatFromImageHeight(imageHeight);
  if (format) {
    tags.format = format;
    basis.format = formatText ? (meta.format ? 'meta' : 'title') : 'imageHeight';
  }

  const patentYear = Number.isFinite(meta.year) ? undefined : yearFromPatent(meta.source);
  if (Number.isFinite(meta.year) || patentYear !== undefined) {
    const year = Number.isFinite(meta.year) ? meta.year : patentYear;
    tags.year = year;
    tags.era = eraOf(year);
    tags.coatingEra = coatingEraOf(year);
    // A patent year is the publication year, usually one to three years before the lens shipped.
    basis.year = Number.isFinite(meta.year) ? 'meta' : 'patent';
  }

  tags.structure = {
    elements: countElements(surfaces),
    groups: countGroups(surfaces),
    aspheres: surfaces.filter((s) => s.type === 'asphere').length,
    cylinders: surfaces.filter((s) => s.type === 'cylinder').length,
    biconics: surfaces.filter((s) => s.type === 'biconic').length,
    cementedGroups: countCementedGroups(surfaces),
  };
  basis.structure = 'prescription';

  if (meta.designer) {
    tags.designer = meta.designer;
    basis.designer = 'meta';
  }

  const sourceText = String(meta.source || '');
  if (/photonstophotos/i.test(sourceText)) {
    tags.source = 'p2p';
  } else if (/solved/i.test(`${sourceText} ${text}`)) {
    tags.source = 'solved';
  } else if (/cutaway|digitized/i.test(`${sourceText} ${meta.notes || ''}`)) {
    tags.source = 'cutaway';
  } else if (/pbrt/i.test(`${sourceText} ${meta.maker || ''}`)) {
    tags.source = 'synthetic';
  } else if (sourceText) {
    tags.source = 'patent';
  }
  if (tags.source) basis.source = 'meta';

  const alsoCinema = alsoCinemaOf(tags, text);
  if (alsoCinema.length) tags.alsoCinema = alsoCinema;

  tags.basis = basis;
  return tags;
}

// Sigma Art DG HSM primes at these focal lengths are also sold, with the same optical formula, as Sigma Cine FF High Speed primes, as the product literature of both lines states.
// Focal lengths within 1 mm of one of these match; a zoom or a non-HSM Art lens never matches.
const SIGMA_ART_CINE_FOCALS_MM = [20, 24, 28, 35, 50, 85, 105];

// Tolerance on the traced efl against a nominal focal length, matching EFL_TOLERANCE in tests/lenses.test.js (docs/LENSES.md).
const EFL_MATCH_TOLERANCE = 0.03;

function alsoCinemaOf(tags, text) {
  const also = [];
  if (tags.brand === 'Sigma' && tags.line === 'Art' && tags.kind === 'prime' && /\bhsm\b/i.test(text) && Number.isFinite(tags.focalMm)) {
    if (SIGMA_ART_CINE_FOCALS_MM.some((f) => Math.abs(f / tags.focalMm - 1) <= EFL_MATCH_TOLERANCE)) also.push('Sigma Cine FF High Speed');
  }
  return also;
}
