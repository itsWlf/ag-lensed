#!/usr/bin/env node
// Renders the library gallery's preview of every lens that has none stored, headlessly.
// Usage: node tools/thumbs.mjs [--port N]
// Starts serve.py on a port of its own, opens the app page in the headless browser of tools/parity.mjs, and asks host/web/panes/lensPreview.js for the preview of each lens the listing reports without one.
// The page renders and stores them as the gallery does for a card in view: beside the lenses for a lens of the repository, in the project folder for a lens of a linked folder.
// Prints the count stored and the lenses that could not be rendered, and exits 0 when none failed.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT, findBrowser, sleep, sweepOrphans, launchBrowser, openTab, CdpClient, evaluate } from './parity.mjs';

const START_TIMEOUT_MS = 60000;
const POLL_MS = 2000;
// A render that has not finished after this long counts as stuck and ends the run.
const STALL_MS = 180000;

function pythonExecutable() {
  for (const relative of ['host/py/.venv/Scripts/python.exe', 'host/py/.venv/bin/python']) {
    const candidate = join(ROOT, relative);
    if (existsSync(candidate)) return candidate;
  }
  return process.platform === 'win32' ? 'python' : 'python3';
}

async function waitFor(url, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(url);
      if (res.ok) return true;
    } catch {
      // Not up yet.
    }
    await sleep(250);
  }
  return false;
}

// The page side: asks for each missing preview in turn and keeps the counts on window.__thumbs.
const PAGE_SCRIPT = `(async () => {
  const state = window.__thumbs = { total: 0, done: 0, failed: [], finished: false, error: null };
  try {
    const { previewUrl, PREVIEW_VERSION } = await import('/host/web/panes/lensPreview.js');
    const listing = await (await fetch('/api/lenses?thumbs=' + PREVIEW_VERSION, { cache: 'no-store' })).json();
    const missing = listing.lenses.filter((e) => !e.thumb && !e.error && (e.kind === 'rig' || e.kind === 'pbrt' || /\\.(json|txt|dat)$/.test(e.path)));
    state.total = missing.length;
    for (const entry of missing) {
      try {
        await previewUrl(entry);
      } catch (err) {
        state.failed.push(entry.path + ': ' + err.message);
      }
      state.done++;
    }
    // Storing is not awaited by the page module, so the last writes get a moment.
    await new Promise((r) => setTimeout(r, 1500));
  } catch (err) {
    state.error = String(err && err.message || err);
  }
  state.finished = true;
})()`;

async function main() {
  const executable = findBrowser();
  if (!executable) {
    console.error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable, or install Microsoft Edge or Google Chrome.');
    process.exitCode = 1;
    return;
  }
  const at = process.argv.indexOf('--port');
  const port = at >= 0 ? Number(process.argv[at + 1]) : 8290 + (process.pid % 500);
  const server = spawn(pythonExecutable(), [join(ROOT, 'serve.py'), String(port)], { cwd: ROOT, stdio: 'ignore' });
  let browser = null;
  let client = null;
  try {
    const base = `http://127.0.0.1:${port}`;
    if (!(await waitFor(`${base}/api/lenses`, START_TIMEOUT_MS))) throw new Error(`serve.py did not answer on port ${port}`);
    await sweepOrphans().catch(() => {});
    browser = await launchBrowser(executable);
    const target = await openTab(browser.port, 'about:blank');
    client = new CdpClient(target.webSocketDebuggerUrl);
    await client.ready();
    await client.send('Runtime.enable');
    await client.send('Page.enable');
    await client.send('Page.navigate', { url: `${base}/index.html` });
    const deadline = Date.now() + START_TIMEOUT_MS;
    let started = false;
    while (Date.now() < deadline && !started) {
      started = await evaluate(client, "document.readyState === 'complete' && typeof window.lensed === 'object' && window.lensed !== null").catch(() => false);
      if (!started) await sleep(250);
    }
    if (!started) throw new Error('the app page did not start');
    await evaluate(client, PAGE_SCRIPT + '; 0');
    let last = -1;
    let lastChange = Date.now();
    for (;;) {
      await sleep(POLL_MS);
      const state = JSON.parse(await evaluate(client, 'JSON.stringify(window.__thumbs || null)'));
      if (!state) continue;
      if (state.done !== last) {
        last = state.done;
        lastChange = Date.now();
        process.stdout.write(`\r${state.done} of ${state.total}`);
      }
      if (state.finished) {
        process.stdout.write('\n');
        if (state.error) throw new Error(state.error);
        console.log(`${state.total - state.failed.length} previews stored, ${state.failed.length} lenses not rendered`);
        for (const f of state.failed) console.log('  ' + f);
        process.exitCode = state.failed.length ? 1 : 0;
        break;
      }
      if (Date.now() - lastChange > STALL_MS) throw new Error(`no preview finished in ${STALL_MS / 1000} s, at ${state.done} of ${state.total}`);
    }
  } finally {
    client?.close();
    if (browser) await browser.kill();
    server.kill();
  }
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) {
  main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
