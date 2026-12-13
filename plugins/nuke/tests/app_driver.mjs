// Drives the app window of a host link over the DevTools protocol: node app_driver.mjs <port> <read | edit | edit:<patch file> | cancel | accept> [text in the page address].
// Several app windows can share one WebView2 browser process and its port; the optional text picks the page whose address holds it, such as a node's link file name.
// read prints the app's state as JSON; edit changes every setting of the quick panel and the rig the link carries and prints the state after it; accept and cancel press those buttons.
// edit:<patch file> also sets the rig fields of a JSON file, {rig path: value}, after the lens change, as the rig panel sets them; a null value removes the field.
// The app must run with LENSED_REMOTE_DEBUG set, which the WebView2 debugging port comes from; plugins/nuke/tests/roundtrip_check.py runs it.

import { readFileSync } from 'node:fs';

const [port, modeArg, match] = process.argv.slice(2);
// The mode, and the patch file of edit:<file>, split at the first colon, since a Windows path holds one of its own.
const at = modeArg.indexOf(':');
const mode = at < 0 ? modeArg : modeArg.slice(0, at);
const patch = at < 0 ? {} : JSON.parse(readFileSync(modeArg.slice(at + 1), 'utf8'));
const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((t) => t.type === 'page' && (!match || decodeURIComponent(t.url).includes(match)));
if (!page) throw new Error(`no page with ${match} in its address`);
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
};
await new Promise((r) => { ws.onopen = r; });
const send = (method, params = {}) => new Promise((r) => {
  const n = ++id;
  pending.set(n, r);
  ws.send(JSON.stringify({ id: n, method, params }));
});
async function evaluate(expr) {
  const res = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (res.result?.exceptionDetails) throw new Error(JSON.stringify(res.result.exceptionDetails).slice(0, 600));
  return res.result?.result?.value;
}

// The app's state as the link carries it.
const READ = `(async () => {
  const app = window.lensed;
  for (let i = 0; i < 100 && !(app && app.link && app.link.base); i++) await new Promise((r) => setTimeout(r, 200));
  const mp = app.link.manualPx;
  const px = mp ? app.sources.manualPixels(mp.width, mp.height) : null;
  const rows = {};
  for (const r of app.layers.rows) rows[r.key] = { visible: !!app.layers.get(r.key).visible, gain: app.layers.get(r.key).gain };
  return {
    lens: app.doc.name,
    exposure: app.doc.render.exposure,
    threshold: app.doc.sources.threshold,
    track: !!app.doc.sources.track.enabled,
    ghostScale: app.doc.render.ghostScale,
    plate: app.sources.plateOn,
    emitters: app.emitters.length,
    manual: app.sources.manual,
    manualPx: px && { on: px.on, x: px.col, y: mp.height - px.row, sizePx: px.sizePx, brightness: px.intensity },
    rows,
    rig: JSON.parse(JSON.stringify(app.doc)),
    inputs: app.sources.inputs(),
    status: document.querySelector('#status')?.textContent.trim().replace(/\\s+/g, ' '),
  };
})()`;

// Every setting changed: the lens (Next in the quick panel), exposure, threshold, tracking, ghost resolution, the manual source, and each layer row's switch and gain.
// The sources choice is the host node's, so it is not changed here.
const EDIT = `(async () => {
  const app = window.lensed;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  document.querySelector('[data-doc="quick.lensNext"]').click();
  for (let i = 0; i < 50; i++) { await wait(200); if (app.doc.name !== window.__lensBefore) break; }
  await wait(1500);
  app.edit((d) => { d.render.exposure = 2.0; d.sources.threshold = 4.5; d.sources.track.enabled = !d.sources.track.enabled; d.render.ghostScale = 0.25; }, 'automation');
  app.sources.setManual({ on: true, xDeg: 3, yDeg: -2, intensity: 12000, sizeDeg: 0.2 });
  const patch = ${JSON.stringify(patch)};
  if (Object.keys(patch).length) {
    app.edit((d) => {
      for (const [path, value] of Object.entries(patch)) {
        const parts = path.split('.');
        let o = d;
        for (const k of parts.slice(0, -1)) o = o[k] && typeof o[k] === 'object' ? o[k] : (o[k] = {});
        if (value === null) delete o[parts.at(-1)];
        else o[parts.at(-1)] = value;
      }
    }, 'automation');
  }
  const plan = { plate: [true, 0.5], primary: [true, -1], ghosts: [true, 9], starburst: [true, 3], glare: [false, 1], bloom: [true, 2], halation: [true, 1.5], dust: [false, 0], lensBlur: [true, 0] };
  for (const [key, [visible, gain]] of Object.entries(plan)) {
    const row = app.layers.rows.find((r) => r.key === key);
    if (!row) continue;
    app.layers.setVisible(key, visible);
    if (row.kind !== 'switch') app.layers.setGain(key, gain, true);
  }
  await wait(1500);
  return true;
})()`;

if (mode === 'read') {
  console.log(JSON.stringify(await evaluate(READ)));
} else if (mode === 'edit') {
  await evaluate('window.__lensBefore = window.lensed.doc.name');
  await evaluate(EDIT);
  console.log(JSON.stringify(await evaluate(READ)));
} else if (mode === 'accept' || mode === 'cancel') {
  const rect = await evaluate(`(() => { const r = document.getElementById('cmd-link-${mode}').getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: rect.x, y: rect.y, button: 'left', clickCount: 1 });
  console.log(JSON.stringify({ clicked: mode }));
}
setTimeout(() => process.exit(0), 300);
