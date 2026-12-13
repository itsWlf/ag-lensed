import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CATALOG, LINES, indexAt, ndVd, cauchyCoefficients, glassErrors } from '../core/glass.js';
import { near } from './fixtures/helpers.js';

const REQUIRED = ['N-BK7', 'N-SK16', 'N-SF11', 'N-LAK9', 'N-SF6', 'F2', 'N-BAF10', 'N-SSK5', 'SF5', 'N-LASF44'];

test('catalog holds the required Schott glasses', () => {
  for (const name of REQUIRED) assert.ok(CATALOG[name], name);
});

// Fluor and phosphate crowns used in modern cine prime rear groups: low index, high Abbe number.
const FLUOR_PHOSPHATE = ['N-FK51A', 'N-FK58', 'N-PK52A', 'S-FPL51', 'S-FPL53', 'S-FPM2'];

test('catalog holds fluor and phosphate crowns with a low index and a high Abbe number', () => {
  for (const name of FLUOR_PHOSPHATE) {
    assert.ok(CATALOG[name], name);
    assert.ok(CATALOG[name].nd >= 1.4 && CATALOG[name].nd <= 1.6, `${name} nd ${CATALOG[name].nd}`);
  }
  // S-FPM2 is a fluoro-phosphate special dispersion glass, not a low index crown, included for its partial dispersion.
  for (const name of FLUOR_PHOSPHATE.filter((n) => n !== 'S-FPM2')) {
    assert.ok(CATALOG[name].vd >= 70 && CATALOG[name].vd <= 95, `${name} vd ${CATALOG[name].vd}`);
  }
});

test('Sellmeier coefficients reproduce the catalog nd and vd', () => {
  for (const [name, entry] of Object.entries(CATALOG)) {
    const { nd, vd } = ndVd(entry);
    near(nd, entry.nd, 2e-5, `${name} nd`);
    near(vd, entry.vd, 0.05, `${name} vd`);
    assert.equal(indexAt(name, 550), indexAt(entry, 550));
  }
});

test('N-BK7 matches published indices at the F and C lines', () => {
  near(indexAt('N-BK7', LINES.F), 1.52238, 2e-5, 'nF');
  near(indexAt('N-BK7', LINES.C), 1.51432, 2e-5, 'nC');
});

test('Cauchy fit from {n, v} is anchored at 587.6 nm and its F minus C difference', () => {
  for (const [n, v] of [[1.5168, 64.17], [1.67, 60], [1.8, 25]]) {
    const g = { n, v };
    near(indexAt(g, 587.6), n, 1e-12, 'nd');
    near(indexAt(g, 486.1) - indexAt(g, 656.3), (n - 1) / v, 1e-12, 'nF - nC');
    const [a, b] = cauchyCoefficients(n, v);
    assert.ok(b > 0 && a < n);
  }
});

test('air and constant index glasses', () => {
  assert.equal(indexAt('air', 400), 1);
  assert.equal(indexAt({ n: 1.6 }, 400), 1.6);
  assert.throws(() => indexAt('NOT-A-GLASS', 550), /unknown catalog/);
});

test('glassErrors reports invalid glass values', () => {
  assert.deepEqual(glassErrors('N-BK7'), []);
  assert.deepEqual(glassErrors({ n: 1.5, v: 60 }), []);
  assert.deepEqual(glassErrors({ sellmeier: CATALOG['N-BK7'].sellmeier }), []);
  assert.ok(glassErrors({ n: 0.5 }).length > 0);
  assert.ok(glassErrors({ sellmeier: [1, 2] }).length > 0);
  assert.ok(glassErrors(42).length > 0);
});
