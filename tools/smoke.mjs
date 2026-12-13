#!/usr/bin/env node
// Loads the app page (index.html) headlessly and fails on any page exception or console error.
// Usage: node tools/smoke.mjs
// The check also fails unless the engine (host/web/gpu/wasmEngine.js) drew a frame to the viewport canvas, reported no error, and the canvas shows a pixel that is not black.
// Uses the static server, headless browser, and DevTools client of tools/parity.mjs, so the page loads as the parity page does: no sidecar, no host link.
// The page counts as started once it has set window.lensed (host/web/app.js); the check then waits SETTLE_MS more, so the first frames draw and their errors are caught.
// A browser only module that fails to load (a syntax error, a missing export) stops the page before window.lensed, so it fails here even when the Node suite never imports it.
// Prints every exception and console error, and exits 0 when there was none and the page started, 1 otherwise.

import { pathToFileURL } from 'node:url';

import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient, evaluate } from './parity.mjs';
import { decodePng } from './png.mjs';

const PAGE_PATH = '/index.html';
const START_TIMEOUT_MS = 60000;
const SETTLE_MS = 5000;
// Time after the document has loaded within which the page must start; a module that failed to load never starts it.
const LOADED_GRACE_MS = 15000;
const POLL_MS = 250;

// Drives one load of the app page and returns { started, problems }, problems being the exception and console error texts in order.
// problems also lists what shows the engine did not draw the viewport.
async function runSmoke(pageUrl, devtoolsPort) {
  const target = await openTab(devtoolsPort, 'about:blank');
  const client = new CdpClient(target.webSocketDebuggerUrl);
  await client.ready();
  const problems = [];
  client.ws.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    if (message.method === 'Runtime.exceptionThrown') {
      const detail = message.params.exceptionDetails;
      problems.push(`page exception: ${detail.exception?.description || detail.text}`);
    } else if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
      problems.push(`page console.error: ${message.params.args.map((a) => a.value ?? a.description).join(' ')}`);
    }
  });
  // Runtime is enabled before the page loads, so an exception thrown while its modules load is reported.
  await client.send('Runtime.enable');
  await client.send('Page.enable');
  await client.send('Page.navigate', { url: pageUrl });

  const deadline = Date.now() + START_TIMEOUT_MS;
  let started = false;
  let loadedAt = null;
  while (Date.now() < deadline) {
    const state = await evaluate(client, "JSON.stringify({ loaded: document.readyState === 'complete', started: typeof window.lensed === 'object' && window.lensed !== null })").catch(() => null);
    const parsed = state ? JSON.parse(state) : { loaded: false, started: false };
    started = parsed.loaded && parsed.started;
    if (started) break;
    if (parsed.loaded && loadedAt === null) loadedAt = Date.now();
    if (loadedAt !== null && Date.now() - loadedAt > LOADED_GRACE_MS) break;
    await sleep(POLL_MS);
  }
  if (started) await sleep(SETTLE_MS);
  if (started) problems.push(...(await engineFrame(client)));
  client.close();
  return { started, problems };
}

// What shows the engine did not draw the viewport, as a list of sentences: its counts (engineCounts of wasmEngine.js) and the pixels of the viewport canvas in a screenshot.
async function engineFrame(client) {
  const out = [];
  const read = await client.send('Runtime.evaluate', { expression: "import('/host/web/gpu/wasmEngine.js').then((m) => JSON.stringify(m.engineCounts))", awaitPromise: true, returnByValue: true });
  const counts = JSON.parse(read.result.value);
  console.log(`engine: ${JSON.stringify(counts)}`);
  if (!counts.canvasFrames) out.push('the engine drew no frame to a canvas');
  if (counts.errors) out.push(`the engine reported ${counts.errors} errors`);
  if (counts.deviceErrors) out.push(`the engine's device reported ${counts.deviceErrors} errors`);
  const rect = JSON.parse(await evaluate(client, "JSON.stringify((() => { const r = document.querySelector('canvas.gpu').getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })())"));
  const shot = await client.send('Page.captureScreenshot', { format: 'png', clip: { ...rect, scale: 1 } });
  const image = decodePng(Buffer.from(shot.data, 'base64'));
  let lit = 0;
  for (let i = 0; i < image.data.length; i += 4) if (image.data[i] + image.data[i + 1] + image.data[i + 2] > 0) lit += 1;
  console.log(`viewport canvas: ${image.width} by ${image.height}, ${lit} pixels not black`);
  if (!lit) out.push('the viewport canvas is black');
  return out;
}

async function main() {
  const executable = findBrowser();
  if (!executable) {
    console.error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable, or install Microsoft Edge or Google Chrome.');
    process.exitCode = 1;
    return;
  }
  console.log(`browser: ${executable}`);
  await sweepOrphans().catch((err) => console.error(`could not check for browsers left by earlier runs: ${err.message}`));
  const site = await startStaticServer(ROOT);
  let browser = null;
  try {
    browser = await launchBrowser(executable);
    const pageUrl = `http://127.0.0.1:${site.port}${PAGE_PATH}`;
    console.log(`page: ${pageUrl}`);
    const { started, problems } = await runSmoke(pageUrl, browser.port);
    for (const p of problems) console.log(p);
    if (!started) console.log('FAIL: the page did not set window.lensed');
    else if (problems.length) console.log(`FAIL: ${problems.length} page exceptions or console errors`);
    else console.log(`PASS: the page started and ran ${SETTLE_MS} ms with no exception or console error`);
    process.exitCode = started && problems.length === 0 ? 0 : 1;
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
