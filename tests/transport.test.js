// host/web/io/transport.js against a stubbed fetch and a stubbed Tauri bridge: in a browser every request is the fetch call itself, and in the shell JSON requests go through the lensed_api command while binary ones stay on HTTP.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { keepGlobals } from './fakedom.js';

const { transport, PYTHON_HEADER } = await import('../host/web/io/transport.js');
const { sidecar } = await import('../host/web/io/sidecar.js');
const { pickPath } = await import('../host/web/io/files.js');
const { OPEN_TYPES } = await import('../host/web/panes/sourcesInput.js');

function json(value, status = 200, headers = {}) {
  return new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json', ...headers } });
}

// Runs fn inside a stubbed shell whose lensed_api command answers with `answer(args)`; returns the calls made to the command and to fetch.
async function inShell(answer, fn) {
  const calls = { command: [], fetch: [], dialog: [] };
  const restore = keepGlobals(['window', 'fetch']);
  globalThis.window = {
    __TAURI__: {
      core: {
        invoke: async (name, args) => {
          if (name === 'plugin:dialog|open') {
            // The shell's dialog refuses null in place of a list of filters.
            assert.notEqual(args.options.filters, null);
            calls.dialog.push(args.options);
            return 'D:/plates/shot.0001.exr';
          }
          assert.equal(name, 'lensed_api');
          calls.command.push(args);
          return answer(args);
        },
      },
      event: { listen: async () => () => {} },
    },
  };
  globalThis.fetch = async (url, init) => {
    calls.fetch.push({ url, init });
    return url === '/api/health' ? json({ ok: true, channelPresets: ['arnold', 'generic'], colorspaces: [{ id: 'logc3_awg3', label: 'ARRI LogC3 Wide Gamut 3' }], colorspaceNotes: [] }) : new Response(new Uint8Array([1, 2, 3]));
  };
  try {
    await fn(calls);
  } finally {
    restore();
  }
  return calls;
}

test('in a browser a request is the fetch call with the same arguments', async () => {
  const seen = [];
  const previous = globalThis.fetch;
  const answer = json({ ok: true });
  globalThis.fetch = async (...args) => {
    seen.push(args);
    return answer;
  };
  try {
    assert.equal(transport.kind, 'http');
    const init = { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{"path":"a.exr"}' };
    assert.equal(await transport.request('/api/exr/emitters', init), answer);
    assert.equal(await transport.request('/api/startup'), answer);
    assert.deepEqual(seen, [['/api/exr/emitters', init], ['/api/startup', {}]]);
    assert.equal(transport.nativeBrowse('exr'), null);
    assert.equal(transport.url('/api/lenses/thumb?hash=a&v=v3'), '/api/lenses/thumb?hash=a&v=v3');
    assert.equal(typeof transport.onStatus(() => {}), 'function');
  } finally {
    globalThis.fetch = previous;
  }
});

test('in the shell a JSON request goes through the command and answers as a Response', async () => {
  const calls = await inShell((args) => (args.target === '/api/startup' ? { status: 404, body: { error: 'no startup scene' }, python: null } : { status: 200, body: { frames: [1, 2] }, python: null }), async () => {
    assert.equal(transport.kind, 'native');
    const res = await transport.request('/api/sequence?path=' + encodeURIComponent('D:/a b/p.0001.exr'));
    assert.equal(res.ok, true);
    assert.equal(res.headers.get(PYTHON_HEADER), null);
    assert.deepEqual(await res.json(), { frames: [1, 2] });
    const missing = await transport.request('/api/startup', { cache: 'no-store' });
    assert.equal(missing.status, 404);
    assert.deepEqual(await missing.json(), { error: 'no startup scene' });
    await transport.request('/api/link/write', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ path: 'x', scene: { a: 1 } }) });
  });
  assert.deepEqual(calls.command, [
    { method: 'GET', target: '/api/sequence?path=D%3A%2Fa%20b%2Fp.0001.exr', body: null },
    { method: 'GET', target: '/api/startup', body: null },
    { method: 'POST', target: '/api/link/write', body: { path: 'x', scene: { a: 1 } } },
  ]);
  assert.equal(calls.fetch.length, 0);
});

test('in the shell binary bodies, binary answers, and static files stay on HTTP', async () => {
  const calls = await inShell(() => assert.fail('the command was called'), async () => {
    await transport.request('/api/exr/preview', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
    await transport.request('/api/exr/write?path=a.exr', { method: 'POST', body: new Blob([new Uint8Array(4)]) });
    await transport.request('/api/upload', { method: 'POST', body: new Blob(['x']) });
    await transport.request('/api/video/frame?path=a.mov&frame=0');
    await transport.request('/api/link/view?path=a');
    await transport.request('/lenses/dgauss.json');
    await transport.request('/api/lenses/thumb?hash=a&v=v3');
    await transport.request('/api/lenses/file?ref=pack%3Aa.b-c%2Fx.json');
    await transport.request('/api/packs/install', { method: 'POST', body: new Uint8Array(4) });
  });
  assert.deepEqual(calls.fetch.map((c) => c.url), ['/api/exr/preview', '/api/exr/write?path=a.exr', '/api/upload', '/api/video/frame?path=a.mov&frame=0', '/api/link/view?path=a', '/lenses/dgauss.json', '/api/lenses/thumb?hash=a&v=v3', '/api/lenses/file?ref=pack%3Aa.b-c%2Fx.json', '/api/packs/install']);
});

test('in the shell an aborted request rejects as fetch does', async () => {
  await inShell(() => new Promise(() => {}), async () => {
    const ctrl = new AbortController();
    const pending = transport.request('/api/lenses', { signal: ctrl.signal });
    ctrl.abort();
    await assert.rejects(pending, { name: 'AbortError' });
    await assert.rejects(transport.request('/api/lenses', { signal: ctrl.signal }), { name: 'AbortError' });
  });
});

test('the sidecar client reads its lists again once the shell has started Python', async () => {
  Object.assign(sidecar, { channelPresets: ['generic'], colorspaces: [], colorspaceNotes: [] });
  const calls = await inShell((args) => (args.target === '/api/health'
    ? { status: 200, body: { ok: true, channelPresets: ['arnold', 'generic'], colorspaces: [{ id: 'logc3_awg3', label: 'ARRI LogC3 Wide Gamut 3' }], colorspaceNotes: [] }, python: null }
    : { status: 200, body: { video: true, frames: [0, 1] }, python: 1 }), async () => {
    const found = await sidecar.sequence('D:/clips/a.mov');
    assert.equal(found.video, true);
    assert.deepEqual(sidecar.colorspaces, [{ id: 'logc3_awg3', label: 'ARRI LogC3 Wide Gamut 3' }]);
    assert.deepEqual(sidecar.channelPresets, ['arnold', 'generic']);
    await sidecar.sequence('D:/clips/a.mov');
    assert.equal(await sidecar.browse('source'), 'D:/plates/shot.0001.exr');
    assert.equal(await sidecar.browse('exr'), 'D:/plates/shot.0001.exr');
    assert.equal(await pickPath('Images, video, and USD', OPEN_TYPES), 'D:/plates/shot.0001.exr');
  });
  // The lists are asked for once per start of Python.
  assert.deepEqual(calls.command.map((c) => c.target), ['/api/sequence?path=D%3A%2Fclips%2Fa.mov', '/api/health', '/api/sequence?path=D%3A%2Fclips%2Fa.mov']);
  assert.equal(calls.dialog.length, 3);
  // The Open button's dialog lists plates, videos, and USD stages.
  for (const type of ['exr', 'png', 'dpx', 'mov', 'usda']) assert.ok(calls.dialog[2].filters[0].extensions.includes(type), type);
  assert.equal(calls.dialog[0].defaultPath, undefined);
  assert.equal(calls.dialog[1].defaultPath, 'D:/plates');
});
