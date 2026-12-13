import { test } from 'node:test';
import assert from 'node:assert/strict';
import { surfacesFromPbrt, surfacesToPbrt, layoutSurfaces, stopIndex, PBRT_DEFAULT_ABBE } from '../core/prescription.js';
import { paraxialTrace } from '../core/sensor.js';
import { readRepo, near } from './fixtures/helpers.js';

const TRIPLET = 'tests/fixtures/pbrt/triplet.txt';

// The rows of the triplet fixture without its comments and blank lines.
const TRIPLET_ROWS = [
  [21.5, 3.6, 1.62, 16],
  [-380, 3.9, 1, 16],
  [-44, 1.25, 1.6, 12.5],
  [20.8, 2.4, 1, 12.5],
  [0, 3.1, 0, 11.2],
  [118, 3.2, 1.62, 13],
  [-31.5, 42, 1, 13],
];

function rowsText(rows, sep = '\t', eol = '\n') {
  return rows.map((r) => r.join(sep)).join(eol) + eol;
}

test('parses the triplet file: seven surfaces, stop at index 4, indices as {n, v}', () => {
  const s = surfacesFromPbrt(readRepo(TRIPLET));
  assert.equal(s.length, 7);
  assert.equal(stopIndex(s), 4);
  assert.deepEqual(s[4], { type: 'stop', radius: 0, thickness: 3.1, glass: 'air', semiDiameter: 5.6, coating: { type: 'none' } });
  assert.deepEqual(s[0].glass, { n: 1.62, v: PBRT_DEFAULT_ABBE });
  assert.deepEqual(s[2].glass, { n: 1.6, v: PBRT_DEFAULT_ABBE });
  assert.equal(s[1].glass, 'air');
  assert.equal(s[0].type, 'sphere');
  assert.equal(s[0].radius, 21.5);
  assert.equal(s[0].semiDiameter, 8);
  assert.equal(s[1].radius, -380);
  assert.equal(s[6].radius, -31.5);
  assert.equal(s[6].thickness, 42);
});

test('comments, blank lines, CRLF line ends, and comma separators parse as the plain rows', () => {
  const plain = surfacesFromPbrt(rowsText(TRIPLET_ROWS));
  assert.deepEqual(surfacesFromPbrt(readRepo(TRIPLET)), plain);
  assert.deepEqual(surfacesFromPbrt(rowsText(TRIPLET_ROWS, ', ', '\r\n')), plain);
  assert.deepEqual(surfacesFromPbrt('# header\n\n' + rowsText(TRIPLET_ROWS, ' ', ' # trailing\n')), plain);
});

test('loading the triplet file and computing efl gives 60 mm within 2 percent', () => {
  const { efl } = paraxialTrace({ surfaces: layoutSurfaces(surfacesFromPbrt(readRepo(TRIPLET))) }, 587.6);
  near(efl, 60, 1.2, 'efl');
});

test('lengths are read in millimeters: doubling every length doubles the efl', () => {
  const efl = (rows) => paraxialTrace({ surfaces: layoutSurfaces(surfacesFromPbrt(rowsText(rows))) }, 587.6).efl;
  const doubled = TRIPLET_ROWS.map(([r, t, n, a]) => [2 * r, 2 * t, n, 2 * a]);
  near(efl(doubled), 2 * efl(TRIPLET_ROWS), 1e-9, 'doubled efl');
});

test('layoutSurfaces sums thicknesses into vertexZ without changing the input', () => {
  const s = surfacesFromPbrt(readRepo(TRIPLET));
  const laid = layoutSurfaces(s);
  assert.equal(laid[0].vertexZ, 0);
  near(laid[1].vertexZ, 3.6, 1e-12, 'z1');
  near(laid[4].vertexZ, 3.6 + 3.9 + 1.25 + 2.4, 1e-12, 'stop z');
  assert.equal(s[0].vertexZ, undefined);
});

test('surfacesToPbrt round trips through surfacesFromPbrt', () => {
  const s = surfacesFromPbrt(readRepo(TRIPLET));
  assert.deepEqual(surfacesFromPbrt(surfacesToPbrt(s)), s);
});

test('rejects files that are not groups of four numbers', () => {
  assert.throws(() => surfacesFromPbrt('1 2 3'), /multiple of four/);
  assert.throws(() => surfacesFromPbrt('# only a comment'), /no values/);
  assert.throws(() => surfacesFromPbrt('1 2 x 4'), /not a number/);
});
