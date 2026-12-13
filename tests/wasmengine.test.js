// The waiting rules of the engine wrapper (host/web/gpu/wasmEngine.js) without a GPU: a fake pack Worker answers as the test tells it.
// Each test imports the wrapper afresh, so the module load it caches belongs to that test alone.

import { test as nodeTest } from 'node:test';
import { keepGlobals } from './fakedom.js';
import assert from 'node:assert/strict';

// Every test puts back the globals it sets (fetch, Worker), since tests/index.js runs every test file in one process.
const test = (name, fn) => nodeTest(name, async (t) => {
  const restore = keepGlobals(['fetch', 'Worker']);
  try {
    return await fn(t);
  } finally {
    restore();
  }
});

let fresh = 0;

// A Worker that records what it is sent and answers nothing on its own; the test posts answers with reply().
class FakeWorker {
  static last = null;

  constructor() {
    this.sent = [];
    this.terminated = false;
    this.onmessage = null;
    this.onerror = null;
    FakeWorker.last = this;
  }

  postMessage(message) {
    this.sent.push(message);
  }

  terminate() {
    this.terminated = true;
  }

  reply(data) {
    if (!this.terminated && this.onmessage) this.onmessage({ data });
  }
}

const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));

// The outcome of a promise within `ms`: "resolved", the rejection message, or "pending".
async function within(promise, ms) {
  return Promise.race([promise.then(() => 'resolved', (err) => err.message), tick(ms).then(() => 'pending')]);
}

// The wrapper imported afresh with the fake Worker; the module's fetch fails with `fails`, else it never answers, so the engine never starts and the Worker is the only party that answers.
async function wrapper(fails) {
  globalThis.Worker = FakeWorker;
  globalThis.fetch = fails
    ? async () => {
      throw new Error('no network in this test');
    }
    : () => new Promise(() => {});
  fresh += 1;
  return import(`../host/web/gpu/wasmEngine.js?test=${fresh}`);
}

test('a module that does not load rejects settled and applied instead of leaving them pending', async () => {
  const { createEngine } = await wrapper(true);
  const engine = createEngine(null);
  engine.ready.catch(() => {});
  engine.setScene({ rig: { name: 'any' } });
  const [settled, applied] = await Promise.all([within(engine.settled(), 2000), within(engine.applied(), 2000)]);
  assert.match(settled, /did not load/);
  assert.match(applied, /did not load/);
  assert.equal(FakeWorker.last.terminated, true);
  engine.dispose();
});

test('settled and applied resolve after dispose, also when called later', async () => {
  const { createEngine } = await wrapper(false);
  const engine = createEngine(null);
  engine.ready.catch(() => {});
  engine.setScene({ rig: { name: 'any' } });
  await tick();
  const waiting = engine.settled();
  engine.dispose();
  assert.equal(await within(waiting, 1000), 'resolved');
  assert.equal(await within(engine.settled(), 1000), 'resolved');
  assert.equal(await within(engine.applied(), 1000), 'resolved');
});

test('a Worker that stops answering rejects settled after the silence the engine allows', async () => {
  const { createEngine } = await wrapper(false);
  const engine = createEngine(null);
  engine.ready.catch(() => {});
  await engine.debugFault('timeouts');
  engine.setScene({ rig: { name: 'any' } });
  const t0 = performance.now();
  const outcome = await within(engine.settled(), 5000);
  assert.match(outcome, /no answer/);
  assert.ok(performance.now() - t0 >= 1400, 'it waited for the silence it allows');
  engine.dispose();
});

test('a refined pack that failed rejects settled called after it, as it rejected the waiters', async () => {
  const { createEngine } = await wrapper(false);
  const engine = createEngine(null);
  engine.ready.catch(() => {});
  engine.onError = () => {};
  engine.setScene({ rig: { name: 'any' } });
  await tick();
  const worker = FakeWorker.last;
  assert.ok(worker.sent.some((m) => m.type === 'pack'), 'the scene was sent');
  worker.reply({ type: 'packed', refine: false, pack: 1, bytes: null });
  assert.equal(await within(engine.settled(), 1000), 'resolved');
  worker.reply({ type: 'error', refine: true, message: 'a refined pack failed' });
  assert.equal(await within(engine.settled(), 1000), 'a refined pack failed');
  // The next scene change clears it.
  engine.setScene({ emitters: [] });
  await tick();
  worker.reply({ type: 'packed', refine: false, pack: 2, bytes: null });
  assert.equal(await within(engine.settled(), 1000), 'resolved');
  engine.dispose();
});

test('an engine that fails to start says so: ready rejects, render throws, stats and onError carry the error', async () => {
  const { createEngine } = await wrapper(true);
  const engine = createEngine(null);
  const errors = [];
  engine.onError = (err) => errors.push(err.message);
  const outcome = await within(engine.ready, 2000);
  assert.match(outcome, /^the engine did not start: .*no network in this test/);
  assert.throws(() => engine.render({}), /the engine did not start/);
  assert.match(engine.stats.error, /the engine did not start/);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /the engine did not start/);
  engine.dispose();
});

test('an engine that starts has no error in its stats', async () => {
  const { createEngine } = await wrapper(false);
  const engine = createEngine(null);
  engine.ready.catch(() => {});
  assert.equal(engine.stats.error, null);
  assert.doesNotThrow(() => engine.render({}));
  engine.dispose();
});
