#!/usr/bin/env node
// Drives the app page (index.html) headlessly through its main controls and checks the result of each step.
// Usage: node tools/uicheck.mjs
// Uses the static server, headless browser, and DevTools client of tools/parity.mjs, so the page runs as in tools/smoke.mjs: no sidecar, no host link.
// Clicks, drags, and keys go through the DevTools Input domain onto the elements a person would use, found by their data-doc keys (host/web/docs/text/*.js).
// A frame counts as drawn when the viewport's frame text is written with a frame time (host/web/panes/viewport.js drawFrame), and the viewport is then idle (app.viewportEngine.idle).
// The lens library reads a listing of the top level lenses in place of lenses/.thumbs/index.json, served through the DevTools Fetch domain, as a static copy of the app reads its own listing.
// The web startup scene is answered with 404 through the same domain, so the page starts as the app starts without a startup scene.
// Any page exception or console error fails the step it happened in.
// The focus picker steps run in a second tab on a serve.py of their own (the sidecar reads the EXR plates and answers /api/depth/sample), with the EXR files of the folder in LENSED_DEPTH_SAMPLES (DEPTH_FILES) and the Python of LENSED_PYTHON or host/py/.venv; without either they print skip.
// The lens pack steps run in a third tab on a serve.py whose user lens folder is a temporary one (APPDATA, HOME, and XDG_DATA_HOME point into a temporary folder): they install the fixture pack (PACK_ZIP) through the library's Install button, open its lens, open a saved scene after the pack is removed, and refuse a zip that is not a pack; without the lensed command line (engine/target/release/lensed) they print skip.
// The Lens packs panel steps follow on the same page: they open the panel, install the fixture pack with the panel's Install button through the file chooser the click opens, read its row, license line, and readme, filter the library by the pack, and remove it, answering the question Remove asks first with Cancel and then with Remove.
// With LENSED_UICHECK_SHOTS naming a folder, the panel steps save packs-panel-empty.png and packs-panel-installed.png there.
// The scene file steps save through the page's downloads into a temporary folder and open the saved files by dropping them on the page, as a browser does (docs/SCENE.md, Scene files); the page's dialogs (the unsaved changes question) are answered as each step sets.
// Prints one line per step, ok, FAIL with the reason, or skip with the reason, and exits 0 when every step passed, 1 otherwise.

import { readFile, readdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { createServer } from 'node:net';
import { spawn } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient } from './parity.mjs';

const PAGE_PATH = '/index.html';
const START_TIMEOUT_MS = 60000;
const FRAME_TIMEOUT_MS = 30000;
const POLL_MS = 50;
const WIDTH = 1600;
const HEIGHT = 1000;
// Frames of the sequence built in the page, and their size in pixels.
const SEQ_FRAMES = 8;
const SEQ_W = 96;
const SEQ_H = 54;
// The library lens the check opens, and the scrub values it types.
const LIBRARY_LENS = 'lenses/dgauss.50mm.json';
const TYPED_EXPOSURE = 1.5;
// The zoom lens the check opens, and the focal length it types into the quick panel's zoom field.
const ZOOM_LENS = 'lenses/zoom-nikkor-1981.80mm.json';
const TYPED_FOCAL = 135;
// A zoom lens of lenses/patents/photo whose zoom states come from its source, and the focal length typed for it.
const PATENT_ZOOM_LENS = 'lenses/patents/photo/US007075731_Example01P.json';
const PATENT_TYPED_FOCAL = 50;
// The fixture lens pack the pack steps install, its id, and the reference of its lens (docs/PACKS.md, Test fixture).
const PACK_ZIP = join(ROOT, 'tests', 'fixtures', 'packs', 'lensed-test.fixture-1.0.0.zip');
const PACK_ID = 'lensed-test.fixture';
const PACK_REF = `pack:${PACK_ID}/tessar-1902.50mm.json`;
const PACK_SUMMARY = 'Installed Lensed Test Fixture 1.0.0 (1 lens)';
// The question asked before the fixture pack is removed.
const PACK_QUESTION = 'Remove Lensed Test Fixture 1.0.0 from the user lens folder?';
// The command line serve.py installs packs through.
const LENSED_CLI = join(ROOT, 'engine', 'target', 'release', process.platform === 'win32' ? 'lensed.exe' : 'lensed');
// The largest frame the check draws, in pixels.
const MAX_COLS = 1920;
const MAX_ROWS = 1280;

// The files the focus picker steps read from the folder in LENSED_DEPTH_SAMPLES: an RGBA plate with a Z channel in meters whose window shows the sky (Z at or past 1e9 m), and three depth layers whose nearest covers part of the frame at about 0.8 m.
const DEPTH_FILES = { plate: 'attic_shot01_depth.exr', near: 'depth_near.exr', mid: 'depth_mid.exr', far: 'depth_far.exr' };
// The depth a pick inside the near layer gives, in mm, and the tolerance of that check.
const NEAR_DEPTH_MM = 800;
const NEAR_TOLERANCE_MM = 100;
// The relative agreement of the plane in focus with the depth the route answers.
const FOCUS_REL_TOL = 1e-6;
// The status line while the picker is armed (ARMED_TEXT of host/web/panes/focusPick.js).
const ARMED_TEXT = 'Click the viewport to set the focus; Shift click keeps picking, Escape cancels.';
// Milliseconds between two samples of the frame progress, the indicator's own refresh (TICK_MS of host/web/ui/frameProgress.js).
const PROGRESS_SAMPLE_MS = 100;
// The CPU slowdown of the page while the frame progress steps watch a frame's work.
const CPU_THROTTLE = 20;
// Milliseconds serve.py has to answer /api/health.
const SIDECAR_START_MS = 60000;

// Key definitions for Input.dispatchKeyEvent.
const KEYS = {
  Enter: { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' },
  Escape: { key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 },
  F1: { key: 'F1', code: 'F1', windowsVirtualKeyCode: 112 },
  Space: { key: ' ', code: 'Space', windowsVirtualKeyCode: 32, text: ' ' },
  z: { key: 'z', code: 'KeyZ', windowsVirtualKeyCode: 90 },
  y: { key: 'y', code: 'KeyY', windowsVirtualKeyCode: 89 },
  s: { key: 's', code: 'KeyS', windowsVirtualKeyCode: 83 },
  ArrowUp: { key: 'ArrowUp', code: 'ArrowUp', windowsVirtualKeyCode: 38 },
  ArrowLeft: { key: 'ArrowLeft', code: 'ArrowLeft', windowsVirtualKeyCode: 37 },
};
// Modifier bits of the Input domain.
const ALT = 1;
const CTRL = 2;
const SHIFT = 8;
// Milliseconds a download has to appear in the downloads folder.
const DOWNLOAD_TIMEOUT_MS = 15000;

// Builds the lens listing of the top level lenses/*.json files, in the shape of lenses/.thumbs/index.json (serve.py write_lens_index).
async function lensListing() {
  const dir = join(ROOT, 'lenses');
  const lenses = [];
  for (const name of (await readdir(dir)).filter((n) => n.endsWith('.json')).sort()) {
    const json = JSON.parse(await readFile(join(dir, name), 'utf8'));
    lenses.push({ name, path: `lenses/${name}`, kind: 'rig', title: json.name || name, meta: json.meta || {}, thumb: false });
  }
  return { thumbs: '', lenses };
}

// Page side helpers: the frame counter over the viewport's frame text.
const PAGE_HELPERS = `(() => {
  const text = document.querySelector('#pane-viewport > header > span.frame-text');
  if (!text) throw new Error('the viewport frame text was not found');
  const state = { frames: 0, errors: 0, text: text.textContent };
  // The frame progress writes the label on every refresh, so a frame counts when the label changes to a frame time, with or without its stale tag.
  new MutationObserver(() => {
    const next = text.textContent;
    if (next === state.text) return;
    state.text = next;
    if (/^(stale {2})?\\d+(\\.\\d+)? ms/.test(next)) state.frames++;
    else if (next === 'render error' || next === 'failed') state.errors++;
  }).observe(text, { childList: true, characterData: true, subtree: true });
  window.__uicheck = state;
  return true;
})()`;

// Page side sampler of the viewport's frame progress (app.viewportEngine.progress) every PROGRESS_SAMPLE_MS and at every change of the frame text: start() clears and starts it, stop() ends it and returns the samples.
const PROGRESS_SAMPLER = `(() => {
  let timer = 0;
  let samples = [];
  const take = () => {
    const p = window.lensed.viewportEngine.progress;
    samples.push({ t: performance.now(), label: p.label, busy: p.busy, shown: p.shown, bar: p.bar, fill: p.fill });
  };
  // Every change of the label is taken as well, since a busy page may run the interval late.
  const label = document.querySelector('#pane-viewport > header > span.frame-text');
  let watching = false;
  new MutationObserver(() => { if (watching) take(); }).observe(label, { childList: true, characterData: true, subtree: true });
  window.__progress = {
    start() {
      clearInterval(timer);
      samples = [];
      watching = true;
      take();
      timer = setInterval(take, ${PROGRESS_SAMPLE_MS});
      return true;
    },
    stop() {
      clearInterval(timer);
      watching = false;
      take();
      return samples;
    },
  };
  return true;
})()`;

// A label of work in progress (describeProgress of host/web/ui/frameProgress.js), with its draft or stale tag.
const WORK_LABEL = /^((draft|stale) {2})?(packing|uploading|rendering|loading|finishing)/;
// The frame text of a painted frame (host/web/panes/viewport.js drawFrame).
const FRAME_LABEL = /^\d+(\.\d+)? ms/;

class Page {
  constructor(client) {
    this.client = client;
  }

  async eval(expression, awaitPromise = false) {
    const r = await this.client.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise });
    if (r.exceptionDetails) throw new Error(`page evaluation failed: ${r.exceptionDetails.exception?.description || r.exceptionDetails.text}`);
    return r.result.value;
  }

  async waitFor(expression, what, timeoutMs = 10000) {
    const end = Date.now() + timeoutMs;
    for (;;) {
      const v = await this.eval(expression).catch(() => null);
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out after ${timeoutMs} ms waiting for ${what}`);
      await sleep(POLL_MS);
    }
  }

  frames() {
    return this.eval('window.__uicheck.frames');
  }

  // Waits for a frame drawn after the count `since`, then for the viewport to be idle.
  async frameAfter(since, timeoutMs = FRAME_TIMEOUT_MS) {
    await this.waitFor(`window.__uicheck.frames > ${since}`, 'a new viewport frame', timeoutMs);
    await this.eval(`window.lensed.viewportEngine.idle(${timeoutMs})`, true);
    const errors = await this.eval('window.__uicheck.errors');
    if (errors) throw new Error('the viewport frame text shows "render error" or "failed"');
  }

  // Scrolls an element into view and returns the center of its box, failing when it is hidden or covered.
  async center(selector) {
    const p = await this.eval(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return { error: 'not found' };
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) return { error: 'not shown' };
      const x = r.left + r.width / 2;
      const y = r.top + r.height / 2;
      const top = document.elementFromPoint(x, y);
      const hit = !!top && (top === el || el.contains(top) || top.contains(el) && top.tagName === 'LABEL');
      return { x, y, hit, top: top ? top.tagName.toLowerCase() + (top.className && typeof top.className === 'string' ? '.' + top.className.trim().split(/\\s+/).join('.') : '') : 'nothing' };
    })()`);
    if (p.error) throw new Error(`${selector}: ${p.error}`);
    if (!p.hit) throw new Error(`${selector} is covered by ${p.top}`);
    return p;
  }

  mouse(type, x, y, extra = {}) {
    return this.client.send('Input.dispatchMouseEvent', { type, x, y, ...extra });
  }

  // Opens every closed group (host/web/ui/layout.js group) around an element by clicking the group's header title.
  async reveal(selector) {
    for (let i = 0; i < 8; i++) {
      const key = await this.eval(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        let closed = null;
        for (let g = el && el.closest('section.group'); g; g = g.parentElement && g.parentElement.closest('section.group')) if (g.classList.contains('closed')) closed = g;
        return closed ? closed.dataset.groupKey : null;
      })()`);
      if (!key) return;
      const head = `section.group[data-group-key="${key}"] > .ghead > span`;
      await this.click(head);
      await this.waitFor(`!document.querySelector('section.group[data-group-key="${key}"]').classList.contains('closed')`, `the ${key} group to open`, 3000);
    }
  }

  async click(selector, modifiers = 0) {
    const { x, y } = await this.center(selector);
    await this.mouse('mouseMoved', x, y, { modifiers });
    await this.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1, modifiers });
    await this.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount: 1, modifiers });
  }

  // Double clicks an element as a pointer does: two presses, the second with a click count of 2.
  async dblclick(selector) {
    const { x, y } = await this.center(selector);
    await this.mouse('mouseMoved', x, y);
    for (const clickCount of [1, 2]) {
      await this.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount });
      await this.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount });
    }
  }

  async hover(selector) {
    const { x, y } = await this.center(selector);
    await this.mouse('mouseMoved', x, y);
  }

  async key(name, modifiers = 0) {
    const k = KEYS[name];
    await this.client.send('Input.dispatchKeyEvent', { type: 'keyDown', modifiers, ...k, ...(modifiers & (CTRL | ALT) ? { text: undefined } : {}) });
    await this.client.send('Input.dispatchKeyEvent', { type: 'keyUp', modifiers, key: k.key, code: k.code, windowsVirtualKeyCode: k.windowsVirtualKeyCode });
  }

  type(text) {
    return this.client.send('Input.insertText', { text });
  }

  // Clicks a scrub field, types a value, and commits it with Enter (host/web/ui/scrub.js).
  async typeInto(selector, text) {
    await this.reveal(selector);
    await this.click(selector);
    await this.waitFor(`document.activeElement === document.querySelector(${JSON.stringify(selector)}) && !document.activeElement.readOnly`, `${selector} to take typing`, 3000);
    await this.type(text);
    await this.key('Enter');
  }

  isShown(selector) {
    return this.eval(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); return !!el && !el.classList.contains('hidden') && el.getClientRects().length > 0; })()`);
  }
}

// Paths whose values differ between two rigs, leaving out fields only `after` has, such as a section a switch added with its defaults.
function changedPaths(before, after, path = '') {
  if (before === null || after === null || typeof before !== 'object' || typeof after !== 'object') {
    return JSON.stringify(before) === JSON.stringify(after) ? [] : [path || '(root)'];
  }
  if (Array.isArray(before) !== Array.isArray(after) || (Array.isArray(before) && before.length !== after.length)) return [path || '(root)'];
  return Object.keys(before).flatMap((k) => changedPaths(before[k], after[k], path ? `${path}.${k}` : k));
}

function expect(cond, message) {
  if (!cond) throw new Error(message);
}

// Returns step(name, fn, cleanup): runs fn, then cleanup when given, prints ok or FAIL with the reason, counts the page's exceptions and console errors of problems against it, and pushes the outcome to results.
function stepper(problems, results) {
  return async function step(name, fn, cleanup = null) {
    const before = problems.length;
    const t0 = Date.now();
    let reason = null;
    try {
      await fn();
    } catch (err) {
      reason = err.message;
    }
    if (cleanup) await cleanup().catch((err) => { reason = reason || `cleanup failed: ${err.message}`; });
    const added = problems.slice(before);
    if (!reason && added.length) reason = `${added.length} page exceptions or console errors, first: ${added[0]}`;
    else if (reason && added.length) reason += `; also ${added[0]}`;
    const secs = ((Date.now() - t0) / 1000).toFixed(1);
    console.log(reason ? `FAIL ${name} (${secs} s): ${reason}` : `ok   ${name} (${secs} s)`);
    results.push(!reason);
    return !reason;
  };
}

async function runChecks(page, problems) {
  const results = [];
  let initialDoc = null;
  const step = stepper(problems, results);
  // The value of every section switch of the current rig (host/web/switches.js), by path.
  const SWITCHES = "(async () => { const m = await import('/host/web/switches.js'); return Object.fromEntries(m.SECTION_SWITCHES.map((p) => [p, m.switchOn(lensed.doc, p)])); })()";

  const started = await step('page starts and draws a first frame', async () => {
    await page.waitFor("document.readyState === 'complete' && typeof window.lensed === 'object' && window.lensed !== null", 'window.lensed', START_TIMEOUT_MS);
    await page.eval(PAGE_HELPERS);
    // The first frame may have been drawn before the counter was installed, so the frame text is read as well.
    await page.waitFor("window.__uicheck.frames > 0 || /^\\d+(\\.\\d+)? ms/.test(window.__uicheck.text)", 'the first viewport frame', FRAME_TIMEOUT_MS);
    await page.eval(`window.lensed.viewportEngine.idle(${FRAME_TIMEOUT_MS})`, true);
    // The library listing is read once at start; the step waits for it so later steps see the lenses.
    await page.waitFor("!document.getElementById('lens-library').disabled", 'the lens library to load');
    // The start lens opens once the library has loaded and no startup scene answered (app.js openStartLens).
    await page.waitFor("(window.lensed.doc.meta?.file || '').startsWith('lenses/')", 'the start lens to open', FRAME_TIMEOUT_MS);
    await page.eval(`window.lensed.viewportEngine.idle(${FRAME_TIMEOUT_MS})`, true);
    initialDoc = await page.eval('JSON.stringify(window.lensed.doc)');
  });
  if (!started) return results;

  await step('the app starts with the lens\'s own effects, the sensor response, and the manual source on, and draws them', async () => {
    // The start rig is the first look's lens (core/switches.js FIRST_LOOK.lens) with its own switches and the first look's rows on (host/web/switches.js firstLook), named by its file in meta.file.
    const want = await page.eval(`(async () => {
      const { normalizeRig } = await import('/core/rig.js');
      const m = await import('/host/web/switches.js');
      const c = await import('/core/switches.js');
      const file = await (await fetch('/lenses/' + c.FIRST_LOOK.lens)).json();
      const rig = m.firstLook(JSON.parse(JSON.stringify(normalizeRig(file))));
      return { name: file.name, file: 'lenses/' + c.FIRST_LOOK.lens, switches: Object.fromEntries(m.SECTION_SWITCHES.map((p) => [p, m.switchOn(rig, p)])), rows: Object.fromEntries(Object.keys(c.ROW_SWITCHES).map((k) => [k, c.rowOn(rig, k)])) };
    })()`, true);
    const start = await page.eval("({ name: lensed.doc.name, file: lensed.doc.meta?.file, shown: document.getElementById('rig-name').textContent })");
    expect(start.name === want.name && start.file === want.file && start.shown.includes(want.name), `the app starts on ${JSON.stringify(start)}, not ${want.name}`);
    const have = await page.eval(SWITCHES, true);
    const wrong = Object.keys(want.switches).filter((p) => have[p] !== want.switches[p]).map((p) => `${p} ${have[p]}`);
    expect(!wrong.length, `the rig starts with ${wrong.join(', ')}, the start lens's first look differs`);
    expect(want.rows.sensorResponse && want.rows.primary && want.rows.ghosts, `the first look's rows are ${JSON.stringify(want.rows)}`);
    const rows = await page.eval(`(() => {
      const out = {};
      for (const d of lensed.layers.rows) {
        const box = document.querySelector('input[type="checkbox"][data-doc="quick.layer.' + d.key + '"]');
        out[d.key] = { on: lensed.layers.on(d.key), checked: box ? box.checked : null };
      }
      return out;
    })()`);
    expect(rows.depthOfField && rows.sensorResponse, `the Mix has no ${!rows.depthOfField ? 'Depth of field' : 'Sensor response'} row`);
    // The hood has no Mix row: its switch is a checkbox of the Barrel and hood group.
    const rowWrong = Object.entries(want.rows).filter(([k, v]) => rows[k] && (rows[k].on !== v || rows[k].checked !== v)).map(([k]) => `${k} ${JSON.stringify(rows[k])}`);
    expect(!rowWrong.length, `the Mix rows ${rowWrong.join(', ')} differ from the rig's sections`);
    expect(await page.eval("lensed.layers.rowVisible('plate')"), 'the plate row starts hidden');
    const src = await page.eval('({ sources: lensed.sources.sourcesOn, plate: lensed.sources.plateOn, manual: lensed.sources.manual, active: lensed.sources.manualActive, emitters: lensed.emitters.length, check: document.querySelector(\'input[data-doc="quick.manual"]\').checked })');
    const m = src.manual;
    expect(src.sources && !src.plate && src.active && src.check && src.emitters === 1, `the sources start as ${JSON.stringify(src)}`);
    expect(m.on && m.xDeg === 4.5 && m.yDeg === 2.5 && m.intensity === 200000, `the manual source starts as ${JSON.stringify(m)}`);
    await page.waitFor("/ full$/.test(window.__uicheck.text)", 'a frame at full quality', FRAME_TIMEOUT_MS);
    const frame = await page.eval('window.lensed.viewportEngine.readback()', true);
    expect(frame.sum > 0, `the first frame reads sum ${frame.sum}`);
  });

  await step('library opens a lens', async () => {
    // The barrel and the hood are switched on first: a lens from the library keeps them as the user set them.
    await page.eval("lensed.edit((d) => { d.lens.barrel = { ...(d.lens.barrel || {}), enabled: true, clearanceMm: 0.5 }; d.lens.hood = { ...(d.lens.hood || {}), enabled: true, lengthMm: 40 }; }, 'lens.barrel.enabled')");
    // The glare and the starburst, which the lens file has on, are switched off: a lens load keeps every section switch.
    await page.eval("lensed.edit((d) => { d.glare.enabled = false; d.starburst.enabled = false; }, 'glare.enabled')");
    const switches = await page.eval(SWITCHES, true);
    const before = await page.eval('({ name: lensed.doc.name, n: lensed.rig.lens.surfaces.length })');
    await page.click('#lens-library');
    await page.waitFor("!document.querySelector('.library').classList.contains('hidden')", 'the library panel to show');
    await page.waitFor("document.querySelectorAll('.library .lib-row').length > 0", 'library rows');
    await page.waitFor("document.activeElement && document.activeElement.classList.contains('lib-search')", 'the library search to take focus', 3000);
    await page.type('gauss');
    const rowSel = `.library .lib-row[data-path="${LIBRARY_LENS}"]`;
    await page.waitFor(`document.querySelectorAll('.library .lib-row').length >= 1 && !!document.querySelector(${JSON.stringify(rowSel)})`, `the row of ${LIBRARY_LENS}`);
    const want = JSON.parse(await readFile(join(ROOT, LIBRARY_LENS), 'utf8'));
    const n0 = await page.frames();
    await page.click(rowSel);
    await page.waitFor(`lensed.doc.name === ${JSON.stringify(want.name)}`, `the rig name to become ${want.name}`);
    await page.frameAfter(n0);
    const after = await page.eval("({ name: lensed.doc.name, n: lensed.rig.lens.surfaces.length, shown: document.getElementById('rig-name').textContent, status: document.getElementById('status-lens').textContent, open: !document.querySelector('.library').classList.contains('hidden') })");
    expect(after.name !== before.name, `the rig name stayed ${before.name}`);
    expect(after.n === want.lens.surfaces.length, `the rig has ${after.n} surfaces, the file ${want.lens.surfaces.length}`);
    expect(after.n !== before.n, `the surface count stayed ${before.n}`);
    expect(after.shown === want.name, `the top bar shows "${after.shown}"`);
    expect(after.status.startsWith(`${after.n} surfaces`), `the status bar shows "${after.status}"`);
    expect(!after.open, 'the library stayed open after choosing a lens');
    const kept = await page.eval('({ barrel: lensed.doc.lens.barrel, hood: lensed.doc.lens.hood })');
    expect(kept.barrel?.enabled === true && kept.barrel?.clearanceMm === 0.5, `the barrel after the lens load is ${JSON.stringify(kept.barrel)}`);
    expect(kept.hood?.enabled === true && kept.hood?.lengthMm === 40, `the hood after the lens load is ${JSON.stringify(kept.hood)}`);
    expect(want.starburst?.enabled === true, `${LIBRARY_LENS} has its starburst off`);
    const moved = Object.entries(await page.eval(SWITCHES, true)).filter(([p, v]) => v !== switches[p]).map(([p, v]) => `${p} ${v}`);
    expect(!moved.length, `the lens load changed the switches ${moved.join(', ')}`);
    const n1 = await page.frames();
    await page.eval("lensed.edit((d) => { delete d.lens.barrel; delete d.lens.hood; d.glare.enabled = true; d.starburst.enabled = true; }, 'lens.barrel.enabled')");
    await page.frameAfter(n1);
  });

  await step('drag on the viewport moves the manual source', async () => {
    const active = await page.eval('lensed.sources.manualActive');
    if (!active) {
      await page.click('input[data-doc="quick.manual"]');
      await page.waitFor('lensed.sources.manualActive', 'the manual source to switch on');
    }
    const m0 = await page.eval('lensed.sources.manual');
    const box = await page.eval("(() => { const c = document.querySelector('#pane-viewport canvas.gpu'); const r = c.getBoundingClientRect(); return { l: r.left, t: r.top, w: r.width, h: r.height }; })()");
    const a = { x: box.l + box.w * 0.7, y: box.t + box.h * 0.3 };
    const b = { x: box.l + box.w * 0.35, y: box.t + box.h * 0.65 };
    let n = await page.frames();
    await page.mouse('mouseMoved', a.x, a.y);
    await page.mouse('mousePressed', a.x, a.y, { button: 'left', buttons: 1, clickCount: 1 });
    await page.frameAfter(n);
    const mA = await page.eval('lensed.sources.manual');
    n = await page.frames();
    for (let i = 1; i <= 8; i++) {
      await page.mouse('mouseMoved', a.x + ((b.x - a.x) * i) / 8, a.y + ((b.y - a.y) * i) / 8, { button: 'left', buttons: 1 });
    }
    await page.mouse('mouseReleased', b.x, b.y, { button: 'left', buttons: 0, clickCount: 1 });
    await page.frameAfter(n);
    const mB = await page.eval('lensed.sources.manual');
    const em = await page.eval('lensed.emitters.find((e) => e.manual) || null');
    expect(mA.xDeg !== m0.xDeg || mA.yDeg !== m0.yDeg, 'pressing on the viewport did not move the manual source');
    expect(mB.xDeg !== mA.xDeg && mB.yDeg !== mA.yDeg, `dragging did not move the manual source (${mA.xDeg}, ${mA.yDeg} deg)`);
    expect(Math.sign(mB.xDeg - mA.xDeg) !== 0 && Math.sign(mB.yDeg - mA.yDeg) !== 0, 'the drag moved the source along one axis only');
    expect(em, 'no manual emitter is emitted');
    const dx = Math.atan2(em.dir[0], -em.dir[2]) * 180 / Math.PI;
    const dy = Math.atan2(em.dir[1], -em.dir[2]) * 180 / Math.PI;
    expect(Math.abs(dx - mB.xDeg) < 1e-6 && Math.abs(dy - mB.yDeg) < 1e-6, `the manual emitter points at ${dx}, ${dy} deg, the source is at ${mB.xDeg}, ${mB.yDeg} deg`);
  });

  await step('every rig section switch turns off and on', async () => {
    // The rig panel's switches, and the Flicker switch the sources pane holds for rig.flicker.
    const keys = await page.eval("[...document.querySelectorAll('#pane-rig input.gswitch, #pane-sources input.gswitch[data-doc=\"group.flicker.switch\"]')].map((el) => el.dataset.doc)");
    expect(keys.length > 0, 'no section switch found in the rig panel');
    expect(keys.includes('group.flicker.switch'), 'the Flicker switch is not in the sources pane');
    const failures = [];
    // The fields switching a row on writes beyond its switch (core/switches.js switchRow), which switching it off leaves: the switches, ROW_ON fields, the rim finish, and the contamination wear.
    const written = await page.eval(`(async () => {
      const c = await import('/core/switches.js');
      return [...Object.values(c.ROW_SWITCHES).flat(), ...Object.values(c.ROW_ON).flatMap((o) => Object.keys(o)), 'lens.edgeFinish'];
    })()`, true);
    const byRow = (p) => written.includes(p) || p.startsWith('contamination.');
    // Whether each row is on, by row key (core/switches.js rowOn).
    const rowsNow = "(async () => { const c = await import('/core/switches.js'); return Object.fromEntries(Object.keys(c.ROW_SWITCHES).map((k) => [k, c.rowOn(lensed.rig, k)])); })()";
    for (const key of keys) {
      const sel = `${key === 'group.flicker.switch' ? '#pane-sources' : '#pane-rig'} input.gswitch[data-doc="${key}"]`;
      // The Flicker switch is in the Sources tab, which is selected for it and left for the Quick tab after.
      if (key === 'group.flicker.switch') await page.click('#pane-sources [role="tab"][data-doc="src.tab.sources"]');
      const rigNow = 'lensed.rig';
      const c0 = await page.eval(`document.querySelector(${JSON.stringify(sel)}).checked`);
      const r0 = await page.eval(rigNow);
      const d0 = await page.eval('JSON.stringify(lensed.doc)');
      const o0 = await page.eval(rowsNow, true);
      let n = await page.frames();
      await page.click(sel);
      await page.frameAfter(n);
      const c1 = await page.eval(`document.querySelector(${JSON.stringify(sel)}).checked`);
      const r1 = await page.eval(rigNow);
      n = await page.frames();
      await page.click(sel);
      await page.frameAfter(n);
      const c2 = await page.eval(`document.querySelector(${JSON.stringify(sel)}).checked`);
      const r2 = await page.eval(rigNow);
      const o2 = await page.eval(rowsNow, true);
      if (c1 === c0) failures.push(`${key}: the switch did not change`);
      else if (JSON.stringify(r1) === JSON.stringify(r0)) failures.push(`${key}: the rig did not change`);
      else if (c2 !== c0) failures.push(`${key}: the switch did not go back`);
      else {
        const moved = changedPaths(r0, r2).filter((p) => !byRow(p));
        const rows = Object.keys(o0).filter((k) => o0[k] !== o2[k]);
        if (moved.length) failures.push(`${key}: the rig did not go back at ${moved.slice(0, 4).join(', ')}`);
        else if (rows.length) failures.push(`${key}: the rows ${rows.join(', ')} did not go back`);
      }
      // The document goes back to its state before the two clicks, for the later steps.
      if (await page.eval(`JSON.stringify(lensed.doc) !== ${JSON.stringify(d0)}`)) {
        await page.eval(`lensed.edit((d) => { const o = ${d0}; for (const k of Object.keys(d)) delete d[k]; Object.assign(d, o); }, 'uicheck switch back')`);
        await page.eval(`window.lensed.viewportEngine.idle(${FRAME_TIMEOUT_MS})`, true);
      }
    }
    await page.click('#pane-sources [role="tab"][data-doc="src.tab.quick"]');
    expect(!failures.length, failures.join('; '));
    console.log(`     ${keys.length} switches: ${keys.map((k) => k.replace(/^group\.|\.switch$/g, '')).join(', ')}`);
  });

  await step('typed scrub values commit, undo, and redo', async () => {
    const e0 = await page.eval('lensed.doc.render.exposure');
    const g0 = await page.eval('lensed.doc.ghosts.gridSize');
    const g1 = g0 === 64 ? 48 : 64;
    let n = await page.frames();
    await page.typeInto('#pane-rig input[data-doc="render.exposure"]', String(TYPED_EXPOSURE));
    await page.waitFor(`lensed.doc.render.exposure === ${TYPED_EXPOSURE}`, `render.exposure to become ${TYPED_EXPOSURE}`, 3000);
    await page.frameAfter(n);
    const quick = await page.eval('document.querySelector(\'input[data-doc="quick.exposure"]\').value');
    expect(Number(quick) === TYPED_EXPOSURE, `the quick panel exposure shows ${quick}`);
    n = await page.frames();
    await page.typeInto('#pane-rig input[data-doc="ghosts.gridSize"]', String(g1));
    await page.waitFor(`lensed.doc.ghosts.gridSize === ${g1}`, `ghosts.gridSize to become ${g1}`, 3000);
    await page.frameAfter(n);
    await page.waitFor("document.activeElement === document.body || !document.activeElement || document.activeElement.tagName !== 'INPUT'", 'the field to give up focus', 3000);
    await page.key('z', CTRL);
    await page.waitFor(`lensed.doc.ghosts.gridSize === ${g0}`, `Ctrl+Z to take ghosts.gridSize back to ${g0}`, 3000);
    const eMid = await page.eval('lensed.doc.render.exposure');
    expect(eMid === TYPED_EXPOSURE, `Ctrl+Z also changed render.exposure to ${eMid}`);
    await page.click('#cmd-undo');
    await page.waitFor(`lensed.doc.render.exposure === ${e0}`, `the Undo button to take render.exposure back to ${e0}`, 3000);
    const field = await page.eval('document.querySelector(\'#pane-rig input[data-doc="render.exposure"]\').value');
    expect(Number(field) === e0, `the exposure field shows ${field} after undo`);
    await page.key('y', CTRL);
    await page.waitFor(`lensed.doc.render.exposure === ${TYPED_EXPOSURE}`, 'Ctrl+Y to redo the exposure', 3000);
    n = await page.frames();
    await page.click('#cmd-undo');
    await page.waitFor(`lensed.doc.render.exposure === ${e0}`, 'the Undo button to undo the redo', 3000);
    await page.frameAfter(n);
  });

  await step('the depth of field quality menu sets the shown sample fields, and a field typed by hand makes it custom', async () => {
    const sel = '#pane-rig select[data-doc="depthOfField.quality"]';
    const pupil = '#pane-rig input[data-doc="depthOfField.pupilSamples"]';
    const saved = await page.eval('JSON.stringify(lensed.doc.depthOfField)');
    const rungs = await page.eval("import('/core/rig.js').then((m) => m.DEPTH_OF_FIELD_RUNGS)", true);
    await page.reveal(sel);
    const shown = () => page.eval(`({ quality: document.querySelector(${JSON.stringify(sel)}).value, pupil: Number(document.querySelector(${JSON.stringify(pupil)}).value), rig: lensed.rig.depthOfField })`);
    const choose = (v) => page.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(v)}; el.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    const seen = [];
    for (const rung of [rungs[0], rungs[3]]) {
      const n = await page.frames();
      await choose(rung.quality);
      await page.waitFor(`lensed.doc.depthOfField.quality === ${JSON.stringify(rung.quality)}`, `depthOfField.quality to become ${rung.quality}`, 3000);
      await page.frameAfter(n);
      const s = await shown();
      seen.push(s.pupil);
      expect(s.quality === rung.quality, `the menu shows ${s.quality} after choosing ${rung.quality}`);
      expect(s.pupil === rung.pupilSamples && s.rig.pupilSamples === rung.pupilSamples && s.rig.mode === rung.mode, `${rung.quality}: pupil samples shown ${s.pupil}, rig ${JSON.stringify(s.rig)}`);
    }
    expect(seen[0] !== seen[1], `the shown pupil samples did not change between rungs: ${seen.join(', ')}`);
    const n = await page.frames();
    await page.typeInto(pupil, '40');
    await page.waitFor("lensed.doc.depthOfField.pupilSamples === 40 && lensed.doc.depthOfField.quality === 'custom'", 'a typed pupil samples value to make the quality custom', 3000);
    await page.frameAfter(n);
    const s = await shown();
    expect(s.quality === 'custom' && s.rig.pupilSamples === 40, `after typing: menu ${s.quality}, rig pupil samples ${s.rig.pupilSamples}`);
    await page.eval(`lensed.edit((d) => { d.depthOfField = ${saved}; }, 'depthOfField')`);
  });

  await step('a Mix checkbox and its rig panel section switch are one switch, and solo is view only', async () => {
    const ghosts = 'input[type="checkbox"][data-doc="quick.layer.ghosts"]';
    const header = '#pane-rig input.gswitch[data-doc="group.ghosts.switch"]';
    const state = `({ rig: lensed.doc.render.ghosts, on: lensed.layers.on('ghosts'), mix: document.querySelector('${ghosts}').checked, header: document.querySelector('${header}').checked })`;
    const s0 = await page.eval(state);
    expect(s0.rig && s0.on && s0.mix && s0.header, `the ghosts start as ${JSON.stringify(s0)}`);
    let n = await page.frames();
    await page.click(ghosts);
    await page.waitFor("lensed.doc.render.ghosts === false && !lensed.layers.on('ghosts')", 'the Mix checkbox to switch the ghosts section off');
    await page.frameAfter(n);
    const s1 = await page.eval(state);
    expect(!s1.mix && !s1.header, `after the Mix click the ghosts are ${JSON.stringify(s1)}`);
    n = await page.frames();
    await page.click(header);
    await page.waitFor("lensed.doc.render.ghosts === true && lensed.layers.on('ghosts')", 'the rig panel switch to switch the ghosts section on');
    await page.frameAfter(n);
    const s2 = await page.eval(state);
    expect(s2.mix && s2.header, `after the rig panel click the ghosts are ${JSON.stringify(s2)}`);
    const primary = 'input[type="checkbox"][data-doc="quick.layer.primary"]';
    const doc0 = await page.eval('JSON.stringify(lensed.doc)');
    n = await page.frames();
    await page.click(primary, ALT);
    await page.waitFor("lensed.layers.get('primary').solo && lensed.layers.rowVisible('primary') && !lensed.layers.rowVisible('ghosts')", 'Alt click to solo the primary layer');
    await page.frameAfter(n);
    const s3 = await page.eval(state);
    expect(s3.rig && s3.on && s3.mix && s3.header, `soloing the primary changed the ghosts to ${JSON.stringify(s3)}`);
    expect(await page.eval(`JSON.stringify(lensed.doc) === ${JSON.stringify(doc0)}`), 'soloing changed the rig');
    n = await page.frames();
    await page.click(primary, ALT);
    await page.waitFor("!lensed.layers.anySolo() && lensed.layers.rowVisible('ghosts')", 'a second Alt click to clear the solo');
    await page.frameAfter(n);
    expect(await page.eval(`JSON.stringify(lensed.doc) === ${JSON.stringify(doc0)}`), 'clearing the solo changed the rig');
  });

  // Reads the frame once the viewport has drawn it at full quality, so two reads have the same size.
  const readFull = async () => {
    await page.waitFor("/ full$/.test(window.__uicheck.text)", 'a frame at full quality', FRAME_TIMEOUT_MS);
    return page.eval('window.lensed.viewportEngine.readback()', true);
  };

  // Drops a lens file on the page, as a file dragged from the desktop, and waits for its frame.
  // A sensor of more pixels than MAX_COLS by MAX_ROWS is scaled to fit inside them, keeping its aspect ratio, so no frame of the check is larger.
  const dropLens = async (path) => {
    const want = JSON.parse(await readFile(join(ROOT, path), 'utf8'));
    const n = await page.frames();
    await page.eval(`(async () => {
      const rig = await (await fetch(${JSON.stringify('/' + path)})).json();
      const s = rig.sensor || {};
      const fit = Math.min(1, ${MAX_COLS} / (s.cols || 1), ${MAX_ROWS} / (s.rows || 1));
      if (fit < 1) rig.sensor = { ...s, cols: Math.floor(s.cols * fit), rows: Math.floor(s.rows * fit) };
      const dt = new DataTransfer();
      dt.items.add(new File([JSON.stringify(rig)], 'uicheck-lens.json', { type: 'application/json' }));
      document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
      return true;
    })()`, true);
    await page.waitFor(`lensed.doc.name === ${JSON.stringify(want.name)}`, `${path} to open`);
    await page.frameAfter(n);
  };

  await step('quick panel f-number sets the iris', async () => {
    const quick = 'input[data-doc="quick.fNumber"]';
    const rigField = '#pane-rig input[data-doc="iris.fNumber"]';
    const f0 = await page.eval('lensed.doc.iris.fNumber');
    const target = f0 === 8 ? 11 : 8;
    const off = await readFull();
    let n = await page.frames();
    await page.typeInto(quick, String(target));
    await page.waitFor(`lensed.doc.iris.fNumber === ${target}`, `iris.fNumber to become ${target}`, 3000);
    await page.frameAfter(n);
    const on = await readFull();
    await page.reveal(rigField);
    const shown = await page.eval(`document.querySelector(${JSON.stringify(rigField)}).value`);
    expect(Number(shown) === target, `the rig panel f-number shows ${shown}`);
    expect(on.width === off.width && on.height === off.height, `the frames were read at ${off.width} by ${off.height} and ${on.width} by ${on.height}`);
    expect(Math.abs(on.sum - off.sum) > 1e-4 * off.sum, `the f-number did not change the frame (sum ${off.sum} at f/${f0}, ${on.sum} at f/${target})`);
    // An arrow key moves the field one third stop along the marked f-numbers.
    n = await page.frames();
    await page.eval(`document.querySelector(${JSON.stringify(quick)}).focus()`);
    await page.key('ArrowUp');
    const next = target === 8 ? 9 : 13;
    await page.waitFor(`lensed.doc.iris.fNumber === ${next}`, `ArrowUp to take iris.fNumber to ${next}`, 3000);
    await page.frameAfter(n);
    console.log(`     f/${f0} to f/${target} to f/${next}: frame sum ${off.sum.toExponential(4)} to ${on.sum.toExponential(4)}`);
    n = await page.frames();
    await page.eval(`lensed.edit((d) => { d.iris.fNumber = ${f0}; }, 'iris.fNumber')`);
    await page.frameAfter(n);
  });

  await step('quick panel zoom solves the Zoom-Nikkor to a focal length', async () => {
    const quick = 'input[data-doc="quick.zoom"]';
    expect(!(await page.isShown(quick)), 'the zoom row shows for a lens without lens.zoom');
    await dropLens(ZOOM_LENS);
    expect(await page.isShown(quick), 'the zoom row is hidden for the Zoom-Nikkor');
    const before = await page.eval('({ p: lensed.doc.lens.zoom.position, efl: Math.abs(lensed.paraxial.efl) })');
    const off = await readFull();
    const n = await page.frames();
    await page.typeInto(quick, String(TYPED_FOCAL));
    await page.waitFor(`lensed.doc.lens.zoom.position > 0.5`, `the zoom position to move toward ${TYPED_FOCAL} mm`, 10000);
    await page.frameAfter(n);
    const on = await readFull();
    const after = await page.eval(`({ p: lensed.doc.lens.zoom.position, efl: Math.abs(lensed.paraxial.efl), field: document.querySelector(${JSON.stringify(quick)}).value })`);
    expect(Math.abs(after.efl - TYPED_FOCAL) < 0.01, `the lens has a focal length of ${after.efl} mm after typing ${TYPED_FOCAL}`);
    expect(Number(after.field) === TYPED_FOCAL, `the zoom field shows ${after.field}`);
    const rigField = '#pane-rig input[data-doc="lens.zoom.position"]';
    await page.reveal(rigField);
    const shown = await page.eval(`document.querySelector(${JSON.stringify(rigField)}).value`);
    expect(Math.abs(Number(shown) - after.p) < 1e-3, `the rig panel zoom position shows ${shown}, the rig holds ${after.p}`);
    expect(Math.abs(on.sum - off.sum) > 1e-4 * off.sum, `the zoom did not change the frame (sum ${off.sum} at ${before.efl} mm, ${on.sum} at ${after.efl} mm)`);
    console.log(`     ${before.efl.toFixed(2)} mm (position ${before.p}) to ${after.efl.toFixed(2)} mm (position ${after.p.toFixed(4)})`);
    await dropLens(PATENT_ZOOM_LENS);
    expect(await page.isShown(quick), `the zoom row is hidden for ${PATENT_ZOOM_LENS}`);
    const n2 = await page.frames();
    await page.typeInto(quick, String(PATENT_TYPED_FOCAL));
    await page.waitFor('lensed.doc.lens.zoom.position > 0', `the zoom position to move toward ${PATENT_TYPED_FOCAL} mm`, 10000);
    await page.frameAfter(n2);
    const pat = await page.eval('({ p: lensed.doc.lens.zoom.position, efl: Math.abs(lensed.paraxial.efl) })');
    expect(Math.abs(pat.efl - PATENT_TYPED_FOCAL) < 0.01, `${PATENT_ZOOM_LENS} has a focal length of ${pat.efl} mm after typing ${PATENT_TYPED_FOCAL}`);
    console.log(`     ${PATENT_ZOOM_LENS}: ${PATENT_TYPED_FOCAL} mm at position ${pat.p.toFixed(4)}`);
    await dropLens(LIBRARY_LENS);
  });

  await step('Condition build and wear set three groups, and the seed rerolls them', async () => {
    const buildSel = '#pane-rig select[data-doc="rig.condition.build"]';
    const wearSel = '#pane-rig select[data-doc="rig.condition.wear"]';
    const seedSel = '#pane-rig input[data-doc="rig.condition.seed"]';
    const d0 = await page.eval('JSON.stringify(lensed.doc)');
    await page.reveal(buildSel);
    // A select's choice is made as the browser makes it: the value set and a change event.
    const choose = (sel, v) => page.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(v)}; el.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`);
    let n = await page.frames();
    await choose(buildSel, 'standard');
    await page.waitFor("lensed.doc.lens.edgeFinish === 'inked'", 'the build to set the rim finish', 3000);
    await page.frameAfter(n);
    n = await page.frames();
    await choose(wearSel, 'worn');
    await page.waitFor('!!lensed.doc.contamination?.front?.scratches?.enabled', 'the wear to set the front scratches', 3000);
    await page.frameAfter(n);
    const a = await page.eval(`({
      figured: lensed.doc.lens.surfaces.filter((s) => s.figure && s.figure.irregularityNm > 0).length,
      glass: lensed.doc.lens.surfaces.filter((s) => s.type !== 'stop').length,
      seeds: lensed.doc.lens.surfaces.map((s) => s.figure?.seed ?? null),
      irr: lensed.doc.lens.surfaces.map((s) => s.figure?.irregularityNm ?? null),
      edge: lensed.rig.edgeScatter.enabled,
      dust: [lensed.doc.contamination.front.dust.enabled, lensed.doc.contamination.rear.dust.enabled, lensed.doc.contamination.front.dust.seed],
      contamOn: lensed.rig.contamination.enabled,
      shown: [document.querySelector(${JSON.stringify(buildSel)}).value, document.querySelector(${JSON.stringify(wearSel)}).value],
      contamMenu: document.querySelector('#pane-rig select[data-doc="contamination.preset"]')?.value,
      edgeSwitch: document.querySelector('#pane-rig input.gswitch[data-doc="group.edgeScatter.switch"]')?.checked ?? null,
    })`);
    expect(a.figured > 0 && a.figured <= a.glass, `${a.figured} surfaces have a figure`);
    expect(a.edge === true && a.contamOn === true, `edge scatter is ${a.edge}, contamination ${a.contamOn}`);
    expect(a.dust[0] && a.dust[1], `dust is ${a.dust[0]} on the front and ${a.dust[1]} on the rear`);
    expect(a.shown[0] === 'standard' && a.shown[1] === 'worn', `the menus show ${a.shown.join(' and ')}`);
    expect(a.contamMenu === 'custom', `the Contamination menu shows ${a.contamMenu}`);
    n = await page.frames();
    const seed0 = Number(await page.eval(`document.querySelector(${JSON.stringify(seedSel)}).value`));
    await page.typeInto(seedSel, String(seed0 + 5));
    await page.waitFor(`lensed.doc.contamination.front.dust.seed === ${a.dust[2] + 5}`, 'the seed to reroll the dust', 3000);
    await page.frameAfter(n);
    const b = await page.eval(`({
      seeds: lensed.doc.lens.surfaces.map((s) => s.figure?.seed ?? null),
      irr: lensed.doc.lens.surfaces.map((s) => s.figure?.irregularityNm ?? null),
      shown: [document.querySelector(${JSON.stringify(buildSel)}).value, document.querySelector(${JSON.stringify(wearSel)}).value],
    })`);
    expect(b.seeds.every((s, k) => s === null || s === a.seeds[k] + 5), `the surface seeds went from ${a.seeds.join(',')} to ${b.seeds.join(',')}`);
    expect(JSON.stringify(b.irr) !== JSON.stringify(a.irr), 'the reroll left every irregularity as it was');
    expect(b.shown[0] === 'standard' && b.shown[1] === 'worn', `after the reroll the menus show ${b.shown.join(' and ')}`);
    // The quick panel holds the same three controls: it shows the rig panel's choice, and a choice made on it shows in the rig panel.
    const quickBuild = '.quickpanel select[data-doc="quick.build"]';
    const quickWear = '.quickpanel select[data-doc="quick.wear"]';
    const quickSeed = '.quickpanel input[data-doc="quick.seed"]';
    const q = await page.eval(`[document.querySelector(${JSON.stringify(quickBuild)}).value, document.querySelector(${JSON.stringify(quickWear)}).value, document.querySelector(${JSON.stringify(quickSeed)}).value]`);
    expect(q[0] === 'standard' && q[1] === 'worn' && Number(q[2]) === seed0 + 5, `the quick panel shows ${q.join(', ')}`);
    n = await page.frames();
    await choose(quickWear, 'used');
    await page.waitFor(`document.querySelector(${JSON.stringify(wearSel)}).value === 'used' && !lensed.doc.contamination.front.scratches.enabled`, 'the quick panel wear choice to reach the rig and the rig panel', 3000);
    await page.frameAfter(n);
    const adv = '#pane-rig section.group[data-group-key="imperfections"] details.figure-list';
    expect(!(await page.eval(`document.querySelector(${JSON.stringify(adv)}).open`)), 'Advanced starts open');
    await page.click(`${adv} > summary`);
    await page.waitFor(`document.querySelector(${JSON.stringify(adv)}).open`, 'Advanced to open', 3000);
    expect(await page.isShown(`${adv} input[data-doc="lens.surfaces[].figure.irregularityNm"]`), 'the surface table is not shown under Advanced');
    console.log(`     ${a.figured} surfaces figured, edge scatter switch ${a.edgeSwitch}, seed ${seed0} to ${seed0 + 5}`);
    n = await page.frames();
    await page.eval(`lensed.edit((d) => { const o = ${d0}; d.lens = o.lens; if (o.contamination) d.contamination = o.contamination; else delete d.contamination; if (o.edgeScatter) d.edgeScatter = o.edgeScatter; else delete d.edgeScatter; }, 'condition')`);
    await page.frameAfter(n);
  });

  await step('Enter on a focused quick panel name opens its group with the rig column collapsed', async () => {
    const collapsed = "document.getElementById('layout').classList.contains('rig-collapsed')";
    await page.click('#pane-rig > header .col-collapse');
    await page.waitFor(collapsed, 'the rig column to collapse', 3000);
    const name = `[...document.querySelectorAll('.quickpanel .qp-jump')].find((s) => s.textContent === 'Ghosts')`;
    const label = await page.eval(`(() => { const el = ${name}; el.focus(); return document.activeElement === el ? el.getAttribute('aria-label') : null; })()`);
    expect(label === 'Open Ghosts in the rig panel', `the Ghosts name took focus with the label ${label}`);
    await page.key('Enter');
    await page.waitFor(`!${collapsed}`, 'the rig column to come back', 3000);
    const open = await page.eval(`!document.querySelector('section.group[data-group-key="ghosts"]').classList.contains('closed')`);
    expect(open, 'the Ghosts group stayed closed');
  });

  await step('quick panel flare tint keeps a color above 1', async () => {
    const d0 = await page.eval('JSON.stringify(lensed.doc.render.flareTint)');
    await page.eval("lensed.edit((d) => { d.render.flareTint = { enabled: true, color: [2, 1, 0.5] }; }, 'render.flareTint')");
    const swatch = '.quickpanel input[data-doc="quick.flareTint.color"]';
    const gain = '.quickpanel input[data-doc="quick.flareTint.gain"]';
    await page.waitFor(`document.querySelector(${JSON.stringify(swatch)}).value === '#ff8040'`, 'the swatch to show the hue of (2, 1, 0.5)', 3000);
    expect(Number(await page.eval(`document.querySelector(${JSON.stringify(gain)}).value`)) === 2, 'the gain does not show 2');
    await page.eval("lensed.edit((d) => { d.render.exposure += 0.5; }, 'render.exposure')");
    await page.eval("lensed.edit((d) => { d.render.exposure -= 0.5; }, 'render.exposure')");
    expect(await page.eval('JSON.stringify(lensed.doc.render.flareTint.color) === "[2,1,0.5]"'), 'an exposure edit changed the tint');
    await page.typeInto(gain, '4');
    await page.waitFor('JSON.stringify(lensed.doc.render.flareTint.color) === "[4,2,1]"', 'the gain to scale the tint to (4, 2, 1)', 3000);
    await page.eval(`lensed.edit((d) => { d.render.flareTint = ${d0}; }, 'render.flareTint')`);
  });

  await step('quick panel names open their group with the rig column collapsed', async () => {
    const collapsed = "document.getElementById('layout').classList.contains('rig-collapsed')";
    await page.click('#pane-rig > header .col-collapse');
    await page.waitFor(collapsed, 'the rig column to collapse', 3000);
    const byText = (text) => `[...document.querySelectorAll('.quickpanel .qp-label')].find((s) => s.textContent === ${JSON.stringify(text)})`;
    // The name is marked so the pointer helpers can find it by a selector.
    await page.eval(`${byText('f-number')}.setAttribute('data-uicheck', 'fnumber')`);
    await page.dblclick('[data-uicheck="fnumber"]');
    await page.waitFor(`!${collapsed}`, 'the rig column to come back', 3000);
    const at = await page.eval(`({ open: !document.querySelector('section.group[data-group-key="iris"]').classList.contains('closed'), focus: document.activeElement?.dataset.doc })`);
    expect(at.open, 'the Iris group stayed closed');
    expect(at.focus === 'iris.fNumber', `the focus is on ${at.focus}`);
    await page.eval(`${byText('f-number')}.removeAttribute('data-uicheck')`);
  });

  await step('custom in the quick panel build and wear menus opens the detail and keeps the rig', async () => {
    const choose = (sel, v) => page.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(v)}; el.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`);
    await page.click('#pane-rig > header .col-collapse');
    await page.waitFor("document.getElementById('layout').classList.contains('rig-collapsed')", 'the rig column to collapse', 3000);
    const before = await page.eval('JSON.stringify(lensed.doc)');
    const quickBuild = '.quickpanel select[data-doc="quick.build"]';
    const shown0 = await page.eval(`document.querySelector(${JSON.stringify(quickBuild)}).value`);
    await choose(quickBuild, 'custom');
    await page.waitFor("!document.getElementById('layout').classList.contains('rig-collapsed')", 'the rig column to come back', 3000);
    const adv = '#pane-rig section.group[data-group-key="imperfections"] details.figure-list';
    const a = await page.eval(`({ open: document.querySelector(${JSON.stringify(adv)}).open, inside: document.querySelector(${JSON.stringify(adv)}).contains(document.activeElement), shown: document.querySelector(${JSON.stringify(quickBuild)}).value, same: JSON.stringify(lensed.doc) === ${JSON.stringify(before)} })`);
    expect(a.open && a.inside, `Advanced is ${a.open ? 'open' : 'closed'} and the focus is ${a.inside ? 'in' : 'outside'} its table`);
    expect(a.shown === shown0, `the build menu shows ${a.shown}, not ${shown0} as the rig reads`);
    expect(a.same, 'custom changed the rig');
    const quickWear = '.quickpanel select[data-doc="quick.wear"]';
    await choose(quickWear, 'custom');
    const b = await page.eval(`({ open: !document.querySelector('section.group[data-group-key="contamination"]').classList.contains('closed'), inside: document.querySelector('section.group[data-group-key="contamination"]').contains(document.activeElement), same: JSON.stringify(lensed.doc) === ${JSON.stringify(before)} })`);
    expect(b.open && b.inside, 'the Contamination group did not open at its fields');
    expect(b.same, 'custom in the wear menu changed the rig');
  });

  await step('rig panel headings, moved fields, and the quick panel focus row', async () => {
    const layout = await page.eval(`(() => {
      const body = document.querySelector('#pane-rig > .body');
      const out = [];
      for (const el of body.children) {
        if (el.classList.contains('rig-heading')) out.push([el.textContent, []]);
        else if (el.matches('section.group') && out.length) out[out.length - 1][1].push(el.dataset.groupKey);
      }
      return {
        out,
        focusInDof: !!document.querySelector('#pane-rig section.group[data-group-key="depthOfField"] input[data-doc="sensor.focusDistanceMm"]'),
        focusInLens: !!document.querySelector('#pane-rig section.group[data-group-key="lens"] input[data-doc="sensor.focusDistanceMm"]'),
        focusInSensor: !!document.querySelector('#pane-rig section.group[data-group-key="sensor"] input[data-doc="sensor.focusDistanceMm"]'),
        flickerInSources: !!document.querySelector('#pane-sources section.group[data-group-key="flicker"]'),
        flickerInRig: !!document.querySelector('#pane-rig section.group[data-group-key="flicker"]'),
        sections: [...document.querySelectorAll('.quickpanel .qp-section-title')].map((t) => t.querySelector('.qp-section-name')?.textContent.trim() || t.firstChild.textContent.trim()),
      };
    })()`);
    const want = [['Lens', ['lens', 'iris', 'barrel']], ['Condition', ['imperfections', 'edgeScatter', 'contamination']], ['Effects', ['ghosts', 'starburst', 'glare', 'lensBlur', 'depthOfField']], ['Camera and sensor', ['camera', 'sensor', 'sensorArtifacts', 'sensorResponse']], ['Render', ['render']]];
    expect(JSON.stringify(layout.out) === JSON.stringify(want), `the rig panel reads ${JSON.stringify(layout.out)}`);
    expect(layout.focusInDof && !layout.focusInLens && !layout.focusInSensor, 'the focus distance is not in the Depth of field group alone');
    expect(layout.flickerInSources && !layout.flickerInRig, 'the Flicker group is not in the sources pane alone');
    console.log(`     quick panel sections: ${layout.sections.join(', ')}`);
    const quick = 'input[data-doc="quick.focus"]';
    await page.eval("lensed.edit((d) => { d.sensor.z = 51; }, 'sensor.z')");
    const n = await page.frames();
    await page.typeInto(quick, '3');
    await page.waitFor('Math.abs(lensed.doc.sensor.focusDistanceMm - 3000) < 1e-6', 'a typed 3 m to reach sensor.focusDistanceMm', 3000);
    await page.frameAfter(n);
    const rigShown = await page.eval(`Number(document.querySelector('#pane-rig input[data-doc="sensor.focusDistanceMm"]').value)`);
    expect(Math.abs(rigShown - 3000) < 1e-3, `the rig panel focus distance shows ${rigShown}`);
    const z = await page.eval('lensed.doc.sensor.z');
    expect(z === 'auto', `a focus edit left sensor.z at ${z}`);
    await page.eval("lensed.edit((d) => { d.sensor.focusDistanceMm = 1e9; }, 'sensor.focusDistanceMm')");
  });

  await step('noise and grain preset menus fill, set the rig, and read custom after a hand edit', async () => {
    const choose = (sel, v) => page.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(v)}; el.dispatchEvent(new Event('change', { bubbles: true })); return el.value === ${JSON.stringify(v)}; })()`);
    const d0 = await page.eval('JSON.stringify(lensed.doc.sensor)');
    const menus = { noise: '#pane-rig select[data-doc="sensor.noise.preset"]', grain: '#pane-rig select[data-doc="sensor.grain.preset"]' };
    await page.reveal(menus.noise);
    for (const [kind, sel] of Object.entries(menus)) {
      await page.waitFor(`document.querySelector(${JSON.stringify(sel)}).options.length > 2`, `the ${kind} preset menu to fill`, 5000);
      const options = await page.eval(`[...document.querySelector(${JSON.stringify(sel)}).options].map((o) => o.value)`);
      expect(options.includes('custom') && options.length >= (kind === 'grain' ? 13 : 12), `the ${kind} menu lists ${options.length} entries`);
      const pick = options[0];
      const n = await page.frames();
      expect(await choose(sel, pick), `the ${kind} menu did not take ${pick}`);
      await page.waitFor(`lensed.doc.sensor.${kind}.enabled === true && document.querySelector(${JSON.stringify(sel)}).value === ${JSON.stringify(pick)}`, `${pick} to switch ${kind} on and show in its menu`, 3000);
      await page.frameAfter(n);
      const path = kind === 'grain' ? 'd.sensor.grain.radiusUm = d.sensor.grain.radiusUm.map((r) => r * 1.5)' : 'd.sensor.noise.readElectrons += 1';
      await page.eval(`lensed.edit((d) => { ${path}; }, 'sensor.${kind}')`);
      await page.waitFor(`document.querySelector(${JSON.stringify(sel)}).value === 'custom'`, `the ${kind} menu to read custom after a hand edit`, 3000);
      console.log(`     ${kind}: ${options.length - 1} presets, ${pick} applied`);
    }
    await page.eval(`lensed.edit((d) => { d.sensor = ${d0}; }, 'sensor')`);
  });

  await step('the Render menus flare output and plate effects output list Full to 1/8 and set the rig', async () => {
    const choose = (sel, v) => page.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(v)}; el.dispatchEvent(new Event('change', { bubbles: true })); return el.value === ${JSON.stringify(v)}; })()`);
    const r0 = await page.eval('JSON.stringify(lensed.doc.render)');
    for (const field of ['flareOutput', 'plateEffectsOutput']) {
      const sel = `#pane-rig select[data-doc="render.${field}"]`;
      await page.reveal(sel);
      const labels = await page.eval(`[...document.querySelector(${JSON.stringify(sel)}).options].map((o) => o.textContent)`);
      expect(JSON.stringify(labels) === JSON.stringify(['Full', '1/2', '1/4', '1/8']), `the ${field} menu lists ${labels.join(', ')}`);
      expect(await page.eval(`document.querySelector(${JSON.stringify(sel)}).value === '1'`), `the ${field} menu does not show Full`);
      for (const v of ['0.25', '0.125', '1']) {
        const n = await page.frames();
        expect(await choose(sel, v), `the ${field} menu did not take ${v}`);
        await page.waitFor(`lensed.doc.render.${field} === ${v}`, `render.${field} to become ${v}`, 3000);
        await page.frameAfter(n);
      }
      console.log(`     ${field}: ${labels.join(', ')}`);
    }
    await page.eval(`lensed.edit((d) => { d.render = ${r0}; }, 'render')`);
  });

  await step('the left column panel switches between its Quick and Sources tabs and keeps the choice', async () => {
    const quickTab = '#pane-sources [role="tab"][data-doc="src.tab.quick"]';
    const sourcesTab = '#pane-sources [role="tab"][data-doc="src.tab.sources"]';
    const state = () => page.eval(`({
      selected: document.querySelector('#pane-sources [role="tab"][aria-selected="true"]')?.textContent,
      quickShown: document.querySelector('#pane-sources .quick-dock').getClientRects().length > 0,
      sourcesShown: document.querySelector('#pane-sources .sources-groups').getClientRects().length > 0,
      saved: localStorage.getItem('lensed.tabs.sources'),
      dockHeight: document.querySelector('#pane-sources .quick-dock').getBoundingClientRect().height,
      paneHeight: document.querySelector('#pane-sources').getBoundingClientRect().height,
    })`);
    let s = await state();
    const first = s;
    expect(s.selected === 'Quick' && s.quickShown && !s.sourcesShown, `the panel opened on ${s.selected}`);
    expect(s.dockHeight > 0.8 * (s.paneHeight - 40), `the Quick tab is ${s.dockHeight} px high in a ${s.paneHeight} px panel`);
    await page.click(sourcesTab);
    await page.waitFor(`document.querySelector(${JSON.stringify(sourcesTab)}).getAttribute('aria-selected') === 'true'`, 'the Sources tab to be selected', 3000);
    s = await state();
    expect(!s.quickShown && s.sourcesShown && s.saved === '"sources"', `after the click Quick shown ${s.quickShown}, Sources shown ${s.sourcesShown}, saved ${s.saved}`);
    // The arrow key moves back to the Quick tab with the focus.
    await page.eval(`document.querySelector(${JSON.stringify(sourcesTab)}).focus()`);
    await page.key('ArrowLeft');
    await page.waitFor(`document.activeElement === document.querySelector(${JSON.stringify(quickTab)}) && document.querySelector(${JSON.stringify(quickTab)}).getAttribute('aria-selected') === 'true'`, 'ArrowLeft to select and focus the Quick tab', 3000);
    console.log(`     Quick tab ${Math.round(first.dockHeight)} of ${Math.round(first.paneHeight)} px`);
  });

  await step('the Threshold name selects the Sources tab and focuses the threshold', async () => {
    const byText = `[...document.querySelectorAll('.quickpanel .qp-jump')].find((s) => s.textContent === 'Threshold')`;
    await page.eval(`${byText}.setAttribute('data-uicheck', 'threshold')`);
    await page.dblclick('[data-uicheck="threshold"]');
    await page.waitFor(`document.querySelector('#pane-sources [role="tab"][data-doc="src.tab.sources"]').getAttribute('aria-selected') === 'true'`, 'the Sources tab to be selected', 3000);
    const at = await page.eval(`({ focus: document.activeElement?.dataset.doc, inSources: !!document.activeElement?.closest('#pane-sources .sources-groups'), open: !document.querySelector('section.group[data-group-key="src.detect"]').classList.contains('closed') })`);
    expect(at.focus === 'sources.threshold' && at.inSources && at.open, `the focus is on ${at.focus}, in the Sources tab ${at.inSources}, Detection open ${at.open}`);
    await page.click('#pane-sources [role="tab"][data-doc="src.tab.quick"]');
    await page.eval(`document.querySelector('[data-uicheck="threshold"]')?.removeAttribute('data-uicheck')`);
  });

  await step('drops on the front element draw into the frame', async () => {
    const read = readFull;
    const set = (on) => page.eval(`lensed.edit((d) => { d.contamination = { ...(d.contamination || {}), enabled: true, front: { ...((d.contamination || {}).front || {}), drops: { ...(((d.contamination || {}).front || {}).drops || {}), enabled: ${on} } } }; }, 'contamination.front.drops.enabled')`);
    const c0 = await page.eval('JSON.stringify(lensed.doc.contamination || null)');
    let n = await page.frames();
    await set(false);
    await page.frameAfter(n);
    const off = await read();
    n = await page.frames();
    await set(true);
    await page.frameAfter(n);
    const on = await read();
    const time = await page.eval('window.__uicheck.text');
    expect(on.engine === 'browser', `the viewport draws with the ${on.engine} engine`);
    expect(on.width === off.width && on.height === off.height, `the frames were read at ${off.width} by ${off.height} and ${on.width} by ${on.height}`);
    expect(Number.isFinite(on.sum) && Number.isFinite(on.peak) && on.sum > 0, `the frame with drops reads sum ${on.sum}, peak ${on.peak}`);
    expect(Math.abs(on.sum - off.sum) > 1e-4 * off.sum, `drops did not change the frame (sum ${off.sum} off, ${on.sum} on)`);
    console.log(`     ${on.width} by ${on.height}: sum ${off.sum.toExponential(4)} without drops, ${on.sum.toExponential(4)} with, frame text "${time}"`);
    n = await page.frames();
    await page.eval(`lensed.edit((d) => { const c = ${c0}; if (c === null) delete d.contamination; else d.contamination = c; }, 'contamination.front.drops.enabled')`);
    await page.frameAfter(n);
  });

  await step('Render dialog and Library open and close', async () => {
    await page.click('#cmd-render');
    await page.waitFor("!document.querySelector('.render-dialog').classList.contains('hidden')", 'the Render dialog to show');
    expect(await page.eval("document.querySelector('.render-dialog').getClientRects().length > 0 && document.querySelector('.render-dialog').children.length > 0"), 'the Render dialog is empty');
    await page.key('Escape');
    await page.waitFor("document.querySelector('.render-dialog').classList.contains('hidden')", 'Escape to close the Render dialog', 3000);
    await page.click('#cmd-render');
    await page.waitFor("!document.querySelector('.render-dialog').classList.contains('hidden')", 'the Render dialog to show again');
    await page.click('.render-dialog button[data-doc="render.cancel"]');
    await page.waitFor("document.querySelector('.render-dialog').classList.contains('hidden')", 'Cancel to close the idle Render dialog', 3000);
    await page.click('#lens-library');
    await page.waitFor("!document.querySelector('.library').classList.contains('hidden') && document.querySelectorAll('.library .lib-row').length > 0", 'the Library to show with rows');
    // Escape clears the filter text first, then closes the panel (host/web/panes/library.js).
    await page.key('Escape');
    if (!(await page.eval("document.querySelector('.library').classList.contains('hidden')"))) {
      expect(await page.eval("document.querySelector('.library .lib-search').value === ''"), 'Escape neither cleared the filter nor closed the Library');
      await page.key('Escape');
    }
    await page.waitFor("document.querySelector('.library').classList.contains('hidden')", 'Escape to close the Library', 3000);
  });

  await step('Docs search and F1 open the documentation', async () => {
    await page.click('#cmd-docs');
    await page.waitFor("!!document.querySelector('.docsoverlay') && !document.querySelector('.docsoverlay').classList.contains('hidden')", 'the Docs overlay to show');
    await page.waitFor("document.activeElement && document.activeElement.classList.contains('dsearch')", 'the Docs search to take focus', 3000);
    await page.type('ghost');
    const hits = await page.waitFor("document.querySelectorAll('.docsoverlay .dhit').length", 'search results for "ghost"', 3000);
    const heading = await page.eval("document.querySelector('.docsoverlay .dpage h1').textContent");
    expect(/results? for "ghost"/.test(heading), `the results heading reads "${heading}"`);
    await page.key('Escape');
    await page.waitFor("document.querySelector('.docsoverlay').classList.contains('hidden')", 'Escape to close the Docs overlay', 3000);
    const target = 'ghosts.gridSize';
    await page.reveal(`#pane-rig input[data-doc="${target}"]`);
    await page.hover(`#pane-rig input[data-doc="${target}"]`);
    await page.key('F1');
    await page.waitFor("!document.querySelector('.docsoverlay').classList.contains('hidden')", 'F1 to open the Docs overlay');
    const anchor = 'k-' + target.replace(/[^a-zA-Z0-9]+/g, '-');
    await page.waitFor(`!!document.querySelector('.docsoverlay .dpage #${anchor}')`, `the entry of ${target}`, 3000);
    await page.click('.docsoverlay .dclose');
    await page.waitFor("document.querySelector('.docsoverlay').classList.contains('hidden')", 'Close to close the Docs overlay', 3000);
    console.log(`     ${hits} results for "ghost"; F1 over ${target} opened at #${anchor}`);
  });

  let sequenceOpen = false;
  await step('the frame text shows the work of a long frame and ends on its frame time with no draft or stale tag', async () => {
    await page.eval(PROGRESS_SAMPLER);
    // The page's CPU is slowed so packing the changed rig outlasts SHOW_DELAY_MS of host/web/ui/frameProgress.js.
    await page.client.send('Emulation.setCPUThrottlingRate', { rate: CPU_THROTTLE });
    const n = await page.frames();
    await page.eval('window.__progress.start()');
    await page.eval(`lensed.edit((d) => { d.sensor.cols = ${MAX_COLS}; d.sensor.rows = ${MAX_ROWS}; d.render.wavelengths = d.render.wavelengths === 16 ? 15 : 16; d.ghosts.gridSize = d.ghosts.gridSize === 64 ? 63 : 64; }, 'render.wavelengths')`);
    await page.frameAfter(n);
    await page.waitFor("!lensed.viewportEngine.progress.busy && lensed.viewportEngine.progress.shown === 'final'", 'the final frame', FRAME_TIMEOUT_MS);
    const samples = await page.eval('window.__progress.stop()');
    const work = samples.filter((x) => WORK_LABEL.test(x.label));
    expect(work.length > 0, `no sample of ${samples.length} showed work; labels ${[...new Set(samples.map((x) => x.label))].slice(0, 4).join(' | ')}`);
    expect(work.every((x) => x.bar && x.bar.indeterminate), 'a browser frame showed a bar with a fraction or no bar while it worked');
    const last = samples[samples.length - 1];
    expect(FRAME_LABEL.test(last.label), `the label ends as "${last.label}"`);
    expect(!last.bar, 'the bar still shows after the frame');
  }, async () => page.client.send('Emulation.setCPUThrottlingRate', { rate: 1 }));

  await step('an edit during a frame shows the image as stale until the next frame', async () => {
    await page.client.send('Emulation.setCPUThrottlingRate', { rate: CPU_THROTTLE });
    await page.eval('window.__progress.start()');
    await page.eval("lensed.edit((d) => { d.render.wavelengths = d.render.wavelengths === 16 ? 15 : 16; }, 'render.wavelengths')");
    await page.waitFor('lensed.viewportEngine.progress.busy', 'the frame to start', FRAME_TIMEOUT_MS);
    await page.eval("lensed.edit((d) => { d.render.wavelengths = d.render.wavelengths === 16 ? 15 : 16; }, 'render.wavelengths.second')");
    await page.waitFor("!lensed.viewportEngine.progress.busy && lensed.viewportEngine.progress.shown === 'final'", 'the final frame', FRAME_TIMEOUT_MS);
    await sleep(2 * PROGRESS_SAMPLE_MS);
    const samples = await page.eval('window.__progress.stop()');
    expect(samples.some((x) => x.shown === 'stale'), `no sample showed the image as stale; shown ${[...new Set(samples.map((x) => x.shown))].join(', ')}`);
    expect(samples.some((x) => x.label.startsWith('stale')), `no label carried the stale tag; labels ${[...new Set(samples.map((x) => x.label))].slice(0, 5).join(' | ')}`);
    const last = samples[samples.length - 1];
    expect(FRAME_LABEL.test(last.label), `the label ends as "${last.label}"`);
  }, async () => page.client.send('Emulation.setCPUThrottlingRate', { rate: 1 }));

  await step('a drag shows draft frames and then the full frame', async () => {
    if (!(await page.eval('lensed.sources.manualActive'))) {
      await page.click('input[data-doc="quick.manual"]');
      await page.waitFor('lensed.sources.manualActive', 'the manual source to switch on');
    }
    const box = await page.eval("(() => { const c = document.querySelector('#pane-viewport canvas.gpu'); const r = c.getBoundingClientRect(); return { l: r.left, t: r.top, w: r.width, h: r.height }; })()");
    const a = { x: box.l + box.w * 0.3, y: box.t + box.h * 0.3 };
    const b = { x: box.l + box.w * 0.6, y: box.t + box.h * 0.6 };
    await page.eval('window.__progress.start()');
    await page.mouse('mouseMoved', a.x, a.y);
    await page.mouse('mousePressed', a.x, a.y, { button: 'left', buttons: 1, clickCount: 1 });
    for (let i = 1; i <= 12; i++) {
      await page.mouse('mouseMoved', a.x + ((b.x - a.x) * i) / 12, a.y + ((b.y - a.y) * i) / 12, { button: 'left', buttons: 1 });
      await sleep(PROGRESS_SAMPLE_MS);
    }
    await page.mouse('mouseReleased', b.x, b.y, { button: 'left', buttons: 0, clickCount: 1 });
    await page.waitFor("!lensed.viewportEngine.progress.busy && lensed.viewportEngine.progress.shown === 'final'", 'the full frame after the drag', FRAME_TIMEOUT_MS);
    await sleep(2 * PROGRESS_SAMPLE_MS);
    const samples = await page.eval('window.__progress.stop()');
    const draft = samples.findIndex((x) => x.shown === 'draft');
    expect(draft >= 0, `no sample showed a draft; shown ${[...new Set(samples.map((x) => x.shown))].join(', ')}`);
    expect(samples.slice(draft).some((x) => x.shown === 'final'), 'no full frame followed the draft');
    const last = samples[samples.length - 1];
    expect(FRAME_LABEL.test(last.label) && / full/.test(last.label), `the label ends as "${last.label}"`);
  });

  sequenceOpen = await step('dropped PNG frames open as a sequence', async () => {
    const n = await page.frames();
    await page.eval(`(async () => {
      const files = [];
      for (let i = 1; i <= ${SEQ_FRAMES}; i++) {
        const c = document.createElement('canvas');
        c.width = ${SEQ_W};
        c.height = ${SEQ_H};
        const g = c.getContext('2d');
        g.fillStyle = '#101010';
        g.fillRect(0, 0, c.width, c.height);
        g.fillStyle = '#ffffff';
        g.beginPath();
        g.arc(10 + i * 9, 20 + i * 2, 3, 0, 2 * Math.PI);
        g.fill();
        const blob = await new Promise((r) => c.toBlob(r, 'image/png'));
        files.push(new File([blob], 'uicheck.' + String(i).padStart(4, '0') + '.png', { type: 'image/png' }));
      }
      const dt = new DataTransfer();
      for (const f of files) dt.items.add(f);
      for (const type of ['dragenter', 'dragover', 'drop']) document.body.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true }));
      return true;
    })()`, true);
    await page.waitFor(`lensed.sequence && lensed.sequence.frames.length === ${SEQ_FRAMES}`, `a sequence of ${SEQ_FRAMES} frames`);
    await page.waitFor("!document.querySelector('#pane-viewport .transport').classList.contains('hidden')", 'the transport bar to show');
    await page.frameAfter(n);
    const s = await page.eval("({ frame: lensed.frame, cols: lensed.doc.sensor.cols, rows: lensed.doc.sensor.rows, text: document.querySelector('#pane-viewport .tp-frame').textContent })");
    expect(s.frame === 1, `the sequence opened at frame ${s.frame}`);
    expect(s.cols === SEQ_W && s.rows === SEQ_H, `the frame is ${s.cols} x ${s.rows}, the plates ${SEQ_W} x ${SEQ_H}`);
    expect(s.text === '1', `the transport shows frame "${s.text}"`);
  });

  const playSel = '#pane-viewport button[data-doc="transport.play"]';
  if (sequenceOpen) {
    await step('transport play advances frames', async () => {
      await page.click(playSel);
      await page.waitFor('lensed.playback.playing', 'playback to start', 3000);
      const seen = new Set();
      const end = Date.now() + 8000;
      while (Date.now() < end && seen.size < 3) {
        seen.add(await page.eval('lensed.frame'));
        await sleep(POLL_MS);
      }
      expect(seen.size >= 3, `playback showed frames ${[...seen].join(', ')} in 8 s`);
      const shown = await page.eval("document.querySelector('#pane-viewport .tp-frame').textContent");
      expect(/^\d+$/.test(shown), `the transport frame text reads "${shown}"`);
    });

    await step('transport pause stops playback', async () => {
      await page.click(playSel);
      const stopped = await page.waitFor('!lensed.playback.playing', 'playback to stop after clicking the pause button', 3000).catch((err) => err);
      const f0 = await page.eval('lensed.frame');
      await sleep(1500);
      const f1 = await page.eval('lensed.frame');
      const playing = await page.eval('lensed.playback.playing');
      if (stopped instanceof Error || playing || f1 !== f0) {
        throw new Error(`after clicking the pause button playback.playing is ${playing} and the frame went from ${f0} to ${f1} in 1.5 s`);
      }
    });

    await step('space plays and pauses with the viewport focused', async () => {
      if (await page.eval('lensed.playback.playing')) await page.eval('lensed.playback.pause()');
      const stage = '#pane-viewport .viewport-stage';
      const { x, y } = await page.center(stage);
      // A press with Alt pans the view instead of moving the manual source, and gives the viewport focus.
      await page.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1, modifiers: ALT });
      await page.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: ALT });
      await page.waitFor("document.activeElement === document.getElementById('pane-viewport')", 'the viewport to take focus', 3000);
      const f0 = await page.eval('lensed.frame');
      await page.key('Space');
      await page.waitFor(`lensed.playback.playing && lensed.frame !== ${f0}`, 'space to start playback and advance a frame', 8000);
      await page.key('Space');
      await page.waitFor('!lensed.playback.playing', 'a second space to stop playback', 3000);
      const f1 = await page.eval('lensed.frame');
      await sleep(800);
      const f2 = await page.eval('lensed.frame');
      expect(f1 === f2, `the frame went from ${f1} to ${f2} after space paused playback`);
    });

    await step('the background fill of a sequence shows its count and ends with every frame cached', async () => {
      if (await page.eval('lensed.playback.playing')) await page.eval('lensed.playback.pause()');
      await page.eval(PROGRESS_SAMPLER);
      // A change of precision empties the render cache, so the fill starts from no cached frame.
      const precision = await page.eval('lensed.playback.settings.precision');
      await page.eval(`lensed.playback.set({ fill: 'off', precision: ${JSON.stringify(precision === 'half' ? 'float' : 'half')} })`);
      await page.eval('window.__progress.start()');
      await page.eval("lensed.playback.set({ fill: 'full' })");
      await page.waitFor(`(() => { const f = lensed.viewportEngine.progress.fill; return !!f && f.total === ${SEQ_FRAMES} && f.ready === f.total; })()`, 'the fill to cache every frame', FRAME_TIMEOUT_MS);
      await sleep(2 * PROGRESS_SAMPLE_MS);
      const samples = await page.eval('window.__progress.stop()');
      const counted = samples.filter((x) => x.fill && x.fill.ready < x.fill.total);
      for (const x of counted) {
        const want = `${x.fill.ready}/${x.fill.total} cached`;
        expect(x.label.endsWith(want), `the label "${x.label}" lacks "${want}"`);
        expect(x.bar && Math.abs(parseFloat(x.bar.width) - (100 * x.fill.ready) / x.fill.total) < 0.11, `the bar is ${x.bar?.width} at ${want}`);
      }
      expect(counted.length > 0, 'no sample showed the fill with frames left to cache');
      const last = samples[samples.length - 1];
      expect(last.fill && last.fill.ready === SEQ_FRAMES, `the fill ends at ${JSON.stringify(last.fill)}`);
      expect(!/\d+\/\d+ cached/.test(last.label) && FRAME_LABEL.test(last.label), `the label ends as "${last.label}"`);
      await page.eval(`lensed.playback.set({ precision: ${JSON.stringify(precision)} })`);
      console.log(`     the fill showed ${counted.length} counted samples: ${[...new Set(counted.map((x) => x.label.split('  ').pop()))].join(', ')}`);
    });

    await step('a rig dropped over a plate keeps the plate frame', async () => {
      await page.eval(`(async () => {
        const rig = await (await fetch('/lenses/dgauss.50mm.json')).json();
        rig.sensor = { ...(rig.sensor || {}), cols: 2400, rows: 1000 };
        const dt = new DataTransfer();
        dt.items.add(new File([JSON.stringify(rig)], 'uicheck-rig.json', { type: 'application/json' }));
        document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
        return true;
      })()`, true);
      await page.waitFor("lensed.doc.name === 'Double Gauss 50mm'", 'the dropped rig to open');
      const s = await page.eval('({ cols: lensed.doc.sensor.cols, rows: lensed.doc.sensor.rows })');
      expect(s.cols === SEQ_W && s.rows === SEQ_H, `the frame is ${s.cols} x ${s.rows} after the drop, the plates ${SEQ_W} x ${SEQ_H}`);
    });
  }

  await step('an opened lens file keeps the switches, and a rig with its writer opens as written', async () => {
    // Drops the library lens as a rig named `name`, with meta.writtenBy set to `writer` when it is given.
    const drop = (name, writer) => page.eval(`(async () => {
      const rig = await (await fetch('/${LIBRARY_LENS}')).json();
      rig.name = ${JSON.stringify(name)};
      if (${JSON.stringify(writer)}) rig.meta = { ...(rig.meta || {}), writtenBy: ${JSON.stringify(writer)} };
      const dt = new DataTransfer();
      dt.items.add(new File([JSON.stringify(rig)], 'uicheck-open.json', { type: 'application/json' }));
      document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
      return true;
    })()`, true);
    if (await page.eval('lensed.playback?.playing')) await page.eval('lensed.playback.pause()');
    // The starburst and the glare are off here, and the lens file has both on: its starburst by its own field, its glare by the default of the section it leaves out.
    await page.eval("lensed.edit((d) => { d.starburst.enabled = false; d.glare.enabled = false; d.edgeScatter.enabled = true; }, 'glare.enabled')");
    const switches = await page.eval(SWITCHES, true);
    await drop('uicheck lens file', null);
    await page.waitFor("lensed.doc.name === 'uicheck lens file'", 'the dropped lens file to open');
    const moved = Object.entries(await page.eval(SWITCHES, true)).filter(([p, v]) => v !== switches[p]).map(([p, v]) => `${p} ${v}`);
    expect(!moved.length, `opening the lens file changed the switches ${moved.join(', ')}`);
    await drop('uicheck written rig', 'lensed-nuke');
    await page.waitFor("lensed.doc.name === 'uicheck written rig'", 'the dropped rig with its writer to open');
    const s = await page.eval('({ starburst: lensed.doc.starburst.enabled, glare: lensed.doc.glare.enabled })');
    expect(s.starburst === true && s.glare === true, `the rig with its writer opened with starburst ${s.starburst} and glare ${s.glare}`);
  });

  await step('New resets to the start rig and the start sources', async () => {
    if (await page.eval('lensed.playback.playing')) await page.eval('lensed.playback.pause()');
    const n = await page.frames();
    await page.click('#cmd-new');
    const init = JSON.parse(initialDoc);
    await page.waitFor(`lensed.doc.name === ${JSON.stringify(init.name)}`, `the rig name to become ${init.name}`, 3000);
    await page.frameAfter(n);
    const doc = await page.eval('lensed.doc');
    // The sensor frame follows the open sequence's plates (app.setPlate), so it is compared without cols, rows, and height.
    const strip = (d) => {
      const c = structuredClone(d);
      for (const k of ['cols', 'rows', 'height']) delete c.sensor[k];
      return JSON.stringify(c);
    };
    expect(strip(doc) === strip(init), 'the rig after New differs from the rig the page started with');
    const shown = await page.eval("document.getElementById('rig-name').textContent");
    expect(shown === init.name, `the top bar shows "${shown}"`);
    const src = await page.eval('({ sources: lensed.sources.sourcesOn, plate: lensed.sources.plateOn, manual: lensed.sources.manual, active: lensed.sources.manualActive })');
    const m = src.manual;
    expect(src.sources && !src.plate && src.active, `the sources after New are ${JSON.stringify(src)}`);
    expect(m.on && m.xDeg === 4.5 && m.yDeg === 2.5 && m.intensity === 200000, `the manual source after New is ${JSON.stringify(m)}`);
    const off = await page.eval("lensed.layers.rows.filter((d) => d.key !== 'plate' && lensed.layers.on(d.key) !== !!document.querySelector('input[type=\"checkbox\"][data-doc=\"quick.layer.' + d.key + '\"]')?.checked).map((d) => d.key)");
    expect(!off.length, `after New the Mix rows ${off.join(', ')} differ from the rig's sections`);
    await page.waitFor("/ full$/.test(window.__uicheck.text)", 'a frame at full quality', FRAME_TIMEOUT_MS);
    const frame = await page.eval('window.lensed.viewportEngine.readback()', true);
    expect(frame.sum > 0, `the frame after New reads sum ${frame.sum}`);
  });

  return results;
}

// The Python that runs serve.py: LENSED_PYTHON, else the interpreter of host/py/.venv; null when neither exists.
function sidecarPython() {
  if (process.env.LENSED_PYTHON) return process.env.LENSED_PYTHON;
  for (const p of [join(ROOT, 'host', 'py', '.venv', 'Scripts', 'python.exe'), join(ROOT, 'host', 'py', '.venv', 'bin', 'python')]) {
    if (existsSync(p)) return p;
  }
  return null;
}

// A free local TCP port.
function freePort() {
  return new Promise((resolve, reject) => {
    const srv = createServer();
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

// Starts serve.py on a free port with a project folder of its own and waits for /api/health; returns {port, close()}.
// `env` replaces the environment of the process when given.
async function startSidecar(python, env = undefined) {
  const port = await freePort();
  const project = await mkdtemp(join(tmpdir(), 'lensed-uicheck-'));
  const proc = spawn(python, ['serve.py', String(port), '--project', project], { cwd: ROOT, stdio: ['ignore', 'ignore', 'pipe'], env });
  let stderr = '';
  proc.stderr.on('data', (d) => { stderr = (stderr + d).slice(-2000); });
  const close = async () => {
    if (proc.exitCode === null) {
      proc.kill();
      await new Promise((done) => proc.once('exit', done));
    }
    await rm(project, { recursive: true, force: true }).catch(() => {});
  };
  const end = Date.now() + SIDECAR_START_MS;
  for (;;) {
    if (proc.exitCode !== null) {
      await close();
      throw new Error(`serve.py exited with code ${proc.exitCode}: ${stderr.trim().split('\n').pop()}`);
    }
    const ok = await fetch(`http://127.0.0.1:${port}/api/health`).then((r) => r.ok).catch(() => false);
    if (ok) return { port, close };
    if (Date.now() > end) {
      await close();
      throw new Error(`serve.py did not answer /api/health in ${SIDECAR_START_MS} ms`);
    }
    await sleep(250);
  }
}

// Opens a tab at url with the page exceptions and console errors gathered in problems and the lens listing served from listing (base64 JSON); returns {client, page, problems}.
// The web startup scene (host/web/web.lensedscene.json) is answered with 404, so the page starts from the start lens and the default scene (app.js openStartLens).
// The page's dialogs are answered with page.dialogs.accept and listed in page.dialogs.list; its downloads go to the folder `downloads`.
async function openPage(browser, url, listing, downloads) {
  const target = await openTab(browser.port, 'about:blank');
  const client = new CdpClient(target.webSocketDebuggerUrl);
  await client.ready();
  const problems = [];
  const dialogs = { list: [], accept: true };
  client.ws.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    if (message.method === 'Runtime.exceptionThrown') {
      const detail = message.params.exceptionDetails;
      problems.push(`page exception: ${detail.exception?.description || detail.text}`);
    } else if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
      problems.push(`page console.error: ${message.params.args.map((a) => a.value ?? a.description).join(' ')}`);
    } else if (message.method === 'Page.javascriptDialogOpening') {
      dialogs.list.push({ type: message.params.type, message: message.params.message });
      client.send('Page.handleJavaScriptDialog', { accept: dialogs.accept }).catch((err) => problems.push(`could not answer a dialog: ${err.message}`));
    } else if (message.method === 'Fetch.requestPaused' && message.params.request.url.includes('/web.lensedscene.json')) {
      client.send('Fetch.fulfillRequest', { requestId: message.params.requestId, responseCode: 404, body: '' })
        .catch((err) => problems.push(`could not answer the web startup scene: ${err.message}`));
    } else if (message.method === 'Fetch.requestPaused') {
      client.send('Fetch.fulfillRequest', {
        requestId: message.params.requestId,
        responseCode: 200,
        responseHeaders: [{ name: 'Content-Type', value: 'application/json' }, { name: 'Cache-Control', value: 'no-store' }],
        body: listing,
      }).catch((err) => problems.push(`could not serve the lens listing: ${err.message}`));
    }
  });
  await client.send('Runtime.enable');
  await client.send('Page.enable');
  await client.send('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: HEIGHT, deviceScaleFactor: 1, mobile: false });
  await client.send('Fetch.enable', { patterns: [{ urlPattern: '*/lenses/.thumbs/index.json*', requestStage: 'Request' }, { urlPattern: '*/host/web/web.lensedscene.json*', requestStage: 'Request' }] });
  await client.send('Page.setDownloadBehavior', { behavior: 'allow', downloadPath: downloads });
  await client.send('Page.navigate', { url });
  const page = new Page(client);
  page.dialogs = dialogs;
  page.downloads = downloads;
  return { client, page, problems };
}

// Empties the page's downloads folder and resolves to the names left in it (none), so a download of a name saved before shows as new.
async function clearDownloads(page) {
  for (const name of await readdir(page.downloads)) await rm(join(page.downloads, name), { force: true });
  return readdir(page.downloads);
}

// Waits for a file in the page's downloads folder that is not among the names in `seen` and resolves to {name, text, json}.
async function nextDownload(page, seen) {
  const end = Date.now() + DOWNLOAD_TIMEOUT_MS;
  for (;;) {
    const names = (await readdir(page.downloads)).filter((n) => !n.endsWith('.crdownload') && !n.endsWith('.tmp') && !seen.includes(n));
    if (names.length) {
      await sleep(100);
      const text = await readFile(join(page.downloads, names[0]), 'utf8');
      return { name: names[0], text, json: JSON.parse(text) };
    }
    if (Date.now() > end) throw new Error(`no new download in ${DOWNLOAD_TIMEOUT_MS} ms`);
    await sleep(POLL_MS);
  }
}

// Drops a file holding `text` on the page under `name`, as a person drags a scene or a lens preset onto the window.
function dropText(page, name, text) {
  return page.eval(`(() => {
    const dt = new DataTransfer();
    dt.items.add(new File([${JSON.stringify(text)}], ${JSON.stringify(name)}, { type: 'application/json' }));
    for (const type of ['dragenter', 'dragover', 'drop']) document.body.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true }));
    return true;
  })()`);
}

// Waits for the end of the open of the scene file `name`: the top bar names it and no file command runs (app.fileBusy).
function sceneOpened(page, name) {
  return page.waitFor(`[${JSON.stringify(name)}, ${JSON.stringify(`${name} *`)}].includes(document.getElementById('doc-name').textContent) && !lensed.fileBusy()`, `the open of ${name} to end`, FRAME_TIMEOUT_MS);
}

// A page function that gives a rig document as JSON text without the writer a save records (and without a meta it leaves empty), for comparing a saved rig with the session's.
const DOC_TEXT = '((d) => { const c = structuredClone(d); if (c.meta) delete c.meta.writtenBy; if (c.meta && !Object.keys(c.meta).length) delete c.meta; return JSON.stringify(c); })';

// The scene file steps on the page without the sidecar: the unsaved mark, Save and Save As as downloads, a dropped scene that opens after the unsaved changes question with the same rig and the same frame, the question answered no, lens presets, and the refusal of a newer or truncated scene file.
async function runSceneFileChecks(page, problems) {
  const results = [];
  const step = stepper(problems, results);
  const docName = "document.getElementById('doc-name').textContent";
  let saved = null;
  await step('an edit shows the unsaved mark in the title and the top bar', async () => {
    // The sensor plane is set to auto, which the start lens file gives as a number, so the save is checked to keep auto.
    await page.eval("lensed.edit((d) => { d.render.exposure = 0.75; d.iris.fNumber = 4; d.sensor.z = 'auto'; }, 'uicheck scene file')");
    await page.waitFor(`${docName}.endsWith(' *') && document.title.includes(' * - ')`, 'the unsaved mark', 3000);
  });
  await step('Save downloads the scene file with the session rig and clears the unsaved mark', async () => {
    const before = await clearDownloads(page);
    await page.click('#cmd-save');
    saved = await nextDownload(page, before);
    expect(saved.name.endsWith('.lensedscene.json'), `the download is named ${saved.name}`);
    expect(saved.json.kind === 'scene' && saved.json.lensed === 1, 'the download is not a version 1 scene');
    expect(await page.eval(`${DOC_TEXT}(lensed.doc) === ${DOC_TEXT}(${saved.text}.rig)`), 'the saved rig differs from the session rig');
    expect(saved.json.rig.sensor.z === 'auto', `sensor.z is saved as ${saved.json.rig.sensor.z}`);
    await page.waitFor(`!${docName}.endsWith(' *') && !document.title.includes(' * - ')`, 'the unsaved mark to clear', 3000);
  });
  await step('Ctrl+Shift+S saves the scene as another download', async () => {
    const before = await clearDownloads(page);
    await page.key('s', CTRL | SHIFT);
    const again = await nextDownload(page, before);
    expect(again.json.kind === 'scene', 'the second download is not a scene');
  });
  await step('a dropped scene opens after the unsaved changes question with the saved rig, manual sources, and frame', async () => {
    expect(saved, 'no saved scene');
    const before = await page.eval('lensed.viewportEngine.readback()', true);
    await page.eval("lensed.edit((d) => { d.render.exposure = 2.5; d.sensor.focusDistanceMm = 777; }, 'uicheck scene file 2')");
    await page.eval('lensed.updateScene((s) => { s.emitters.manual[0].xDeg = -9; })');
    await page.waitFor(`${docName}.endsWith(' *')`, 'the unsaved mark', 3000);
    const asked = page.dialogs.list.length;
    page.dialogs.accept = true;
    const n = await page.frames();
    await dropText(page, saved.name, saved.text);
    await page.waitFor(`${docName} === ${JSON.stringify(saved.name)}`, 'the dropped scene to open', FRAME_TIMEOUT_MS);
    await sceneOpened(page, saved.name);
    expect(page.dialogs.list.length === asked + 1 && page.dialogs.list.at(-1).type === 'confirm', 'the unsaved changes question was not asked');
    await page.frameAfter(n);
    const same = await page.eval(`${DOC_TEXT}(lensed.doc) === ${DOC_TEXT}(${saved.text}.rig) && JSON.stringify(lensed.scene.emitters) === JSON.stringify(${saved.text}.emitters)`);
    expect(same, 'the opened rig or manual sources differ from the saved ones');
    const after = await page.eval('lensed.viewportEngine.readback()', true);
    const rel = (a, b) => Math.abs(a - b) / Math.max(1e-30, Math.abs(b));
    // Two draws of one scene in the browser engine differ by up to about 1.2e-6 of the peak, so the peak is held to 1e-5 and the sum to 1e-6.
    expect(rel(after.sum, before.sum) < 1e-6 && rel(after.peak, before.peak) < 1e-5, `the frame after opening differs: sum ${after.sum} vs ${before.sum}, peak ${after.peak} vs ${before.peak}`);
  });
  await step('New asks about unsaved changes and keeps the session when the answer is no', async () => {
    await page.eval("lensed.edit((d) => { d.render.exposure = 1.25; }, 'uicheck scene file 3')");
    await page.waitFor(`${docName}.endsWith(' *')`, 'the unsaved mark', 3000);
    const asked = page.dialogs.list.length;
    page.dialogs.accept = false;
    try {
      await page.click('#cmd-new');
      await sleep(500);
    } finally {
      page.dialogs.accept = true;
    }
    expect(page.dialogs.list.length === asked + 1, 'New did not ask');
    expect(await page.eval('lensed.doc.render.exposure === 1.25'), 'New replaced the rig after the answer no');
  });
  let preset = null;
  await step('Save Lens downloads a lens preset without the sensor, sources, or render sections', async () => {
    const before = await clearDownloads(page);
    await page.click('#cmd-save-lens');
    preset = await nextDownload(page, before);
    expect(preset.name.endsWith('.lens.json'), `the preset is named ${preset.name}`);
    for (const key of ['sensor', 'camera', 'sources', 'render', 'depthOfField']) expect(preset.json[key] === undefined, `the preset holds ${key}`);
    expect(preset.json.lens && preset.json.iris && preset.json.ghosts, 'the preset lacks the lens, the iris, or the ghost edits');
  });
  await step('a dropped lens preset puts in its lens and iris and keeps the focus, the exposure, and the section switches', async () => {
    expect(preset, 'no saved preset');
    // The starburst and glare switches are set opposite to the preset's, and its starburst gain is changed, so the drop shows which come from the preset.
    const sb = !preset.json.starburst.enabled;
    const gl = !preset.json.glare.enabled;
    await page.eval(`lensed.edit((d) => { d.iris.fNumber = 11; d.sensor.focusDistanceMm = 4321; d.render.exposure = -1; d.starburst.enabled = ${sb}; d.starburst.gain = ${preset.json.starburst.gain * 2}; d.glare.enabled = ${gl}; }, 'uicheck preset')`);
    await dropText(page, preset.name, preset.text);
    await page.waitFor(`lensed.doc.iris.fNumber === ${preset.json.iris.fNumber}`, 'the preset iris', 5000);
    const s = await page.eval('({ focus: lensed.doc.sensor.focusDistanceMm, exposure: lensed.doc.render.exposure, lens: JSON.stringify(lensed.doc.lens), file: lensed.doc.meta.file, sb: lensed.doc.starburst.enabled, gain: lensed.doc.starburst.gain, gl: lensed.doc.glare.enabled })');
    expect(s.focus === 4321 && s.exposure === -1, `the preset changed the focus (${s.focus}) or the exposure (${s.exposure})`);
    expect(s.sb === sb && s.gl === gl, `the preset changed the starburst switch to ${s.sb} or the glare switch to ${s.gl}`);
    expect(s.gain === preset.json.starburst.gain, `the starburst gain is ${s.gain}, the preset's ${preset.json.starburst.gain}`);
    expect(s.lens === JSON.stringify(preset.json.lens), 'the lens differs from the preset lens');
    expect(s.file === preset.name, `meta.file is ${s.file}`);
  });
  await step('a scene of a newer version and a truncated scene file are refused with a message and leave the session as it was', async () => {
    expect(saved, 'no saved scene');
    const state = `({ doc: ${DOC_TEXT}(lensed.doc), emitters: JSON.stringify(lensed.scene.emitters), name: ${docName} })`;
    const s0 = await page.eval(state);
    const asked = page.dialogs.list.length;
    const msg = "document.getElementById('status-msg')";
    const newer = { ...saved.json, lensed: 99 };
    await dropText(page, 'newer.lensedscene.json', JSON.stringify(newer));
    await page.waitFor(`${msg}.textContent.startsWith('newer.lensedscene.json: ') && ${msg}.textContent.includes('schema version 99 is newer than this build supports')`, 'the newer version message', 5000);
    await dropText(page, 'cut.lensedscene.json', saved.text.slice(0, Math.floor(saved.text.length / 2)));
    await page.waitFor(`${msg}.textContent.startsWith('cut.lensedscene.json: not valid JSON')`, 'the invalid JSON message', 5000);
    expect(await page.eval(`${msg}.classList.contains('error')`), 'the message is not shown as an error');
    const s1 = await page.eval(state);
    expect(s1.doc === s0.doc && s1.emitters === s0.emitters && s1.name === s0.name, 'the session changed');
    expect(page.dialogs.list.length === asked, 'a refused file asked about unsaved changes');
  });
  return results;
}

// Page side helpers of the focus picker steps: the depth the route answers at a frame point as the picker asks it, the screen point of a frame point, and the plane in focus of the rig.
const FOCUS_HELPERS = `(async () => {
  const { sidecar } = await import('/host/web/io/sidecar.js');
  const { frameToPlate, plateCamera, focusDepth } = await import('/core/focuspick.js');
  const { rigAtFrame } = await import('/core/animation.js');
  const app = window.lensed;
  window.__focus = {
    // The body of POST /api/depth/sample at frame point (col, row), as panes/focusPick.js request() builds it.
    body(col, row) {
      const src = app.depthSource();
      if (!src) return null;
      const { cols, rows } = app.rig.sensor;
      const doc = rigAtFrame(app.doc, app.frameNumber());
      const camera = plateCamera(doc);
      const geometry = src.kind === 'layers' ? { overscan: doc.depthOfField?.plateOverscan || 0, scale: camera.plateFocalMm / camera.eflMm } : {};
      const { u, v } = frameToPlate(col, row, cols, rows, geometry);
      return { ...src.body, u, v, frame: src.kind === 'layers' ? app.frameNumber() : app.sequence ? app.frame : null };
    },
    async sample(col, row) {
      const body = this.body(col, row);
      return body ? sidecar.depthSample(body) : null;
    },
    // The first frame point of an n by m lattice whose sample passes test, or null.
    async find(n, m, test) {
      const { cols, rows } = app.rig.sensor;
      for (let j = 0; j < m; j++) {
        for (let i = 0; i < n; i++) {
          const col = Math.floor(((i + 0.5) / n) * cols) + 0.5;
          const row = Math.floor(((j + 0.5) / m) * rows) + 0.5;
          const res = await this.sample(col, row);
          if (res && test(res)) return { col, row, res };
        }
      }
      return null;
    },
    // The screen point over frame point (col, row), from the viewport canvas's box.
    screen(col, row) {
      const c = document.querySelector('#pane-viewport canvas.gpu');
      const r = c.getBoundingClientRect();
      const { cols, rows } = app.rig.sensor;
      return { x: r.left + (col / cols) * r.width, y: r.top + (row / rows) * r.height };
    },
    // The depth of the plane in focus of the rig at the current frame, in mm from the plate camera center.
    plane() {
      const doc = rigAtFrame(app.doc, app.frameNumber());
      return focusDepth(doc, plateCamera(doc));
    },
  };
  return true;
})()`;

// The focus picker steps (docs/schema/depthoffield.md, Focus picker and Plate with depth) on a page served by serve.py, with the EXR files of the folder `dir` (DEPTH_FILES).
async function runFocusChecks(page, problems, dir) {
  const results = [];
  const step = stepper(problems, results);
  const file = (k) => join(dir, DEPTH_FILES[k]).replaceAll('\\', '/');
  const quickPick = '.quickpanel button[data-doc="quick.focusPick"]';
  const dofSwitch = 'section.group[data-group-key="src.depth"] input[data-doc="depthOfField.enabled"]';
  const opened = await step('focus picker page starts with the sidecar', async () => {
    await page.waitFor("document.readyState === 'complete' && typeof window.lensed === 'object' && window.lensed !== null", 'window.lensed', START_TIMEOUT_MS);
    await page.eval(PAGE_HELPERS);
    await page.waitFor("window.__uicheck.frames > 0 || /^\\d+(\\.\\d+)? ms/.test(window.__uicheck.text)", 'the first viewport frame', FRAME_TIMEOUT_MS);
    await page.eval(FOCUS_HELPERS, true);
    await page.waitFor("import('/host/web/io/sidecar.js').then((m) => m.sidecar.available)", 'the sidecar to answer', SIDECAR_START_MS);
  });
  if (!opened) return results;

  // Opens an EXR in the source row as a person types its path and presses Enter.
  const openPlate = async (path) => {
    await page.eval(`(() => {
      const el = document.querySelector('input[data-doc="src.input.path"]');
      el.value = ${JSON.stringify(path)};
      el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    })()`);
    await page.waitFor(`(lensed.plate?.kind === 'exr' || lensed.sequence?.kind === 'exr') && document.querySelector('input[data-doc="src.input.path"]').value === ${JSON.stringify(path)}`, `the plate ${path} to open`, FRAME_TIMEOUT_MS);
  };
  // Sets the path of a depth layer row (fg, mg, bg) as a typed and committed field.
  const setLayer = (key, path) => page.eval(`(() => {
    const el = document.querySelector('input[data-doc="src.depth.${key}"]');
    el.value = ${JSON.stringify(path)};
    el.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
  const clickFrame = async (point, modifiers = 0) => {
    const { x, y } = await page.eval(`window.__focus.screen(${point.col}, ${point.row})`);
    await page.mouse('mouseMoved', x, y, { modifiers });
    await page.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1, modifiers });
    await page.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount: 1, modifiers });
  };
  const arm = async () => {
    if (!(await page.isShown(quickPick))) await showTab('quick');
    await page.click(quickPick);
    await page.waitFor('lensed.focusPicker.armed', 'the picker to arm', 3000);
  };
  const center = () => page.eval('({ col: lensed.rig.sensor.cols / 2 + 0.5, row: lensed.rig.sensor.rows / 2 + 0.5 })');
  // Selects the Quick or the Sources tab of the left column panel.
  const showTab = async (name) => {
    const tab = `#pane-sources [role="tab"][data-doc="src.tab.${name}"]`;
    await page.click(tab);
    await page.waitFor(`document.querySelector(${JSON.stringify(tab)}).getAttribute('aria-selected') === 'true'`, `the ${name} tab to be selected`, 3000);
  };

  const filled = await step('an EXR plate with a depth channel shows loading plate, fills the FG depth layer, and enables the pick buttons', async () => {
    if (hasLayers(await page.eval('lensed.depth'))) await page.eval('lensed.setDepth(null)');
    await page.eval(PROGRESS_SAMPLER);
    await page.eval('window.__progress.start()');
    await openPlate(file('plate'));
    await page.waitFor("lensed.depth?.layers?.length === 1 && lensed.depth.layers[0].depthChannel === 'Z'", 'the FG layer to fill from channel Z', FRAME_TIMEOUT_MS);
    await page.waitFor('!lensed.viewportEngine.progress.busy', 'the plate and its frame', FRAME_TIMEOUT_MS);
    await sleep(2 * PROGRESS_SAMPLE_MS);
    const samples = await page.eval('window.__progress.stop()');
    const loading = samples.filter((x) => /^((draft|stale) {2})?loading plate/.test(x.label));
    expect(loading.length > 0 && loading.every((x) => x.bar && x.bar.indeterminate), `the frame text did not show "loading plate" with an indeterminate bar; labels ${[...new Set(samples.map((x) => x.label))].slice(0, 5).join(' | ')}`);
    expect(FRAME_LABEL.test(samples[samples.length - 1].label), `the label ends as "${samples[samples.length - 1].label}"`);
    const s = await page.eval(`({ depth: lensed.depth, fg: document.querySelector('input[data-doc="src.depth.fg"]').value, dof: document.querySelector(${JSON.stringify(dofSwitch)}).checked, buttons: [...document.querySelectorAll('button[data-doc="quick.focusPick"]')].map((b) => b.classList.contains('no-source')) })`);
    expect(s.depth.depthUnit === 'm', `the filled layer's depth unit is ${s.depth.depthUnit}`);
    expect(s.fg === s.depth.layers[0].path, `the FG row shows "${s.fg}", the layer ${s.depth.layers[0].path}`);
    expect(s.dof === false, 'the depth of field switch of the Depth layers section is checked');
    expect(s.buttons.length >= 1 && s.buttons.every((d) => !d), `pick buttons without a source: ${JSON.stringify(s.buttons)}`);
  });

  if (filled) {
    await step('the quick panel picker arms, and a click at the frame center sets the focus from the depth as one undo step', async () => {
      await arm();
      const armed = await page.eval(`({ picking: document.querySelector('#pane-viewport .viewport-stage').classList.contains('picking'), status: document.getElementById('status-msg').textContent })`);
      expect(armed.picking, 'the stage lacks the picking class while armed');
      expect(armed.status.includes(ARMED_TEXT), `the status line reads "${armed.status}"`);
      const c = await center();
      const res = await page.eval(`window.__focus.sample(${c.col}, ${c.row})`, true);
      expect(res && res.covered && res.depthMm > 0, `the route answers ${JSON.stringify(res)} at the frame center`);
      const before = await page.eval('JSON.stringify(lensed.doc)');
      const f0 = await page.eval('lensed.doc.sensor.focusDistanceMm');
      await clickFrame(c);
      await page.waitFor(`lensed.doc.sensor.focusDistanceMm !== ${f0}`, 'the focus distance to change', FRAME_TIMEOUT_MS);
      const plane = await page.eval('window.__focus.plane()');
      expect(Math.abs(plane - res.depthMm) <= FOCUS_REL_TOL * res.depthMm, `the plane in focus lies at ${plane} mm, the route's depth ${res.depthMm} mm`);
      const after = await page.eval(`({ armed: lensed.focusPicker.armed, picking: document.querySelector('#pane-viewport .viewport-stage').classList.contains('picking') })`);
      expect(!after.armed && !after.picking, 'the picker stayed armed after a click');
      const picked = await page.eval('JSON.stringify(lensed.doc)');
      await page.click('#cmd-undo');
      await page.waitFor(`JSON.stringify(lensed.doc) !== ${JSON.stringify(picked)}`, 'undo to change the rig', 3000);
      const undone = await page.eval('JSON.stringify(lensed.doc)');
      expect(undone === before, 'one undo does not return the rig to its state before the pick');
      await page.click('#cmd-redo');
      await page.waitFor(`JSON.stringify(lensed.doc) === ${JSON.stringify(picked)}`, 'redo to restore the pick', 3000);
    });

    await step('Shift click keeps the picker armed, a click on the sky sets the focus to infinity, and Escape disarms', async () => {
      const sky = await page.eval('window.__focus.find(12, 8, (r) => r.covered && (r.depthMm === null || r.depthMm >= 1e12))', true);
      expect(sky, 'no point of a 12 by 8 lattice samples the sky');
      const near = await page.eval('window.__focus.find(12, 8, (r) => r.covered && r.depthMm !== null && r.depthMm < 1e7)', true);
      expect(near, 'no point of a 12 by 8 lattice has a finite depth');
      await arm();
      await clickFrame(near, 8);
      await page.waitFor(`Math.abs(window.__focus.plane() - ${near.res.depthMm}) <= ${FOCUS_REL_TOL} * ${near.res.depthMm}`, 'the Shift click to set the focus', FRAME_TIMEOUT_MS);
      expect(await page.eval('lensed.focusPicker.armed'), 'the picker disarmed after a Shift click');
      await clickFrame(sky, 8);
      await page.waitFor('lensed.doc.sensor.focusDistanceMm === 1e9', 'the focus to become 1e9 mm', FRAME_TIMEOUT_MS);
      expect(await page.eval('lensed.focusPicker.armed'), 'the picker disarmed after a second Shift click');
      await page.key('Escape');
      await page.waitFor('!lensed.focusPicker.armed', 'Escape to disarm the picker', 3000);
      const picking = await page.eval("document.querySelector('#pane-viewport .viewport-stage').classList.contains('picking')");
      expect(!picking, 'the stage kept the picking class after Escape');
    });

    await step('closing the plate removes the filled layer, and a layer set by hand survives reopening the plate', async () => {
      await showTab('sources');
      await page.click('[data-doc="src.clear"]');
      await page.waitFor('!lensed.depth || !lensed.depth.layers?.length', 'the filled layer to go with the plate', FRAME_TIMEOUT_MS);
      await showTab('quick');
      await setLayer('fg', file('far'));
      await page.waitFor(`lensed.depth?.layers?.[0]?.path === ${JSON.stringify(file('far'))}`, 'the hand set FG layer', 3000);
      await openPlate(file('plate'));
      const d = await page.eval('lensed.depth');
      expect(d?.layers?.length === 1 && d.layers[0].path === file('far'), `the layers after reopening the plate are ${JSON.stringify(d)}`);
    });
  }

  await step('with near, mid, and far layers a pick inside the near layer sets the focus to about 0.8 m', async () => {
    await page.eval('lensed.setDepth(null)');
    await setLayer('fg', file('near'));
    await setLayer('mg', file('mid'));
    await setLayer('bg', file('far'));
    await page.waitFor('lensed.depth?.layers?.length === 3', 'three depth layers', 3000);
    expect(await page.eval("lensed.depthSource()?.kind === 'layers'"), 'the picker does not read the layers');
    const hit = await page.eval(`window.__focus.find(2, 54, (r) => r.covered && r.depthMm !== null && Math.abs(r.depthMm - ${NEAR_DEPTH_MM}) <= ${NEAR_TOLERANCE_MM})`, true);
    expect(hit, `no point of a 2 by 54 lattice has a depth within ${NEAR_TOLERANCE_MM} mm of ${NEAR_DEPTH_MM} mm`);
    await arm();
    await clickFrame(hit);
    await page.waitFor('!lensed.focusPicker.armed', 'the pick to finish', FRAME_TIMEOUT_MS);
    const plane = await page.eval('window.__focus.plane()');
    expect(Math.abs(plane - hit.res.depthMm) <= FOCUS_REL_TOL * hit.res.depthMm, `the plane in focus lies at ${plane} mm, the route's depth ${hit.res.depthMm} mm`);
  });

  await step('while the picker is not armed a drag moves the manual source and an Alt drag pans', async () => {
    expect(!(await page.eval('lensed.focusPicker.armed')), 'the picker is armed');
    if (!(await page.eval('lensed.sources.manualActive'))) {
      await page.click('input[data-doc="quick.manual"]');
      await page.waitFor('lensed.sources.manualActive', 'the manual source to switch on');
    }
    const box = await page.eval("(() => { const c = document.querySelector('#pane-viewport canvas.gpu'); const r = c.getBoundingClientRect(); return { l: r.left, t: r.top, w: r.width, h: r.height }; })()");
    const drag = async (a, b, modifiers) => {
      await page.mouse('mouseMoved', a.x, a.y, { modifiers });
      await page.mouse('mousePressed', a.x, a.y, { button: 'left', buttons: 1, clickCount: 1, modifiers });
      for (let i = 1; i <= 8; i++) await page.mouse('mouseMoved', a.x + ((b.x - a.x) * i) / 8, a.y + ((b.y - a.y) * i) / 8, { button: 'left', buttons: 1, modifiers });
      await page.mouse('mouseReleased', b.x, b.y, { button: 'left', buttons: 0, clickCount: 1, modifiers });
    };
    const m0 = await page.eval('lensed.sources.manual');
    const f0 = await page.eval('lensed.doc.sensor.focusDistanceMm');
    await drag({ x: box.l + box.w * 0.7, y: box.t + box.h * 0.3 }, { x: box.l + box.w * 0.4, y: box.t + box.h * 0.6 }, 0);
    await page.waitFor(`(() => { const m = lensed.sources.manual; return m.xDeg !== ${m0.xDeg} && m.yDeg !== ${m0.yDeg}; })()`, 'the drag to move the manual source', 3000);
    expect(await page.eval(`lensed.doc.sensor.focusDistanceMm === ${f0}`), 'the drag changed the focus distance');
    const r0 = await page.eval("document.querySelector('#pane-viewport canvas.gpu').getBoundingClientRect().left");
    const m1 = await page.eval('lensed.sources.manual');
    await drag({ x: box.l + box.w * 0.5, y: box.t + box.h * 0.5 }, { x: box.l + box.w * 0.5 + 120, y: box.t + box.h * 0.5 }, ALT);
    await page.waitFor(`Math.abs(document.querySelector('#pane-viewport canvas.gpu').getBoundingClientRect().left - ${r0} - 120) < 2`, 'the Alt drag to pan the image 120 px', 3000);
    const m2 = await page.eval('lensed.sources.manual');
    expect(m2.xDeg === m1.xDeg && m2.yDeg === m1.yDeg, 'the Alt drag moved the manual source');
  });

  // Scene files with footage (docs/SCENE.md, Scene files): the plate and its depth layer by path, and a moved plate listed as missing.
  let footage = null;
  await step('a saved scene holds the EXR plate, its depth layer, and depth of field, and opens them again after New', async () => {
    if (!(await page.eval("lensed.plate?.kind === 'exr'"))) await openPlate(file('plate'));
    await page.waitFor('lensed.depth?.layers?.length >= 1', 'a depth layer', FRAME_TIMEOUT_MS);
    await page.eval("lensed.edit((d) => { d.depthOfField.enabled = true; d.render.exposure = 0.5; }, 'uicheck footage scene')");
    const before = await clearDownloads(page);
    await page.click('#cmd-save');
    footage = await nextDownload(page, before);
    const plate = footage.json.inputs?.plate?.path || '';
    expect(plate.replaceAll('\\', '/').endsWith(DEPTH_FILES.plate), `inputs.plate.path is "${plate}"`);
    expect(footage.json.inputs.depth?.layers?.length >= 1, 'the scene has no depth layers');
    expect(footage.json.rig.depthOfField.enabled === true, 'depth of field is not on in the saved rig');
    expect(Array.isArray(footage.json.files) && footage.json.files.some((f) => f.field === '/inputs/plate/path'), 'the scene has no file table entry for the plate');
    page.dialogs.accept = true;
    await page.click('#cmd-new');
    await page.waitFor('!lensed.plate && !lensed.depth', 'New to close the plate and the layers', FRAME_TIMEOUT_MS);
    await dropText(page, footage.name, footage.text);
    await page.waitFor("lensed.plate?.kind === 'exr'", 'the plate to open again', FRAME_TIMEOUT_MS);
    await sceneOpened(page, footage.name);
    const same = await page.eval(`JSON.stringify(lensed.depth) === JSON.stringify(${footage.text}.inputs.depth) && ${DOC_TEXT}(lensed.doc) === ${DOC_TEXT}(${footage.text}.rig)`);
    expect(same, 'the opened depth layers or rig differ from the saved ones');
  });
  await step('a scene whose plate moved lists it in the missing files bar, opens the rest, and saves the plate path again', async () => {
    expect(footage, 'no saved scene');
    const moved = structuredClone(footage.json);
    const gone = join(dir, 'moved away', DEPTH_FILES.plate).replaceAll('\\', '/');
    moved.inputs.plate.path = gone;
    for (const f of moved.files) if (f.field === '/inputs/plate/path') Object.assign(f, { path: gone, relative: null });
    await page.eval("lensed.edit((d) => { d.render.exposure = 0.25; }, 'uicheck moved')");
    await dropText(page, 'moved.lensedscene.json', JSON.stringify(moved));
    await page.waitFor("!document.getElementById('missing-files').classList.contains('hidden')", 'the missing files bar', FRAME_TIMEOUT_MS);
    await sceneOpened(page, 'moved.lensedscene.json');
    const s = await page.eval(`({ text: document.getElementById('missing-files').textContent, locate: document.querySelectorAll('#missing-files button[data-doc="top.locate"]').length, plate: lensed.plate, layers: lensed.depth?.layers?.length || 0, status: document.getElementById('status-msg').textContent })`);
    expect(s.text.includes(`plate ${DEPTH_FILES.plate}`) && s.locate === 1, `the bar reads "${s.text}"`);
    expect(!s.plate, 'a plate is open');
    expect(s.layers >= 1, 'the depth layers did not open');
    expect(/missing: /.test(s.status), `the status reads "${s.status}"`);
    const before = await clearDownloads(page);
    await page.click('#cmd-save');
    const again = await nextDownload(page, before);
    expect(again.json.inputs?.plate?.path === gone, `the saved plate path is ${again.json.inputs?.plate?.path}`);
    await page.click('#missing-files button[data-doc="top.missingDismiss"]');
    await page.waitFor("document.getElementById('missing-files').classList.contains('hidden')", 'the bar to hide', 3000);
  });

  return results;
}

// Sets the file of the library's hidden zip input (the Install button's chooser) to `path` through DevTools, as a person choosing that file does.
async function chooseZip(page, path) {
  const found = await page.client.send('Runtime.evaluate', { expression: "document.querySelector('.library input[type=file]')" });
  if (!found.result?.objectId) throw new Error('the library has no zip input');
  await page.client.send('DOM.setFileInputFiles', { files: [path], objectId: found.result.objectId });
}

// Clicks `selector`, answers the file chooser the click opens with `path` through DevTools, and resolves once the chooser has the file.
async function clickChooser(page, selector, path) {
  const client = page.client;
  await client.send('Page.setInterceptFileChooserDialog', { enabled: true });
  let onMessage = null;
  const opened = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no file chooser opened from ${selector}`)), FRAME_TIMEOUT_MS);
    onMessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.method !== 'Page.fileChooserOpened') return;
      clearTimeout(timer);
      resolve(message.params);
    };
    client.ws.addEventListener('message', onMessage);
  });
  try {
    await page.click(selector);
    const { backendNodeId } = await opened;
    await client.send('DOM.setFileInputFiles', { files: [path], backendNodeId });
  } finally {
    client.ws.removeEventListener('message', onMessage);
    await client.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
}

// Saves a PNG of the element `selector` as `name` in the folder of LENSED_UICHECK_SHOTS, when it names one.
async function shot(page, selector, name) {
  const dir = process.env.LENSED_UICHECK_SHOTS;
  if (!dir) return;
  const rect = await page.eval(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: r.height }; })()`);
  const png = await page.client.send('Page.captureScreenshot', { format: 'png', clip: { ...rect, scale: 1 } });
  await writeFile(join(resolve(dir), name), Buffer.from(png.data, 'base64'));
}

// The Lens packs panel steps (panes/packs.js) on the page of the lens pack steps, whose user lens folder `user` holds no pack.
async function runPacksPanelChecks(page, problems, user) {
  const results = [];
  const step = stepper(problems, results);
  const statusText = "document.getElementById('status-msg').textContent";
  const row = `.packs-panel .pk-row[data-pack="${PACK_ID}"]`;

  const opened = await step('Packs opens the Lens packs panel, which lists no pack and the folders searched', async () => {
    await page.click('#lens-library');
    await page.waitFor("!document.querySelector('.library').classList.contains('hidden')", 'the library panel to show');
    await page.waitFor("!document.querySelector('.library button[data-doc=\"library.packs\"]').classList.contains('hidden')", 'the Packs button', FRAME_TIMEOUT_MS);
    await page.click('.library button[data-doc="library.packs"]');
    await page.waitFor("!document.querySelector('.packs-panel').classList.contains('hidden') && !!document.querySelector('.packs-panel .pk-root')", 'the panel and its folders', FRAME_TIMEOUT_MS);
    const s = await page.eval(`({
      empty: document.querySelector('.packs-panel .pk-list').textContent,
      roots: [...document.querySelectorAll('.packs-panel .pk-root')].map((r) => r.textContent),
      folder: document.querySelector('.packs-panel button[data-doc="packs.openFolder"]').classList.contains('hidden'),
    })`);
    expect(s.empty === 'No lens packs are installed.', `the list reads "${s.empty}"`);
    expect(s.roots.some((r) => r.startsWith('user folder')) && s.roots.some((r) => r.startsWith('built in')), `the folders read ${JSON.stringify(s.roots)}`);
    expect(s.folder, 'Open folder shows in a browser');
    await shot(page, '.packs-panel', 'packs-panel-empty.png');
  });
  if (!opened) return results;

  const installed = await step("the panel's Install installs the fixture pack and lists its row with its license line", async () => {
    await clickChooser(page, '.packs-panel button[data-doc="packs.install"]', PACK_ZIP);
    await page.waitFor(`${statusText} === ${JSON.stringify(PACK_SUMMARY)}`, 'the install summary in the status line', FRAME_TIMEOUT_MS);
    expect(existsSync(join(user, 'packs', PACK_ID, 'lensed-pack.json')), `${user} holds no packs/${PACK_ID}`);
    await page.waitFor(`!!document.querySelector('${row}')`, 'the pack row in the panel', FRAME_TIMEOUT_MS);
    const s = await page.eval(`(() => {
      const r = document.querySelector('${row}');
      return { line: r.querySelector('.pk-line').textContent, license: r.querySelector('.pk-license')?.textContent, root: r.dataset.root, remove: !!r.querySelector('button[data-doc="packs.remove"]') };
    })()`);
    expect(s.line.includes('Lensed Test Fixture') && s.line.includes('1.0.0') && s.line.includes('1 lens') && s.line.includes('user folder'), `the row reads "${s.line}"`);
    expect(s.license === 'Test fixture of the Lensed repository, Apache License 2.0.', `the license line reads "${s.license}"`);
    expect(s.root === 'user' && s.remove, 'the row has no Remove button');
    await page.waitFor(`!!document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]')`, 'the pack group in the library', FRAME_TIMEOUT_MS);
    const badge = await page.eval(`document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]').closest('.lib-group').querySelector('.lib-row .lib-pack')?.textContent`);
    expect(badge === 'pack', 'the pack lens row has no pack badge');
  });
  if (!installed) return results;

  await step('Readme shows the readme text of the pack', async () => {
    await page.click(`${row} button[data-doc="packs.readme"]`);
    await page.waitFor(`/^# Lensed Test Fixture/.test(document.querySelector('${row} .pk-readme').textContent)`, 'the readme text', FRAME_TIMEOUT_MS);
    await shot(page, '.packs-panel', 'packs-panel-installed.png');
    await page.click(`${row} button[data-doc="packs.readme"]`);
    await page.waitFor(`document.querySelector('${row} .pk-readme').classList.contains('hidden')`, 'the readme to hide', 3000);
  });

  await step('Escape closes the panel and leaves the library open, and the Pack menu of the library shows the lenses of the pack', async () => {
    await page.eval("document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
    const closed = await page.eval("({ panel: document.querySelector('.packs-panel').classList.contains('hidden'), library: document.querySelector('.library').classList.contains('hidden') })");
    expect(closed.panel && !closed.library, `Escape left the panel ${closed.panel ? 'closed' : 'open'} and the library ${closed.library ? 'closed' : 'open'}`);
    await page.eval(`(() => {
      const select = document.querySelector('.library select[data-doc="library.facet.pack"]');
      select.value = 'Lensed Test Fixture';
      select.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    const s = await page.eval("({ rows: document.querySelectorAll('.library .lib-row').length, groups: [...document.querySelectorAll('.library .lib-ghead')].map((g) => g.dataset.pack || '') })");
    expect(s.rows === 1 && s.groups.length === 1 && s.groups[0] === PACK_ID, `the list shows ${s.rows} rows in ${JSON.stringify(s.groups)}`);
    await page.click('.library button[data-doc="library.clear"]');
  });

  await step("the panel's Remove asks, keeps the pack on Cancel, and on Remove takes it out of the user folder, the panel, and the library", async () => {
    // A click in the library outside the panel closes the panel, so it is opened again.
    if (await page.eval("document.querySelector('.packs-panel').classList.contains('hidden')")) await page.click('.library button[data-doc="library.packs"]');
    await page.waitFor(`!!document.querySelector('${row} button[data-doc="packs.remove"]')`, 'the Remove button of the pack row', FRAME_TIMEOUT_MS);
    const asked = page.dialogs.list.length;
    page.dialogs.accept = false;
    await page.click(`${row} button[data-doc="packs.remove"]`);
    for (let t = 0; t < 60 && page.dialogs.list.length === asked; t++) await sleep(POLL_MS);
    await sleep(300);
    expect(page.dialogs.list.length === asked + 1 && page.dialogs.list.at(-1).message === PACK_QUESTION, `the questions asked were ${JSON.stringify(page.dialogs.list.slice(asked))}`);
    expect(existsSync(join(user, 'packs', PACK_ID)) && await page.eval(`!!document.querySelector('${row}')`), 'Cancel removed the pack');
    page.dialogs.accept = true;
    await page.click(`${row} button[data-doc="packs.remove"]`);
    await page.waitFor(`${statusText} === 'Removed Lensed Test Fixture 1.0.0'`, 'the remove summary in the status line', FRAME_TIMEOUT_MS);
    expect(page.dialogs.list.length === asked + 2 && page.dialogs.list.at(-1).message === PACK_QUESTION, 'the second Remove did not ask');
    await page.waitFor(`!document.querySelector('${row}') && document.querySelector('.packs-panel .pk-list').textContent === 'No lens packs are installed.'`, 'the row to leave the panel', FRAME_TIMEOUT_MS);
    await page.waitFor(`!document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]')`, 'the pack group to leave the library', FRAME_TIMEOUT_MS);
    expect(!existsSync(join(user, 'packs', PACK_ID)), `${user} still holds packs/${PACK_ID}`);
    await page.eval("document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
    const s = await page.eval("({ panel: document.querySelector('.packs-panel').classList.contains('hidden'), library: document.querySelector('.library').classList.contains('hidden') })");
    expect(s.panel && !s.library, 'Escape did not close the panel alone');
    await page.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
  });

  return results;
}

// The lens pack steps (docs/PACKS.md) on a page served by serve.py whose user lens folder is `user`.
async function runPackChecks(page, problems, user) {
  const results = [];
  const step = stepper(problems, results);
  const statusText = "document.getElementById('status-msg').textContent";
  const opened = await step('lens pack page starts with serve.py', async () => {
    await page.waitFor("document.readyState === 'complete' && typeof window.lensed === 'object' && window.lensed !== null", 'window.lensed', START_TIMEOUT_MS);
    await page.eval(PAGE_HELPERS);
    await page.waitFor("window.__uicheck.frames > 0 || /^\\d+(\\.\\d+)? ms/.test(window.__uicheck.text)", 'the first viewport frame', FRAME_TIMEOUT_MS);
    await page.waitFor("import('/host/web/io/sidecar.js').then((m) => m.sidecar.server)", 'serve.py to answer', SIDECAR_START_MS);
  });
  if (!opened) return results;

  const installed = await step('Install puts the fixture pack in the user folder, says so in the status line, and lists its group', async () => {
    await page.click('#lens-library');
    await page.waitFor("!document.querySelector('.library').classList.contains('hidden')", 'the library panel to show');
    await page.waitFor("document.querySelectorAll('.library .lib-row').length > 0", 'library rows', FRAME_TIMEOUT_MS);
    const shown = await page.eval("!document.querySelector('.library button[data-doc=\"library.installPack\"]').classList.contains('hidden')");
    expect(shown, 'the Install button is hidden on serve.py');
    await chooseZip(page, PACK_ZIP);
    await page.waitFor(`${statusText} === ${JSON.stringify(PACK_SUMMARY)}`, 'the install summary in the status line', FRAME_TIMEOUT_MS);
    expect(existsSync(join(user, 'packs', PACK_ID, 'lensed-pack.json')), `${user} holds no packs/${PACK_ID}`);
    await page.waitFor(`!!document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]')`, 'the pack group in the library', FRAME_TIMEOUT_MS);
  });
  if (!installed) return results;

  let saved = null;
  await step('a lens of the pack opens from its group with its reference in meta.file', async () => {
    const n0 = await page.frames();
    await page.eval(`(() => {
      const head = document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]');
      const row = head.closest('.lib-group').querySelector('.lib-row');
      row.dataset.uicheck = 'pack-row';
      return true;
    })()`);
    await page.click('.library .lib-row[data-uicheck="pack-row"]');
    await page.waitFor(`lensed.doc.meta?.file === ${JSON.stringify(PACK_REF)}`, `meta.file to become ${PACK_REF}`, FRAME_TIMEOUT_MS);
    await page.frameAfter(n0);
    const meta = await page.eval('lensed.doc.meta.pack');
    expect(meta?.id === PACK_ID && meta?.version === '1.0.0', `meta.pack is ${JSON.stringify(meta)}`);
    const before = await clearDownloads(page);
    await page.click('#cmd-save');
    saved = await nextDownload(page, before);
    expect(saved.json.rig?.meta?.pack?.id === PACK_ID, 'the saved scene does not carry meta.pack');
  });

  await step('Remove asks, naming the pack and its version, then takes the pack out of the user folder and the library', async () => {
    await page.click('#lens-library');
    await page.waitFor(`!!document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"] button[data-doc="library.removePack"]')`, 'the Remove button of the pack group', FRAME_TIMEOUT_MS);
    const asked = page.dialogs.list.length;
    page.dialogs.accept = true;
    await page.click(`.library .lib-ghead[data-pack="${PACK_ID}"] button[data-doc="library.removePack"]`);
    await page.waitFor(`${statusText} === 'Removed Lensed Test Fixture 1.0.0'`, 'the remove summary in the status line', FRAME_TIMEOUT_MS);
    const question = page.dialogs.list.slice(asked);
    expect(question.length === 1 && question[0].type === 'confirm' && question[0].message === PACK_QUESTION, `the questions asked were ${JSON.stringify(question)}`);
    await page.waitFor(`!document.querySelector('.library .lib-ghead[data-pack="${PACK_ID}"]')`, 'the pack group to leave the library', FRAME_TIMEOUT_MS);
    expect(!existsSync(join(user, 'packs', PACK_ID)), `${user} still holds packs/${PACK_ID}`);
    await page.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
  });

  await step('a scene whose lens pack is not installed opens from its inline rig and names the pack', async () => {
    expect(saved, 'no saved scene');
    await dropText(page, 'packed.lensedscene.json', saved.text);
    await sceneOpened(page, 'packed.lensedscene.json');
    const s = await page.eval(`({ status: ${statusText}, file: lensed.doc.meta?.file })`);
    expect(s.status.endsWith('Lens from Lensed Test Fixture 1.0.0, which is not installed.'), `the status reads "${s.status}"`);
    expect(s.file === PACK_REF, `meta.file is ${s.file}`);
  });

  await step('a zip that is not a lens pack is refused in the status line and installs nothing', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'lensed-uicheck-zip-'));
    try {
      const bad = join(dir, 'not-a-pack.zip');
      await writeFile(bad, 'not a zip');
      await page.click('#lens-library');
      await page.waitFor("!document.querySelector('.library').classList.contains('hidden')", 'the library panel to show');
      await chooseZip(page, bad);
      await page.waitFor(`/refused/.test(${statusText})`, 'the refusal in the status line', FRAME_TIMEOUT_MS);
      const packs = existsSync(join(user, 'packs')) ? (await readdir(join(user, 'packs'))).filter((n) => !n.startsWith('.')) : [];
      expect(!packs.length, `the user folder holds ${packs.join(', ')}`);
      await page.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });

  return results;
}

// Whether a depth value holds layers.
function hasLayers(d) {
  return !!d?.layers?.length;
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
  const listing = Buffer.from(JSON.stringify(await lensListing())).toString('base64');
  const site = await startStaticServer(ROOT);
  const downloads = await mkdtemp(join(tmpdir(), 'lensed-uicheck-downloads-'));
  let browser = null;
  let sidecarServer = null;
  let packServer = null;
  let packHome = null;
  const t0 = Date.now();
  try {
    browser = await launchBrowser(executable);
    const pageUrl = `http://127.0.0.1:${site.port}${PAGE_PATH}`;
    console.log(`page: ${pageUrl}`);
    const main = await openPage(browser, pageUrl, listing, downloads);
    const results = await runChecks(main.page, main.problems);
    results.push(...(await runSceneFileChecks(main.page, main.problems)));
    main.client.close();
    // The focus picker steps, on a serve.py of their own.
    const dir = process.env.LENSED_DEPTH_SAMPLES;
    const python = sidecarPython();
    const missing = dir ? Object.values(DEPTH_FILES).filter((f) => !existsSync(join(dir, f))) : [];
    if (!dir) console.log('skip focus picker steps: LENSED_DEPTH_SAMPLES names no folder of depth samples');
    else if (missing.length) console.log(`skip focus picker steps: ${dir} lacks ${missing.join(', ')}`);
    else if (!python) console.log('skip focus picker steps: no Python for serve.py (LENSED_PYTHON or host/py/.venv)');
    else {
      sidecarServer = await startSidecar(python);
      const url = `http://127.0.0.1:${sidecarServer.port}${PAGE_PATH}`;
      console.log(`page with the sidecar: ${url}`);
      const focus = await openPage(browser, url, listing, downloads);
      results.push(...(await runFocusChecks(focus.page, focus.problems, dir)));
      focus.client.close();
    }
    // The lens pack steps, on a serve.py of their own whose user lens folder is temporary.
    if (!python) console.log('skip lens pack steps: no Python for serve.py (LENSED_PYTHON or host/py/.venv)');
    else if (!existsSync(LENSED_CLI)) console.log(`skip lens pack steps: ${LENSED_CLI} is not built`);
    else {
      packHome = await mkdtemp(join(tmpdir(), 'lensed-uicheck-user-'));
      const env = { ...process.env, APPDATA: packHome, HOME: packHome, XDG_DATA_HOME: packHome };
      delete env.LENSED_LENS_PATH;
      const user = process.platform === 'win32' ? join(packHome, 'Lensed') : process.platform === 'darwin' ? join(packHome, 'Library', 'Application Support', 'Lensed') : join(packHome, 'lensed');
      packServer = await startSidecar(python, env);
      const url = `http://127.0.0.1:${packServer.port}${PAGE_PATH}`;
      console.log(`page with a temporary user lens folder: ${url}`);
      const packs = await openPage(browser, url, listing, downloads);
      results.push(...(await runPackChecks(packs.page, packs.problems, user)));
      results.push(...(await runPacksPanelChecks(packs.page, packs.problems, user)));
      packs.client.close();
    }
    const failed = results.filter((r) => !r).length;
    const secs = ((Date.now() - t0) / 1000).toFixed(1);
    if (failed) console.log(`FAIL: ${failed} of ${results.length} steps failed (${secs} s)`);
    else console.log(`PASS: ${results.length} steps (${secs} s)`);
    process.exitCode = failed ? 1 : 0;
  } finally {
    if (browser) await browser.kill();
    if (sidecarServer) await sidecarServer.close();
    if (packServer) await packServer.close();
    if (packHome) await rm(packHome, { recursive: true, force: true });
    await site.close();
    await rm(downloads, { recursive: true, force: true });
  }
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) {
  main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
