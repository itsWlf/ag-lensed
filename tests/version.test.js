// Checks that every package built from this repository states the version of core/version.js, the one a written document records in meta.writtenBy.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { LENSED_VERSION } from '../core/version.js';
import { readRepo, readJSON } from './fixtures/helpers.js';

// The version line of the [package] or [project] table of a TOML file.
function tomlVersion(path) {
  const m = /^version\s*=\s*"([^"]+)"/m.exec(readRepo(path));
  assert.ok(m, `${path}: no version line`);
  return m[1];
}

test('LENSED_VERSION is three numbers', () => {
  assert.match(LENSED_VERSION, /^\d+\.\d+\.\d+$/);
});

test('the Rust crates, the desktop app, and the Python sidecar state LENSED_VERSION', () => {
  const tomls = [
    'engine/lensed-core/Cargo.toml', 'engine/lensed-pack/Cargo.toml', 'engine/lensed-gpu/Cargo.toml', 'engine/lensed-ffi/Cargo.toml', 'engine/lensed-cli/Cargo.toml',
    'app/src-tauri/Cargo.toml', 'plugins/ae/Cargo.toml', 'host/py/pyproject.toml',
  ];
  for (const path of tomls) assert.equal(tomlVersion(path), LENSED_VERSION, path);
  assert.equal(readJSON('app/package.json').version, LENSED_VERSION, 'app/package.json');
  assert.equal(readJSON('app/src-tauri/tauri.conf.json').version, LENSED_VERSION, 'app/src-tauri/tauri.conf.json');
});

test('the Nuke plugin states LENSED_VERSION', () => {
  const m = /^LENSED_VERSION = "([^"]+)"$/m.exec(readRepo('plugins/nuke/lensed_link.py'));
  assert.ok(m, 'plugins/nuke/lensed_link.py: no LENSED_VERSION line');
  assert.equal(m[1], LENSED_VERSION);
});
