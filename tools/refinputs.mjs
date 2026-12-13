// Hashes the inputs the browser references of tests/equiv/ depend on, so a reference made from other inputs is found (tests/equivrefs.test.js).
// Usage: node tools/refinputs.mjs [--list] prints the two hashes, and with --list the files each covers.
// The engine inputs are every file of kernels/, host/web/gpu/, host/web/engine/ (the built engine module, which holds the packer), and host/web/wasm/ (the built core module), every module those and tools/gatescenes.mjs import, the Double Gauss rig, the texture image of the textured scene, and the gate constants of tools/gatescenes.mjs.
// The app reference adds host/web/export/jobs.js with the modules it imports and the sidecar's EXR writer.
// Line endings of text files are read as LF, so a checkout with CRLF gives the same hash; the WebAssembly modules and the texture image are hashed as bytes.

import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT } from './parity.mjs';
import * as gate from './gatescenes.mjs';

// The exports of tools/gatescenes.mjs that fix the gate scenes and the request.
export const GATE_CONSTANTS = ['STAGE_FLAGS', 'EXPORT_REQUEST', 'FIELD_EMITTERS', 'EDGE_EMITTERS', 'EDGE_IRIS', 'EDGE_WALLS', 'EDGE_FINISH', 'GATE_DUST', 'GATE_SCRATCHES', 'GATE_SENSOR_DUST', 'GATE_TEXTURE'];

const ENGINE_FOLDERS = ['kernels', 'host/web/gpu', 'host/web/engine', 'host/web/wasm'];
const ENGINE_FILES = ['tools/gatescenes.mjs', 'lenses/dgauss.50mm.json', gate.GATE_TEXTURE];
const APP_FILES = ['host/web/export/jobs.js', 'host/py/lensed_host/exr.py'];

const IMPORTS = [
  /(?:\bfrom\s*|\bimport\s*\(\s*|\bimport\s+)['"`](\.{1,2}\/[^'"`]+)['"`]/g,
  /new URL\(\s*['"`](\.{1,2}\/[^'"`]+)['"`]\s*,\s*import\.meta\.url/g,
];

function filesUnder(folder) {
  const out = [];
  for (const name of readdirSync(folder).sort()) {
    const path = join(folder, name);
    if (statSync(path).isDirectory()) out.push(...filesUnder(path));
    else out.push(path);
  }
  return out;
}

function text(path) {
  if (path.endsWith('.wasm') || path.endsWith('.png')) return readFileSync(path).toString('base64');
  return readFileSync(path, 'utf8').replace(/\r\n/g, '\n');
}

// The files reached from `start` through relative imports, worker URLs included, as absolute paths.
function closure(start) {
  const seen = new Set();
  const queue = [...start];
  while (queue.length) {
    const path = queue.pop();
    if (seen.has(path)) continue;
    seen.add(path);
    if (!/\.m?js$/.test(path)) continue;
    const source = text(path);
    for (const re of IMPORTS) {
      for (const m of source.matchAll(re)) {
        const target = resolve(dirname(path), m[1]);
        if (existsSync(target) && statSync(target).isFile()) queue.push(target);
      }
    }
  }
  return seen;
}

// The paths of a closure from the repository root, sorted.
function pathsOf(start) {
  return [...closure(start)].map((p) => relative(ROOT, p).replace(/\\/g, '/')).sort();
}

function hashOf(start) {
  const hash = createHash('sha256');
  for (const p of pathsOf(start)) {
    // The gate constants stand for tools/gatescenes.mjs.
    if (p === 'tools/gatescenes.mjs') continue;
    hash.update(`${p}\0${text(join(ROOT, p))}\0`);
  }
  hash.update(JSON.stringify(GATE_CONSTANTS.map((k) => [k, gate[k]])));
  return hash.digest('hex');
}

function engineStart() {
  return [...ENGINE_FOLDERS.flatMap((f) => filesUnder(join(ROOT, f))), ...ENGINE_FILES.map((f) => join(ROOT, f))];
}

function startOf(fileName) {
  const start = engineStart();
  if (fileName === 'app.browser.json') start.push(...APP_FILES.map((f) => join(ROOT, f)));
  return start;
}

// The files a reference of tests/equiv/ depends on.
export function inputFiles(fileName) {
  return pathsOf(startOf(fileName));
}

// The hash a file of tests/equiv/ records as `inputs`: that of the engine inputs, and for app.browser.json that of the engine and export inputs.
export function inputsHash(fileName) {
  return hashOf(startOf(fileName));
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) {
  console.log(`engine  ${inputsHash('emitter.js.json')}`);
  console.log(`app     ${inputsHash('app.browser.json')}`);
  if (process.argv.includes('--list')) {
    const engine = inputFiles('emitter.js.json');
    console.log(`engine files (${engine.length}):\n${engine.join('\n')}`);
    const app = inputFiles('app.browser.json').filter((p) => !engine.includes(p));
    console.log(`app files beyond those (${app.length}):\n${app.join('\n')}`);
  }
}
