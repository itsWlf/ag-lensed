#!/usr/bin/env node
// Times the page's engine in headless Chrome and checks its error paths, through tools/enginebench.html.
// Usage: node tools/enginebench.mjs frames [scene] | settle [scene] | start | faults | playback [scene] [flicker] | fill [scene] [flicker] | extensions | hostview | cache [scene] [half] | flicker | resources | races [--module <path>]
//   frames  the frame time of a scene (default emitter) after 10 frames: 40 frames drawn and finished, and 10 drawn and read back.
//   settle  a scene set on a new engine and then a change of its iris: the time to the first finished frame that shows the change, to settled, to a finished settled frame, and the longest main thread block.
//   interact  the playback cache steps of an edit (default scene emitter): a capture after one emitter moved, and a present after a change of the starburst gain, the median and longest of 12 runs each.
//   fill  the playback cache of 12 frames of a scene (default emitter) filled and scrubbed: the time of the fill, and the median and longest capture and present; "flicker" turns the rig's flicker on.
//   start   the times from the start of the page load to the engine ready, the first finished frame, and the settled frame.
//   playback  60 frame numbers stepped over a scene as playback steps them, each set, settled, drawn, and finished: frames and packed scenes per second; "flicker" turns the rig's flicker on.
//   extensions  draft quality, cull headroom, ghost energies, and the rim loss ledger read through the engine; exits 1 when a step fails.
//   hostview  the mean code values of a canvas drawn with each display transform, with and without a synthetic host LUT.
//   cache  a frame of a scene (default emitter; "edge" for the edge scatter) with every gate stage captured into a playback cache entry and presented from it, against the frame rendered directly; without "half" it exits 1 when the presented frame is not within 1e-4 of the direct one.
//          "half" stores the entry as rgba16float.
//   flicker  renderLayers with request.frame while the rig flickers, against the same frame set on the scene; exits 1 when the two differ by more than 1e-4.
//   resources  the GPU textures and buffers an engine leaves live over three cycles of scene changes, draft switches, exports, playback cache presents, and plates, and after its disposal; exits 1 when the third cycle leaves more than the first or a disposed engine leaves any.
//   races  calls that overlap on one engine (a frame set while a rig that turns the flicker on is packed, two renderLayers at different frames, a present while the halation changes) and a pack Worker and a pool Worker that die without an error event; exits 1 when a step fails.
//   perf  runs tests/perf.html (the interactive timing probe) and prints its lines; "perf profile" adds the packer's stage times of every pack.
//   --module <path from the repository root> loads the engine wrapper from another file.
//   With LENSED_PACK_PROFILE set in the environment, the settle and playback steps also return the stage times of the packed scenes.
//   faults  a validation error, an uncaptured error and GPU errors of the page during engine calls (device errors that fail no call), a rig that does not pack, a panic of the packer (also with draft settings and cull headroom set), a failed rim loss job and probe job, a pack that fails after its bytes, and a destroyed device, each followed by a frame; exits 1 when a step fails.
// Each run starts one browser, runs one step, prints what the page returns as JSON, and stops the browser.
// The browser is LENSED_BROWSER, else Chrome, else what tools/parity.mjs finds.

import { existsSync } from 'node:fs';

import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient } from './parity.mjs';

const CHROME = ['C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe', 'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe'];
const READY_TIMEOUT_MS = 180000;
// The largest relative difference of a sum or peak the cache and flicker steps accept, the float32 tolerance of tools/refs.mjs.
const TOLERANCE = 1e-4;

async function call(client, expression) {
  const result = await client.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (result.exceptionDetails) throw new Error(`page evaluation failed: ${result.exceptionDetails.exception?.description || result.exceptionDetails.text}`);
  return result.result.value;
}

async function main() {
  const args = process.argv.slice(2);
  const at = args.indexOf('--module');
  const module = at >= 0 ? args.splice(at, 2)[1] : '';
  const [step, scene = 'emitter', flag = ''] = args;
  if (!['frames', 'settle', 'start', 'faults', 'playback', 'extensions', 'hostview', 'perf', 'cache', 'flicker', 'interact', 'fill', 'resources', 'races'].includes(step)) throw new Error('usage: node tools/enginebench.mjs frames [scene] | settle [scene] | start | faults | playback [scene] [flicker] | fill [scene] [flicker] | extensions | hostview | cache [scene] [half] | flicker | resources | races [--module <path>]');
  const executable = (process.env.LENSED_BROWSER && existsSync(process.env.LENSED_BROWSER) && process.env.LENSED_BROWSER) || CHROME.find((p) => existsSync(p)) || findBrowser();
  if (!executable) throw new Error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable.');
  await sweepOrphans().catch(() => {});
  const site = await startStaticServer(ROOT);
  const browser = await launchBrowser(executable);
  const problems = [];
  try {
    const target = await openTab(browser.port, 'about:blank');
    const client = new CdpClient(target.webSocketDebuggerUrl);
    await client.ready();
    client.ws.addEventListener('message', (event) => {
      const m = JSON.parse(event.data);
      if (m.method === 'Runtime.exceptionThrown') problems.push(`exception: ${m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text}`);
      else if (m.method === 'Runtime.consoleAPICalled' && (m.params.type === 'error' || m.params.type === 'warning')) problems.push(`console.${m.params.type}: ${m.params.args.map((x) => x.value ?? x.description).join(' ')}`);
    });
    await client.send('Runtime.enable');
    await client.send('Page.enable');
    if (step === 'perf') {
      await client.send('Page.navigate', { url: `http://127.0.0.1:${site.port}/tests/perf.html${scene === 'profile' ? '?profile=1' : ''}` });
      const end = Date.now() + 480000;
      let result = null;
      while (Date.now() < end && !result && !problems.some((p) => p.startsWith('exception'))) {
        result = await call(client, "window.perf ? document.getElementById('log').textContent : null").catch(() => null);
        if (!result) await sleep(500);
      }
      console.log(result || `the perf page did not finish: ${await call(client, "document.getElementById('log').textContent").catch(() => '')}`);
      if (problems.length) console.log(`page problems:\n${problems.join('\n')}`);
      client.close();
      return;
    }
    await client.send('Page.navigate', { url: `http://127.0.0.1:${site.port}/tools/enginebench.html?bench=1${step === 'start' ? '&start=1' : ''}${process.env.LENSED_PACK_PROFILE ? '&profile=1' : ''}${module ? `&module=${encodeURIComponent(module)}` : ''}` });
    const deadline = Date.now() + READY_TIMEOUT_MS;
    let ready = false;
    while (Date.now() < deadline && !ready) {
      ready = await call(client, "typeof window.bench === 'object' && window.bench !== null").catch(() => false);
      if (!ready) await sleep(100);
    }
    if (!ready) throw new Error(`the page did not start: ${problems.join('; ')}`);
    let out;
    if (step === 'start') out = await call(client, 'window.benchStart');
    else if (step === 'frames') out = await call(client, `window.bench.frames(${JSON.stringify(scene)}, 10, 40)`);
    else if (step === 'settle') out = await call(client, `window.bench.settle(${JSON.stringify(scene)})`);
    else if (step === 'playback') out = await call(client, `window.bench.playback(${JSON.stringify(scene)}, 60, ${flag === 'flicker'})`);
    else if (step === 'extensions') out = await call(client, 'window.bench.extensions()');
    else if (step === 'hostview') out = await call(client, 'window.bench.hostview()');
    else if (step === 'cache') out = await call(client, `window.bench.cache(${JSON.stringify(scene)}, null, ${flag === 'half'})`);
    else if (step === 'flicker') out = await call(client, 'window.bench.flicker()');
    else if (step === 'fill') out = await call(client, `window.bench.fill(${JSON.stringify(scene)}, 12, ${flag === 'flicker'})`);
    else if (step === 'interact') out = await call(client, `window.bench.interact(${JSON.stringify(scene)}, 12)`);
    else if (step === 'resources') out = await call(client, 'window.bench.resources()');
    else if (step === 'races') out = await call(client, 'window.bench.races()');
    else out = await call(client, 'window.bench.faults()');
    console.log(JSON.stringify(out, null, 1));
    if (problems.length) console.log(`page problems:\n${problems.join('\n')}`);
    if ((step === 'faults' || step === 'extensions' || step === 'resources' || step === 'races') && !out.ok) process.exitCode = 1;
    if (step === 'cache' && !flag) {
      const d = out.presentedAgainstDirect;
      if (d.sum > TOLERANCE || d.peak > TOLERANCE) {
        console.log(`over ${TOLERANCE}: the presented frame against the direct one`);
        process.exitCode = 1;
      }
    }
    if (step === 'flicker' && out.askedAgainstSet.rel > TOLERANCE) process.exitCode = 1;
    client.close();
  } finally {
    await browser.kill();
    await site.close();
  }
}

main().catch((err) => { console.error(err); process.exitCode = 1; });
