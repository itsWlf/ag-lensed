// Stage checks of the parity page: three kernels drawn through the engine (renderLayers) against their CPU references in core/.
// Lens blur: kernels/psf.wgsl on a synthetic plate against applyPsf of core/psf.js, with a black border wider than the kernel and, with lensBlur.edge "black" and "repeat", with none; the plate layer must match within PSF_TOLERANCE of the brightest plate value and keep the plate's sum within PSF_ENERGY_TOLERANCE.
// Sensor response: kernels/response.wgsl on a synthetic plate against sensorResponse of core/response.js on the same plate, in five configurations of the response sections; the plate layer must equal the plate value for value, and the response, noise, and grain layers and their sum with the plate layer must match within RESPONSE_TOLERANCE of max(1, |CPU image value|), except a fraction RESPONSE_MISMATCH_FRACTION of values where float32 and float64 place a Poisson inversion on different sides of a step, and RESPONSE_AHD_MISMATCH_FRACTION with the AHD demosaic, where they can pick different directions at a near tie.
// Lens contamination: the halos, scratch streaks, and smudge and haze scatter that kernels/contamination.wgsl draws into the contamination layer, against dustHaloAt and scatterValueAt of core/contamination.js at every pixel, with every component on, a haze texture, and two sources, on the Master Prime at f/2.8 at 480 by 360 and on the Double Gauss at 240 by 160; within CONTAMINATION_TOLERANCE of the layer's peak.
// A third case puts drops and diffuse dust on both elements of the Double Gauss at f/8 and drops on a pane in front of it and dust on surface 1, and adds the defocused disks of diskValueAt, within CONTAMINATION_TOLERANCE.

import { defaultRig, normalizeRig } from '../core/rig.js';
import { buildPsfAtlas, applyPsf } from '../core/psf.js';
import { resample, plateEffectsSize } from '../core/resample.js';
import { sensorResponse, grainTable } from '../core/response.js';
import {
  contaminationModel, scatterFractions, dustHaloKernel, dustHaloRows, dustHaloAt, contaminationSources, scatterValueAt, scatterExtent, streakReach, SCATTER_SCRATCH,
  keptDisks, rearRows, diskSection, diskValueAt,
} from '../core/contamination.js';
import { wavelengthSamples, REC709_LUMA } from '../core/color.js';
import { createRenderer } from '../host/web/gpu/renderer.js';

// Largest plate layer difference against applyPsf, relative to the brightest plate value: the atlas is float16 on the GPU.
export const PSF_TOLERANCE = 2e-3;
// Largest difference of the upsampled plate from resample of core/resample.js, as a share of the value or of 1 below 1: a few float32 steps of 16 summed products.
export const RESAMPLE_TOLERANCE = 1e-5;
// Largest relative change of the plate's sum through the pass, for a plate with a black border wider than the kernel.
export const PSF_ENERGY_TOLERANCE = 2e-3;
// Columns of the lens blur check; rows follow the sensor aspect.
const PSF_COLS = 480;

// Largest difference of a response value, relative to max(1, |CPU image value|), outside the Poisson steps, and the largest fraction of values allowed beyond it.
export const RESPONSE_TOLERANCE = 1e-4;
export const RESPONSE_MISMATCH_FRACTION = 1e-4;
// The fraction allowed for the AHD demosaic, which picks a direction per pixel where the homogeneity of its two candidates nearly ties, so float32 and float64 can pick differently there.
export const RESPONSE_AHD_MISMATCH_FRACTION = 1e-3;
const RESPONSE_COLS = 480;
const RESPONSE_ROWS = 270;
const RESPONSE_FRAME = 17;

// Largest contamination layer difference against the CPU, relative to the layer's peak.
export const CONTAMINATION_TOLERANCE = 2e-3;
// The cases of the contamination check: a lens from lenses/, the layer size in pixels (render.patternScale 1), and the f-number, or null for the rig's own.
const CONTAMINATION_CASES = [
  { lens: 'masterprime-2004.50mm.json', layer: [480, 360], fNumber: 2.8 },
  { lens: 'dgauss.50mm.json', layer: [240, 160], fNumber: null },
  { lens: 'dgauss.50mm.json', layer: [240, 160], fNumber: 8, drops: true },
];
// The haze texture of the contamination check, a path from the repository root.
const CONTAMINATION_TEXTURE = 'tests/fixtures/dust/spots.png';

// The response sections of the five configurations, merged over the defaults.
const RESPONSE_CONFIGS = {
  'all on, Malvar': {
    olpf: { enabled: true }, mosaic: { enabled: true, demosaic: 'malvar' }, noise: { enabled: true, seed: 3, rowElectrons: 1, columnElectrons: 1, prnu: 0.005 },
    grain: { enabled: true, seed: 9 }, highlights: { enabled: true, shoulder: true },
  },
  'noise without mosaic, OLPF 1.5 px': { olpf: { enabled: true, spacingPx: 1.5 }, noise: { enabled: true, seed: 5, readElectrons: 6 } },
  'grain only': { grain: { enabled: true, seed: 2, radiusUm: [0.5, 0.4, 0.8] } },
  'bilinear, clip, shoulder': { mosaic: { enabled: true, pattern: 'gbrg', demosaic: 'bilinear' }, noise: { enabled: true, seed: 7 }, highlights: { enabled: true, shoulder: true, desaturation: 0.5 } },
  'AHD, OLPF, noise, clip': { olpf: { enabled: true }, mosaic: { enabled: true, pattern: 'grbg', demosaic: 'ahd' }, noise: { enabled: true, seed: 13 }, highlights: { enabled: true } },
};

// A raw rig with the primary and ghost layers off, render.primarySource "none", and every artifact section off, so the plate layer is the plate alone.
function plateOnly(raw) {
  const r = structuredClone(raw);
  r.render = { ...(r.render || {}), primary: false, ghosts: false, primarySource: 'none' };
  for (const k of ['starburst', 'glare', 'lensBlur']) r[k] = { ...(r[k] || {}), enabled: false };
  r.contamination = { ...(r.contamination || {}), enabled: false };
  r.sensor = { ...(r.sensor || {}) };
  for (const k of ['bloom', 'halation', 'dust', 'olpf', 'mosaic', 'noise', 'grain', 'highlights']) r.sensor[k] = { ...(r.sensor[k] || {}), enabled: false };
  return r;
}

// Deterministic generator.
function lcg(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

// Synthetic plate of the lens blur check: single pixel stars on black, a checker block, and thin lines, with a black border of `border` pixels.
function psfPlate(cols, rows, border) {
  const data = new Float32Array(cols * rows * 3);
  const rand = lcg(1234);
  const set = (c, r, v) => {
    if (c < border || r < border || c >= cols - border || r >= rows - border) return;
    data.set(v, (r * cols + c) * 3);
  };
  const square = Math.max(4, Math.round(cols / 80));
  for (let r = Math.round(rows * 0.35); r < Math.round(rows * 0.65); r++) {
    for (let c = Math.round(cols * 0.05); c < Math.round(cols * 0.25); c++) set(c, r, (Math.floor(c / square) + Math.floor(r / square)) % 2 === 0 ? [0.8, 0.8, 0.8] : [0.05, 0.05, 0.05]);
  }
  for (let c = 0; c < cols; c++) set(c, Math.round(rows * 0.15), [0.5, 0.5, 0.5]);
  for (let r = 0; r < rows; r++) set(Math.round(cols * 0.85), r, [0.5, 0.5, 0.5]);
  const stars = Math.round((cols * rows) / 900);
  for (let k = 0; k < stars; k++) {
    const c = Math.floor(rand() * cols);
    const r = Math.floor(rand() * rows);
    const v = 2 + 60 * rand() ** 3;
    set(c, r, [v, v, v]);
  }
  const m = border + 2;
  for (const [fc, fr] of [[0, 0], [1, 0], [0, 1], [1, 1], [0.5, 0], [0.5, 1], [0, 0.5], [1, 0.5], [0.5, 0.5]]) set(Math.round(m + fc * (cols - 1 - 2 * m)), Math.round(m + fr * (rows - 1 - 2 * m)), [40, 40, 40]);
  return { width: cols, height: rows, data };
}

// Synthetic plate of the response check: an exposure ramp of 14 stops from 0.001 across the frame in three tinted bands, a color checker strip, and bright points above the clip value.
function responsePlate(cols, rows) {
  const data = new Float32Array(cols * rows * 3);
  const tints = [[1, 1, 1], [1, 0.6, 0.3], [0.3, 0.6, 1]];
  for (let r = 0; r < rows; r++) {
    const band = Math.min(2, Math.floor((3 * r) / rows));
    for (let c = 0; c < cols; c++) {
      const v = 0.001 * 2 ** ((14 * c) / (cols - 1));
      for (let k = 0; k < 3; k++) data[(r * cols + c) * 3 + k] = v * tints[band][k];
    }
  }
  const patches = [[0.18, 0.18, 0.18], [0.6, 0.1, 0.05], [0.05, 0.4, 0.1], [0.05, 0.1, 0.5], [0.9, 0.85, 0.8], [0.02, 0.02, 0.02]];
  const pw = Math.floor(cols / patches.length);
  for (let p = 0; p < patches.length; p++) {
    for (let r = Math.floor(rows * 0.45); r < Math.floor(rows * 0.55); r++) for (let c = p * pw; c < (p + 1) * pw; c++) data.set(patches[p], (r * cols + c) * 3);
  }
  for (let k = 0; k < 24; k++) {
    const c = Math.floor(((k + 0.5) / 24) * cols);
    const r = Math.floor(rows * 0.8);
    for (let j = -2; j <= 2; j++) for (let i = -2; i <= 2; i++) data.set([60, 40, 30], ((r + j) * cols + c + i) * 3);
  }
  return { width: cols, height: rows, data };
}

// The RGB values of a renderLayers layer, which must be float32 RGB at the given size.
function layerOf(set, key, [w, h]) {
  const l = set.layers.find((x) => x.key === key);
  if (!l || !l.data) return new Float32Array(w * h * 3);
  if (l.width !== w || l.height !== h) throw new Error(`layer ${key} is ${l.width} by ${l.height}, expected ${w} by ${h}`);
  const v = new Float32Array(l.data.buffer, l.data.byteOffset, l.data.byteLength / 4);
  if (v.length !== w * h * 3) throw new Error(`layer ${key} holds ${v.length} values for ${w} by ${h} RGB pixels`);
  return v;
}

const sum = (a) => a.reduce((s, v) => s + v, 0);

// Draws a scene through a renderer and returns the layers asked for, at full quality, once the scene has settled.
async function draw(renderer, rig, plate, emitters, frame, request) {
  renderer.setPlate(plate);
  renderer.setRig(rig);
  renderer.setEmitters(emitters);
  renderer.setFrame(frame);
  renderer.render({});
  await renderer.settled();
  return renderer.renderLayers({ ...request, frame, half: false });
}

// Lens blur through the engine against applyPsf.
export async function lensBlurCheck(device, rawRig) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  try {
    const base = normalizeRig(rawRig);
    const raw = plateOnly(rawRig);
    raw.sensor = { ...raw.sensor, cols: PSF_COLS, rows: Math.round((PSF_COLS * base.sensor.height) / base.sensor.width) };
    raw.lensBlur = { ...(rawRig.lensBlur || {}), enabled: true, edge: 'black' };
    const rig = normalizeRig(raw);
    const atlas = buildPsfAtlas(rig);
    const size = [rig.sensor.cols, rig.sensor.rows];
    const lines = [];
    const cases = [];
    // A plate with a black border wider than the kernel keeps its sum; the edges are checked on a plate with none.
    const bordered = psfPlate(size[0], size[1], atlas.radius + 1);
    const flat = psfPlate(size[0], size[1], 0);
    for (let i = 0; i < flat.data.length; i++) flat.data[i] += 0.18;
    for (const [name, plate, edge] of [['bordered', bordered, 'black'], ['edge black', flat, 'black'], ['edge repeat', flat, 'repeat']]) {
      const r = structuredClone(rig);
      r.lensBlur.edge = edge;
      const got = layerOf(await draw(renderer, r, plate, [], 0, { plate: true }), 'plate', size);
      const want = applyPsf(plate, atlas, atlas.mix, edge).data;
      let peak = 0;
      for (const v of plate.data) peak = Math.max(peak, v);
      let worst = 0;
      for (let i = 0; i < want.length; i++) worst = Math.max(worst, Math.abs(got[i] - want[i]));
      const c = { name, edge, relative: worst / peak, pass: worst / peak <= PSF_TOLERANCE };
      if (name === 'bordered') {
        const sIn = sum(plate.data);
        c.energyGpu = sum(got) / sIn - 1;
        c.energyCpu = sum(want) / sIn - 1;
        c.pass = c.pass && Math.abs(c.energyGpu) <= PSF_ENERGY_TOLERANCE && Math.abs(c.energyCpu) <= PSF_ENERGY_TOLERANCE;
      }
      cases.push(c);
      lines.push(`lens blur ${name}: ${size[0]} by ${size[1]}, radius ${atlas.radius}, ${atlas.tapCount} taps, max |GPU - CPU| ${c.relative.toExponential(2)} of the peak${c.energyGpu !== undefined ? `, sum out over in - 1 GPU ${c.energyGpu.toExponential(2)} CPU ${c.energyCpu.toExponential(2)}` : ''} ${c.pass ? 'pass' : 'FAIL'}`);
    }
    return { pass: cases.every((c) => c.pass), cases, lines, worst: Math.max(...cases.map((c) => c.relative)) };
  } finally {
    renderer.destroy();
  }
}

// The plate effects drawn at a reduced size and upsampled (render.plateEffectsOutput, kernels/resample.wgsl) against resample of core/resample.js.
// A plate of exactly the reduced size is drawn one plate pixel per pixel, and the lens blur at mix 0 leaves it as it is, so the plate layer is the plate upsampled by the engine's filter.
export async function resampleCheck(device, rawRig) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  try {
    const base = normalizeRig(rawRig);
    const cases = [];
    const lines = [];
    for (const filter of ['cubic', 'hermite']) {
      for (const scale of [0.5, 0.25]) {
        const raw = plateOnly(rawRig);
        raw.sensor = { ...raw.sensor, cols: PSF_COLS, rows: Math.round((PSF_COLS * base.sensor.height) / base.sensor.width) };
        raw.lensBlur = { ...(rawRig.lensBlur || {}), enabled: true, mix: 0 };
        raw.render = { ...raw.render, plateEffectsOutput: scale, outputFilter: filter };
        const rig = normalizeRig(raw);
        const [pw, ph] = plateEffectsSize(rig);
        const plate = psfPlate(pw, ph, 0);
        for (let i = 0; i < plate.data.length; i++) plate.data[i] += 0.18;
        const size = [rig.sensor.cols, rig.sensor.rows];
        const got = layerOf(await draw(renderer, rig, plate, [], 0, { plate: true }), 'plate', size);
        const want = resample(plate, 3, size[0], size[1], filter).data;
        let worst = 0;
        for (let i = 0; i < want.length; i++) worst = Math.max(worst, Math.abs(got[i] - want[i]) / Math.max(1, Math.abs(want[i])));
        const energy = sum(got) / sum(want) - 1;
        const c = { filter, scale, relative: worst, energy, pass: worst <= RESAMPLE_TOLERANCE };
        cases.push(c);
        lines.push(`resample ${filter} at ${scale}: ${pw} by ${ph} to ${size[0]} by ${size[1]}, max |GPU - CPU| ${worst.toExponential(2)} of the value, sum GPU over CPU - 1 ${energy.toExponential(2)} ${c.pass ? 'pass' : 'FAIL'}`);
      }
    }
    return { pass: cases.every((c) => c.pass), cases, lines, worst: Math.max(...cases.map((c) => c.relative)) };
  } finally {
    renderer.destroy();
  }
}

// Sensor response through the engine against sensorResponse.
export async function responseCheck(device) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  try {
    const size = [RESPONSE_COLS, RESPONSE_ROWS];
    const plate = responsePlate(...size);
    const lines = [];
    const configs = [];
    for (const [name, sections] of Object.entries(RESPONSE_CONFIGS)) {
      const raw = plateOnly(defaultRig());
      raw.sensor.width = 36;
      raw.sensor.height = (36 * size[1]) / size[0];
      raw.sensor.cols = size[0];
      raw.sensor.rows = size[1];
      for (const [k, v] of Object.entries(sections)) raw.sensor[k] = { ...raw.sensor[k], ...v };
      const rig = normalizeRig(raw);
      const set = await draw(renderer, rig, plate, [], RESPONSE_FRAME, { plate: true, response: true, noise: true, grain: true });
      const gpu = { plate: layerOf(set, 'plate', size), response: layerOf(set, 'response', size), noise: layerOf(set, 'noise', size), grain: layerOf(set, 'grain', size) };
      gpu.image = gpu.plate.map((v, i) => v + gpu.response[i] + gpu.noise[i] + gpu.grain[i]);
      // The plate layer of a plate the size of the sensor reads each texel once, so it is the plate itself.
      let plateDifferences = 0;
      for (let i = 0; i < plate.data.length; i++) if (gpu.plate[i] !== plate.data[i]) plateDifferences++;
      const cpu = sensorResponse(plate, rig, RESPONSE_FRAME, grainTable(rig));
      let worst = 0;
      let mismatches = 0;
      let count = 0;
      for (const key of ['image', 'response', 'noise', 'grain']) {
        for (let i = 0; i < cpu[key].length; i++) {
          const e = Math.abs(gpu[key][i] - cpu[key][i]) / Math.max(1, Math.abs(cpu.image[i]));
          count++;
          if (!(e <= RESPONSE_TOLERANCE)) mismatches++;
          else worst = Math.max(worst, e);
        }
      }
      const c = { name, worst, mismatches, plateDifferences, fraction: mismatches / count, pass: plateDifferences === 0 && mismatches / count <= (sections.mosaic?.demosaic === 'ahd' ? RESPONSE_AHD_MISMATCH_FRACTION : RESPONSE_MISMATCH_FRACTION) };
      configs.push(c);
      lines.push(`sensor response ${name}: plate layer values other than the plate's ${plateDifferences}, max relative |GPU - CPU| ${worst.toExponential(2)}, ${mismatches} values beyond ${RESPONSE_TOLERANCE} (${c.fraction.toExponential(2)}) ${c.pass ? 'pass' : 'FAIL'}`);
    }
    return { pass: configs.every((c) => c.pass), configs, lines, worst: Math.max(...configs.map((c) => c.worst)), fraction: Math.max(...configs.map((c) => c.fraction)) };
  } finally {
    renderer.destroy();
  }
}

// Decodes an image at a repository path to a gray image as the pack Worker does: Rec. 709 luma of its 8 bit values over 255.
async function grayImage(path) {
  const res = await fetch(`../${path}`, { cache: 'no-store' });
  const bitmap = await createImageBitmap(await res.blob(), { colorSpaceConversion: 'none', premultiplyAlpha: 'none' });
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const ctx = canvas.getContext('2d');
  ctx.drawImage(bitmap, 0, 0);
  const px = ctx.getImageData(0, 0, bitmap.width, bitmap.height).data;
  const data = new Float32Array(bitmap.width * bitmap.height);
  for (let i = 0; i < data.length; i++) data[i] = (REC709_LUMA[0] * px[i * 4] + REC709_LUMA[1] * px[i * 4 + 1] + REC709_LUMA[2] * px[i * 4 + 2]) / 255;
  return { width: bitmap.width, height: bitmap.height, data };
}

// Lens contamination patterns through the engine against the CPU, at every pixel of the contamination layer, for each case of CONTAMINATION_CASES.
export async function contaminationCheck(device) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  try {
    const cases = [];
    for (const c of CONTAMINATION_CASES) cases.push(await contaminationCase(renderer, c));
    return { pass: cases.every((c) => c.pass), relative: Math.max(...cases.map((c) => c.relative)), cases, halos: cases.reduce((n, c) => n + c.halos, 0), scatter: cases.reduce((n, c) => n + c.scatter, 0), lines: cases.flatMap((c) => c.lines) };
  } finally {
    renderer.destroy();
  }
}

// One case of the contamination check.
async function contaminationCase(renderer, { lens, layer, fNumber, drops = false }) {
  const rawRig = await (await fetch(`../lenses/${lens}`, { cache: 'no-store' })).json();
  const raw = plateOnly(rawRig);
  const [w, h] = layer;
  raw.sensor = { ...raw.sensor, cols: w, rows: h };
  raw.render.patternScale = 1;
  raw.render.exposure = 0;
  if (fNumber !== null) raw.iris = { ...(raw.iris || {}), fNumber };
  raw.contamination = { enabled: true, gain: 1, front: {}, rear: {} };
  if (drops) {
    // Drops and diffuse dust on both elements: the front element's disks, the rear element's cone and veil, and the halos of both.
    for (const e of ['front', 'rear']) raw.contamination[e] = { drops: { enabled: true, coverage: 0.1 }, dust: { enabled: true, minSizeUm: 150, diffuse: 0.5 } };
    // Drops on a pane 150 mm in front of the lens, whose disks are smaller than the front element's.
    raw.contamination.pane = { distanceMm: 150, drops: { enabled: true, coverage: 0.003 } };
    // Dust on surface 1, whose disks come through the lens behind it.
    raw.contamination.inner = { surface: 1, dust: { enabled: true, level: 500, diffuse: 0.5 } };
  } else {
    for (const e of ['front', 'rear']) for (const k of ['dust', 'scratches', 'smudge', 'haze']) raw.contamination[e][k] = { enabled: true };
    raw.contamination.rear.haze.texture = CONTAMINATION_TEXTURE;
  }
  const rig = normalizeRig(raw);
  const emitters = [
    { dir: [0, 0, -1], distanceMm: 1e9, radiance: [2000, 1800, 1500], angularRadius: 0.001 },
    { dir: [0.12, -0.05, -0.99], distanceMm: 1e9, radiance: [500, 700, 900], angularRadius: 0.002 },
  ];
  const got = layerOf(await draw(renderer, rig, null, emitters, 0, { contamination: true }), 'contamination', [w, h]);
  const images = { [CONTAMINATION_TEXTURE]: await grayImage(CONTAMINATION_TEXTURE) };
  const model = contaminationModel(rig, images);
  const lambdas = wavelengthSamples(rig.render.wavelengths);
  const f = scatterFractions(rig, model, lambdas);
  const kernel = dustHaloKernel(rig, model, lambdas, w, h, f);
  const kept = keptDisks(rig, model, f);
  const src = contaminationSources(rig, model, emitters, lambdas, f, rearRows(rig, model, kernel, kept));
  const disks = diskSection(rig, model, emitters, lambdas, w, h, f, kept);
  const sigmaPx = 0.5 * Math.sqrt((rig.sensor.width / w) * (rig.sensor.height / h));
  const rows = dustHaloRows(kernel, src.halos, sigmaPx);
  const lmax = Math.max(...lambdas);
  const peakFraction = (s) => {
    if (!(s.component >= 0)) return 1;
    let m = 0;
    for (let k = 0; k < src.waveCount; k++) m = Math.max(m, src.fractions[s.component * src.waveCount + k]);
    return m;
  };
  const extents = src.scatter.map((s) => scatterExtent(s, lmax, sigmaPx, rig.sensor, s.kind === SCATTER_SCRATCH ? streakReach(s, peakFraction(s), lmax, sigmaPx, rig.contamination.minValue, 1) : Infinity));
  let worst = 0;
  let peak = 0;
  let total = 0;
  for (let row = 0; row < h; row++) {
    for (let col = 0; col < w; col++) {
      const x = (0.5 - (col + 0.5) / w) * rig.sensor.width;
      const y = ((row + 0.5) / h - 0.5) * rig.sensor.height;
      const want = [0, 0, 0];
      src.halos.forEach((hl, k) => {
        if (Math.abs(x - hl.x) > kernel.extentMm || Math.abs(y - hl.y) > kernel.extentMm) return;
        const v = dustHaloAt(rows, k, Math.hypot(x - hl.x, y - hl.y));
        for (let c = 0; c < 3; c++) want[c] += hl.color[c] * v[c];
      });
      src.scatter.forEach((s, k) => {
        const dx = x - s.x;
        const dy = y - s.y;
        const a = dx * s.axis[0] + dy * s.axis[1];
        const b = -dx * s.axis[1] + dy * s.axis[0];
        if (Math.abs(a) > extents[k][0] || Math.abs(b) > extents[k][1]) return;
        const v = scatterValueAt(s, src, lambdas, x, y, sigmaPx);
        for (let c = 0; c < 3; c++) want[c] += v[c];
      });
      if (disks) {
        const v = diskValueAt(disks, rig.iris, x, y);
        for (let c = 0; c < 3; c++) want[c] += v[c];
      }
      const o = (row * w + col) * 3;
      for (let c = 0; c < 3; c++) {
        worst = Math.max(worst, Math.abs(got[o + c] - want[c]));
        peak = Math.max(peak, Math.abs(want[c]));
        total += want[c];
      }
    }
  }
  const relative = peak > 0 ? worst / peak : Infinity;
  const pass = peak > 0 && relative <= CONTAMINATION_TOLERANCE;
  const lines = [`lens contamination ${lens.replace(/\.json$/, '')}${fNumber !== null ? ` f/${fNumber}` : ''}${drops ? ' drops and diffuse dust, pane drops, inner dust' : ''}: ${w} by ${h}, ${src.halos.length} halos, ${disks ? disks.particles.length : 0} disk particles, ${src.glareScatter} smudge and haze patterns, ${src.scatter.length - src.glareScatter} streaks, max |GPU - CPU| ${relative.toExponential(2)} of the peak ${peak.toExponential(3)}, CPU sum ${total.toExponential(4)}, GPU sum ${sum(got).toExponential(4)} ${pass ? 'pass' : 'FAIL'}`];
  return { pass, relative, peak, halos: src.halos.length, scatter: src.scatter.length, lines };
}
