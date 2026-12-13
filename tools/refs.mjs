#!/usr/bin/env node
// Regenerates the browser reference numbers of the equivalence gate in tests/equiv/, with no browser window and no human.
// Usage: node tools/refs.mjs [--out <folder>] [--only native|app] [--compare <folder> [<folder>] [--gate]]
// Writes <scene>.js.json and <scene>.f16.js.json for the gate scenes bare, emitter, plate, relensed, and textured: referenceStats of tools/gatescenes.mjs on a float32 device and on a device without float32-blendable.
// Writes app.browser.json: the sum and peak of every layer of the EXR that runRender (host/web/export/jobs.js) writes for the emitter scene on the browser engine.
// The app reference needs the sidecar: serve.py is started on a free port with LENSED_PYTHON, else with uv run in host/py, and the EXR goes to a temporary folder that is removed.
// --out names another folder for the files; --only limits the run to the engine numbers (native) or the app reference (app).
// --compare draws nothing: it prints the largest relative difference of a sum or peak between the files of two folders (the second defaults to tests/equiv/) and exits 1 when a layer is on one side only.
// --gate, with --compare, applies the tolerances of engine/lensed-gpu/tests/equivalence.rs without its allowances: 1e-4 with the noise layer left out on the float32 files, and 5e-2 with the response, noise, and grain layers left out on the float16 files.
// It prints every sum and peak over the tolerance and exits 1 when there is one; for a float16 file it also prints how many values differ by more than 1e-4.
// The browser is LENSED_BROWSER, else Chrome, else what tools/parity.mjs finds.
// Each file records a hash of the kernels, the engine module and its page modules, and the gate scenes it was drawn from; tests/equivrefs.test.js fails when the tree has moved on.
// Regenerating changes the gate, so a commit of new numbers says why they moved.

import { spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:net';
import { existsSync, readdirSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { inputsHash } from './refinputs.mjs';
import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient } from './parity.mjs';

// The folder of the committed references.
export const REFS_DIR = join(ROOT, 'tests', 'equiv');
// The gate scenes with browser numbers (SCENES in engine/lensed-gpu/tests/equivalence.rs).
export const SCENES = ['bare', 'emitter', 'plate', 'relensed', 'textured'];
// The file of the app's browser export reference.
export const APP_FILE = 'app.browser.json';

const PAGE_PATH = '/tools/refs.html';
const READY_TIMEOUT_MS = 60000;
const SIDECAR_TIMEOUT_MS = 60000;

const CHROME = [
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/google-chrome',
];

function browserPath() {
  const fromEnv = process.env.LENSED_BROWSER;
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  return CHROME.find((p) => existsSync(p)) || findBrowser();
}

function arg(name) {
  const i = process.argv.indexOf(name);
  return i < 0 ? null : process.argv[i + 1] || '';
}

// Evaluates an expression in the page, waits for its promise, and returns its value as plain JSON.
async function call(client, expression) {
  const result = await client.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (result.exceptionDetails) throw new Error(`page evaluation failed: ${result.exceptionDetails.exception?.description || result.exceptionDetails.text}`);
  return result.result.value;
}

// Opens tools/refs.html at `origin` and resolves with its DevTools client once the page has set window.refs.
// A page exception or console error while the client is open is added to `problems`.
async function openRefsPage(devtoolsPort, origin, problems) {
  const target = await openTab(devtoolsPort, 'about:blank');
  const client = new CdpClient(target.webSocketDebuggerUrl);
  await client.ready();
  client.ws.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    if (message.method === 'Runtime.exceptionThrown') {
      const detail = message.params.exceptionDetails;
      problems.push(`page exception: ${detail.exception?.description || detail.text}`);
    } else if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
      problems.push(`page console.error: ${message.params.args.map((a) => a.value ?? a.description).join(' ')}`);
    }
  });
  await client.send('Runtime.enable');
  await client.send('Page.enable');
  await client.send('Page.navigate', { url: `${origin}${PAGE_PATH}` });
  const deadline = Date.now() + READY_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const ready = await call(client, "typeof window.refs === 'object' && window.refs !== null").catch(() => false);
    if (ready) return client;
    if (problems.length) break;
    await sleep(250);
  }
  client.close();
  throw new Error(`${origin}${PAGE_PATH} did not start: ${problems.join('; ') || 'timed out'}`);
}

// A TCP port nothing listens on.
function freePort() {
  return new Promise((done, fail) => {
    const server = createServer();
    server.on('error', fail);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });
}

// The command and options that run Python on a script with the sidecar's packages, in host/py: LENSED_PYTHON, else uv run.
// On Windows uv is started through the shell, which takes one command line.
function pythonCommand(script, ...args) {
  const cwd = join(ROOT, 'host', 'py');
  const fromEnv = process.env.LENSED_PYTHON;
  if (fromEnv) return [fromEnv, [script, ...args], { cwd }];
  if (process.platform !== 'win32') return ['uv', ['run', 'python', script, ...args], { cwd }];
  return [`uv run python ${[script, ...args].map((a) => `"${a}"`).join(' ')}`, [], { cwd, shell: true }];
}

function stopTree(child) {
  if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  else child.kill();
}

// Starts serve.py on a free port and resolves with { origin, stop } once /api/health answers.
async function startSidecar() {
  const port = await freePort();
  const [cmd, args, options] = pythonCommand(join(ROOT, 'serve.py'), String(port));
  const child = spawn(cmd, args, { ...options, stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  child.stderr.on('data', (chunk) => { stderr += chunk.toString(); });
  const origin = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + SIDECAR_TIMEOUT_MS;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) break;
    const ok = await fetch(`${origin}/api/health`).then((r) => r.ok, () => false);
    if (ok) return { origin, stop: () => stopTree(child) };
    await sleep(250);
  }
  stopTree(child);
  throw new Error(`serve.py did not start (${cmd}):${stderr.trim().split('\n').slice(-3).join(' ')}`);
}

// Prints the sum and peak over R, G, and B of every layer of an EXR file as JSON, the bare channels as "beauty", with floatStats of tools/gatescenes.mjs.
const EXR_STATS = `
import json, sys
import numpy
import OpenImageIO as oiio
inp = oiio.ImageInput.open(sys.argv[1])
spec = inp.spec()
layers = {}
for i, name in enumerate(spec.channelnames):
    layer = name.rsplit(".", 1)[0] if "." in name else "beauty"
    px = inp.read_image(0, 0, i, i + 1, oiio.FLOAT)
    entry = layers.setdefault(layer, {"sum": 0.0, "peak": 0.0})
    entry["sum"] += float(px.sum(dtype=numpy.float64))
    entry["peak"] = max(entry["peak"], float(px.max()))
inp.close()
print(json.dumps({"width": spec.width, "height": spec.height, "layers": layers}))
`;

async function exrStats(file, scratch) {
  const script = join(scratch, 'exr_stats.py');
  await writeFile(script, EXR_STATS);
  const [cmd, args, options] = pythonCommand(script, file);
  const r = spawnSync(cmd, args, { ...options, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  if (r.status !== 0) throw new Error(`could not read ${file}: ${r.stderr}`);
  return JSON.parse(r.stdout.trim().split('\n').pop());
}

// Writes a reference file with one layer per line and the hash of the inputs it was drawn from (tools/refinputs.mjs), which tests/equivrefs.test.js checks.
async function write(dir, name, value) {
  await mkdir(dir, { recursive: true });
  const { layers, ...rest } = value;
  const head = { inputs: inputsHash(name), ...rest };
  const lines = Object.entries(layers).map(([key, l]) => `  ${JSON.stringify(key)}: ${JSON.stringify(l)}`);
  const text = `${JSON.stringify(head, null, 1).replace(/\n\}$/, '')},\n "layers": {\n${lines.join(',\n')}\n }\n}\n`;
  JSON.parse(text);
  await writeFile(join(dir, name), text);
  console.log(`wrote ${join(dir, name)}`);
}

// Draws the references and writes them to `out`.
async function generate(out, only) {
  const executable = browserPath();
  if (!executable) throw new Error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable, or install Google Chrome.');
  console.log(`browser: ${executable}`);
  await sweepOrphans().catch((err) => console.error(`could not check for browsers left by earlier runs: ${err.message}`));
  const site = await startStaticServer(ROOT);
  let browser = null;
  let sidecar = null;
  let exrDir = null;
  const problems = [];
  try {
    browser = await launchBrowser(executable);
    const version = await fetch(`http://127.0.0.1:${browser.port}/json/version`).then((r) => r.json()).then((v) => v.Browser, () => '');
    if (only !== 'app') {
      const client = await openRefsPage(browser.port, `http://127.0.0.1:${site.port}`, problems);
      const source = { generator: 'tools/refs.mjs', browser: version, adapter: await call(client, 'window.refs.adapterInfo()') };
      for (const float16 of [false, true]) {
        for (const name of SCENES) {
          const stats = await call(client, `window.refs.nativeStats(${JSON.stringify(name)}, ${float16})`);
          const want = float16 ? 'rgba16float' : 'rgba32float';
          if (stats.layerFormat !== want) throw new Error(`${name}: the engine drew ${stats.layerFormat} layers, not ${want}`);
          await write(out, `${name}${float16 ? '.f16' : ''}.js.json`, { source, ...stats });
        }
      }
      client.close();
    }
    if (only !== 'native') {
      const t0 = Date.now();
      const step = (what) => console.log(`app reference: ${what} (${((Date.now() - t0) / 1000).toFixed(1)} s)`);
      sidecar = await startSidecar();
      step('sidecar answers');
      exrDir = await mkdtemp(join(tmpdir(), 'lensed-refs-'));
      const client = await openRefsPage(browser.port, sidecar.origin, problems);
      step('page ready');
      const source = { generator: 'tools/refs.mjs', browser: version, adapter: await call(client, 'window.refs.adapterInfo()') };
      const files = await call(client, `window.refs.appExport(${JSON.stringify(exrDir.replace(/\\/g, '/'))})`);
      step('export written');
      client.close();
      // The browser is stopped before the EXR is read, which takes a while for a file of many layers.
      await browser.kill();
      browser = null;
      await write(out, APP_FILE, { source, ...(await exrStats(files[0], exrDir)) });
    }
    if (problems.length) throw new Error(problems.join('\n'));
  } finally {
    if (browser) await browser.kill();
    if (sidecar) sidecar.stop();
    await site.close();
    if (exrDir) await rm(exrDir, { recursive: true, force: true }).catch(() => {});
  }
}

function relative(a, b) {
  return a === b ? 0 : Math.abs(a - b) / Math.max(Math.abs(a), Math.abs(b), 1e-30);
}

// The largest relative difference of a sum or peak between two reference files, with the layer it is on; `missing` lists layers drawn on one side only.
export function compareFiles(a, b) {
  const worst = { rel: 0, at: '' };
  const missing = [];
  for (const key of new Set([...Object.keys(a.layers), ...Object.keys(b.layers)])) {
    const [x, y] = [a.layers[key] ?? null, b.layers[key] ?? null];
    if (x === null || y === null) {
      if ((x === null) !== (y === null)) missing.push(key);
      continue;
    }
    for (const q of ['sum', 'peak']) {
      const rel = relative(x[q], y[q]);
      if (rel > worst.rel) Object.assign(worst, { rel, at: `${key} ${q}` });
    }
  }
  return { worst, missing };
}

// The tolerances of --gate and the layers it leaves out: TOLERANCE and EXCEPTED of engine/lensed-gpu/tests/equivalence.rs for a float32 file, F16_TOLERANCE and F16_EXCEPTED for a float16 file.
export const GATE = {
  float32: { tolerance: 1e-4, excepted: ['noise'] },
  float16: { tolerance: 5e-2, excepted: ['response', 'noise', 'grain'] },
};

// Every sum and peak of two reference files that differs by more than `tolerance`, the `excepted` layers left out, as lines.
export function gateRows(a, b, { tolerance, excepted }) {
  const rows = [];
  for (const key of Object.keys(a.layers)) {
    const [x, y] = [a.layers[key], b.layers[key] ?? null];
    if (excepted.includes(key) || !x || !y) continue;
    for (const q of ['sum', 'peak']) {
      const rel = relative(x[q], y[q]);
      if (rel > tolerance) rows.push(`${key} ${q}: ${x[q]} against ${y[q]}, relative ${rel.toExponential(2)}`);
    }
  }
  return rows;
}

async function compare(dirA, dirB, gate) {
  let failed = false;
  for (const name of readdirSync(dirA).filter((n) => n.endsWith('.json')).sort()) {
    if (!existsSync(join(dirB, name))) {
      console.log(`${name.padEnd(24)} absent from ${dirB}`);
      failed = true;
      continue;
    }
    const [a, b] = await Promise.all([dirA, dirB].map(async (d) => JSON.parse(await readFile(join(d, name), 'utf8'))));
    let note = '';
    if (gate) {
      const rule = name.includes('.f16.') ? GATE.float16 : GATE.float32;
      const over = gateRows(a, b, rule);
      for (const row of over) console.log(`  ${name}: ${row}`);
      if (over.length) failed = true;
      note = `, ${over.length} over ${rule.tolerance} outside ${rule.excepted.join(', ')}`;
      if (rule !== GATE.float32) note += `, ${gateRows(a, b, { tolerance: GATE.float32.tolerance, excepted: rule.excepted }).length} over ${GATE.float32.tolerance}`;
      for (const key of rule.excepted) for (const file of [a, b]) delete file.layers[key];
    }
    const { worst, missing } = compareFiles(a, b);
    console.log(`${name.padEnd(24)} ${Object.keys(a.layers).length} layers, largest relative difference ${worst.rel.toExponential(2)}${worst.at ? ` (${worst.at})` : ''}${missing.length ? `, on one side only: ${missing.join(', ')}` : ''}${note}`);
    if (missing.length) failed = true;
  }
  process.exitCode = failed ? 1 : 0;
}

async function main() {
  if (process.argv.includes('--compare')) {
    const i = process.argv.indexOf('--compare');
    const dirs = process.argv.slice(i + 1).filter((a) => !a.startsWith('--')).slice(0, 2);
    if (!dirs.length) throw new Error('--compare needs a folder');
    await compare(resolve(dirs[0]), dirs[1] ? resolve(dirs[1]) : REFS_DIR, process.argv.includes('--gate'));
    return;
  }
  const only = arg('--only');
  if (only && only !== 'native' && only !== 'app') throw new Error(`--only takes native or app (got "${only}")`);
  await generate(arg('--out') ? resolve(arg('--out')) : REFS_DIR, only);
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) main().catch((err) => { console.error(err); process.exitCode = 1; });
