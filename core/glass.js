// @ts-check
// Glass dispersion: catalog Sellmeier glasses and two term Cauchy fits from index and Abbe number.
// The functions call the Rust core (engine/lensed-core/src/glass.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

// Sellmeier coefficients from the SCHOTT optical glass catalog, Zemax AGF release 2017-01-20b, and the Ohara optical glass catalog.
// Values transcribed from the copy in the refractiveindex.info database (specs/schott/optical/<name>.yml and specs/ohara/optical/<name>.yml), which reproduces each manufacturer's own datasheet.
// https://github.com/polyanskiy/refractiveindex.info-database
// Formula: n^2 = 1 + B1 L^2 / (L^2 - C1) + B2 L^2 / (L^2 - C2) + B3 L^2 / (L^2 - C3), L in micrometers, C in micrometers squared.
// Each entry is itself a valid `surface.glass` value: {sellmeier: [B1, B2, B3, C1, C2, C3]}, plus the catalog nd and vd for reference.
export const CATALOG = Object.freeze({
  'N-BK7': { sellmeier: [1.03961212, 0.231792344, 1.01046945, 0.00600069867, 0.0200179144, 103.560653], nd: 1.5168, vd: 64.17 },
  'N-BAK4': { sellmeier: [1.28834642, 0.132817724, 0.945395373, 0.00779980626, 0.0315631177, 105.965875], nd: 1.56883, vd: 55.98 },
  'N-SK14': { sellmeier: [0.936155374, 0.594052018, 1.04374583, 0.00461716525, 0.016885927, 103.736265], nd: 1.60311, vd: 60.6 },
  'N-SK16': { sellmeier: [1.34317774, 0.241144399, 0.994317969, 0.00704687339, 0.0229005, 92.7508526], nd: 1.62041, vd: 60.32 },
  'N-SSK5': { sellmeier: [1.59222659, 0.103520774, 1.05174016, 0.00920284626, 0.0423530072, 106.927374], nd: 1.65844, vd: 50.88 },
  'N-BAF10': { sellmeier: [1.5851495, 0.143559385, 1.08521269, 0.00926681282, 0.0424489805, 105.613573], nd: 1.67003, vd: 47.11 },
  'N-LAK9': { sellmeier: [1.46231905, 0.344399589, 1.15508372, 0.00724270156, 0.0243353131, 85.4686868], nd: 1.691, vd: 54.71 },
  'N-LAK8': { sellmeier: [1.33183167, 0.546623206, 1.19084015, 0.00620023871, 0.0216465439, 82.5827736], nd: 1.713, vd: 53.83 },
  'N-LAF3': { sellmeier: [1.73155854, 0.150874455, 1.06586596, 0.00953833914, 0.0407887211, 98.0758545], nd: 1.717, vd: 47.96 },
  'N-LAF7': { sellmeier: [1.74028764, 0.226710554, 1.32525548, 0.010792558, 0.0538626639, 106.268665], nd: 1.7495, vd: 34.82 },
  'N-LAF21': { sellmeier: [1.87134529, 0.25078301, 1.22048639, 0.0093332228, 0.0345637762, 83.2404866], nd: 1.788, vd: 47.49 },
  'N-LASF44': { sellmeier: [1.78897105, 0.38675867, 1.30506243, 0.00872506277, 0.0308085023, 92.7743824], nd: 1.8042, vd: 46.5 },
  'F2': { sellmeier: [1.34533359, 0.209073176, 0.937357162, 0.00997743871, 0.0470450767, 111.886764], nd: 1.62004, vd: 36.37 },
  'F5': { sellmeier: [1.3104463, 0.19603426, 0.96612977, 0.00958633048, 0.0457627627, 115.011883], nd: 1.60342, vd: 38.03 },
  'SF1': { sellmeier: [1.55912923, 0.284246288, 0.968842926, 0.0121481001, 0.0534549042, 112.174809], nd: 1.71736, vd: 29.51 },
  'SF2': { sellmeier: [1.40301821, 0.231767504, 0.939056586, 0.0105795466, 0.0493226978, 112.405955], nd: 1.64769, vd: 33.85 },
  'SF5': { sellmeier: [1.46141885, 0.247713019, 0.949995832, 0.0111826126, 0.0508594669, 112.041888], nd: 1.6727, vd: 32.21 },
  'N-SF1': { sellmeier: [1.60865158, 0.237725916, 1.51530653, 0.0119654879, 0.0590589722, 135.521676], nd: 1.71736, vd: 29.62 },
  'N-SF5': { sellmeier: [1.52481889, 0.187085527, 1.42729015, 0.011254756, 0.0588995392, 129.141675], nd: 1.67271, vd: 32.25 },
  'N-SF6': { sellmeier: [1.77931763, 0.338149866, 2.08734474, 0.0133714182, 0.0617533621, 174.01759], nd: 1.80518, vd: 25.36 },
  'N-SF10': { sellmeier: [1.62153902, 0.256287842, 1.64447552, 0.0122241457, 0.0595736775, 147.468793], nd: 1.72828, vd: 28.53 },
  'N-SF11': { sellmeier: [1.73759695, 0.313747346, 1.89878101, 0.013188707, 0.0623068142, 155.23629], nd: 1.78472, vd: 25.68 },
  'N-SF15': { sellmeier: [1.57055634, 0.218987094, 1.50824017, 0.0116507014, 0.0597856897, 132.709339], nd: 1.69892, vd: 30.2 },
  // Fluor and phosphate crowns: low index, high Abbe number, used in modern cine prime rear groups for secondary spectrum control.
  // Schott coefficients from the same refractiveindex.info transcription as the glasses above (specs/schott/optical/<name>.yml).
  'N-FK51A': { sellmeier: [0.971247817, 0.216901417, 0.904651666, 0.00472301995, 0.0153575612, 168.68133], nd: 1.48656, vd: 84.47 },
  'N-FK58': { sellmeier: [0.738042712, 0.363371967, 0.989296264, 0.00339065607, 0.0117551189, 212.842145], nd: 1.456, vd: 90.9 },
  'N-PK52A': { sellmeier: [1.029607, 0.1880506, 0.736488165, 0.00516800155, 0.0166658798, 138.964129], nd: 1.497, vd: 81.61 },
  // Ohara coefficients from the refractiveindex.info transcription of the Ohara optical glass catalog (specs/ohara/optical/<name>.yml).
  'S-FPL51': { sellmeier: [1.17010505, 0.0475710783, 0.763832445, 0.00616203924, 0.0263372876, 141.882642], nd: 1.496999, vd: 81.545888 },
  'S-FPL53': { sellmeier: [0.983532327, 0.069568814, 1.11409238, 0.00492234955, 0.0193581091, 264.275294], nd: 1.43875, vd: 94.946025 },
  'S-FPM2': { sellmeier: [0.761242785, 0.747033375, 0.938928947, 0.00321174095, 0.0140234423, 139.52353], nd: 1.59522, vd: 67.735723 },
});

// Fraunhofer and helium lines used by glass catalogs for nd and vd, in nanometers.
export const LINES = Object.freeze({ d: 587.5618, F: 486.1327, C: 656.2725 });

// Returns true when a `surface.glass` value means air.
export function isAir(glass) {
  return glass === 'air' || glass === undefined || glass === null;
}

// Returns the two Cauchy coefficients [A, B] (B in micrometers squared) for index n at 587.6 nm and Abbe number v.
// The fit satisfies n(587.6) = n and n(486.1) - n(656.3) = (n - 1) / v exactly.
export function cauchyCoefficients(n, v) {
  return Array.from(wasm().glass_cauchy_coefficients(n, v));
}

// The kinds a glass crosses to the module as, with up to six numbers: Sellmeier coefficients, an index with no dispersion, or an index and an Abbe number.
const KIND_AIR = 0;
const KIND_SELLMEIER = 1;
const KIND_INDEX = 2;
const KIND_INDEX_ABBE = 3;

// Calls fn(kind, c0, ..., c5, ...rest) of the module for any accepted `surface.glass` value, with a catalog name read into its Sellmeier coefficients.
function withGlass(fn, glass, lambdaNm) {
  if (isAir(glass)) return fn(KIND_AIR, 0, 0, 0, 0, 0, 0, lambdaNm);
  if (typeof glass === 'string') {
    const entry = CATALOG[glass];
    if (!entry) throw new Error(`glass: unknown catalog name "${glass}"`);
    const s = entry.sellmeier;
    return fn(KIND_SELLMEIER, s[0], s[1], s[2], s[3], s[4], s[5], lambdaNm);
  }
  if (typeof glass === 'object') {
    if (Array.isArray(glass.sellmeier)) {
      const s = glass.sellmeier;
      return fn(KIND_SELLMEIER, s[0], s[1], s[2], s[3], s[4], s[5], lambdaNm);
    }
    if (typeof glass.n === 'number') {
      if (glass.v === undefined || glass.v === null) return fn(KIND_INDEX, glass.n, 0, 0, 0, 0, 0, lambdaNm);
      return fn(KIND_INDEX_ABBE, glass.n, glass.v, 0, 0, 0, 0, lambdaNm);
    }
  }
  throw new Error(`glass: unrecognized value ${JSON.stringify(glass)}`);
}

// Returns the refractive index of any accepted `surface.glass` value at a wavelength in nanometers.
// Accepted values: "air", a CATALOG name, {n, v}, {n} (no dispersion), or {sellmeier: [B1, B2, B3, C1, C2, C3]}.
// Air is treated as index 1 at every wavelength.
export function indexAt(glass, lambdaNm) {
  return withGlass(wasm().glass_index_at, glass, lambdaNm);
}

// Returns {nd, vd} computed from the glass dispersion at the catalog d, F, and C lines.
export function ndVd(glass) {
  const [nd, vd] = withGlass(wasm().glass_nd_vd, glass);
  return { nd, vd };
}

// Returns a list of problems with a `surface.glass` value, empty when it is valid.
export function glassErrors(glass) {
  return JSON.parse(wasm().glass_errors(JSON.stringify(glass) ?? 'undefined'));
}
