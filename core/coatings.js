// @ts-check
// Thin film coatings: layer materials, presets, and resolution of a surface coating to the form core/trace.js evaluates.
// The functions call the Rust core (engine/lensed-core/src/coatings.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// The layers of a preset come from the Rust core the first time they are read.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

// Largest number of layers in a {type: "stack"} coating.
// kernels/trace.wgsl declares the same value as COATING_MAX_LAYERS, and tests/coatings.test.js checks that they agree.
export const MAX_COATING_LAYERS = 16;

// Layer materials with dispersion fits valid from 380 to 750 nm at least, wavelengths in micrometers.
// `sellmeier`: n^2 = 1 + constant + sum of B lambda^2 / (lambda^2 - C^2) over terms [B, C], C in micrometers (refractiveindex.info formula 1).
// `cauchy`: n = sum of A lambda^p over terms [A, p] (refractiveindex.info formula 5).
// Entries marked `fit` are least squares fits of one Sellmeier term and a constant to the tabulated data of the cited entry from 380 to 750 nm, with the largest residual in `fit`.
// Absorption is not modeled: every layer is lossless, which the cited films are to within an extinction coefficient of 3e-3 above 380 nm.
export const MATERIALS = Object.freeze({
  MgF2: {
    sellmeier: { constant: 0, terms: [[0.48755108, 0.04338408], [0.39875031, 0.09461442], [2.3120353, 23.793604]] },
    source: 'M. J. Dodge, Refractive properties of magnesium fluoride, Appl. Opt. 23, 1980 (1984), ordinary ray; refractiveindex.info MgF2 Dodge-o',
  },
  SiO2: {
    sellmeier: { constant: 0, terms: [[0.6961663, 0.0684043], [0.4079426, 0.1162414], [0.8974794, 9.896161]] },
    source: 'I. H. Malitson, Interspecimen comparison of the refractive index of fused silica, J. Opt. Soc. Am. 55, 1205 (1965); refractiveindex.info SiO2 Malitson',
  },
  Al2O3: {
    sellmeier: { constant: -0.723309, terms: [[2.48375, 0.0911]] },
    fit: 9.1e-5,
    source: 'R. Boidin et al., Pulsed laser deposited alumina thin films, Ceramics International 42, 1177 (2016), amorphous film; refractiveindex.info Al2O3 Boidin',
  },
  ZrO2: {
    sellmeier: { constant: 0.885798, terms: [[2.52359, 0.16024]] },
    fit: 5.2e-5,
    source: 'R. A. Synowicki and T. E. Tiwald, Optical properties of bulk c-ZrO2, c-MgO and a-As2S3 determined by variable angle spectroscopic ellipsometry, Thin Solid Films 455, 248 (2004), bulk cubic zirconia; refractiveindex.info ZrO2 Synowicki',
  },
  TiO2: {
    sellmeier: { constant: 2.25051, terms: [[1.96594, 0.28336]] },
    fit: 2.6e-3,
    source: 'T. Siefke et al., Materials pushing the application limits of wire grid polarizers further into the deep ultraviolet spectral range, Adv. Opt. Mater. 4, 1780 (2016), ALD film; refractiveindex.info TiO2 Siefke',
  },
  Ta2O5: {
    sellmeier: { constant: 0.776843, terms: [[2.53369, 0.18998]] },
    fit: 1.3e-5,
    source: 'L. Gao, F. Lemarchand, M. Lequime, Exploitation of multiple incidences spectrometric measurements for thin film reverse engineering, Opt. Express 20, 15734 (2012), ion assisted electron beam film; refractiveindex.info Ta2O5 Gao',
  },
  HfO2: {
    cauchy: [[1.875, 0], [6.28e-3, -2], [5.8e-4, -4]],
    source: 'M. F. Al-Kuhaili, Optical properties of hafnium oxide thin films and their application in energy-efficient windows, Opt. Mat. 27, 383 (2004), electron beam film; refractiveindex.info HfO2 Al-Kuhaili',
  },
});

// The place of each material in MATERIALS, which is the number it crosses to the module as.
let materialCodes = null;

// Returns the index of a MATERIALS entry at a wavelength in nanometers.
export function materialIndex(name, lambdaNm) {
  materialCodes ??= new Map(Object.keys(MATERIALS).map((key, i) => [key, i]));
  const code = materialCodes.get(name);
  if (code === undefined) throw new Error(`coating: unknown material "${name}"`);
  return wasm().coatings_material_index(code, lambdaNm);
}

// Returns the index of a stack layer, {material, thicknessNm} or {n, thicknessNm}, at a wavelength in nanometers.
export function layerIndex(layer, lambdaNm) {
  return typeof layer.material === 'string' ? materialIndex(layer.material, lambdaNm) : layer.n;
}

// Returns the physical thickness in nanometers of a layer of `qwot` quarter waves of optical thickness at `lambdaNm`.
// `what` is a MATERIALS name or an index.
export function quarterWaveNm(what, lambdaNm, qwot = 1) {
  const n = typeof what === 'string' ? materialIndex(what, lambdaNm) : what;
  return wasm().coatings_quarter_wave_nm(n, lambdaNm, qwot);
}

// Adds to each preset its `layers`, read from the Rust core on first use and kept.
// A quarter wave layer has the thickness of its quarter waves of optical thickness rounded to 0.01 nm.
// The graded index film runs from the substrate index to the outer index over equal sublayers, outer layer first, with the quintic profile n(t) = n0 + (ns - n0) (10 t^3 - 15 t^4 + 6 t^5), t from 0 at the outer face to 1 at the substrate (W. H. Southwell, Gradient-index antireflection coatings, Opt. Lett. 8, 584 (1983)), sampled at the middle of each sublayer.
function withLayers(presets) {
  for (const [name, preset] of Object.entries(presets)) {
    let layers = null;
    Object.defineProperty(preset, 'layers', {
      enumerable: true,
      configurable: true,
      get() {
        layers ??= JSON.parse(wasm().coatings_preset_layers(name));
        return layers;
      },
    });
  }
  return Object.freeze(presets);
}

// Coating presets by name.
// Layers are listed from the outer medium (the air side) to the substrate, as in every {type: "stack"} coating.
// `target` is what tests/coatings.test.js checks at normal incidence on `substrate`: the reflectance at `at` nm, the largest reflectance over `band` nm, or the mean over `band` nm, as fractions.
// Presets named "approximate" are not fitted to a measured curve of a commercial coating; their notes say what they stand for.
export const COATING_PRESETS = withLayers({
  uncoated: {
    label: 'uncoated',
    era: 'before 1940',
    notes: 'Bare glass: the Fresnel reflectance of the substrate, about 4 percent per air to glass surface at index 1.5.',
    source: 'Born and Wolf, Principles of Optics, section 1.5',
    substrate: 'N-BK7',
    target: { at: 550, R: [0.04, 0.045] },
  },
  'single-mgf2': {
    label: 'single MgF2',
    era: '1940s to 1960s',
    notes: 'One quarter wave of MgF2 at 550 nm, the single layer coating used on most coated lenses from the 1940s to the 1960s; residual reflectance near 1.3 percent at 550 nm on index 1.52 glass, rising toward blue and red, so ghosts are violet to purple.',
    source: 'A. Smakula, German patent DE 685767 (1935, Carl Zeiss); H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.2',
    substrate: 'N-BK7',
    target: { at: 550, R: [0.011, 0.015] },
  },
  'v-coat': {
    label: 'two layer V',
    era: '1950s onward',
    notes: 'Quarter wave Al2O3 under quarter wave MgF2 at 550 nm: a zero near 550 nm where n(Al2O3) is close to n(MgF2) sqrt(n substrate), rising steeply on both sides (a V shaped curve).',
    source: 'H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.3 (quarter quarter double layer)',
    substrate: 'N-BK7',
    target: { at: 550, R: [0, 0.001] },
  },
  'qhq-broadband': {
    label: 'quarter half quarter',
    era: '1950s to 1970s',
    notes: 'Quarter wave MgF2, half wave ZrO2, and quarter wave Al2O3 at 550 nm from air to glass; the half wave layer is absent at 550 nm and flattens the curve into a broad W shape.',
    source: 'L. B. Lockhart and P. King, Three-layered reflection-reducing coatings, J. Opt. Soc. Am. 37, 689 (1947); H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.4',
    substrate: 'N-BK7',
    target: { band: [450, 650], maxR: 0.008 },
  },
  'multicoat-1970s': {
    label: 'multicoat 1970s (approximate)',
    era: '1970s to 1990s',
    notes: 'Approximate: a seven layer MgF2, ZrO2, and Al2O3 design built from quarter wave multiples at 510 nm (1, 2, 0.5, 0.25, 0.5, 2, 1 from air), standing for the multicoatings introduced in the early 1970s (the Pentax SMC, Zeiss T*, Canon SSC, and Nikon NIC lines). Its residual reflectance is below 0.5 percent from 430 to 680 nm and rises steeply below 430 nm and above 680 nm, so ghosts are faint and blue violet to purple. It is not fitted to a measured curve of any of those coatings.',
    source: 'Design form: H. A. Macleod, Thin-Film Optical Filters, 4th ed., chapter 4 (multilayer broadband antireflection coatings); A. Musset and A. Thelen, Multilayer antireflection coatings, Progress in Optics 8, 201 (1970)',
    substrate: 'N-BK7',
    target: { band: [430, 660], meanR: 0.002 },
  },
  'broadband-modern': {
    label: 'modern broadband',
    era: '2000s onward',
    notes: 'Eight layer Ta2O5 and SiO2 design with an MgF2 outer layer, below 0.25 percent from 410 to 690 nm at normal incidence; it stands for current broadband multicoatings. Thicknesses were found by minimizing the largest reflectance over 410 to 690 nm on N-BK7.',
    source: 'Design form: H. A. Macleod, Thin-Film Optical Filters, 4th ed., chapter 4',
    substrate: 'N-BK7',
    target: { band: [420, 680], maxR: 0.003 },
  },
  'vintage-amber-single': {
    label: 'vintage amber, single layer',
    era: '1940s to 1960s',
    notes: 'One quarter wave of MgF2 at 450 nm: the reflectance minimum sits in the blue, so the residual reflection and the ghosts are amber.',
    source: 'Single layer theory: H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.2',
    substrate: 'N-BK7',
    target: { at: 450, R: [0.011, 0.016] },
  },
  'vintage-amber-double': {
    label: 'vintage amber, two layer',
    era: '1950s to 1970s',
    notes: 'The two layer V coat centered at 460 nm: near zero in the blue and rising to a few percent in the red, which gives strongly amber ghosts.',
    source: 'H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.3',
    substrate: 'N-BK7',
    target: { at: 460, R: [0, 0.001] },
  },
  'vintage-magenta-single': {
    label: 'vintage magenta, single layer',
    era: '1940s to 1960s',
    notes: 'One quarter wave of MgF2 at 515 nm: the minimum in the green leaves blue and red reflected in about equal parts, so ghosts are magenta.',
    source: 'Single layer theory: H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.2',
    substrate: 'N-BK7',
    target: { at: 515, R: [0.011, 0.015] },
  },
  'vintage-magenta-double': {
    label: 'vintage magenta, two layer',
    era: '1950s to 1970s',
    notes: 'The two layer V coat centered at 515 nm: a narrow zero in the green with steep rises to blue and red, which gives saturated magenta ghosts.',
    source: 'H. A. Macleod, Thin-Film Optical Filters, 4th ed., section 4.3',
    substrate: 'N-BK7',
    target: { at: 515, R: [0, 0.001] },
  },
  'nanostructure-graded': {
    label: 'subwavelength structure (graded index)',
    era: '2008 onward',
    notes: 'A subwavelength structured layer approximated as a graded index film: twelve sublayers of a quintic profile from index 1.02 to 1.52 over 450 nm. It stands for the moth eye and nanostructure coatings on recent lenses (the Canon SWC, Nikon Nano Crystal Coat, and Sony Nano AR lines), which add a graded layer over a dense multilayer.',
    source: 'W. H. Southwell, Gradient-index antireflection coatings, Opt. Lett. 8, 584 (1983)',
    substrate: 'N-BK7',
    target: { band: [420, 680], maxR: 0.001 },
  },
});

// Names of the presets in the order the rig panel lists them.
export const COATING_PRESET_NAMES = Object.freeze(Object.keys(COATING_PRESETS));

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

// Returns the stack a {type: "preset", name} coating stands for, {type: "stack", preset: name, layers}, or the coating unchanged for any other value.
// An unknown name is left as given, so validation reports it.
export function resolveCoating(coating) {
  if (!isObject(coating) || coating.type !== 'preset' || !(coating.name in COATING_PRESETS)) return coating;
  return { type: 'stack', preset: coating.name, layers: structuredClone(COATING_PRESETS[coating.name].layers) };
}

// Returns a list of problems with a `surface.coating` value, empty when it is valid.
export function coatingErrors(c) {
  return JSON.parse(wasm().coatings_errors(JSON.stringify(c) ?? 'undefined'));
}

// Largest reflectance a {type: "table"} coating may hold, MAX_TABLE_REFLECTANCE in engine/lensed-core/src/coatings.rs.
export const MAX_TABLE_REFLECTANCE = 0.99;

// Returns the equivalent quarter wave layer {n, thicknessNm} of a {type: "table"} coating at a wavelength in nanometers on a substrate of index ns.
// The table's reflectance R is interpolated linearly in wavelength with its end values held, and the layer index is n^2 = ns (1 + sqrt R) / (1 - sqrt R), the root at or above sqrt(ns), with thickness lambda / (4 n) (Macleod, Thin-Film Optical Filters, 4th ed., chapter 2).
export function tableLayer(coating, ns, lambdaNm) {
  const [n, thicknessNm] = wasm().coatings_table_layer(Float64Array.from(coating.wavelengthsNm), Float64Array.from(coating.reflectance), ns, lambdaNm);
  return { n, thicknessNm };
}

// A number cell of a reflectance file: digits with an optional sign, decimal point, and exponent.
const NUMBER_CELL = /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/;

// Returns the number in a cell, with a decimal comma read as a point when `decimalComma`, or NaN.
function cellNumber(cell, decimalComma) {
  let t = cell.trim().replace(/^"(.*)"$/, '$1').trim();
  if (decimalComma) t = t.replace(',', '.');
  return NUMBER_CELL.test(t) ? Number(t) : NaN;
}

// Parses the text of a CSV file of reflectance against wavelength into {wavelengthsNm, reflectance}, sorted by wavelength, or throws an Error that names the row.
// Columns are separated by tabs, semicolons, or commas, whichever the first row holds first in that order; with semicolons a decimal comma is read as a point.
// The first row may be a header; a header containing % or any reflectance above 1 means the values are percent.
// A header whose columns after the first are numbers is a table of angles, which is not supported.
// Blank rows are skipped, and every other row holds a wavelength in nanometers and a reflectance.
export function parseReflectanceCsv(text) {
  const lines = String(text).replace(/^\uFEFF/, '').split(/\r\n|\r|\n/);
  const first = lines.find((l) => l.trim() !== '');
  if (first === undefined) throw new Error('the file has no rows');
  const sep = first.includes('\t') ? '\t' : first.includes(';') ? ';' : ',';
  const decimalComma = sep === ';';
  let percent = false;
  const rows = [];
  let headerSeen = false;
  lines.forEach((line, i) => {
    if (line.trim() === '') return;
    const row = i + 1;
    const cells = line.split(sep);
    const values = cells.map((c) => cellNumber(c, decimalComma));
    if (!headerSeen && rows.length === 0 && Number.isNaN(values[0])) {
      headerSeen = true;
      if (cells.length > 2 && values.slice(1).every((v) => !Number.isNaN(v))) throw new Error(`row ${row}: angle columns are not supported yet`);
      percent = line.includes('%');
      return;
    }
    headerSeen = true;
    if (cells.length !== 2) throw new Error(`row ${row}: must hold a wavelength and a reflectance`);
    if (values.some((v) => Number.isNaN(v))) throw new Error(`row ${row}: must hold two numbers`);
    if (!(values[0] > 0)) throw new Error(`row ${row}: the wavelength must be above 0`);
    rows.push({ row, wavelength: values[0], reflectance: values[1] });
  });
  if (rows.length === 0) throw new Error('the file has no data rows');
  if (rows.some((r) => r.reflectance > 1)) percent = true;
  rows.sort((a, b) => a.wavelength - b.wavelength);
  for (let k = 1; k < rows.length; k++) {
    if (rows[k].wavelength === rows[k - 1].wavelength) throw new Error(`row ${Math.max(rows[k].row, rows[k - 1].row)}: repeats the wavelength ${rows[k].wavelength} nm`);
  }
  const scale = percent ? 0.01 : 1;
  for (const r of rows) {
    const value = r.reflectance * scale;
    if (!(value >= 0 && value <= MAX_TABLE_REFLECTANCE)) throw new Error(`row ${r.row}: the reflectance must be from 0 to ${percent ? MAX_TABLE_REFLECTANCE * 100 + ' %' : MAX_TABLE_REFLECTANCE}`);
  }
  return { wavelengthsNm: rows.map((r) => r.wavelength), reflectance: rows.map((r) => r.reflectance * scale) };
}

// Preset for each coatingEra value of core/tags.js.
// The nano era gets the graded index preset only when the title names a structured coating; otherwise it gets the modern broadband preset.
export const ERA_PRESET = {
  uncoated: 'uncoated',
  single: 'single-mgf2',
  multi: 'multicoat-1970s',
  modern: 'broadband-modern',
  nano: 'broadband-modern',
};

// Title words for subwavelength structured coatings: Canon SWC and ASC, Nikon Nano Crystal and ARNEO, Sony Nano AR.
const NANO_TITLE = /\b(SWC|ASC|Nano|ARNEO)\b/i;

// Returns the preset name for a rig, or undefined when its coating era is unknown.
export function presetFor(rig, title) {
  const era = rig.meta?.tags?.coatingEra;
  if (!era) return undefined;
  if (era === 'nano' && NANO_TITLE.test(title || '')) return 'nanostructure-graded';
  return ERA_PRESET[era];
}
