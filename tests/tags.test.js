// Checks core/tags.js: title parsing against lens titles, format from image height, structure counts.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { deriveTags } from '../core/tags.js';
import { defaultRig, normalizeRig } from '../core/rig.js';
import { readJSON } from './fixtures/helpers.js';

// A minimal rig whose lens traces fine, used to isolate title parsing from prescription data.
function titleRig() {
  return defaultRig();
}

function tagsForTitle(title) {
  return deriveTags(titleRig(), title);
}

// Twenty five lens titles, covering brands, zooms, macro, fisheye, cine, teleconverter, soft focus, and anamorphic.
const TITLE_CASES = [
  ['Sigma 50mm F1.4 DG HSM Art', { brand: 'Sigma', line: 'Art', use: 'photo', kind: 'prime' }],
  ['Sigma 24mm F1.4 DG HSM Art', { brand: 'Sigma', line: 'Art' }],
  ['Canon RF15-35mm F2.8 L IS USM', { brand: 'Canon', kind: 'zoom', focalRangeMm: [15, 35] }],
  ['Nikon AF-S DX Zoom-Nikkor 18-70mm f/3.5-4.5G IF-ED', { brand: 'Nikon', kind: 'zoom', focalRangeMm: [18, 70], format: 'apsc' }],
  ['Zoom-Nikkor 80-200mm f/4 at 80mm', { brand: 'Nikon', kind: 'zoom', focalRangeMm: [80, 200] }],
  ['Ricoh smc Pentax 6x7 Macro 100mm f4.0', { brand: 'Pentax', kind: 'prime', format: 'mediumformat' }],
  ['Fisheye-Nikkor 6mm f/2.8', { brand: 'Nikon', kind: 'prime' }],
  ['Schneider Cine-Xenon 25mm f/1.4', { brand: 'Schneider', line: 'Cine-Xenon', use: 'cinema' }],
  ['ARRI/Zeiss Master Prime 50mm T1.3', { brand: 'Zeiss', line: 'Master Prime', use: 'cinema' }],
  ['Leica Summicron-M 50mm F2 v5', { brand: 'Leica', line: 'Summicron' }],
  ['Voigtlander Heliar 100mm f/4', { brand: 'Voigtlander', line: 'Heliar' }],
  ['Carl Zeiss Jena Tessar 50mm f/5.5', { brand: 'Zeiss', line: 'Tessar' }],
  ['Sony FE 135mm F1.8 GM', { brand: 'Sony', line: 'G Master', format: 'fullframe' }],
  ['Olympus OM Zuiko 50mm f/1.2', { brand: 'Olympus', line: 'Zuiko' }],
  ['Cosina Voigtlander Cine-Tele-Anastigmat 100mm F4.5', { brand: 'Voigtlander', use: 'cinema' }],
  ['Nikon TC-E3ED with Main Lens (JP 2001-174702, Example 1)', { brand: 'Nikon' }],
  ['Minolta MD 85mm f/2.8 Varisoft Rokkor', { brand: 'Minolta' }],
  ['TH Swiss Irix 150mm f/2.8 Macro', { kind: 'prime' }],
  ['Sirui 35mm F1.8 1.33x Anamorphic', { brand: 'Sirui', projection: { type: 'anamorphic', squeeze: 1.33 } }],
  ['Canon FD50mm f/1.2L', { brand: 'Canon', kind: 'prime' }],
  ['Taylor, Taylor and Hobson Cooke Speed Panchro 50mm f/2', { brand: 'Cooke', line: 'Speed Panchro', use: 'cinema' }],
  ['Tokina AT-X 11-16mm f/2.8', { brand: 'Tokina', kind: 'zoom', focalRangeMm: [11, 16] }],
  ['Samyang AF 85mm F1.4 EF', { brand: 'Samyang' }],
  ['7Artisans 25mm f/1.8', { brand: '7Artisans' }],
  ['Laowa 15mm f2 Zero-D', { brand: 'Laowa' }],
];

for (const [title, expected] of TITLE_CASES) {
  test(`title parsing: "${title}"`, () => {
    const tags = tagsForTitle(title);
    for (const [key, value] of Object.entries(expected)) {
      assert.deepEqual(tags[key], value, `${key} of "${title}"`);
    }
  });
}

test('specialty: macro, fisheye, teleconverter, and soft focus are each read from the title', () => {
  assert.ok(tagsForTitle('Ricoh smc Pentax 6x7 Macro 100mm f4.0').specialty.includes('macro'));
  assert.ok(tagsForTitle('TH Swiss Irix 150mm f/2.8 Macro').specialty.includes('macro'));
  assert.ok(tagsForTitle('Fisheye-Nikkor 6mm f/2.8').specialty.includes('fisheye'));
  assert.ok(tagsForTitle('Nikon TC-E3ED with Main Lens (JP 2001-174702, Example 1)').specialty.includes('teleconverter'));
  assert.ok(tagsForTitle('Minolta MD 85mm f/2.8 Varisoft Rokkor').specialty.includes('soft-focus'));
});

test('a title with no T stop, cine word, or known cine line tags as photo', () => {
  assert.equal(tagsForTitle('Sigma 50mm F1.4 DG HSM Art').use, 'photo');
});

test('a T stop in the title tags cinema and carries tStop', () => {
  const tags = tagsForTitle('ARRI/Zeiss Master Prime 50mm T1.3');
  assert.equal(tags.use, 'cinema');
  assert.equal(tags.aperture.tStop, 1.3);
});

test('format: a keyword in free text wins over the image height table', () => {
  const rig = { ...defaultRig(), meta: { format: 'Super 35, Image height 21.6 mm' } };
  assert.equal(deriveTags(rig, 'Some Lens 35mm f/2').format, 'super35');
});

test('format: a cinema "large format" (LPL mount) is full frame, not photographic large format', () => {
  const rig = { ...defaultRig(), meta: { format: 'Large Format (LPL mount)' } };
  assert.equal(deriveTags(rig, 'Some Lens 50mm T1.8').format, 'fullframe');
});

test('format from image height alone, with no keyword: nominal diagonals land in their band', () => {
  const table = [
    ['Image height 15.86 mm', '1inch'],
    ['Image height 21.63 mm', 'mft'],
    ['Image height 27.5 mm', 'apsc'],
    ['Image height 31.1 mm', 'super35'],
    ['Image height 43.2 mm', 'fullframe'],
  ];
  for (const [format, expected] of table) {
    const rig = { ...defaultRig(), meta: { format } };
    assert.equal(deriveTags(rig, 'Unnamed Lens 50mm f/2').format, expected, format);
  }
});

test('era and coatingEra are decade buckets and a year based suggestion', () => {
  const rig = { ...defaultRig(), meta: { year: 1931 } };
  const tags = deriveTags(rig, 'Sonnar 50mm f/2');
  assert.equal(tags.era, '1930s');
  assert.equal(tags.coatingEra, 'uncoated');
  const rig2 = { ...defaultRig(), meta: { year: 1951 } };
  assert.equal(deriveTags(rig2, 'Biogon 21mm f/4.5').coatingEra, 'single');
  const rig3 = { ...defaultRig(), meta: { year: 1890 } };
  assert.equal(deriveTags(rig3, 'Old Lens').era, 'pre-1930');
});

test('structure counts: the Master Prime rig has twelve elements, one asphere, one cemented group', () => {
  const rig = readJSON('lenses/masterprime-2004.50mm.json');
  const tags = deriveTags(rig, rig.name);
  assert.equal(tags.structure.elements, 12);
  assert.equal(tags.structure.aspheres, 1);
  assert.equal(tags.structure.cylinders, 0);
  assert.equal(tags.structure.cementedGroups, 1);
});

test('structure counts: the Sirui anamorphic rig has five cylinder surfaces and four cemented groups', () => {
  const rig = readJSON('lenses/sirui-2019.35mm.json');
  const tags = deriveTags(rig, rig.name);
  assert.equal(tags.structure.cylinders, 5);
  assert.equal(tags.structure.cementedGroups, 4);
  assert.equal(tags.projection.type, 'anamorphic');
  near_(tags.projection.squeeze, 1.33);
});

function near_(actual, expected) {
  assert.ok(Math.abs(actual - expected) < 1e-9, `${actual} != ${expected}`);
}

test('alsoCinema: a Sigma Art DG HSM 50mm prime is also tagged as Sigma Cine FF High Speed', () => {
  const tags = tagsForTitle('Sigma 50mm F1.4 DG HSM Art');
  assert.deepEqual(tags.alsoCinema, ['Sigma Cine FF High Speed']);
});

test('alsoCinema: a Sigma Art DG HSM zoom is not tagged, even at a matching focal length', () => {
  const tags = tagsForTitle('Sigma 24-70mm F2.8 DG HSM Art');
  assert.equal(tags.alsoCinema, undefined);
});

test('a hand made rig normalizes and traces before tags are derived: deriveTags accepts a raw, un-normalized rig', () => {
  const raw = readJSON('lenses/biogon-1951.21mm.json');
  const tags = deriveTags(raw, raw.name);
  assert.ok(Number.isFinite(tags.focalMm));
  assert.equal(normalizeRig(raw).lens.surfaces.length > 0, true);
});

test('tags.basis records prescription, title, and meta provenance', () => {
  const rig = readJSON('lenses/zuiko-1976.50mm.json');
  const tags = deriveTags(rig, rig.name);
  assert.equal(tags.basis.structure, 'prescription');
  assert.equal(tags.basis.brand, 'title');
  assert.equal(tags.basis.year, 'meta');
});

test('yearFromPatent reads the year from US, JP, WO, and CN identifiers', async () => {
  const { yearFromPatent } = await import('../core/tags.js');
  assert.equal(yearFromPatent('US 3,883,229'), 1975);
  assert.equal(yearFromPatent('US 1,955,591'), 1934);
  assert.equal(yearFromPatent('US20190094496'), 2019);
  assert.equal(yearFromPatent('JP 2014-048488 A'), 2014);
  assert.equal(yearFromPatent('WO2016-136352'), 2016);
  assert.equal(yearFromPatent('CN 105807400 A'), 2016);
  assert.equal(yearFromPatent('US 2001/0006433'), 2001);
  assert.equal(yearFromPatent('WO 2014/007298'), 2014);
  assert.equal(yearFromPatent('KR 10-2014-0184971'), 2014);
  assert.equal(yearFromPatent('CH 479879 A'), undefined);
  assert.equal(yearFromPatent('US 4,490,854'), 1984);
  assert.equal(yearFromPatent('US 4,490,855'), 1985);
  assert.equal(yearFromPatent('US 8,925,111'), 2014);
  assert.equal(yearFromPatent('US 8,925,112'), 2015);
  assert.equal(yearFromPatent('US 12,185,647'), 2024);
  assert.equal(yearFromPatent('US 12,185,648'), 2025);
  assert.equal(yearFromPatent('US 12,514,139'), 2026);
});
