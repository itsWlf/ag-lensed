import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig } from '../core/rig.js';
import { traceRay } from '../core/trace.js';
import { readJSON, near } from './fixtures/helpers.js';

// tests/fixtures/dgauss_rays.json holds fixed rays and their traceRay results; tests/parity.html can compare the GPU against the same file.
const fixture = readJSON('tests/fixtures/dgauss_rays.json');

test('traceRay reproduces the stored double Gauss ray fixture', () => {
  const lens = normalizeRig(readJSON(fixture.rig)).lens;
  assert.ok(fixture.rays.length > 100);
  for (const [k, ray] of fixture.rays.entries()) {
    const r = traceRay(lens, ray.origin, ray.dir, ray.lambdaNm, ray.path);
    const e = ray.expected;
    assert.equal(r.alive, e.alive, `ray ${k} alive`);
    near(r.throughput, e.throughput, 1e-12, `ray ${k} throughput`);
    for (let c = 0; c < 3; c++) {
      near(r.pos[c], e.pos[c], 1e-9, `ray ${k} pos ${c}`);
      near(r.dir[c], e.dir[c], 1e-12, `ray ${k} dir ${c}`);
    }
    if (e.stopUV === null) assert.equal(r.stopUV, null);
    else for (let c = 0; c < 2; c++) near(r.stopUV[c], e.stopUV[c], 1e-12, `ray ${k} stopUV ${c}`);
  }
});
