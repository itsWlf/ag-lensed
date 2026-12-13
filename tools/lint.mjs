#!/usr/bin/env node
// Runs the linters: cargo clippy over the Rust crates with every warning an error, and the TypeScript checker over the JavaScript files jsconfig.json names.
// Usage: node tools/lint.mjs [engine] [app] [ae] [js]
//   engine  clippy over the engine workspace (every target), and over lensed-wasm and lensed-gpu-web for wasm32-unknown-unknown.
//   app     clippy over the desktop shell (app/src-tauri).
//   ae      clippy over the After Effects plugin (plugins/ae).
//   js      the checker of the typescript package with the options of jsconfig.json: type errors, undefined names, unused variables and parameters.
// With no step named it runs every step.
// A step whose program is missing (cargo, the wasm32 target, the typescript package) is reported as skipped.
// LENSED_TYPESCRIPT names the typescript.js file to load, else the typescript package is resolved from the repository root.
// Exits 1 when a step fails.

import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';

import { ROOT } from './parity.mjs';

const SHELL = process.platform === 'win32';

function cargo(args, cwd) {
  const r = spawnSync('cargo', args, { cwd: join(ROOT, cwd), stdio: 'inherit', shell: SHELL });
  return r.error ? 'skip' : r.status === 0 ? 'pass' : 'fail';
}

function hasCargo() {
  return spawnSync('cargo', ['--version'], { stdio: 'ignore', shell: SHELL }).status === 0;
}

function hasWasmTarget() {
  const r = spawnSync('rustup', ['target', 'list', '--installed'], { encoding: 'utf8', shell: SHELL });
  return r.status === 0 && r.stdout.split(/\r?\n/).includes('wasm32-unknown-unknown');
}

const DENY = ['--', '-D', 'warnings'];

// Each step: its name and a function that returns 'pass', 'fail', or 'skip' with a note.
const STEPS = {
  engine() {
    if (!hasCargo()) return ['skip', 'cargo is not on PATH'];
    const host = cargo(['clippy', '--workspace', '--all-targets', '--release', ...DENY], 'engine');
    if (!hasWasmTarget()) return [host, 'the wasm32-unknown-unknown target is not installed, so the WebAssembly crates were checked for the host only'];
    const wasm = cargo(['clippy', '--release', '--target', 'wasm32-unknown-unknown', '-p', 'lensed-wasm', '-p', 'lensed-gpu-web', ...DENY], 'engine');
    return [host === 'pass' && wasm === 'pass' ? 'pass' : 'fail', ''];
  },
  app() {
    if (!hasCargo()) return ['skip', 'cargo is not on PATH'];
    return [cargo(['clippy', '--all-targets', '--release', ...DENY], 'app/src-tauri'), ''];
  },
  ae() {
    if (!hasCargo()) return ['skip', 'cargo is not on PATH'];
    return [cargo(['clippy', '--all-targets', '--release', ...DENY], 'plugins/ae'), ''];
  },
  js() {
    let ts;
    try {
      const require = createRequire(join(ROOT, 'package.json'));
      ts = require(process.env.LENSED_TYPESCRIPT || 'typescript');
    } catch {
      return ['skip', 'the typescript package is not found'];
    }
    const file = join(ROOT, 'jsconfig.json');
    const config = ts.parseConfigFileTextToJson(file, readFileSync(file, 'utf8'));
    const parsed = ts.parseJsonConfigFileContent(config.config, ts.sys, ROOT, undefined, file);
    const program = ts.createProgram(parsed.fileNames, parsed.options);
    const diagnostics = [...parsed.errors, ...ts.getPreEmitDiagnostics(program)];
    for (const d of diagnostics) {
      const where = d.file ? `${d.file.fileName.slice(ROOT.length + 1)}:${d.file.getLineAndCharacterOfPosition(d.start).line + 1}: ` : '';
      console.log(`${where}TS${d.code} ${ts.flattenDiagnosticMessageText(d.messageText, ' ')}`);
    }
    console.log(`typescript ${ts.version}: ${parsed.fileNames.length} files, ${diagnostics.length} diagnostics`);
    return [diagnostics.length ? 'fail' : 'pass', ''];
  },
};

const named = process.argv.slice(2);
for (const n of named) if (!STEPS[n]) throw new Error(`unknown step ${n}: the steps are ${Object.keys(STEPS).join(', ')}`);
const rows = [];
for (const name of named.length ? named : Object.keys(STEPS)) {
  console.log(`--- ${name}`);
  const [status, note] = STEPS[name]();
  rows.push([name, status, note]);
}
console.log('');
for (const [name, status, note] of rows) console.log(`${status.padEnd(5)} ${name.padEnd(7)}${note ? ` ${note}` : ''}`);
process.exitCode = rows.some((r) => r[1] === 'fail') ? 1 : 0;
