// Runs tools/smoke.mjs (the app page loaded headlessly, failing on any page exception or console error) as a child process and asserts it exits 0.
// The Node suite never imports the browser only modules, so this is the check that each of them loads.
// Skips, with a visible message, when LENSED_SKIP_GPU is set or when no browser is found, as tests/gpu.test.js does.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

import { findBrowser } from '../tools/parity.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const SMOKE_SCRIPT = join(ROOT, 'tools', 'smoke.mjs');
// tools/smoke.mjs waits at most 60 seconds for the page to start and 5 more for it to settle; this leaves room for process startup and teardown.
const CHILD_TIMEOUT_MS = 120000;

test('app page smoke check (tools/smoke.mjs) exits 0', (t) => {
  if (process.env.LENSED_SKIP_GPU) {
    t.skip('LENSED_SKIP_GPU is set, skipping the headless app page check.');
    return;
  }
  if (!findBrowser()) {
    t.skip('no Chromium based browser found (checked LENSED_BROWSER and the known Edge and Chrome locations), skipping the headless app page check.');
    return;
  }
  const result = spawnSync(process.execPath, [SMOKE_SCRIPT], { cwd: ROOT, encoding: 'utf8', timeout: CHILD_TIMEOUT_MS });
  if (result.stdout) console.log(result.stdout);
  if (result.stderr) console.error(result.stderr);
  assert.equal(result.signal, null, `tools/smoke.mjs was killed by signal ${result.signal} (likely the ${CHILD_TIMEOUT_MS} ms test timeout)`);
  assert.equal(result.status, 0, 'tools/smoke.mjs exited non-zero; see the page exceptions and console errors above');
});
