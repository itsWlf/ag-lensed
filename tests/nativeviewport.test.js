// host/web/io/native.js createNativeViewport against a stubbed Tauri bridge and a stubbed fetch: the frame requests the native viewport sends while a long frame is in flight.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { keepGlobals } from './fakedom.js';

const { createNativeViewport } = await import('../host/web/io/native.js');

const VIEW = { exposure: 0, layerGains: { primary: 1, ghost: 1 }, isolate: null, width: 64, height: 36, draft: false, display: 'rolloff' };

// A promise with its resolve function.
function deferred() {
  let resolve;
  const promise = new Promise((r) => { resolve = r; });
  return { promise, resolve };
}

// A frame's bytes as ViewFrame::to_bytes writes them: the 32 byte header and 1 by 1 RGBA8 pixels.
function frameBytes() {
  const b = new ArrayBuffer(36);
  const v = new DataView(b);
  v.setUint32(0, 0x31464756, true);
  v.setUint32(4, 1, true);
  v.setUint32(8, 1, true);
  return new Uint8Array(b);
}

// Runs fn with a native viewport inside a stubbed shell whose frame server URL is `frameUrl`; invoke(name, args) answers the commands.
async function inShell(frameUrl, invoke, fetchStub, fn) {
  const restore = keepGlobals(['window', 'fetch']);
  globalThis.window = {
    __TAURI__: {
      core: {
        invoke: async (name, args) => (name === 'lensed_view_begin' ? { engine: 'test', frameUrl, progressUrl: null } : invoke(name, args)),
      },
      event: { listen: async () => () => {} },
    },
  };
  globalThis.fetch = fetchStub;
  try {
    const native = createNativeViewport();
    await native.begin();
    await fn(native);
  } finally {
    restore();
  }
}

test('frames posted to the frame server carry the session and the next frame number', async () => {
  const posts = [];
  const fetchStub = async (url, init) => {
    posts.push(JSON.parse(init.body));
    return new Response(frameBytes(), { status: 200 });
  };
  await inShell('http://127.0.0.1:1/frame/t', async () => null, fetchStub, async (native) => {
    await (await native.frame(VIEW, { rig: {} })).arrived;
    await (await native.frame(VIEW)).arrived;
    assert.deepEqual(posts.map((p) => p.seq), [1, 2]);
    assert.equal(posts[0].session, posts[1].session);
    assert.equal(posts[1].scene, null);
  });
});

test('a canceled frame from the frame server arrives as null', async () => {
  await inShell('http://127.0.0.1:1/frame/t', async () => null, async () => new Response('canceled', { status: 409 }), async (native) => {
    assert.equal(await (await native.frame(VIEW, { rig: {} })).arrived, null);
  });
});

test('without the frame server a scene change is sent at once and a frame overtaken while it waits is not drawn', async () => {
  const calls = [];
  const first = deferred();
  const invoke = async (name, args) => {
    calls.push(name);
    if (name === 'lensed_view_frame') {
      // The first frame runs until the test lets it end, as a long depth of field frame does; the shell answers a canceled frame with the code "canceled".
      if (calls.filter((c) => c === 'lensed_view_frame').length === 1) {
        await first.promise;
        throw Object.assign(new Error('frame canceled'), { code: 'canceled' });
      }
      return frameBytes();
    }
    return null;
  };
  await inShell(null, invoke, async () => assert.fail('no fetch without the frame server'), async (native) => {
    const a = native.frame(VIEW, { rig: { a: 1 } });
    await new Promise((r) => setTimeout(r, 10));
    const b = native.frame({ ...VIEW, exposure: 1 }, { rig: { b: 1 } });
    const c = native.frame({ ...VIEW, exposure: 2 }, { rig: { c: 1 } });
    await new Promise((r) => setTimeout(r, 10));
    // Both scene changes went out while the first frame was in flight, which cancels it in the shell.
    assert.deepEqual(calls, ['lensed_view_scene', 'lensed_view_frame', 'lensed_view_scene', 'lensed_view_scene']);
    first.resolve();
    assert.equal(await (await a).arrived, null, 'the canceled frame arrives as null');
    assert.equal(await (await b).arrived, null, 'the frame overtaken while it waited is not drawn');
    const drawn = await (await c).arrived;
    assert.deepEqual([drawn.width, drawn.height], [1, 1]);
    assert.equal(calls.filter((x) => x === 'lensed_view_frame').length, 2, 'only the first and the newest frame are drawn');
  });
});
