// @ts-check
// Spectral sampling and color conversion: CIE 1931 2 degree observer to linear Rec. 709.
// The functions call the Rust core (engine/lensed-core/src/color.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

// CIE 1931 2 degree color matching functions x, y, z at 5 nm steps from 360 to 830 nm.
// Source: CIE 015:2018 Colorimetry, table of the CIE 1931 standard colorimetric observer.
// Transcribed from the 1 nm table published by the Colour and Vision Research Laboratory (CVRL), University College London, http://www.cvrl.org/database/data/cmfs/ciexyz31_1.csv, keeping every fifth row.
// Each row is wavelength, x, y, z.
export const CMF_START = 360;
export const CMF_STEP = 5;
export const CMF_ROWS = [
  [360, 0.0001299, 3.917e-06, 0.0006061],
  [365, 0.0002321, 6.965e-06, 0.001086],
  [370, 0.0004149, 1.239e-05, 0.001946],
  [375, 0.0007416, 2.202e-05, 0.003486],
  [380, 0.001368, 3.9e-05, 0.00645],
  [385, 0.002236, 6.4e-05, 0.01055],
  [390, 0.004243, 0.00012, 0.02005],
  [395, 0.00765, 0.000217, 0.03621],
  [400, 0.01431, 0.000396, 0.06785],
  [405, 0.02319, 0.00064, 0.1102],
  [410, 0.04351, 0.00121, 0.2074],
  [415, 0.07763, 0.00218, 0.3713],
  [420, 0.13438, 0.004, 0.6456],
  [425, 0.21477, 0.0073, 1.03905],
  [430, 0.2839, 0.0116, 1.3856],
  [435, 0.3285, 0.01684, 1.62296],
  [440, 0.34828, 0.023, 1.74706],
  [445, 0.34806, 0.0298, 1.7826],
  [450, 0.3362, 0.038, 1.77211],
  [455, 0.3187, 0.048, 1.7441],
  [460, 0.2908, 0.06, 1.6692],
  [465, 0.2511, 0.0739, 1.5281],
  [470, 0.19536, 0.09098, 1.28764],
  [475, 0.1421, 0.1126, 1.0419],
  [480, 0.09564, 0.13902, 0.81295],
  [485, 0.05795, 0.1693, 0.6162],
  [490, 0.03201, 0.20802, 0.46518],
  [495, 0.0147, 0.2586, 0.3533],
  [500, 0.0049, 0.323, 0.272],
  [505, 0.0024, 0.4073, 0.2123],
  [510, 0.0093, 0.503, 0.1582],
  [515, 0.0291, 0.6082, 0.1117],
  [520, 0.06327, 0.71, 0.07825],
  [525, 0.1096, 0.7932, 0.05725],
  [530, 0.1655, 0.862, 0.04216],
  [535, 0.22575, 0.91485, 0.02984],
  [540, 0.2904, 0.954, 0.0203],
  [545, 0.3597, 0.9803, 0.0134],
  [550, 0.43345, 0.99495, 0.00875],
  [555, 0.51205, 1, 0.00575],
  [560, 0.5945, 0.995, 0.0039],
  [565, 0.6784, 0.9786, 0.00275],
  [570, 0.7621, 0.952, 0.0021],
  [575, 0.8425, 0.9154, 0.0018],
  [580, 0.9163, 0.87, 0.00165],
  [585, 0.9786, 0.8163, 0.0014],
  [590, 1.0263, 0.757, 0.0011],
  [595, 1.0567, 0.6949, 0.001],
  [600, 1.0622, 0.631, 0.0008],
  [605, 1.0456, 0.5668, 0.0006],
  [610, 1.0026, 0.503, 0.00034],
  [615, 0.9384, 0.4412, 0.00024],
  [620, 0.85445, 0.381, 0.00019],
  [625, 0.7514, 0.321, 0.0001],
  [630, 0.6424, 0.265, 5e-05],
  [635, 0.5419, 0.217, 3e-05],
  [640, 0.4479, 0.175, 2e-05],
  [645, 0.3608, 0.1382, 1e-05],
  [650, 0.2835, 0.107, 0],
  [655, 0.2187, 0.0816, 0],
  [660, 0.1649, 0.061, 0],
  [665, 0.1212, 0.04458, 0],
  [670, 0.0874, 0.032, 0],
  [675, 0.0636, 0.0232, 0],
  [680, 0.04677, 0.017, 0],
  [685, 0.0329, 0.01192, 0],
  [690, 0.0227, 0.00821, 0],
  [695, 0.01584, 0.005723, 0],
  [700, 0.0113592, 0.004102, 0],
  [705, 0.00811092, 0.002929, 0],
  [710, 0.00579035, 0.002091, 0],
  [715, 0.00410946, 0.001484, 0],
  [720, 0.00289933, 0.001047, 0],
  [725, 0.00204919, 0.00074, 0],
  [730, 0.00143997, 0.00052, 0],
  [735, 0.000999949, 0.0003611, 0],
  [740, 0.000690079, 0.0002492, 0],
  [745, 0.000476021, 0.0001719, 0],
  [750, 0.000332301, 0.00012, 0],
  [755, 0.000234826, 8.48e-05, 0],
  [760, 0.000166151, 6e-05, 0],
  [765, 0.000117413, 4.24e-05, 0],
  [770, 8.30753e-05, 3e-05, 0],
  [775, 5.87065e-05, 2.12e-05, 0],
  [780, 4.15099e-05, 1.499e-05, 0],
  [785, 2.93533e-05, 1.06e-05, 0],
  [790, 2.06738e-05, 7.4657e-06, 0],
  [795, 1.45598e-05, 5.2578e-06, 0],
  [800, 1.0254e-05, 3.7029e-06, 0],
  [805, 7.22146e-06, 2.6078e-06, 0],
  [810, 5.08587e-06, 1.8366e-06, 0],
  [815, 3.58165e-06, 1.2934e-06, 0],
  [820, 2.52253e-06, 9.1093e-07, 0],
  [825, 1.77651e-06, 6.4153e-07, 0],
  [830, 1.25114e-06, 4.5181e-07, 0],
];

// XYZ to linear Rec. 709 primaries with D65 white, from IEC 61966-2-1 (sRGB), which shares the ITU-R BT.709 primaries.
export const XYZ_TO_REC709 = Object.freeze([
  3.2404542, -1.5371385, -0.4985314,
  -0.9692660, 1.8760108, 0.0415560,
  0.0556434, -0.2040259, 1.0572252,
]);

// Rec. 709 luminance weights, from ITU-R BT.709.
export const REC709_LUMA = Object.freeze([0.2126, 0.7152, 0.0722]);

// XYZ to ACEScg (AP1 primaries, D60 white x 0.32168, y 0.33767), from Academy S-2014-004.
// Built the same way as the Rec. 709 matrix above, from the AP1 primaries (red 0.713, 0.293; green 0.165, 0.830; blue 0.128, 0.044) and the ACES white point, which matches the ACES reference implementation's XYZ_2_AP1_MAT (ACESlib.Utilities_Color.ctl).
export const XYZ_TO_ACESCG = Object.freeze([
  1.6410233797, -0.3248032942, -0.2364246952,
  -0.6636628587, 1.6153315917, 0.0167563477,
  0.0117218943, -0.0082844420, 0.9883948585,
]);

// ACEScg (AP1) luminance weights: the Y row of the AP1 to XYZ matrix, the inverse of XYZ_TO_ACESCG, which matches the ACES reference implementation's AP1_2_XYZ_MAT.
export const ACESCG_LUMA = Object.freeze([0.2722287168, 0.6740817658, 0.0536895174]);

// Chromaticities (x, y) of the red, green, and blue primaries and the white point of the linear input spaces, as the plate reader has them (lensed_pack::plate, host/py/lensed_host/sources.py PRIMARIES).
export const PRIMARIES = Object.freeze({
  rec709: [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06], [0.3127, 0.3290]],
  acescg: [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044], [0.32168, 0.33767]],
  'aces2065-1': [[0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.0770], [0.32168, 0.33767]],
});

// The working spaces (render.colorspace in core/rig.js) in the order the module numbers them.
const WORKING_SPACES = ['rec709', 'acescg'];

// Returns the module's number of a working space ("rec709" when none is given), for the modules of core/ that call the module.
export function spaceCode(space) {
  const code = WORKING_SPACES.indexOf(space || 'rec709');
  if (code < 0) throw new Error(`unknown working space ${space}, expected one of ${WORKING_SPACES.join(', ')}`);
  return code;
}

// The row major 3 by 3 matrix taking linear RGB in `from` primaries to `to` primaries (PRIMARIES), with a Bradford adaptation between their white points.
export function conversionMatrix(from, to) {
  const m = wasm().color_conversion_matrix(String(from), String(to));
  return [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]];
}

const lumaCache = [null, null];

// Returns the luminance of a linear RGB triple in the given working space ("rec709", the default, or "acescg").
// The weights come from the module once per working space, and the three products are summed here.
export function luminance(rgb, space = 'rec709') {
  const code = spaceCode(space);
  const luma = (lumaCache[code] ??= wasm().color_luma(code));
  return luma[0] * rgb[0] + luma[1] * rgb[1] + luma[2] * rgb[2];
}

// Returns `count` wavelengths in nanometers spaced evenly over 400 to 700 inclusive.
// A single sample is placed at 550 nm.
export function wavelengthSamples(count) {
  if (!Number.isInteger(count) || count < 1) throw new Error('wavelengthSamples: count must be a positive integer');
  return Array.from(wasm().color_wavelength_samples(count));
}

// Returns [x, y, z] of the CIE 1931 2 degree observer at a wavelength, linearly interpolated, zero outside 360 to 830 nm.
export function cmf(lambdaNm) {
  return Array.from(wasm().color_cmf(lambdaNm));
}

const weightCache = new Map();

// Returns one [r, g, b] weight per wavelength so that rgb = sum over i of values[i] * weights[i].
// Each sample stands for a band of the spectrum, and its weight is the CIE 1931 XYZ integral over that band converted to the given working space ("rec709", the default, or "acescg").
// Band edges are the midpoints between neighboring samples in wavelength order; the lowest band starts at 360 nm and the highest ends at 830 nm, the limits of the table.
// A band whose color lies outside the working space is moved toward its luminance until no channel is negative, so no weight is negative and no traced light gives a negative pixel value.
// Each channel is then divided by the response to a flat spectrum, so a flat spectrum of 1.0 gives [1, 1, 1].
// With fewer than three samples color cannot be represented, so each weight is the sample's share of luminance Y on all three channels.
// The result is frozen, and a later call with the same wavelengths and working space returns the same array.
export function spectralRGBWeights(lambdas, space = 'rec709') {
  const n = lambdas.length;
  if (n === 0) throw new Error('spectralRGBWeights: no wavelengths');
  const code = spaceCode(space);
  const key = `${space}|${lambdas.join(',')}`;
  const cached = weightCache.get(key);
  if (cached) return cached;
  const flat = wasm().color_spectral_rgb_weights(lambdas, code);
  const result = new Array(n);
  for (let i = 0; i < n; i++) result[i] = Object.freeze([flat[3 * i], flat[3 * i + 1], flat[3 * i + 2]]);
  Object.freeze(result);
  if (weightCache.size > 64) weightCache.clear();
  weightCache.set(key, result);
  return result;
}

// Integrates spectral samples to XYZ with the CIE 1931 2 degree observer and returns linear RGB in the given working space ("rec709", the default, or "acescg"), normalized so a flat spectrum of 1.0 gives [1, 1, 1].
// The weights are those of spectralRGBWeights, and the products are summed here.
export function spectrumToRGB(lambdas, values, space = 'rec709') {
  const wts = spectralRGBWeights(lambdas, space);
  const out = [0, 0, 0];
  for (let i = 0; i < wts.length; i++) {
    out[0] += values[i] * wts[i][0];
    out[1] += values[i] * wts[i][1];
    out[2] += values[i] * wts[i][2];
  }
  return out;
}

// Returns one weight per wavelength so that spectrumToRGB(lambdas, weights, space) reproduces rgb.
// Basis: the spectrum is a combination of 1, cos(pi t), and cos(2 pi t) with t = (lambda - 400) / 300.
// The three coefficients are solved exactly for the given wavelengths, so the round trip through spectrumToRGB is exact for a color the basis reaches with no negative weight.
// Because the constant is a basis function, rgb [1, 1, 1] maps to a flat spectrum of 1.0.
// No weight is negative: a color with a negative channel is first moved toward its luminance, and a saturated color whose smooth spectrum would dip below 0 at a wavelength is mixed toward the non-negative spectrum that best reproduces it (Lawson and Hanson 1974, Solving Least Squares Problems, chapter 23, algorithm NNLS) by the least amount that lifts every weight to 0 or more.
// The mix reproduces the color exactly when the samples' colors reach it with non-negative amounts, and otherwise comes as close as they allow.
// With fewer than three samples each weight is the luminance of rgb in the given working space ("rec709", the default, or "acescg"), or 0 when that is negative.
export function rgbToSpectrumWeights(rgb, lambdas, space = 'rec709') {
  return Array.from(wasm().color_rgb_to_spectrum_weights(rgb[0], rgb[1], rgb[2], lambdas, spaceCode(space)));
}
