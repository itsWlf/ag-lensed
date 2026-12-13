import { test } from 'node:test';
import assert from 'node:assert/strict';
import { enumerateGhosts, ghostPath, ghostGroups, ghostIrisBlur, lodGridSize, remapGhostOverrides } from '../core/ghosts.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { layoutSurfaces } from '../core/prescription.js';
import { readJSON } from './fixtures/helpers.js';

test('enumerateGhosts returns N (N - 1) / 2 lens ghosts and excludes the stop', () => {
  for (const rig of [readJSON('lenses/dgauss.50mm.json'), defaultRig()]) {
    const lens = normalizeRig(rig).lens;
    const stop = lens.surfaces.findIndex((s) => s.type === 'stop');
    const n = lens.surfaces.filter((s) => s.type !== 'stop').length;
    const ghosts = enumerateGhosts(lens).filter((g) => !g.id.startsWith('s-'));
    assert.equal(ghosts.length, (n * (n - 1)) / 2);
    const ids = new Set();
    for (const g of ghosts) {
      const [j, i] = g.reflectAt;
      assert.ok(i < j);
      assert.notEqual(i, stop);
      assert.notEqual(j, stop);
      assert.equal(g.id, `${i}-${j}`);
      ids.add(g.id);
    }
    assert.equal(ids.size, ghosts.length);
  }
});

test('the double Gauss has 45 lens ghosts and 10 sensor reflection ghosts', () => {
  const ghosts = enumerateGhosts(normalizeRig(readJSON('lenses/dgauss.50mm.json')).lens);
  assert.equal(ghosts.length, 55);
  assert.equal(ghosts.filter((g) => g.id.startsWith('s-')).length, 10);
});

test('a lens without a sensor plane has no sensor reflection ghosts', () => {
  const lens = layoutSurfaces(defaultRig().lens.surfaces);
  assert.equal(enumerateGhosts({ surfaces: lens }).filter((g) => g.id.startsWith('s-')).length, 0);
});

test('ghostPath parses ids', () => {
  assert.deepEqual(ghostPath('3-7'), { reflectAt: [7, 3] });
  assert.throws(() => ghostPath('7-3'));
  assert.throws(() => ghostPath('a-b'));
  const lens = normalizeRig(readJSON('lenses/dgauss.50mm.json')).lens;
  assert.deepEqual(ghostPath('s-4', lens), { reflectAt: [11, 4] });
  assert.throws(() => ghostPath('s-4'), /needs the lens/);
});

test('cavity ghosts: anamorphic surface pairs bounce two and three times when maxReflections allows', async () => {
  const { enumerateGhosts, ghostPath, isAnamorphicSurface } = await import('../core/ghosts.js');
  const { encounterSequence } = await import('../core/trace.js');
  const { normalizeRig } = await import('../core/rig.js');
  const rig = normalizeRig(readJSON('lenses/sirui-2019.35mm.json'));
  const lens = rig.lens;
  const anamorphic = lens.surfaces.map((s, k) => (isAnamorphicSurface(s) && s.type !== 'stop' ? k : -1)).filter((k) => k >= 0);
  const pairs = (anamorphic.length * (anamorphic.length - 1)) / 2;
  const two = enumerateGhosts(lens, 2);
  const four = enumerateGhosts(lens, 4);
  const six = enumerateGhosts(lens, 6);
  assert.equal(four.length - two.length, pairs);
  assert.equal(six.length - two.length, 2 * pairs);
  const cavity = four.find((g) => /x2$/.test(g.id));
  const [i, j] = cavity.id.replace('x2', '').split('-').map(Number);
  assert.deepEqual(cavity.reflectAt, [j, i, j, i]);
  assert.deepEqual(ghostPath(cavity.id).reflectAt, cavity.reflectAt);
  const seq = encounterSequence(lens, cavity);
  assert.equal(seq.filter((e) => e.reflect).length, 4);
  // The ray ends at the last surface traveling forward, after visiting j, i, j, i in that order.
  assert.deepEqual(seq.filter((e) => e.reflect).map((e) => e.surface), [j, i, j, i]);
  assert.equal(seq.at(-1).surface, lens.surfaces.length - 1);
  assert.equal(seq.at(-1).forward, true);
});

test('cavity ghosts: a lens without anamorphic surfaces gains none', async () => {
  const { enumerateGhosts } = await import('../core/ghosts.js');
  const { normalizeRig } = await import('../core/rig.js');
  const lens = normalizeRig(readJSON('lenses/masterprime-2004.50mm.json')).lens;
  assert.equal(enumerateGhosts(lens, 6).length, enumerateGhosts(lens, 2).length);
});

test('ghostGroups groups lens ghosts by front surface in order and sensor ghosts last', () => {
  const lens = { surfaces: [{ type: 'sphere' }, { type: 'sphere' }, { type: 'flat' }, { type: 'cylinder' }] };
  const groups = ghostGroups(['2-3', '0-1', 's-1', '0-3', '0-3x2', 's-0'], lens);
  assert.deepEqual(groups.map((g) => [g.key, g.label, g.ids]), [
    ['surface-0', 'surface 0 (sphere)', ['0-1', '0-3', '0-3x2']],
    ['surface-2', 'surface 2 (flat)', ['2-3']],
    ['sensor', 'sensor reflections', ['s-1', 's-0']],
  ]);
  assert.deepEqual(ghostGroups([]), []);
});

test('ghostIrisBlur: a plate ghost in front of the stop images the stop at the stop itself', () => {
  // A plane parallel plate ahead of the stop: the ghost between its faces crosses the stop once, after both reflections, and no surface follows, so L is the stop to sensor distance and the radius the stop's own.
  const rig = normalizeRig({ lensed: 1, name: 'plate', lens: { surfaces: [
    { type: 'flat', radius: 0, thickness: 5, glass: 'N-BK7', semiDiameter: 60, coating: { type: 'none' } },
    { type: 'flat', radius: 0, thickness: 10, glass: 'air', semiDiameter: 60, coating: { type: 'none' } },
    { type: 'stop', radius: 0, thickness: 20, glass: 'air', semiDiameter: 10 }] }, sensor: { z: 50 } });
  const blur = ghostIrisBlur(rig.lens, { reflectAt: [1, 0] }, 550);
  const want = Math.sqrt(550e-6 * 35) / 10;
  assert.ok(Math.abs(blur - want) < 1e-12, `${blur} vs ${want}`);
  assert.equal(ghostIrisBlur(rig.lens, null, 550), 0);
});

test('ghostIrisBlur: every double Gauss ghost lies in (0, 1] and the direct path at 0', () => {
  const rig = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  for (const g of enumerateGhosts(rig.lens, rig.ghosts.maxReflections)) {
    const b = ghostIrisBlur(rig.lens, g, 550);
    assert.ok(b > 0 && b <= 1, `${g.id ?? JSON.stringify(g.reflectAt)}: ${b}`);
  }
  assert.equal(ghostIrisBlur(rig.lens, null, 550), 0);
});

test('lodGridSize halves the cells per side down to the extent the cell allowance asks for', () => {
  // 1000 pixels at 4 per cell need 250 cells: the full 127 stay. 100 pixels need 25: 127, 64, 32 (16 would be too few), so 33. 3 pixels need one cell: 2.
  assert.equal(lodGridSize(128, 1000, 4), 128);
  assert.equal(lodGridSize(128, 100, 4), 33);
  assert.equal(lodGridSize(128, 3, 4), 2);
  assert.equal(lodGridSize(128, 100, 0), 128);
  assert.equal(lodGridSize(32, 60, 4), 17);
});

test('remapGhostOverrides carries overrides across a surface or wall edit and drops the ids that vanish', () => {
  const overrides = { '1-4': { gain: 2 }, '2-3x2': { enabled: false }, 's-3': { tint: [1, 0, 0] }, 'f-1': { gain: 0.5 }, 'w-0': { gain: 3 }, 'w-2': { enabled: false } };
  // A surface inserted at 2 moves every index from 2 up.
  assert.deepEqual(remapGhostOverrides(overrides, { surface: (k) => (k >= 2 ? k + 1 : k) }), { '1-5': { gain: 2 }, '3-4x2': { enabled: false }, 's-4': { tint: [1, 0, 0] }, 'f-1': { gain: 0.5 }, 'w-0': { gain: 3 }, 'w-2': { enabled: false } });
  // Surface 3 removed: the ids that name it go, the rest move down.
  assert.deepEqual(remapGhostOverrides(overrides, { surface: (k) => (k === 3 ? null : k > 3 ? k - 1 : k) }), { '1-3': { gain: 2 }, 'f-1': { gain: 0.5 }, 'w-0': { gain: 3 }, 'w-2': { enabled: false } });
  // Surfaces 1 and 4 swapped: the pair keeps the smaller index first.
  assert.deepEqual(Object.keys(remapGhostOverrides({ '1-2': {}, '1-4': {} }, { surface: (k) => (k === 1 ? 4 : k === 4 ? 1 : k) })), ['2-4', '1-4']);
  // Wall 1 removed: w-2 becomes w-1.
  assert.deepEqual(remapGhostOverrides({ 'w-0': { gain: 3 }, 'w-1': { gain: 4 }, 'w-2': { enabled: false } }, { wall: (n) => (n === 1 ? null : n > 1 ? n - 1 : n) }), { 'w-0': { gain: 3 }, 'w-1': { enabled: false } });
  // With the edited lens's ghost list, ids it does not have are dropped.
  assert.deepEqual(remapGhostOverrides(overrides, { ghosts: ['1-4', 'w-0'] }), { '1-4': { gain: 2 }, 'w-0': { gain: 3 } });
});
