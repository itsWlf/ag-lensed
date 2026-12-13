import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  wavelengthSamples, cmf, spectrumToRGB, spectralRGBWeights, rgbToSpectrumWeights, luminance,
  XYZ_TO_ACESCG, ACESCG_LUMA,
} from '../core/color.js';
import { near } from './fixtures/helpers.js';

test('wavelengthSamples spans 400 to 700 inclusive', () => {
  assert.deepEqual(wavelengthSamples(5), [400, 475, 550, 625, 700]);
  assert.deepEqual(wavelengthSamples(2), [400, 700]);
  assert.deepEqual(wavelengthSamples(1), [550]);
  assert.throws(() => wavelengthSamples(0));
});

test('cmf matches the CIE 1931 table and interpolates linearly', () => {
  assert.deepEqual(cmf(555), [0.51205, 1, 0.00575]);
  assert.deepEqual(cmf(600), [1.0622, 0.631, 0.0008]);
  const mid = cmf(557.5);
  near(mid[1], (1 + 0.995) / 2, 1e-12, 'y at 557.5');
  assert.deepEqual(cmf(300), [0, 0, 0]);
  assert.deepEqual(cmf(900), [0, 0, 0]);
});

test('a flat spectrum of 1.0 gives [1, 1, 1]', () => {
  for (const count of [1, 2, 3, 5, 16, 31]) {
    const l = wavelengthSamples(count);
    const rgb = spectrumToRGB(l, l.map(() => 1));
    for (const c of rgb) near(c, 1, 1e-12, `count ${count}`);
  }
});

test('a monochromatic 610 nm sample is red and a 450 nm sample is blue', () => {
  const l = wavelengthSamples(31);
  const red = spectrumToRGB(l, l.map((x) => (x === 610 ? 1 : 0)));
  assert.ok(red[0] > red[1] && red[0] > red[2]);
  const blue = spectrumToRGB(l, l.map((x) => (x === 450 ? 1 : 0)));
  assert.ok(blue[2] > blue[0] && blue[2] > blue[1]);
});

// Exact where the samples' band colors reach the color with non-negative amounts; three bands cannot reach a saturated orange, see the test below.
test('rgbToSpectrumWeights round trips through spectrumToRGB', () => {
  for (const count of [5, 8, 31]) {
    const l = wavelengthSamples(count);
    for (const rgb of [[1, 1, 1], [0.8, 0.4, 0.1], [0.1, 0.3, 0.9], [2, 0.5, 0.5]]) {
      const back = spectrumToRGB(l, rgbToSpectrumWeights(rgb, l));
      for (let c = 0; c < 3; c++) near(back[c], rgb[c], 1e-9, `count ${count} channel ${c}`);
    }
  }
});

test('white maps to a flat spectrum', () => {
  const l = wavelengthSamples(5);
  for (const w of rgbToSpectrumWeights([1, 1, 1], l)) near(w, 1, 1e-9, 'weight');
});

test('fewer than three samples carry luminance', () => {
  const l = wavelengthSamples(1);
  const w = rgbToSpectrumWeights([1, 0, 0], l);
  near(w[0], luminance([1, 0, 0]), 1e-12, 'weight');
});

test('luminance and spectrumToRGB default to rec709 and take "acescg" as a working space', () => {
  const l = wavelengthSamples(5);
  const flatRec709 = spectrumToRGB(l, l.map(() => 1));
  const flatAcescg = spectrumToRGB(l, l.map(() => 1), 'acescg');
  for (const c of flatRec709) near(c, 1, 1e-9, 'rec709 flat');
  for (const c of flatAcescg) near(c, 1, 1e-9, 'acescg flat');
  // ACEScg primaries are wider than Rec. 709, so a saturated spectral sample looks different in each space.
  const red = l.map((x) => (x === l[0] ? 1 : 0));
  const rec709Red = spectrumToRGB(l, red);
  const acescgRed = spectrumToRGB(l, red, 'acescg');
  assert.notDeepEqual(rec709Red, acescgRed);
  assert.throws(() => spectrumToRGB(l, red, 'rec2020'), /unknown working space/);
});

test('ACEScg luminance weights sum to 1 and differ from the Rec. 709 weights', () => {
  near(ACESCG_LUMA[0] + ACESCG_LUMA[1] + ACESCG_LUMA[2], 1, 1e-9, 'sum');
  assert.notEqual(luminance([1, 0, 0]), luminance([1, 0, 0], 'acescg'));
  // XYZ_TO_ACESCG and the AP1 to XYZ matrix whose Y row is ACESCG_LUMA are inverses.
  near(luminance([1, 1, 1], 'acescg'), 1, 1e-9, 'white');
  assert.equal(XYZ_TO_ACESCG.length, 9);
});

test('spectralRGBWeights caches per working space separately', () => {
  const l = wavelengthSamples(5);
  const wRec709 = spectralRGBWeights(l);
  const wAcescg = spectralRGBWeights(l, 'acescg');
  assert.notDeepEqual(wRec709, wAcescg);
  // Calling again returns the same cached arrays (by reference) for each space.
  assert.equal(spectralRGBWeights(l), wRec709);
  assert.equal(spectralRGBWeights(l, 'acescg'), wAcescg);
});

test('rgbToSpectrumWeights round trips in acescg', () => {
  const l = wavelengthSamples(8);
  for (const rgb of [[1, 1, 1], [0.8, 0.4, 0.1], [0.1, 0.3, 0.9]]) {
    const back = spectrumToRGB(l, rgbToSpectrumWeights(rgb, l, 'acescg'), 'acescg');
    for (let c = 0; c < 3; c++) near(back[c], rgb[c], 1e-9, `channel ${c}`);
  }
});

test('no spectral weight is negative, for 1 to 64 samples in both working spaces', () => {
  for (const space of ['rec709', 'acescg']) {
    for (let count = 1; count <= 64; count++) {
      const l = wavelengthSamples(count);
      for (const w of spectralRGBWeights(l, space)) for (const v of w) assert.ok(v >= 0, `${count} samples ${space}: weight ${v}`);
    }
  }
});

test('rgbToSpectrumWeights never returns a negative weight, and keeps a saturated color close where the bands reach it', () => {
  let seed = 7;
  const rand = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };
  for (const space of ['rec709', 'acescg']) {
    for (const count of [3, 5, 8, 16, 64]) {
      const l = wavelengthSamples(count);
      for (let k = 0; k < 200; k++) {
        const rgb = [rand() * 2 - 0.2, rand() * 2 - 0.2, rand() * 2 - 0.2];
        for (const v of rgbToSpectrumWeights(rgb, l, space)) assert.ok(v >= 0, `${count} samples ${space} rgb ${rgb}: weight ${v}`);
      }
    }
  }
  const l = wavelengthSamples(5);
  const red = spectrumToRGB(l, rgbToSpectrumWeights([1, 0, 0], l));
  assert.ok(red[0] > 0.99 && red[1] < 0.03 && red[2] < 0.03, `pure red came back as ${red}`);
  const three = wavelengthSamples(3);
  const orange = spectrumToRGB(three, rgbToSpectrumWeights([0.8, 0.4, 0.1], three));
  assert.ok(orange[0] > orange[1] && orange[1] > orange[2], `three bands keep the hue of orange: ${orange}`);
});

// The conversion the app's host view applies before the host's LUT; host/py/lensed_host/sources.py conversion_matrix gives the same, and the Rec. 709 to ACEScg row matches the Academy's published matrix to 4 decimals.
test('conversionMatrix takes Rec. 709 to ACEScg with a Bradford adaptation, and back', async () => {
  const { conversionMatrix } = await import('../core/color.js');
  const m = conversionMatrix('rec709', 'acescg');
  const want = [[0.6131, 0.3395, 0.0474], [0.0702, 0.9164, 0.0134], [0.0206, 0.1096, 0.8698]];
  m.forEach((row, r) => row.forEach((v, c) => assert.ok(Math.abs(v - want[r][c]) < 1e-4, `${r} ${c}: ${v}`)));
  for (const row of m) assert.ok(Math.abs(row[0] + row[1] + row[2] - 1) < 1e-9);
  const back = conversionMatrix('acescg', 'rec709');
  const id = m.map((row, r) => [0, 1, 2].map((c) => row[0] * back[0][c] + row[1] * back[1][c] + row[2] * back[2][c]));
  id.forEach((row, r) => row.forEach((v, c) => assert.ok(Math.abs(v - (r === c ? 1 : 0)) < 1e-9)));
  assert.throws(() => conversionMatrix('rec709', 'p3'));
});
