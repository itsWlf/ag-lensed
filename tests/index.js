// Entry point for `node --test tests/`.
// Node 24 resolves a directory argument as a module, so this file loads every *.test.js file in this folder.

import { readdirSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
for (const name of readdirSync(here).filter((f) => f.endsWith('.test.js')).sort()) {
  await import(pathToFileURL(join(here, name)).href);
}
