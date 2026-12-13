// USD light occlusion in the rig and in the body of POST /api/usd/emitters (host/web/io/sidecar.js usdEmittersBody): sources.usd.occlusion and sources.usd.occlusionIgnore.

import test from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { normalizeScene } from '../core/scene.js';
import { usdEmittersBody } from '../host/web/io/sidecar.js';

test('a rig has occlusion on and nothing ignored by default, as the Nuke node', () => {
  const usd = defaultRig().sources.usd;
  assert.equal(usd.occlusion, true);
  assert.equal(usd.occlusionIgnore, '');
  const { occlusion, occlusionIgnore, ...older } = usd;
  const rig = normalizeRig({ ...defaultRig(), sources: { ...defaultRig().sources, usd: older } });
  assert.deepEqual([rig.sources.usd.occlusion, rig.sources.usd.occlusionIgnore], [true, '']);
});

test('occlusion must be a boolean and occlusionIgnore a string', () => {
  const rig = defaultRig();
  rig.sources.usd.occlusion = 'on';
  rig.sources.usd.occlusionIgnore = ['*glass*'];
  const { errors } = validateRig(rig);
  assert.ok(errors.includes('sources.usd.occlusion: must be a boolean'));
  assert.ok(errors.includes('sources.usd.occlusionIgnore: must be a string'));
});

test('the emitters body carries the rig occlusion settings with the other options', () => {
  const rig = defaultRig();
  assert.deepEqual(usdEmittersBody('stage.usda', rig, null), { path: 'stage.usda', rig, cameraPrim: null, occlusion: true, occlusionIgnore: '' });
  rig.sources.usd.occlusion = false;
  rig.sources.usd.occlusionIgnore = '*glass* /geo/wall';
  const body = usdEmittersBody('stage.usda', rig, '/cam', { lights: { '/key': { enabled: false } }, includeDome: true, time: 12 });
  assert.deepEqual(body, { path: 'stage.usda', rig, cameraPrim: '/cam', lights: { '/key': { enabled: false } }, includeDome: true, time: 12, occlusion: false, occlusionIgnore: '*glass* /geo/wall' });
});

test('a scene file keeps the occlusion settings of its rig', () => {
  const rig = defaultRig();
  rig.sources.usd.occlusion = false;
  rig.sources.usd.occlusionIgnore = '*/glass*';
  const scene = normalizeScene({ lensed: 1, kind: 'scene', rig });
  assert.equal(scene.rig.sources.usd.occlusion, false);
  assert.equal(scene.rig.sources.usd.occlusionIgnore, '*/glass*');
  const back = normalizeScene(JSON.parse(JSON.stringify(scene)));
  assert.deepEqual([back.rig.sources.usd.occlusion, back.rig.sources.usd.occlusionIgnore], [false, '*/glass*']);
});
