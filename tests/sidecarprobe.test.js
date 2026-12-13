// Startup probe of host/web/io/sidecar.js against a stubbed fetch: a sidecar that answers late, a static copy with no API, and no server.

import { test as nodeTest } from 'node:test';
import { keepGlobals } from './fakedom.js';
import assert from 'node:assert/strict';

// Every test puts back the globals it sets (fetch), since tests/index.js runs every test file in one process.
const test = (name, fn) => nodeTest(name, async (t) => {
  const restore = keepGlobals(['fetch']);
  try {
    return await fn(t);
  } finally {
    restore();
  }
});

const { sidecar } = await import('../host/web/io/sidecar.js');

function reset() {
  Object.assign(sidecar, { server: false, available: false, staticLibrary: false, healthError: null });
}

function json(value, status = 200) {
  return new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json' } });
}

test('probe waits for a sidecar whose first health request fails', async () => {
  reset();
  let healthCalls = 0;
  globalThis.fetch = async (url) => {
    if (url === '/api/health') {
      healthCalls++;
      if (healthCalls === 1) throw new TypeError('Failed to fetch');
      return json({ ok: true, channelPresets: ['generic'], colorspaces: [], colorspaceNotes: [] });
    }
    if (url === '/api/lenses') return json({ lenses: [{ name: 'a.json', path: 'lenses/a.json', kind: 'rig' }] });
    return json({ error: 'not found' }, 404);
  };
  const probe = await sidecar.probe();
  assert.equal(healthCalls, 2);
  assert.equal(probe.sidecar, true);
  assert.equal(probe.lenses.length, 1);
  assert.equal(sidecar.server, true);
  assert.deepEqual(sidecar.channelPresets, ['generic']);
});

test('probe falls back to the static listing at once when the server has no API', async () => {
  reset();
  let healthCalls = 0;
  globalThis.fetch = async (url) => {
    if (url === '/api/health') {
      healthCalls++;
      return new Response('not found', { status: 404 });
    }
    if (url === '/lenses/.thumbs/index.json') return json({ lenses: [{ name: 'b.json', path: 'lenses/b.json' }] });
    return new Response('not found', { status: 404 });
  };
  const probe = await sidecar.probe();
  assert.equal(healthCalls, 1);
  assert.equal(probe.sidecar, false);
  assert.equal(sidecar.staticLibrary, true);
  assert.equal(probe.lenses.length, 1);
});

test('probe keeps the sidecar on when the lens listing fails', async () => {
  reset();
  globalThis.fetch = async (url) => {
    if (url === '/api/health') return json({ ok: true });
    return json({ error: 'listing failed' }, 500);
  };
  const probe = await sidecar.probe();
  assert.equal(probe.sidecar, true);
  assert.deepEqual(probe.lenses, []);
  assert.match(sidecar.healthError, /listing failed/);
});
