// The import of a measured coating (host/web/io/coatingFile.js): the unit check and the line the status bar shows.

import test from 'node:test';
import assert from 'node:assert/strict';

import { coatingFromFile, describeTable } from '../host/web/io/coatingFile.js';

test('a file becomes a table coating that names its file', () => {
  assert.deepEqual(coatingFromFile('400,0.02\n700,0.03', 'ar.csv'), { type: 'table', wavelengthsNm: [400, 700], reflectance: [0.02, 0.03], source: 'ar.csv' });
});

test('a wavelength that is not in nanometers is rejected', () => {
  assert.throws(() => coatingFromFile('0.4,0.02\n0.7,0.03', 'ar.csv'), /the wavelengths must be in nanometers, 100 or more; the file has 0.4$/);
  assert.throws(() => coatingFromFile('1,000;0,02\n700;0,03', 'ar.csv'), /the file has 1$/);
  assert.throws(() => coatingFromFile('400,0.02\n1e309,0.03', 'ar.csv'), /the file has Infinity$/);
});

test('the description states the points, the wavelengths, and the reflectance in percent', () => {
  assert.equal(describeTable(coatingFromFile('400,0.8\n550,0.2\n700,0.6', 'a')), '3 points, 400 to 700 nm, reflectance 20 % to 80 %');
  assert.equal(describeTable(coatingFromFile('550,0.4', 'a')), '1 point, 550 nm, reflectance 40 %');
});
