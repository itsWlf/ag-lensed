#!/usr/bin/env node
// Builds the WebAssembly modules of the browser host, each into its own folder with its JavaScript glue and build.json.
//   core    the Rust core (engine/lensed-wasm) into host/web/wasm/: lensed_wasm_bg.wasm and lensed_wasm.js.
//   engine  the GPU engine (engine/lensed-gpu-web, with the kernels of kernels/) into host/web/engine/: lensed_gpu_web_bg.wasm and lensed_gpu_web.js.
// build.json records a hash of the sources the module is built from and a hash of each built file; tests/wasm.test.js fails when either differs.
// Usage: node tools/wasm.mjs build [core|engine] | check [core|engine] | chrome
//   build   compiles with cargo and wasm-bindgen and writes the folder; needs cargo, the wasm32-unknown-unknown target, and the wasm-bindgen command of the version in engine/Cargo.lock.
//   check   compares the folder with the sources and prints the result; needs no Rust toolchain.
//   chrome  loads the core module in a headless browser through host/web/wasmLoader.js and prints its version.
// build and check take both modules when none is named.
// CARGO_TARGET_DIR sets the cargo target folder of a build, engine/target otherwise.
// The same sources give the same bytes on one platform and toolchain, in any checkout folder: source paths in the module are written from the repository root and the cargo home.
// A merge conflict in a built folder is resolved by building again, never by hand.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync, existsSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { gzipSync } from 'node:zlib';

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
export const RECORD_FILE = 'build.json';

// The modules: the folder each is written to from the repository root, its crate, the name of its files, and what it is built from besides the workspace manifest and lock file (crates, and folders whose files it embeds).
export const MODULES = {
  core: { out: 'host/web/wasm', crate: 'lensed-wasm', name: 'lensed_wasm', crates: ['engine/lensed-core', 'engine/lensed-pack', 'engine/lensed-wasm'], folders: [] },
  engine: { out: 'host/web/engine', crate: 'lensed-gpu-web', name: 'lensed_gpu_web', crates: ['engine/lensed-core', 'engine/lensed-pack', 'engine/lensed-gpu', 'engine/lensed-gpu-web'], folders: ['kernels'] },
};

// The folder and files of the core module.
export const OUT = MODULES.core.out;
export const WASM_FILE = wasmFile(MODULES.core);
export const GLUE_FILE = glueFile(MODULES.core);

const SOURCE_FILES = ['engine/Cargo.toml', 'engine/Cargo.lock'];

export function wasmFile(module) {
  return `${module.name}_bg.wasm`;
}

export function glueFile(module) {
  return `${module.name}.js`;
}

function walk(dir) {
  const out = [];
  for (const entry of readdirSync(join(ROOT, dir), { withFileTypes: true })) {
    const path = `${dir}/${entry.name}`;
    if (entry.isDirectory()) out.push(...walk(path));
    else out.push(path);
  }
  return out;
}

// The source files of a module, as paths from the repository root with forward slashes, in code unit order.
export function sourceFiles(module = MODULES.core) {
  const files = [...SOURCE_FILES];
  for (const crate of module.crates) files.push(`${crate}/Cargo.toml`, ...walk(`${crate}/src`));
  for (const folder of module.folders) files.push(...walk(folder));
  return files.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

// The hash of a module's sources: SHA-256 over each path and the hash of its text with line ends as LF, so a checkout with CRLF line ends gives the same value.
export function sourceHash(module = MODULES.core) {
  const hash = createHash('sha256');
  for (const path of sourceFiles(module)) {
    const text = readFileSync(join(ROOT, path), 'utf8').replace(/\r\n/g, '\n');
    hash.update(`${path}\n${sha256(text)}\n`);
  }
  return hash.digest('hex');
}

// The record of a module's last build, or null when its folder has none.
export function readRecord(module = MODULES.core) {
  const path = join(ROOT, module.out, RECORD_FILE);
  return existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : null;
}

// The hash of a built file as it is on disk, or null when it is absent.
export function builtHash(name, module = MODULES.core) {
  const path = join(ROOT, module.out, name);
  return existsSync(path) ? sha256(readFileSync(path)) : null;
}

// What is out of date in a module's folder, as a list of sentences; empty when the folder matches the sources.
export function stale(module = MODULES.core) {
  const record = readRecord(module);
  if (!record) return [`${module.out}/${RECORD_FILE} is missing`];
  const out = [];
  if (record.sources !== sourceHash(module)) out.push(`the sources of ${module.out}/ changed after the module was built`);
  for (const name of [wasmFile(module), glueFile(module)]) {
    if (builtHash(name, module) !== record.files?.[name]) out.push(`${module.out}/${name} is not the file the build recorded`);
  }
  return out;
}

// The version of a package in engine/Cargo.lock.
function lockedVersion(name) {
  const lock = readFileSync(join(ROOT, 'engine', 'Cargo.lock'), 'utf8').replace(/\r\n/g, '\n');
  const at = lock.indexOf(`name = "${name}"\nversion = "`);
  if (at < 0) throw new Error(`engine/Cargo.lock has no package ${name}`);
  return lock.slice(at).match(/version = "([^"]+)"/)[1];
}

function run(cmd, args, options = {}) {
  return execFileSync(cmd, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], ...options });
}

function build(module) {
  const started = Date.now();
  const want = lockedVersion('wasm-bindgen');
  let have;
  try {
    have = run('wasm-bindgen', ['--version']).trim().split(/\s+/)[1];
  } catch {
    have = null;
  }
  if (have !== want) {
    throw new Error(`the wasm-bindgen command must be version ${want} (found ${have ?? 'none'}): cargo install wasm-bindgen-cli --version ${want} --locked`);
  }
  const rustc = run('rustc', ['--version']).trim();
  const targetDir = process.env.CARGO_TARGET_DIR || join(ROOT, 'engine', 'target');
  const cargoHome = process.env.CARGO_HOME || join(homedir(), '.cargo');
  // Source paths in panic messages are written from fixed names, so the bytes do not depend on where the checkout or the cargo home is.
  const flags = [`--remap-path-prefix=${ROOT}=lensed`, `--remap-path-prefix=${cargoHome}=cargo`];
  const env = { ...process.env, CARGO_TARGET_DIR: targetDir, CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') };
  delete env.RUSTFLAGS;
  run('cargo', ['build', '--locked', '-p', module.crate, '--target', 'wasm32-unknown-unknown', '--profile', 'wasm'], { cwd: join(ROOT, 'engine'), env, stdio: 'inherit' });
  const built = join(targetDir, 'wasm32-unknown-unknown', 'wasm', `${module.name}.wasm`);
  const stage = mkdtempSync(join(tmpdir(), 'lensed-wasm-'));
  try {
    run('wasm-bindgen', [built, '--target', 'web', '--no-typescript', '--out-dir', stage, '--out-name', module.name], { stdio: 'inherit' });
    const out = join(ROOT, module.out);
    mkdirSync(out, { recursive: true });
    const files = {};
    for (const name of [wasmFile(module), glueFile(module)]) {
      const bytes = readFileSync(join(stage, name));
      writeFileSync(join(out, name), bytes);
      files[name] = sha256(bytes);
    }
    const wasm = readFileSync(join(out, wasmFile(module)));
    const record = { sources: sourceHash(module), files, wasmBytes: wasm.length, wasmGzipBytes: gzipSync(wasm, { level: 9 }).length, rustc, wasmBindgen: want };
    writeFileSync(join(out, RECORD_FILE), `${JSON.stringify(record, null, 2)}\n`);
    console.log(`wrote ${module.out}/: ${wasmFile(module)} ${record.wasmBytes} bytes (${record.wasmGzipBytes} gzip), ${glueFile(module)} ${statSync(join(out, glueFile(module))).size} bytes, in ${((Date.now() - started) / 1000).toFixed(1)} s`);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

// Loads the module in a headless browser with the GPU off, through the loader the page uses, and prints its version.
async function chrome() {
  const { findBrowser, startStaticServer, sleep } = await import('./parity.mjs');
  const { spawn } = await import('node:child_process');
  const executable = findBrowser();
  if (!executable) throw new Error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable.');
  const server = await startStaticServer(ROOT);
  const profile = mkdtempSync(join(tmpdir(), 'lensed-wasm-chrome-'));
  const page = `http://127.0.0.1:${server.port}/tools/wasm_check.html`;
  const proc = spawn(executable, ['--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check', `--user-data-dir=${profile}`, '--virtual-time-budget=10000', '--dump-dom', page], { stdio: ['ignore', 'pipe', 'ignore'] });
  let dom = '';
  proc.stdout.on('data', (chunk) => (dom += chunk));
  const code = await new Promise((resolve) => proc.once('exit', resolve));
  await server.close();
  await sleep(300);
  rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  const found = dom.match(/<pre id="out">([^<]*)<\/pre>/);
  if (!found || !found[1].startsWith('lensed ')) throw new Error(`the page did not print a version (browser exit code ${code}): ${found ? found[1] : dom.slice(0, 400)}`);
  console.log(found[1]);
}

// The modules a command names: one by name, or both.
function named(name) {
  if (!name) return Object.values(MODULES);
  if (!MODULES[name]) throw new Error(`unknown module "${name}": core or engine`);
  return [MODULES[name]];
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const command = process.argv[2];
  try {
    if (command === 'build') {
      for (const module of named(process.argv[3])) build(module);
    } else if (command === 'check') {
      let failed = false;
      for (const module of named(process.argv[3])) {
        const problems = stale(module);
        for (const p of problems) console.log(p);
        console.log(problems.length ? 'stale: run node tools/wasm.mjs build' : `${module.out}/ is up to date with its sources`);
        failed ||= problems.length > 0;
      }
      process.exit(failed ? 1 : 0);
    } else if (command === 'chrome') {
      await chrome();
    } else {
      console.error('usage: node tools/wasm.mjs build [core|engine] | check [core|engine] | chrome');
      process.exit(2);
    }
  } catch (err) {
    console.error(err.message);
    process.exit(1);
  }
}
