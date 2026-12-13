// Shared helpers for the Node tests: file loading relative to the repo root.

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

export function readRepo(path) {
  return readFileSync(join(ROOT, path), 'utf8');
}

export function readJSON(path) {
  return JSON.parse(readRepo(path));
}

export function near(actual, expected, tol, label = '') {
  if (!(Math.abs(actual - expected) <= tol)) {
    throw new Error(`${label} expected ${expected} within ${tol}, got ${actual}`);
  }
}
