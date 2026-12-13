// render.flareOutput, render.plateEffectsOutput, and render.outputFilter: the schema's defaults and checks, older rigs, the upsampling of core/resample.js against its definition, the playback cache keys, and the plugin panels' fields.
// The reference kernel is the uniform cubic B-spline in its closed form (de Boor, A Practical Guide to Splines, 1978), the filter of Mitchell and Netravali (SIGGRAPH 1988) with B = 1 and C = 0.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

import { defaultRig, normalizeRig, validateRig, OUTPUT_SCALES, OUTPUT_FILTERS } from '../core/rig.js';
import { resample, filterWeight, mitchellNetravali, ghostDrawnSize, patternDrawnSize, plateEffectsSize, flareSize, scaled, OUTPUT_FILTER_BC } from '../core/resample.js';
import { patternLayerSize } from '../core/edgescatter.js';
import { rigStageKeys, frameStageKeys, emitterKey, STAGES } from '../host/web/play/keys.js';
import { panelData, fieldsInclude, fieldsRust } from '../tools/nuke_panel_data.mjs';

const bspline = (x) => {
  const a = Math.abs(x);
  if (a < 1) return 2 / 3 - a * a + (a * a * a) / 2;
  if (a < 2) return (2 - a) ** 3 / 6;
  return 0;
};

test('the rig has the output scales at Full and the hermite filter by default', () => {
  const r = normalizeRig(defaultRig());
  assert.equal(r.render.flareOutput, 1);
  assert.equal(r.render.plateEffectsOutput, 1);
  assert.equal(r.render.outputFilter, 'hermite');
  assert.deepEqual(OUTPUT_SCALES, [1, 0.5, 0.25, 0.125]);
  assert.deepEqual(OUTPUT_FILTERS, ['hermite', 'cubic']);
  assert.deepEqual(Object.keys(OUTPUT_FILTER_BC), OUTPUT_FILTERS);
});

test('validateRig takes only the four output scales and the listed filters', () => {
  for (const key of ['flareOutput', 'plateEffectsOutput']) {
    for (const v of OUTPUT_SCALES) {
      const r = defaultRig();
      r.render[key] = v;
      assert.deepEqual(validateRig(r).errors, [], `${key} ${v}`);
    }
    for (const v of [0, 0.3, 2, 1 / 16, '1/2', null]) {
      const r = defaultRig();
      r.render[key] = v;
      assert.ok(validateRig(r).errors.some((e) => e.startsWith(`render.${key}:`)), `${key} ${v} is refused`);
    }
  }
  const r = defaultRig();
  r.render.outputFilter = 'hermite';
  assert.deepEqual(validateRig(r).errors, []);
  r.render.outputFilter = 'lanczos';
  assert.ok(validateRig(r).errors.some((e) => e.startsWith('render.outputFilter:')));
});

test('an older rig without the fields takes their defaults', () => {
  const dir = new URL('./fixtures/rigs/', import.meta.url);
  const files = readdirSync(dir).filter((f) => f.endsWith('.json'));
  assert.ok(files.length > 0);
  for (const f of files) {
    const doc = JSON.parse(readFileSync(new URL(f, dir), 'utf8'));
    assert.ok(!('flareOutput' in (doc.render || {})), `${f} already has the field`);
    const r = normalizeRig(doc);
    assert.equal(r.render.flareOutput, 1, f);
    assert.equal(r.render.plateEffectsOutput, 1, f);
    assert.equal(r.render.outputFilter, 'hermite', f);
  }
});

test('the cubic filter is the cubic B-spline, never negative, and its weights sum to 1', () => {
  for (let i = -2600; i <= 2600; i++) {
    const x = i / 1000;
    assert.ok(Math.abs(filterWeight('cubic', x) - bspline(x)) < 1e-15, `x = ${x}`);
    assert.ok(filterWeight('cubic', x) >= 0);
  }
  for (let i = 0; i < 1000; i++) {
    const t = i / 1000;
    let sum = 0;
    for (let k = -1; k <= 2; k++) sum += mitchellNetravali(t - k, 1, 0);
    assert.ok(Math.abs(sum - 1) < 1e-14, `phase ${t}: ${sum}`);
  }
  // The cubic Hermite with zero end slopes, 2|x|^3 - 3x^2 + 1 inside 1.
  for (let i = -2600; i <= 2600; i++) {
    const x = i / 1000;
    const a = Math.abs(x);
    assert.ok(Math.abs(filterWeight('hermite', x) - (a < 1 ? 2 * a * a * a - 3 * a * a + 1 : 0)) < 1e-15, `x = ${x}`);
    assert.ok(filterWeight('hermite', x) >= 0);
  }
  assert.throws(() => filterWeight('lanczos', 0));
});

// The upsampled image as the definition reads, one value at a time, with the closed form B-spline.
function reference(img, dw, dh) {
  const { width: sw, height: sh, data } = img;
  const out = new Float64Array(dw * dh * 3);
  for (let oy = 0; oy < dh; oy++) {
    const y = ((oy + 0.5) * sh) / dh - 0.5;
    for (let ox = 0; ox < dw; ox++) {
      const x = ((ox + 0.5) * sw) / dw - 0.5;
      for (let c = 0; c < 3; c++) {
        let v = 0;
        for (let j = Math.floor(y) - 1; j <= Math.floor(y) + 2; j++) {
          for (let i = Math.floor(x) - 1; i <= Math.floor(x) + 2; i++) {
            const ci = Math.min(sw - 1, Math.max(0, i));
            const cj = Math.min(sh - 1, Math.max(0, j));
            v += bspline(x - i) * bspline(y - j) * data[(cj * sw + ci) * 3 + c];
          }
        }
        out[(oy * dw + ox) * 3 + c] = v;
      }
    }
  }
  return out;
}

// A deterministic image of positive values with sharp spots.
function image(w, h, seed) {
  let s = (seed * 2654435761 + 1) >>> 0;
  const data = new Float32Array(w * h * 3);
  for (let i = 0; i < data.length; i++) {
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    s >>>= 0;
    const u = s / 0xffffffff;
    data[i] = u > 0.97 ? 1000 * u : u;
  }
  return { width: w, height: h, data };
}

test('resample matches the definition', () => {
  for (const [sw, sh, dw, dh] of [[17, 11, 34, 22], [12, 9, 48, 36], [5, 7, 40, 56], [23, 13, 91, 50]]) {
    const img = image(sw, sh, sw * 31 + sh);
    const got = resample(img, 3, dw, dh, 'cubic').data;
    const want = reference(img, dw, dh);
    let worst = 0;
    for (let i = 0; i < want.length; i++) worst = Math.max(worst, Math.abs(got[i] - want[i]) / Math.max(1, Math.abs(want[i])));
    assert.ok(worst < 1e-6, `${sw} by ${sh} to ${dw} by ${dh}: ${worst}`);
  }
});

test('an integer factor keeps the mean of light away from the edges, and the mean at the edges is printed', () => {
  const sum = (a) => a.reduce((s, v) => s + v, 0);
  for (const filter of OUTPUT_FILTERS) {
    for (const k of [2, 4, 8]) {
      const img = image(40, 24, k);
      for (let y = 0; y < 24; y++) for (let x = 0; x < 40; x++) if (x < 2 || y < 2 || x >= 38 || y >= 22) for (let c = 0; c < 3; c++) img.data[(y * 40 + x) * 3 + c] = 0;
      const a = sum(img.data) / (40 * 24);
      const b = sum(resample(img, 3, 40 * k, 24 * k, filter).data) / (40 * 24 * k * k);
      assert.ok(Math.abs((b - a) / a) < 1e-6, `${filter} factor ${k}: ${a} drawn, ${b} upsampled`);
      const edge = image(240, 135, 100 + k);
      const e0 = sum(edge.data) / (240 * 135);
      const e1 = sum(resample(edge, 3, 240 * k, 135 * k, filter).data) / (240 * 135 * k * k);
      console.log(`${filter} factor ${k}: mean of light away from the edges ${((b - a) / a).toExponential(2)} relative; over the whole layer ${((e1 - e0) / e0).toExponential(2)} relative`);
    }
  }
});

test('the drawn sizes are the layer sizes at Full and follow the flare output', () => {
  const r = normalizeRig(defaultRig());
  assert.deepEqual(flareSize(r), [r.sensor.cols, r.sensor.rows]);
  assert.deepEqual(ghostDrawnSize(r), [scaled(r.sensor.cols, r.render.ghostScale), scaled(r.sensor.rows, r.render.ghostScale)]);
  assert.deepEqual(patternDrawnSize(r), [scaled(r.sensor.cols, r.render.patternScale), scaled(r.sensor.rows, r.render.patternScale)]);
  assert.deepEqual(patternLayerSize(r), patternDrawnSize(r));
  r.render.flareOutput = 0.25;
  assert.deepEqual(ghostDrawnSize(r), [120, 80]);
  assert.deepEqual(patternDrawnSize(r), [480, 320]);
  r.render.plateEffectsOutput = 0.5;
  assert.deepEqual(plateEffectsSize(r), [1920, 1280], 'no plate effect is on');
  r.lensBlur.enabled = true;
  assert.deepEqual(plateEffectsSize(r), [960, 640]);
});

test('the STMaps of a rig do not depend on the output scales', async () => {
  const { stmapSetup, distortUV } = await import('../core/stmap.js');
  const raw = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));
  const full = normalizeRig(raw);
  const reduced = normalizeRig({ ...raw, render: { ...(raw.render || {}), flareOutput: 0.25, plateEffectsOutput: 0.125, outputFilter: 'hermite' } });
  const [a, b] = [stmapSetup(full), stmapSetup(reduced)];
  assert.deepEqual(a, b);
  for (let i = 0; i <= 8; i++) {
    for (let j = 0; j <= 8; j++) {
      const x = (i / 8 - 0.5) * full.sensor.width * 0.9;
      const y = (j / 8 - 0.5) * full.sensor.height * 0.9;
      assert.deepEqual(distortUV(reduced.lens, b, x, y, 550), distortUV(full.lens, a, x, y, 550), `${x}, ${y}`);
    }
  }
});

const SOURCE = { emitterKey: emitterKey([{ dir: [0, 0, -1], radiance: [10, 10, 10], angularRadius: 0.001 }]), plateId: 'plate#1' };
const changed = (a, b) => {
  const ka = frameStageKeys(rigStageKeys(a), SOURCE);
  const kb = frameStageKeys(rigStageKeys(b), SOURCE);
  return STAGES.filter((n) => ka[n] !== kb[n]).sort();
};

test('the playback cache keys hold the output scales', () => {
  const base = normalizeRig(defaultRig());
  base.lens.edgeFinish = 'ground';
  base.contamination.front.dust.enabled = true;
  const flare = structuredClone(base);
  flare.render.flareOutput = 0.5;
  assert.deepEqual(changed(base, flare), ['contamination', 'edgeScatter', 'ghosts', 'glare', 'starburst'].filter((n) => STAGES.includes(n)).sort());
  const plate = structuredClone(base);
  plate.render.plateEffectsOutput = 0.5;
  assert.deepEqual(changed(base, plate), [], 'no plate effect is on');
  const blurred = structuredClone(base);
  blurred.lensBlur.enabled = true;
  const blurredHalf = structuredClone(blurred);
  blurredHalf.render.plateEffectsOutput = 0.5;
  assert.deepEqual(changed(blurred, blurredHalf), ['plate']);
});

test('every plugin shows the two fields with the labels Full, 1/2, 1/4, and 1/8', async () => {
  const data = JSON.parse(await panelData());
  const fields = data.panel.rigFields.filter((f) => f[2] === 'render.flareOutput' || f[2] === 'render.plateEffectsOutput');
  assert.deepEqual(fields.map((f) => [f[0], f[1], f[2], f[3], f[4], f[5]]), [
    ['Flare', 'Render', 'render.flareOutput', 'Flare output', 'c', 'outputScales'],
    ['Flare', 'Render', 'render.plateEffectsOutput', 'Plate effects output', 'c', 'outputScales'],
  ]);
  assert.deepEqual(data.outputScales, [{ value: 1, label: 'Full' }, { value: 0.5, label: '1/2' }, { value: 0.25, label: '1/4' }, { value: 0.125, label: '1/8' }]);
  assert.ok(!('render.flareOutput' in data.limits) && !('render.plateEffectsOutput' in data.limits), 'a choice field has no range');
  for (const f of fields) assert.ok(f[6].split(/\s+/).length <= 25 && /^Sets /.test(f[6]), f[6]);
  const inc = await fieldsInclude();
  assert.ok(inc.includes('{"Full", "1/2", "1/4", "1/8"}') && inc.includes('{"1", "0.5", "0.25", "0.125"}'));
  assert.ok(inc.includes('"render.flareOutput", "Flare output"') && inc.includes('"render.plateEffectsOutput", "Plate effects output"'));
  const rs = await fieldsRust();
  assert.ok(rs.includes('labels: &["Full", "1/2", "1/4", "1/8"], values: &["1", "0.5", "0.25", "0.125"]'));
  assert.ok(rs.includes('label: "Flare output"') && rs.includes('label: "Plate effects output"'));
});
