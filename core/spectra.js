// @ts-check
// Emitter spectra: the smooth fit of an emitter's RGB (rgbToSpectrumWeights in core/color.js) or a tabulated lamp spectrum named on the emitter (`spectrum`).
// A tabulated spectrum is averaged over the band each wavelength sample stands for, the bands of spectralRGBWeights (edges at the midpoints between samples, the outer bands out to 360 and 830 nm), and scaled so the traced color has the luminance of the emitter's RGB.
// The functions call the Rust core (engine/lensed-core/src/spectra.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.
//
// Sources.
// sodium: low pressure sodium, the Na I D2 and D1 lines at 588.995 and 589.592 nm in the ratio 2 to 1 of their upper level statistical weights (NIST Atomic Spectra Database, Kramida, Ralchenko, Reader, and NIST ASD Team).
// led: CIE illuminant LED-B3, a phosphor converted white LED (CIE 015:2018 Colorimetry, 4th ed., doi:10.25039/TR.015.2018), 380 to 780 nm at 5 nm.
// fluorescent: CIE illuminant F11, a narrow band triphosphor fluorescent lamp (CIE 15:2004 Colorimetry, 3rd ed., tables data), 380 to 780 nm at 5 nm.
// Both tables are relative spectral power as transcribed in the colour-science dataset (colour/colorimetry/datasets/illuminants/sds.py, Mansencal et al.); only their shape is used.

import { rgbToSpectrumWeights, luminance, spaceCode } from './color.js';
import { wasm } from './wasm.js';

// Values of an emitter's `spectrum`; "smooth" (the default, and a missing field) is the fit of its RGB.
export const SPECTRUM_PRESETS = ['smooth', 'sodium', 'led', 'fluorescent'];

// First wavelength and step in nm of the tabulated presets.
export const SPECTRUM_TABLE_START = 380;
export const SPECTRUM_TABLE_STEP = 5;

// CIE LED-B3 relative spectral power, 380 to 780 nm at 5 nm.
const LED_B3 = [
  0.00, 0.00, 0.01, 0.02, 0.05, 0.11, 0.25, 0.56, 1.20, 2.37,
  4.24, 7.17, 12.11, 17.70, 18.87, 14.58, 9.90, 7.53, 6.02, 5.11,
  5.17, 5.82, 6.77, 7.88, 8.94, 9.82, 10.52, 11.06, 11.51, 11.93,
  12.37, 12.83, 13.31, 13.79, 14.26, 14.68, 15.08, 15.42, 15.72, 15.97,
  16.18, 16.37, 16.50, 16.55, 16.50, 16.32, 16.00, 15.54, 14.96, 14.27,
  13.48, 12.62, 11.71, 10.78, 9.85, 8.93, 8.04, 7.20, 6.42, 5.69,
  5.02, 4.42, 3.88, 3.39, 2.95, 2.56, 2.22, 1.92, 1.65, 1.43,
  1.23, 1.06, 0.91, 0.78, 0.68, 0.58, 0.50, 0.43, 0.37, 0.32,
  0.28,
];

// CIE F11 relative spectral power, 380 to 780 nm at 5 nm.
const F11 = [
  0.91, 0.63, 0.46, 0.37, 1.29, 12.68, 1.59, 1.79, 2.46, 3.33,
  4.49, 33.94, 12.13, 6.95, 7.19, 7.12, 6.72, 6.13, 5.46, 4.79,
  5.66, 14.29, 14.96, 8.97, 4.72, 2.33, 1.47, 1.10, 0.89, 0.83,
  1.18, 4.90, 39.59, 72.84, 32.61, 7.52, 2.83, 1.96, 1.67, 4.43,
  11.28, 14.76, 12.73, 9.74, 7.33, 9.72, 55.27, 42.58, 13.18, 13.16,
  12.26, 5.11, 2.07, 2.34, 3.58, 3.01, 2.48, 2.14, 1.54, 1.33,
  1.46, 1.94, 2.00, 1.20, 1.35, 4.10, 5.58, 2.51, 0.57, 0.27,
  0.23, 0.21, 0.24, 0.24, 0.20, 0.24, 0.32, 0.26, 0.16, 0.12,
  0.09,
];

// Each preset is a table (relative power at SPECTRUM_TABLE_START + k SPECTRUM_TABLE_STEP, linear between knots, 0 outside) or a list of lines [nm, power].
export const SPECTRUM_DATA = Object.freeze({
  sodium: Object.freeze({ lines: Object.freeze([Object.freeze([588.995, 2]), Object.freeze([589.592, 1])]) }),
  led: Object.freeze({ table: Object.freeze(LED_B3) }),
  fluorescent: Object.freeze({ table: Object.freeze(F11) }),
});

// Returns the band [a, b] in nm of every sample, as spectralRGBWeights bands them: edges at the midpoints between samples in wavelength order, the lowest band from 360 nm and the highest to 830 nm.
export function spectrumBands(lambdas) {
  const flat = wasm().spectra_bands(lambdas);
  const out = new Array(lambdas.length);
  for (let i = 0; i < out.length; i++) out[i] = [flat[2 * i], flat[2 * i + 1]];
  return out;
}

// Throws for a name that is not a preset with data, as presetBandPower does.
function checkPreset(name) {
  if (typeof name !== 'string' || !Object.hasOwn(SPECTRUM_DATA, name)) throw new Error(`presetBandPower: unknown spectrum ${name}`);
}

// Returns, per sample, the mean relative power of a preset over the sample's band (its integral over the band over the band width).
// A table is integrated with the trapezoid rule on its knots, exact for the piecewise linear table.
// A line adds its power to the band that holds it, the band [a, b) with a <= lambda < b, the highest band including its upper edge.
export function presetBandPower(name, lambdas) {
  checkPreset(name);
  return Array.from(wasm().spectra_preset_band_power(name, lambdas));
}

// Returns one weight per wavelength sample for an emitter of RGB radiance `rgb` and spectrum `name`.
// "smooth" (or undefined) is rgbToSpectrumWeights(rgb, lambdas, space).
// A preset is presetBandPower scaled so the color the samples trace to (the weights times spectralRGBWeights) has the luminance of rgb, or all 0 when that luminance is not above 0.
export function emitterSpectrumWeights(rgb, name, lambdas, space = 'rec709') {
  if (name === undefined || name === 'smooth') return rgbToSpectrumWeights(rgb, lambdas, space);
  checkPreset(name);
  if (lambdas.length === 0) throw new Error('spectralRGBWeights: no wavelengths');
  return Array.from(wasm().spectra_emitter_spectrum_weights(rgb[0], rgb[1], rgb[2], name, lambdas, spaceCode(space)));
}

// ---- Layers built per emitter from its light: the starburst, the glare, and the lens contamination patterns ----
// A smooth emitter's patterns are built for a flat spectrum and scaled per channel by its RGB radiance.
// A lamp emitter's patterns are built per wavelength sample with spectrumUnitPower, its spectrum scaled to a traced color of luminance 1, and scaled in every channel by the luminance of its RGB radiance, so they take the color its spectrum traces to, as the traced paths do.

// Returns the weights per wavelength sample of a lamp spectrum that trace to a color of luminance 1 (emitterSpectrumWeights of a white of luminance 1), or null for the smooth spectrum.
export function spectrumUnitPower(name, lambdas, space = 'rec709') {
  if (name === undefined || name === null || name === 'smooth') return null;
  return emitterSpectrumWeights([1, 1, 1], name, lambdas, space);
}

// Returns the per channel scale of an emitter's patterns: its RGB radiance for the smooth spectrum, and the luminance of that radiance in every channel for a lamp spectrum.
export function emitterLayerScale(emitter, space = 'rec709') {
  const rgb = emitter.radiance || [0, 0, 0];
  const name = emitter.spectrum;
  if (name === undefined || name === null || name === 'smooth') return rgb;
  const y = Math.max(0, luminance(rgb, space));
  return [y, y, y];
}

// Returns the RGB color of an emitter's layers that take one color for all wavelengths (the glare): its radiance for the smooth spectrum, and for a lamp spectrum the color its spectrum traces to through the wavelength samples, the luminance of its radiance times the sum over samples of spectrumUnitPower times the CIE weights.
export function emitterLayerColor(emitter, lambdas, space = 'rec709') {
  const name = emitter.spectrum;
  if (name === undefined || name === null || name === 'smooth') return emitter.radiance || [0, 0, 0];
  checkPreset(name);
  if (lambdas.length === 0) throw new Error('spectralRGBWeights: no wavelengths');
  const code = spaceCode(space);
  const rgb = emitter.radiance || [0, 0, 0];
  return Array.from(wasm().spectra_emitter_layer_color(rgb[0], rgb[1], rgb[2], name, lambdas, code));
}
