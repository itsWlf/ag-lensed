// The Nuke release zip (tools/package.py) carries every file of plugins/nuke the panel loads, so a new module there cannot be left out of the package.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { readRepo, ROOT } from './fixtures/helpers.js';

test('NUKE_FILES in tools/package.py lists every top-level file of plugins/nuke', () => {
  const m = /^NUKE_FILES = \[([^\]]+)\]$/m.exec(readRepo('tools/package.py'));
  assert.ok(m, 'tools/package.py: no NUKE_FILES line');
  const listed = [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
  const files = readdirSync(join(ROOT, 'plugins', 'nuke'), { withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => e.name);
  assert.deepEqual([...listed].sort(), files.sort());
});
