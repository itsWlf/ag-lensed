#!/usr/bin/env node
// Runs tests/parity.html headlessly and prints its PASS or FAIL lines, with no browser window and no human.
// Usage: node tools/parity.mjs
// Starts a plain node:http static server on an ephemeral port and launches a headless Chromium browser with WebGPU enabled.
// Opens tests/parity.html and polls it over the Chrome DevTools Protocol until every section has printed PASS or FAIL, or 180 seconds pass.
// Prints the page body and exits 0 when every section passed and 1 otherwise.
// Always stops the browser and the server it started, never anything else.
// The browser is found from LENSED_BROWSER (a full path to the executable) first, then from the known Edge and Chrome install locations on this machine.
// No npm dependency is used: the server is node:http, and the DevTools Protocol is driven over Node's own global WebSocket and fetch.
// The server, browser, and DevTools helpers are exported for tools/smoke.mjs, which loads the app page through the same harness.

import { createServer } from 'node:http';
import { spawn, execFile } from 'node:child_process';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, basename, extname, normalize, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';

export const ROOT = join(fileURLToPath(import.meta.url), '..', '..');
const PARITY_PATH = '/tests/parity.html';
const TIMEOUT_MS = 180000;
const LAUNCH_TIMEOUT_MS = 20000;
const POLL_MS = 500;
// The longest wait for the page to answer one DevTools evaluate; the parity page's CPU references keep its main thread busy for several seconds at a time.
export const EVALUATE_TIMEOUT_MS = 60000;

// Every profile directory starts with this prefix, followed by the pid of the node process that owns it.
// The pid lets a later run tell a live run's browser from one left behind by a run that was killed.
const PROFILE_PREFIX = 'lensed-parity-profile-';

// Chromium flags this machine needs for a headless WebGPU adapter over D3D11 ANGLE on Windows.
// --headless=new is the modern headless mode, which (unlike the legacy one) can return a WebGPU adapter.
// --enable-unsafe-webgpu turns WebGPU on for Chromium builds that still gate it behind that flag.
// --use-angle=d3d11 and --use-gl=angle pick the ANGLE D3D11 backend, which is the one that works headless
// here; the default (D3D12 or SwiftShader) either fails to create an adapter or falls back to software.
// --disable-gpu-sandbox avoids a sandbox failure when the GPU process opens the real graphics driver.
// --ignore-gpu-blocklist and --disable-gpu-driver-bug-workarounds stop Chromium from refusing or
// downgrading the adapter on a driver it has not fully vetted for headless use.
// --no-first-run skips first run setup dialogs that would otherwise block on a profile that was never used.
export const CHROMIUM_FLAGS = [
  '--headless=new',
  '--enable-unsafe-webgpu',
  '--use-angle=d3d11',
  '--use-gl=angle',
  '--disable-gpu-sandbox',
  '--ignore-gpu-blocklist',
  '--disable-gpu-driver-bug-workarounds',
  '--no-first-run',
  '--remote-debugging-port=0',
];

// Known Edge and Chrome executables on a 64 bit Windows install, checked in this order after LENSED_BROWSER.
const KNOWN_BROWSERS = [
  'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
  'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
];

// Finds a browser executable: LENSED_BROWSER first, then the known Edge and Chrome locations.
// Returns the path, or null when none exists.
export function findBrowser() {
  const fromEnv = process.env.LENSED_BROWSER;
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  for (const candidate of KNOWN_BROWSERS) {
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

export function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

const CONTENT_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json',
  '.wgsl': 'text/plain; charset=utf-8',
  '.md': 'text/plain; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.usda': 'text/plain; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.wasm': 'application/wasm',
  '.exr': 'image/x-exr',
};

// Starts a static file server over the repository root, with caching disabled, on an ephemeral port.
// The root is resolved to an absolute path in the platform's form, so a Windows root written with forward slashes serves too.
// Returns { port, close }; close() stops listening and resolves once the socket is released.
export function startStaticServer(rootGiven) {
  const root = resolve(rootGiven);
  const server = createServer((req, res) => {
    const urlPath = decodeURIComponent(req.url.split('?')[0]);
    const relative = normalize(urlPath).replace(/^([.][.][/\\])+/, '');
    const filePath = join(root, relative);
    if (!filePath.startsWith(root + sep) && filePath !== root) {
      res.writeHead(403).end('forbidden');
      return;
    }
    readFile(filePath)
      .then((data) => {
        const type = CONTENT_TYPES[extname(filePath).toLowerCase()] || 'application/octet-stream';
        res.writeHead(200, { 'Content-Type': type, 'Cache-Control': 'no-store, no-cache, must-revalidate, max-age=0' });
        res.end(data);
      })
      .catch(() => {
        res.writeHead(404).end('not found');
      });
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      resolve({
        port: server.address().port,
        close: () => new Promise((done) => server.close(done)),
      });
    });
  });
}

// Lists every process whose command line contains `marker`, as [{ pid, commandLine }], leaving out the query process itself.
// The browser's own child processes and any process it relaunched into all carry the profile directory on their command lines.
async function findProcesses(marker) {
  const run = promisify(execFile);
  const found = [];
  if (process.platform === 'win32') {
    const script =
      "$m = $env:LENSED_PARITY_MARKER; Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -and $_.CommandLine.IndexOf($m, [StringComparison]::OrdinalIgnoreCase) -ge 0 } | ForEach-Object { \"$($_.ProcessId)`t$($_.CommandLine)\" }";
    const { stdout } = await run('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
      env: { ...process.env, LENSED_PARITY_MARKER: marker },
      maxBuffer: 16 * 1024 * 1024,
      windowsHide: true,
    });
    for (const line of stdout.split(/\r?\n/)) {
      const tab = line.indexOf('\t');
      if (tab > 0) found.push({ pid: parseInt(line.slice(0, tab), 10), commandLine: line.slice(tab + 1) });
    }
  } else {
    const { stdout } = await run('ps', ['-eo', 'pid=,args='], { maxBuffer: 16 * 1024 * 1024 });
    for (const line of stdout.split('\n')) {
      const match = line.match(/^\s*(\d+)\s+(.*)$/);
      if (match && match[2].includes(marker)) found.push({ pid: parseInt(match[1], 10), commandLine: match[2] });
    }
  }
  return found.filter((p) => Number.isInteger(p.pid) && p.pid !== process.pid);
}

function isAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return err.code === 'EPERM';
  }
}

// Stops every process whose command line contains `marker`, retrying until none is left or 10 seconds pass.
// Returns the number of processes that were still running after the last attempt.
async function stopProcesses(marker) {
  const deadline = Date.now() + 10000;
  let remaining = await findProcesses(marker);
  while (remaining.length > 0 && Date.now() < deadline) {
    for (const { pid } of remaining) {
      try {
        process.kill(pid);
      } catch {
        // Already gone.
      }
    }
    await sleep(250);
    remaining = await findProcesses(marker);
  }
  return remaining.length;
}

// Stops browsers left behind by earlier runs whose node process is gone, for instance one killed by a test timeout.
// A browser whose owning run is still alive is left alone, so two runs at once do not stop each other.
export async function sweepOrphans() {
  const owners = new Set();
  for (const { commandLine } of await findProcesses(PROFILE_PREFIX)) {
    const match = commandLine.match(new RegExp(`${PROFILE_PREFIX}(\\d+)-[A-Za-z0-9]+`));
    if (match && !isAlive(parseInt(match[1], 10))) owners.add(match[0]);
  }
  for (const profileName of owners) {
    const left = await stopProcesses(profileName);
    console.log(`stopped browser processes left behind by an earlier run (${profileName})${left ? `, ${left} still running` : ''}`);
    await rm(join(tmpdir(), profileName), { recursive: true, force: true }).catch(() => {});
  }
}

// Launches a browser headless with a fresh, disposable profile and waits for its DevTools port.
// Returns { port, profileDir, kill }, where kill() stops every process using the profile and removes it.
// Edge on Windows can relaunch itself into a new process and exit 0 at once, so an exit code of 0 is not a failure: the relaunched browser writes the port file.
// On any launch failure, every process started with the profile is stopped before the error is thrown.
export async function launchBrowser(executable) {
  const profileDir = await mkdtemp(join(tmpdir(), `${PROFILE_PREFIX}${process.pid}-`));
  const profileName = basename(profileDir);
  const args = [...CHROMIUM_FLAGS, `--user-data-dir=${profileDir}`];
  const proc = spawn(executable, args, { stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  proc.stderr.on('data', (chunk) => {
    stderr += chunk.toString();
  });
  let spawnError = null;
  proc.once('error', (err) => {
    spawnError = err;
  });

  const kill = async () => {
    proc.stderr.destroy();
    if (proc.exitCode === null && proc.signalCode === null) {
      try {
        proc.kill();
      } catch {
        // Already gone.
      }
    }
    try {
      const left = await stopProcesses(profileName);
      if (left > 0) console.error(`${left} browser processes using ${profileDir} could not be stopped`);
    } catch (err) {
      console.error(`could not list the browser processes using ${profileDir}: ${err.message}`);
    }
    await rm(profileDir, { recursive: true, force: true }).catch(() => {});
  };

  const portFile = join(profileDir, 'DevToolsActivePort');
  try {
    const deadline = Date.now() + LAUNCH_TIMEOUT_MS;
    while (Date.now() < deadline) {
      if (spawnError) throw new Error(`could not start ${executable}: ${spawnError.message}`);
      if (proc.signalCode !== null || (proc.exitCode !== null && proc.exitCode !== 0)) {
        throw new Error(`browser exited early with ${proc.signalCode ?? `code ${proc.exitCode}`}: ${stderr}`);
      }
      if (existsSync(portFile)) {
        const text = await readFile(portFile, 'utf8');
        const port = parseInt(text.split('\n')[0], 10);
        if (Number.isInteger(port) && port > 0) return { port, profileDir, kill };
      }
      await sleep(100);
    }
    throw new Error(`timed out waiting for ${portFile} (browser exit code ${proc.exitCode}, stderr: ${stderr})`);
  } catch (err) {
    await kill();
    throw err;
  }
}

// Opens a new tab at `url` through the browser's HTTP DevTools endpoint and returns its target info,
// which carries the per page webSocketDebuggerUrl used for the Chrome DevTools Protocol.
export async function openTab(devtoolsPort, url) {
  const base = `http://127.0.0.1:${devtoolsPort}`;
  const endpoint = `${base}/json/new?${encodeURIComponent(url)}`;
  let res = await fetch(endpoint, { method: 'PUT' });
  if (!res.ok) res = await fetch(endpoint, { method: 'GET' });
  if (!res.ok) throw new Error(`could not open a tab at ${url}: HTTP ${res.status}`);
  return res.json();
}

// A minimal Chrome DevTools Protocol client over Node's global WebSocket: send(method, params) resolves with the command's result, matched by id.
// No reconnect logic, since this script owns the one connection for the one page it drives for the length of one run.
// When the connection closes or the page's renderer crashes, every command waiting for an answer is rejected, and later commands reject at once.
export class CdpClient {
  constructor(webSocketDebuggerUrl) {
    this.ws = new WebSocket(webSocketDebuggerUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.failure = null;
    const fail = (reason) => {
      this.failure ??= new Error(reason);
      for (const { reject } of this.pending.values()) reject(this.failure);
      this.pending.clear();
    };
    this.ws.addEventListener('close', () => fail('the DevTools connection to the page closed'));
    this.ws.addEventListener('error', () => fail('the DevTools connection to the page failed'));
    this.ws.addEventListener('message', (event) => {
      const message = JSON.parse(event.data);
      if (message.method === 'Inspector.targetCrashed') fail('the page renderer crashed');
      if (message.id !== undefined && this.pending.has(message.id)) {
        const { resolve, reject } = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.error) reject(new Error(message.error.message));
        else resolve(message.result);
      }
    });
  }

  async ready() {
    if (this.ws.readyState === WebSocket.OPEN) return;
    await new Promise((resolve, reject) => {
      this.ws.addEventListener('open', () => resolve(), { once: true });
      this.ws.addEventListener('error', () => reject(new Error('DevTools WebSocket failed to open')), { once: true });
    });
  }

  send(method, params = {}) {
    if (this.failure) return Promise.reject(this.failure);
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // Already closed.
    }
  }
}

// Evaluates `expression` in the page and returns its value, read back as plain JSON.
// Throws when the page does not answer within timeoutMs, for instance while its main thread is blocked.
export async function evaluate(client, expression, timeoutMs = EVALUATE_TIMEOUT_MS) {
  let timer = null;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`the page did not answer a DevTools evaluate within ${timeoutMs / 1000} s (its main thread is blocked or its renderer is gone)`)), timeoutMs);
  });
  let result;
  try {
    result = await Promise.race([client.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: false }), late]);
  } finally {
    clearTimeout(timer);
  }
  if (result.exceptionDetails) {
    const text = result.exceptionDetails.exception?.description || result.exceptionDetails.text;
    throw new Error(`page evaluation failed: ${text}`);
  }
  return result.result.value;
}

// Drives one headless run of tests/parity.html and returns { ok, timedOut, bodyText, pass }.
async function runParity(pageUrl, devtoolsPort) {
  const target = await openTab(devtoolsPort, pageUrl);
  const client = new CdpClient(target.webSocketDebuggerUrl);
  await client.ready();
  await client.send('Runtime.enable');
  await client.send('Inspector.enable').catch(() => {});
  // Surface the page's own console errors and uncaught exceptions as they happen, for the FAIL case where a device request error stops main() before any section prints anything.
  client.ws.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    if (message.method === 'Runtime.exceptionThrown') {
      const detail = message.params.exceptionDetails;
      console.error(`page exception: ${detail.exception?.description || detail.text}`);
    } else if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
      console.error(`page console.error: ${message.params.args.map((a) => a.value ?? a.description).join(' ')}`);
    }
  });

  const deadline = Date.now() + TIMEOUT_MS;
  let finished = null;
  while (Date.now() < deadline) {
    const state = await evaluate(
      client,
      "(() => { const r = window.parityResult; return JSON.stringify({ ready: !!(r && r.done), pass: r ? !!r.pass : null }); })()",
      Math.max(1000, Math.min(EVALUATE_TIMEOUT_MS, deadline - Date.now())),
    );
    const parsed = JSON.parse(state);
    if (parsed.ready) {
      finished = parsed;
      break;
    }
    await sleep(POLL_MS);
  }

  const bodyText = await evaluate(client, 'document.body.innerText');
  client.close();
  return { timedOut: finished === null, pass: finished ? finished.pass : false, bodyText };
}

async function main() {
  const executable = findBrowser();
  if (!executable) {
    console.error(
      'No browser found. Set LENSED_BROWSER to a Chromium based browser executable, or install Microsoft Edge or Google Chrome.',
    );
    process.exitCode = 1;
    return;
  }
  console.log(`browser: ${executable}`);
  console.log(`flags: ${CHROMIUM_FLAGS.join(' ')}`);

  await sweepOrphans().catch((err) => console.error(`could not check for browsers left by earlier runs: ${err.message}`));
  const site = await startStaticServer(ROOT);
  let browser = null;
  try {
    browser = await launchBrowser(executable);
    const pageUrl = `http://127.0.0.1:${site.port}${PARITY_PATH}`;
    console.log(`page: ${pageUrl}`);
    const result = await runParity(pageUrl, browser.port);
    console.log('');
    console.log(result.bodyText);
    console.log('');
    if (result.timedOut) {
      console.error(`timed out after ${TIMEOUT_MS} ms waiting for every section to print PASS or FAIL.`);
      process.exitCode = 1;
    } else {
      process.exitCode = result.pass ? 0 : 1;
    }
  } finally {
    if (browser) await browser.kill();
    await site.close();
  }
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) {
  main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
