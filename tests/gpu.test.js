// Runs tools/parity.mjs (the headless WebGPU parity check) as a child process and asserts it exits 0.
// Skips, with a visible message, when LENSED_SKIP_GPU is set or when no browser is found, so this suite stays green on a machine with no GPU or no Chromium based browser (hosted CI runners, for instance).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

import { findBrowser } from '../tools/parity.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const PARITY_SCRIPT = join(ROOT, 'tools', 'parity.mjs');
// tools/parity.mjs has its own 180 second timeout; this leaves room for process startup and teardown.
const CHILD_TIMEOUT_MS = 210000;

test('GPU parity check (tools/parity.mjs) exits 0', (t) => {
  if (process.env.LENSED_SKIP_GPU) {
    t.skip('LENSED_SKIP_GPU is set, skipping the headless GPU parity check.');
    return;
  }
  const browser = findBrowser();
  if (!browser) {
    t.skip('no Chromium based browser found (checked LENSED_BROWSER and the known Edge and Chrome locations), skipping the headless GPU parity check.');
    return;
  }

  const result = spawnSync(process.execPath, [PARITY_SCRIPT], {
    cwd: ROOT,
    encoding: 'utf8',
    timeout: CHILD_TIMEOUT_MS,
  });

  if (result.stdout) console.log(result.stdout);
  if (result.stderr) console.error(result.stderr);
  assert.equal(result.signal, null, `tools/parity.mjs was killed by signal ${result.signal} (likely the ${CHILD_TIMEOUT_MS} ms test timeout)`);
  assert.equal(result.status, 0, 'tools/parity.mjs exited non-zero; see the printed PASS and FAIL lines above');
});
