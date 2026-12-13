// Equivalence of the native viewport with the browser viewport inside the desktop shell (docs/APP.md, Native viewport).
// Launches the debug build (app/src-tauri/target/debug/lensed.exe, built by cargo build) with its own WebView2 data folder, drives the page over the WebView2 debug port, and closes it with a close request, so the shell stops its sidecar.
// The scene is the Double Gauss test emitter scene of native_equivalence.rs (every artifact section on, the test emitter at (6, 4) degrees with radiance 24 and radius 0.3 degrees) with the sensor noise off, since its random numbers are hashed on the GPU and differ between backends.
// Both engines draw it in the viewport, and the sum and peak of each one's linear readback at exposure 0 (the peak readout's readback) agree within 1e-4 relative.
// The native engine's RGBA8 display frame, drawn with the page's native view (app.viewportEngine.nativeView, which carries the view transform) at the sensor size, matches the browser engine's canvas within one code value on at least 99.9 percent of the pixels, at exposures 0 and 4 stops, for that scene and for the Double Gauss rig as it is (no sensor response, so the composite's display entry point draws it).
// The canvas is read inside the browser engine's own submit, before the frame is presented, since a WebGPU canvas keeps no copy of a presented frame.
// Run with: node --test app/src-tauri/tests/viewport_equivalence.mjs (the test skips when the debug build is absent).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const EXE = join(HERE, '..', 'target', 'debug', 'lensed.exe');
const TOLERANCE = 1e-4;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Starts the shell and resolves to {proc, debugPort, close} once it prints its debug port.
export async function launchShell() {
  const dataDir = mkdtempSync(join(tmpdir(), 'lensed-viewport-webview-'));
  const proc = spawn(EXE, [], { env: { ...process.env, WEBVIEW2_USER_DATA_FOLDER: dataDir }, stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  const debugPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no debug port within 90 s: ${stderr}`)), 90000);
    proc.stderr.on('data', (chunk) => {
      stderr += chunk.toString();
      const m = stderr.match(/remote debugging on http:\/\/127\.0\.0\.1:(\d+)\/json/);
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
    });
    proc.once('exit', (code) => reject(new Error(`the shell exited with ${code}: ${stderr}`)));
  });
  const close = async () => {
    // The page closes the window through the shell's close command, which does not ask about unsaved changes (docs/APP.md, Scene files).
    if (proc.exitCode === null) {
      const page = await connectPage(debugPort).catch(() => null);
      if (page) {
        await page.eval("await window.__TAURI__.core.invoke('lensed_close_window'); return true;").catch(() => false);
        page.close();
        await Promise.race([new Promise((r) => proc.once('exit', r)), sleep(15000)]);
      }
    }
    if (proc.exitCode === null) {
      // A close request without /F, which the shell answers by stopping its sidecar and exiting.
      try {
        execFileSync('taskkill', ['/PID', String(proc.pid)], { stdio: 'ignore' });
      } catch {
        // Already gone.
      }
      const exited = await Promise.race([new Promise((r) => proc.once('exit', () => r(true))), sleep(15000).then(() => false)]);
      if (!exited) execFileSync('taskkill', ['/PID', String(proc.pid), '/T', '/F'], { stdio: 'ignore' });
    }
    await sleep(500);
    rmSync(dataDir, { recursive: true, force: true });
  };
  return { proc, debugPort, close };
}

// A minimal DevTools Protocol client over Node's global WebSocket.
export class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.id = 1;
    this.pending = new Map();
    this.ws.addEventListener('message', (event) => {
      const m = JSON.parse(event.data);
      const p = m.id !== undefined && this.pending.get(m.id);
      if (!p) return;
      this.pending.delete(m.id);
      if (m.error) p.reject(new Error(m.error.message));
      else p.resolve(m.result);
    });
  }

  open() {
    return new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true });
      this.ws.addEventListener('error', () => reject(new Error('DevTools WebSocket failed')), { once: true });
    });
  }

  send(method, params = {}) {
    const id = this.id++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  // Evaluates an async expression in the page and returns its JSON value.
  async eval(expression) {
    const r = await this.send('Runtime.evaluate', { expression: `(async () => { ${expression} })()`, returnByValue: true, awaitPromise: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result.value;
  }

  close() {
    this.ws.close();
  }
}

// Connects to the shell's page once it is served by the sidecar.
export async function connectPage(debugPort) {
  const end = Date.now() + 90000;
  while (Date.now() < end) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${debugPort}/json`)).json();
      const page = targets.find((t) => t.type === 'page' && t.url.startsWith('http://127.0.0.1:'));
      if (page) {
        const cdp = new Cdp(page.webSocketDebuggerUrl);
        await cdp.open();
        // The target can be listed before its document has the sidecar's origin.
        while (Date.now() < end) {
          const ready = await cdp.eval("return location.origin.startsWith('http://127.0.0.1') && document.readyState === 'complete';").catch(() => false);
          if (ready) return cdp;
          await sleep(250);
        }
        cdp.close();
      }
    } catch {
      // Not up yet.
    }
    await sleep(250);
  }
  throw new Error('the page did not appear on the debug port');
}

// Page code: waits for the app and its native viewport, then loads the scene of this test.
export const LOAD_SCENE = `
  const { app, docFromRig } = await import(location.origin + '/host/web/app.js');
  for (let i = 0; i < 600 && !(app.viewportEngine && app.viewportEngine.native); i++) await new Promise((r) => setTimeout(r, 50));
  if (!app.viewportEngine?.native) throw new Error('the native viewport did not start');
  const doc = await (await fetch('/lenses/dgauss.50mm.json')).json();
  const set = (path, v) => { const k = path.split('.'); let o = doc; for (const x of k.slice(0, -1)) o = o[x] ??= {}; o[k.at(-1)] = v; };
  set('render.primary', true);
  set('render.ghosts', true);
  set('render.primarySource', 'emitters');
  for (const s of ['starburst', 'glare', 'lensBlur', 'sensor.bloom', 'sensor.halation', 'sensor.dust']) set(s + '.enabled', true);
  for (const side of ['front', 'rear']) for (const k of ['dust', 'scratches', 'smudge', 'haze']) set('contamination.' + side + '.' + k + '.enabled', true);
  for (const k of ['olpf', 'mosaic', 'grain', 'highlights']) set('sensor.' + k + '.enabled', true);
  set('sensor.noise.enabled', false);
  app.replaceDoc(docFromRig(doc), 'viewport equivalence');
  app.updateScene((s) => { s.emitters.manual[0] = { on: true, xDeg: 6, yDeg: 4, intensity: 24, sizeDeg: 0.3 }; });
  await new Promise((r) => setTimeout(r, 200));
  return { emitters: app.emitters.length, cols: app.rig.sensor.cols, rows: app.rig.sensor.rows };
`;

// Page code: draws the scene with one engine and reads it back.
export const READBACK = (mode) => `
  const { app } = await import(location.origin + '/host/web/app.js');
  app.viewportEngine.setMode('${mode}');
  await app.viewportEngine.idle();
  return await app.viewportEngine.readback();
`;

// Page code: loads the Double Gauss rig as it is with the default test emitter.
export const LOAD_DEFAULT_RIG = `
  const { app, docFromRig } = await import(location.origin + '/host/web/app.js');
  const doc = await (await fetch('/lenses/dgauss.50mm.json')).json();
  app.replaceDoc(docFromRig(doc), 'viewport equivalence');
  app.updateScene((s) => { s.emitters.manual[0] = { on: true, xDeg: 8, yDeg: 4, intensity: 20000, sizeDeg: 0.1 }; });
  await new Promise((r) => setTimeout(r, 200));
  return { emitters: app.emitters.length };
`;

// Page code: the browser engine's canvas at `exposure` stops, read in the engine's submit, against the native display frame at the sensor size, as the fraction of pixels within one code value and the largest difference.
export const COMPARE_DISPLAY = (exposure) => `
  const { app } = await import(location.origin + '/host/web/app.js');
  const canvas = document.querySelector('.viewport-stage canvas');
  const off = new OffscreenCanvas(canvas.width, canvas.height);
  const ctx = off.getContext('2d', { colorSpace: 'srgb' });
  let browser = null;
  const submit = GPUQueue.prototype.submit;
  GPUQueue.prototype.submit = function (buffers) {
    submit.call(this, buffers);
    ctx.drawImage(canvas, 0, 0);
    browser = ctx.getImageData(0, 0, off.width, off.height).data;
  };
  try {
    app.viewportEngine.setMode('browser');
    app.edit((d) => { d.render.exposure = ${exposure}; });
    await app.viewportEngine.idle(60000);
    await new Promise((r) => setTimeout(r, 1500));
    await app.viewportEngine.idle(60000);
  } finally {
    GPUQueue.prototype.submit = submit;
  }
  const { cols, rows } = app.rig.sensor;
  app.viewportEngine.setMode('native');
  await app.viewportEngine.idle(60000);
  // The page's own native view, which carries the view transform the canvas is drawn with, at the sensor size and full quality.
  const view = { ...app.viewportEngine.nativeView, width: cols, height: rows, draft: false };
  if (view.display !== 'rolloff' && view.display !== 'clip') throw new Error('the native view names no view transform: ' + view.display);
  const { arrived } = await app.viewportEngine.native.frame(view);
  const f = await arrived;
  let within = 0;
  let worst = 0;
  for (let i = 0; i < f.width * f.height; i++) {
    let d = 0;
    for (let c = 0; c < 3; c++) d = Math.max(d, Math.abs(f.pixels[i * 4 + c] - browser[i * 4 + c]));
    if (d <= 1) within++;
    worst = Math.max(worst, d);
  }
  return { canvas: [off.width, off.height], frame: [f.width, f.height], within: within / (f.width * f.height), worst };
`;

const relative = (a, b) => (a === b ? 0 : Math.abs(a - b) / Math.max(Math.abs(a), Math.abs(b), 1e-30));

test('the native viewport matches the browser viewport', { skip: !existsSync(EXE) && `${EXE} is absent`, timeout: 300000 }, async () => {
  const shell = await launchShell();
  try {
    const cdp = await connectPage(shell.debugPort);
    try {
      const loaded = await cdp.eval(LOAD_SCENE);
      assert.equal(loaded.emitters, 1);
      const native = await cdp.eval(READBACK('native'));
      const browser = await cdp.eval(READBACK('browser'));
      const again = await cdp.eval(READBACK('native'));
      console.log(`native  ${native.width} x ${native.height} sum ${native.sum} peak ${native.peak}`);
      console.log(`browser ${browser.width} x ${browser.height} sum ${browser.sum} peak ${browser.peak}`);
      console.log(`sum rel ${relative(native.sum, browser.sum).toExponential(2)}, peak rel ${relative(native.peak, browser.peak).toExponential(2)}`);
      assert.equal(native.engine, 'native');
      assert.equal(browser.engine, 'browser');
      assert.deepEqual([native.width, native.height], [browser.width, browser.height]);
      assert.ok(native.sum > 0 && native.peak > 0);
      assert.ok(relative(native.sum, browser.sum) <= TOLERANCE, `sum: native ${native.sum} browser ${browser.sum}`);
      assert.ok(relative(native.peak, browser.peak) <= TOLERANCE, `peak: native ${native.peak} browser ${browser.peak}`);
      assert.ok(relative(again.sum, native.sum) <= TOLERANCE, `switching back draws the same native frame: ${again.sum} and ${native.sum}`);
    } finally {
      cdp.close();
    }
  } finally {
    await shell.close();
  }
});

test('the native display frame matches the browser canvas', { skip: !existsSync(EXE) && `${EXE} is absent`, timeout: 300000 }, async () => {
  const shell = await launchShell();
  try {
    const cdp = await connectPage(shell.debugPort);
    try {
      for (const [scene, code] of [['every section', LOAD_SCENE], ['the rig as it is', LOAD_DEFAULT_RIG]]) {
        await cdp.eval(code);
        for (const exposure of [0, 4]) {
          const r = await cdp.eval(COMPARE_DISPLAY(exposure));
          console.log(`${scene}, exposure ${exposure}: ${(r.within * 100).toFixed(4)} percent of pixels within one code value, largest difference ${r.worst}`);
          assert.deepEqual(r.frame, r.canvas);
          assert.ok(r.within >= 0.999, `${scene} at exposure ${exposure}: ${r.within} of pixels within one code value`);
        }
      }
    } finally {
      cdp.close();
    }
  } finally {
    await shell.close();
  }
});
