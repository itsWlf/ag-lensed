import { test } from 'node:test';
import assert from 'node:assert/strict';
import { surfacesFromZemaxText, decodeZemaxBytes } from '../core/prescription.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { near } from './fixtures/helpers.js';

// A small synthetic .zmx in the layout OpticStudio writes: an object surface, a catalog glass sphere, an even asphere with a model glass, the stop, a conic surface, and the image surface.
const SAMPLE = [
  'VERS 190513 80 123457 L123457',
  'MODE SEQ',
  'NAME Synthetic asphere test',
  'UNIT MM X W X CM MR CPMM',
  'ENPD 2.0E+1',
  'SURF 0',
  '  TYPE STANDARD',
  '  CURV 0.0 0 0 0 0 ""',
  '  HIDE 0 0 0 0 0 0 0 0 0 0',
  '  MIRR 2 0',
  '  SLAB 1',
  '  DISZ INFINITY',
  'SURF 1',
  '  COMM front element',
  '  TYPE STANDARD',
  '  CURV 2.5E-2 0 0 0 0 ""',
  '  HIDE 0 0 0 0 0 0 0 0 0 0',
  '  MIRR 2 0',
  '  SLAB 2',
  '  DISZ 4.0',
  '  GLAS N-BK7 1 0 1.5168 64.17 0 0 0 0 0 0',
  '  DIAM 12.5 1 0 0 1 ""',
  '  POPS 0 0 0 0 0 0 0 0 1 1 1 1 0 0 0 0',
  'SURF 2',
  '  TYPE EVENASPH',
  '  CURV -1.0E-2 0 0 0 0 ""',
  '  PARM 1 0',
  '  PARM 2 1.5E-5',
  '  PARM 3 -2.25E-8',
  '  PARM 4 3.0E-11',
  '  PARM 5 0',
  '  PARM 6 0',
  '  PARM 7 0',
  '  PARM 8 0',
  '  DISZ 2.0',
  '  GLAS ___BLANK 1 0 1.6 40.0 0 0 0 0 0 0',
  '  CONI -0.75',
  '  DIAM 12 1 0 0 1 ""',
  'SURF 3',
  '  TYPE STANDARD',
  '  CURV -2.0E-2 0 0 0 0 ""',
  '  DISZ 3.0',
  '  DIAM 12 1 0 0 1 ""',
  'SURF 4',
  '  STOP',
  '  TYPE STANDARD',
  '  CURV 0.0 0 0 0 0 ""',
  '  DISZ 5.0',
  '  DIAM 6.5 0 0 0 1 ""',
  'SURF 5',
  '  TYPE STANDARD',
  '  CURV 1.0E-2 0 0 0 0 ""',
  '  DISZ 6.0',
  '  GLAS N-SF11 1 0 1.78472 25.68 0 0 0 0 0 0',
  '  CONI 1.5',
  '  DIAM 10 1 0 0 1 ""',
  'SURF 6',
  '  TYPE STANDARD',
  '  CURV 0.0 0 0 0 0 ""',
  '  DISZ 40.0',
  '  DIAM 10 1 0 0 1 ""',
  'SURF 7',
  '  TYPE STANDARD',
  '  CURV 0.0 0 0 0 0 ""',
  '  DISZ 0',
  '  DIAM 20 0 0 0 1 ""',
].join('\r\n');

test('surfacesFromZemaxText reads radii, thicknesses, glasses, semi diameters, the stop, conics, and even asphere terms', () => {
  const s = surfacesFromZemaxText(SAMPLE);
  assert.equal(s.length, 6);
  assert.deepEqual(s.map((x) => x.type), ['sphere', 'asphere', 'sphere', 'stop', 'asphere', 'flat']);
  assert.deepEqual(s[0], { type: 'sphere', radius: 40, thickness: 4, glass: 'N-BK7', semiDiameter: 12.5, coating: { type: 'none' } });
  assert.equal(s[1].radius, -100);
  assert.equal(s[1].conic, -0.75);
  assert.deepEqual(s[1].coefficients, [1.5e-5, -2.25e-8, 3e-11, 0]);
  assert.deepEqual(s[1].glass, { n: 1.6, v: 40 });
  assert.equal(s[2].glass, 'air');
  assert.equal(s[2].radius, -50);
  assert.deepEqual(s[3], { type: 'stop', radius: 0, thickness: 5, glass: 'air', semiDiameter: 6.5, coating: { type: 'none' } });
  assert.equal(s[4].conic, 1.5);
  assert.deepEqual(s[4].coefficients, [0, 0, 0, 0]);
  assert.equal(s[4].glass, 'N-SF11');
  assert.equal(s[5].thickness, 40);
  // The result is a valid rig lens.
  const rig = normalizeRig({ ...defaultRig(), lens: { surfaces: s } });
  assert.ok(rig.sensor.z > rig.lens.surfaces[5].vertexZ);
});

test('surfacesFromZemaxText converts inch units, including the asphere coefficients', () => {
  const text = SAMPLE.replace('UNIT MM', 'UNIT IN');
  const s = surfacesFromZemaxText(text);
  near(s[0].radius, 40 * 25.4, 1e-9, 'radius');
  near(s[0].thickness, 4 * 25.4, 1e-12, 'thickness');
  near(s[0].semiDiameter, 12.5 * 25.4, 1e-12, 'semi diameter');
  // A coefficient of r^(2n) scales by unit^(1 - 2n), so the sag in millimeters is unit times the sag in inches.
  const rIn = 3;
  const sagIn = 1.5e-5 * rIn ** 4 + -2.25e-8 * rIn ** 6 + 3e-11 * rIn ** 8;
  const rMm = rIn * 25.4;
  const co = s[1].coefficients;
  const sagMm = co[0] * rMm ** 4 + co[1] * rMm ** 6 + co[2] * rMm ** 8;
  near(sagMm, sagIn * 25.4, 1e-12, 'polynomial sag');
});

test('surfacesFromZemaxText splits a stop on a curved surface into a stop and the surface', () => {
  const text = SAMPLE.replace('SURF 4\r\n  STOP\r\n', 'SURF 4\r\n').replace('SURF 1\r\n', 'SURF 1\r\n  STOP\r\n');
  const s = surfacesFromZemaxText(text);
  assert.equal(s.length, 7);
  assert.deepEqual(s[0], { type: 'stop', radius: 0, thickness: 0, glass: 'air', semiDiameter: 12.5, coating: { type: 'none' } });
  assert.equal(s[1].radius, 40);
  assert.equal(s[4].type, 'flat');
});

test('surfacesFromZemaxText rejects what a rig cannot represent', () => {
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('TYPE EVENASPH', 'TYPE TOROIDAL')), /surface 2: type TOROIDAL/);
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('PARM 1 0', 'PARM 1 0.001')), /surface 2: the r\^2 term/);
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('PARM 8 0', 'PARM 8 0\r\n  PARM 12 1e-30')), /surface 2: terms above r\^22 \(PARM 12\)/);
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('TYPE EVENASPH', 'TYPE ODDASPH')), /surface 2: type ODDASPH is not supported/);
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('  STOP\r\n', '')), /no surface is marked STOP/);
  assert.throws(() => surfacesFromZemaxText(SAMPLE.replace('GLAS ___BLANK 1 0 1.6 40.0', 'GLAS UNKNOWN')), /glass UNKNOWN/);
  assert.throws(() => surfacesFromZemaxText('SURF 0\nSURF 1'), /expected an object surface/);
});

test('surfacesFromZemaxText reads an EVENASPH surface through A16 (PARM 8) and the sag matches the Zemax power series', () => {
  const parms = { 2: 1.5e-5, 3: -2.25e-8, 4: 3e-11, 5: -4e-14, 6: 5e-17, 7: -6e-20, 8: 7e-23 };
  // The asphere block of SAMPLE lists PARM 1 to PARM 8 on consecutive lines; they are replaced with the A4 to A16 values above.
  const text = SAMPLE.replace(/ {2}PARM 2 [^\r]*\r\n {2}PARM 3 [^\r]*\r\n {2}PARM 4 [^\r]*\r\n {2}PARM 5 [^\r]*\r\n {2}PARM 6 [^\r]*\r\n {2}PARM 7 [^\r]*\r\n {2}PARM 8 [^\r]*/,
    Object.entries(parms).map(([n, v]) => `  PARM ${n} ${v}`).join('\r\n'));
  assert.notEqual(text, SAMPLE);
  for (const unitName of ['MM', 'IN']) {
    const unitMm = unitName === 'MM' ? 1 : 25.4;
    const s = surfacesFromZemaxText(text.replace('UNIT MM', `UNIT ${unitName}`));
    const co = s[1].coefficients;
    assert.equal(co.length, 7);
    // Sag in lens units at r = 4 lens units, from the PARM values, against the imported coefficients in millimeters.
    const r = 4;
    let sagUnit = 0;
    for (const [n, v] of Object.entries(parms)) sagUnit += v * r ** (2 * Number(n));
    let sagMm = 0;
    co.forEach((a, j) => { sagMm += a * (r * unitMm) ** (2 * j + 4); });
    near(sagMm, sagUnit * unitMm, 1e-12 * Math.abs(sagUnit * unitMm), `${unitName} polynomial sag`);
    const rig = normalizeRig({ ...defaultRig(), lens: { surfaces: s } });
    assert.deepEqual(rig.lens.surfaces[1].coefficients, co);
  }
});

test('decodeZemaxBytes reads UTF-16 with and without a byte order mark, and UTF-8', () => {
  const le = Buffer.from(SAMPLE, 'utf16le');
  const be = Buffer.from(le).swap16();
  const cases = {
    'UTF-16 LE with a mark': Buffer.concat([Buffer.from([0xff, 0xfe]), le]),
    'UTF-16 LE without a mark': le,
    'UTF-16 BE with a mark': Buffer.concat([Buffer.from([0xfe, 0xff]), be]),
    'UTF-8 with a mark': Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(SAMPLE, 'utf8')]),
    'UTF-8': Buffer.from(SAMPLE, 'utf8'),
  };
  const expected = surfacesFromZemaxText(SAMPLE);
  for (const [what, bytes] of Object.entries(cases)) {
    const text = decodeZemaxBytes(new Uint8Array(bytes));
    assert.equal(text, SAMPLE, what);
    assert.deepEqual(surfacesFromZemaxText(text), expected, what);
  }
});
