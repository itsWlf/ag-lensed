// Render dialog content: output options, layer and STMap checkboxes, and the progress and results views.
// menu.js owns the dialog's open, close, and placement; this module builds what goes inside it.
//
// Runs through runRender(app, options, onProgress) -> Promise<{files}> of jobs.js.
// runRenderFallback below drives the other jobs.js and sequence.js exports under the same options shape when jobs.js exports no runRender.

import { exportRequests } from '../gpu/artifacts/registry.js';
import { h, prefs, fmt, iconButton } from '../ui/dom.js';
import { props } from '../ui/layout.js';
import { tip } from '../docs/index.js';
import { sidecar } from '../io/sidecar.js';
import { isNative } from '../io/native.js';
import { slug, exportStmaps, exportGhostLayers, exportBeauty, mixRig } from './jobs.js';
import { exportSequence } from './sequence.js';
import { joinPath } from './exr.js';

const STORE_KEY = 'renderDialog';

// renderLayers request flags other than perGhost, from the artifact registry: {key, label, hint, enabled(rig), layers}.
const REQUESTS = exportRequests();

// Layer flags with every request set to `value`, plate set to `plate`, and perGhost.
function layerFlags(value, plate, perGhost) {
  const out = {};
  for (const r of REQUESTS) out[r.key] = r.key === 'plate' ? plate : value;
  out.perGhost = perGhost;
  return out;
}

// True when any request flag or a per ghost layer is set.
function anyRequested(layers, except = null) {
  return REQUESTS.some((r) => r.key !== except && layers[r.key]) || (Array.isArray(layers.perGhost) ? layers.perGhost.length > 0 : layers.perGhost === 'all');
}
const DEFAULT_DIR = 'out/';
const DEFAULT_PATTERN = '{rig}.%04d.exr';

// runRender (and sequence.js's parsePattern, for the fallback) both need the pattern to already end in .exr.
// This guards a pattern typed or persisted without one.
function patternWithExt(pattern) {
  const p = String(pattern || DEFAULT_PATTERN).trim() || DEFAULT_PATTERN;
  return /\.exr$/i.test(p) ? p : `${p}.exr`;
}

function defaultSettings() {
  return {
    outputDir: DEFAULT_DIR,
    pattern: DEFAULT_PATTERN,
    fileType: 'exr-half',
    png: false,
    frameMode: 'current',
    first: null,
    last: null,
    layers: layerFlags(true, false, 'all'),
    stmaps: { mono: false, chromatic: false },
    ghostScaleOverride: null,
  };
}

// Deep merges saved settings (the stored ones by default) onto the defaults so a field added later always has a value.
function loadSettings(saved = prefs.get(STORE_KEY, null)) {
  const s = defaultSettings();
  if (!saved || typeof saved !== 'object') return s;
  for (const key of Object.keys(s)) {
    if (!(key in saved)) continue;
    if (key === 'layers' || key === 'stmaps') Object.assign(s[key], saved[key] || {});
    else s[key] = saved[key];
  }
  return s;
}

function saveSettings(s) {
  prefs.set(STORE_KEY, s);
}

// The old Export menu's items, as quick presets over the same options.
const PRESETS = {
  beauty: {
    frameMode: 'current',
    layers: layerFlags(true, false, 'all'),
    stmaps: { mono: false, chromatic: false },
  },
  ghostLayers: {
    frameMode: 'current',
    layers: layerFlags(true, true, 'all'),
    stmaps: { mono: false, chromatic: false },
  },
  stmaps: {
    frameMode: 'current',
    layers: layerFlags(false, false, []),
    stmaps: { mono: true, chromatic: true },
  },
  sequence: {
    frameMode: 'sequence',
    layers: layerFlags(true, false, 'all'),
    stmaps: { mono: false, chromatic: false },
  },
};

// Whether the rig enables each request's artifact; plate is set by the caller from the loaded plate.
function artifactFlags(rig) {
  const out = {};
  for (const r of REQUESTS) if (r.key !== 'plate') out[r.key] = !!rig && !!r.enabled(rig);
  return out;
}

// Layers an export writes for these flags: each request's layer count (the sensor response adds response, noise, and grain) plus the per ghost layers.
function layerCount(layers, ghostIds) {
  let n = 0;
  for (const r of REQUESTS) if (layers[r.key]) n += r.layers;
  if (layers.perGhost === 'all') n += ghostIds.length;
  else if (Array.isArray(layers.perGhost)) n += layers.perGhost.filter((id) => ghostIds.includes(id)).length;
  return n;
}

function frameCountOf(app, settings) {
  if (settings.frameMode !== 'sequence') return 1;
  if (!app.sequence) return 0;
  const first = Number(settings.first);
  const last = Number(settings.last);
  return app.sequence.frames.filter((f) => f >= first && f <= last).length;
}

function fmtTime(ms) {
  if (ms == null || !Number.isFinite(ms)) return '--';
  const s = Math.round(ms / 1000);
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${m}:${String(r).padStart(2, '0')}`;
}

// Picks a frame or layer count out of a legacy onProgress string, such as "frame 12 (3 of 40): ..." or "Checking ghost 3-7 (5 of 42)".
// A "frame " prefix (sequence.js) means frame progress.
// Anything else with one "(i of n)" is treated as layer progress, since that is what jobs.js reports today.
const FRAME_RE = /^frame\s+-?\d+\s+\((\d+)\s+of\s+(\d+)\)/i;
const COUNT_RE = /\((\d+)\s+of\s+(\d+)\)/;

function parseLegacyProgress(message) {
  const fm = FRAME_RE.exec(message);
  if (fm) return { frame: Number(fm[1]), frameCount: Number(fm[2]), layer: null, layerCount: null };
  const cm = COUNT_RE.exec(message);
  if (cm) return { frame: null, frameCount: null, layer: Number(cm[1]), layerCount: Number(cm[2]) };
  return { frame: null, frameCount: null, layer: null, layerCount: null };
}

// Mutates rig.render.ghostScale for the duration of fn, then restores it.
// Used around exportSequence, which reads app.rig itself rather than taking a rig argument.
async function withGhostScale(rig, scale, fn) {
  if (typeof scale !== 'number') return fn();
  const prev = rig.render.ghostScale;
  rig.render.ghostScale = scale;
  try {
    return await fn();
  } finally {
    rig.render.ghostScale = prev;
  }
}

// Drives the jobs.js and sequence.js export functions under the runRender(app, options, onProgress) shape.
// fileType and png are not honored here: these exports write 32 bit float EXR.
// The pattern's frame token only applies to a sequence run; a single frame run ignores it.
// perGhost does not trim which ghost layers a layered EXR carries, since jobs.js decides that from the rig's own ghost overrides.
// Cancellation is checked between steps.
// A sequence run also stops after the frame in progress, through exportSequence's own isCancelled polling.
export async function runRenderFallback(app, options, onProgress) {
  if (!app.rig || app.error) throw new Error('Render needs a valid rig');
  const { outputDir, pattern, frames, layers, stmaps, ghostScale, signal } = options;
  const doc = app.doc;
  const files = [];
  const aborted = () => !!(signal && signal.aborted);
  const t0 = performance.now();
  const toProgress = (message) => {
    const parsed = parseLegacyProgress(message);
    const elapsedMs = performance.now() - t0;
    const etaMs = parsed.frame && parsed.frameCount ? (elapsedMs / parsed.frame) * (parsed.frameCount - parsed.frame) : null;
    onProgress({ stage: message, message, elapsedMs, etaMs, ...parsed });
  };

  if ((stmaps?.mono || stmaps?.chromatic) && !aborted()) {
    if (stmaps.mono) {
      const res = await exportStmaps(app.rig, doc, { dir: outputDir, chromatic: false, onProgress: toProgress });
      files.push(...res.map((r) => r.path));
    }
    if (stmaps.chromatic && !aborted()) {
      const res = await exportStmaps(app.rig, doc, { dir: outputDir, chromatic: true, onProgress: toProgress });
      files.push(...res.map((r) => r.path));
    }
  }

  const wantsLayers = !!(layers && anyRequested(layers));
  if (!wantsLayers || aborted()) return { files };

  if (frames && typeof frames.first === 'number' && typeof frames.last === 'number') {
    if (!app.sequence) throw new Error('Render needs a loaded sequence for a frame range');
    // The contract's pattern carries no extension, only {rig} and %04d tokens.
    // sequence.js needs an extension after the frame token, and the sidecar only writes EXR today.
    // Add .exr unless the user already typed one.
    let legacyPattern = String(pattern || DEFAULT_PATTERN).replace('{rig}', slug(doc?.name));
    if (!/\.exr$/i.test(legacyPattern)) legacyPattern += '.exr';
    const withExt = legacyPattern;
    const result = await withGhostScale(app.rig, ghostScale, () => exportSequence(app, {
      dir: outputDir,
      pattern: withExt,
      first: frames.first,
      last: frames.last,
      onProgress: toProgress,
      isCancelled: aborted,
    }));
    for (const w of result.written) files.push(w.beauty, w.layers);
    return { files };
  }

  const rig = structuredClone(mixRig(app));
  if (typeof ghostScale === 'number') rig.render.ghostScale = ghostScale;
  const emitters = app.emitters.slice();
  const onlyPrimary = layers.primary && !anyRequested(layers, 'primary');
  if (onlyPrimary) {
    const res = await exportBeauty(rig, doc, emitters, { dir: outputDir, onProgress: toProgress, plate: app.plate, frame: app.frameNumber() });
    files.push(...res.map((r) => r.path));
    return { files };
  }
  const res = await exportGhostLayers(rig, doc, emitters, { dir: outputDir, onProgress: toProgress, plate: app.plate, frame: app.frameNumber() });
  files.push(...res.map((r) => r.path));
  return { files };
}

// Builds the render dialog's content into `panel` (an empty element menu.js owns) and wires Run and Cancel.
// `place()` repositions the panel after its size changes; call it after any layout changing update.
// `isOpen()` says whether the dialog shows; app notifications refresh it only while it does, and menu.js refreshes it when it opens.
// Returns {isBusy(), cancel(), refresh()}.
export function buildRenderPanel(panel, app, { place, close, isOpen = () => true }) {
  let settings = loadSettings();
  let busy = false;
  let abortCtrl = null;
  let ghostListOpen = false;

  function persist() {
    saveSettings(settings);
  }

  // The settings a scene file keeps as its output (docs/SCENE.md): read for a saved scene, set from an opened one.
  app.renderSettings = {
    get: () => structuredClone(settings),
    set(saved) {
      if (busy || !saved || typeof saved !== 'object') return;
      settings = loadSettings(saved);
      typed.clear();
      persist();
      refresh();
    },
  };

  // Text and number fields save on change, so a field with focus or with typed text not yet saved keeps its text when the dialog refreshes.
  const typed = new Set();
  function trackTyping(input) {
    input.addEventListener('input', () => typed.add(input));
    input.addEventListener('change', () => typed.delete(input));
    input.addEventListener('blur', () => typed.delete(input));
  }
  function setField(input, value) {
    if (typed.has(input) || input.ownerDocument?.activeElement === input) return;
    input.value = value;
  }

  // --- Output folder and pattern ---

  const outputDirInput = h('input', { type: 'text', value: settings.outputDir, spellcheck: false, doc: 'render.outputDir' });
  const browseBtn = iconButton('folder', '', null, { doc: 'render.browse' });
  const patternInput = h('input', { type: 'text', value: settings.pattern, spellcheck: false, doc: 'render.pattern' });

  outputDirInput.addEventListener('change', () => { settings.outputDir = outputDirInput.value.trim() || DEFAULT_DIR; persist(); updateEstimate(); });
  patternInput.addEventListener('change', () => { settings.pattern = patternInput.value.trim() || DEFAULT_PATTERN; persist(); });
  trackTyping(outputDirInput);
  trackTyping(patternInput);
  browseBtn.addEventListener('click', async () => {
    try {
      const path = await sidecar.browse('folder');
      if (path) {
        outputDirInput.value = path;
        settings.outputDir = path;
        persist();
      }
    } catch (err) {
      app.status(`Browse folder: ${err.message}`, true);
    }
  });

  // --- Frame range ---

  const frameModeSelect = h('select', { doc: 'render.frames' }, h('option', { value: 'current' }, 'Current frame'), h('option', { value: 'sequence' }, 'Sequence range'));
  frameModeSelect.value = settings.frameMode;
  const firstInput = h('input', { type: 'number', step: 1, doc: 'render.first' });
  const lastInput = h('input', { type: 'number', step: 1, doc: 'render.last' });
  const frameNote = h('span', { class: 'dim' });

  function syncFrameInputs() {
    const seq = app.sequence;
    const on = settings.frameMode === 'sequence';
    frameModeSelect.title = seq ? tip('render.frames') : 'No sequence is loaded; load one in the sources pane to render a range';
    firstInput.disabled = !on || !seq;
    lastInput.disabled = !on || !seq;
    if (seq) {
      if (settings.first == null || settings.first < seq.frames[0] || settings.first > seq.frames.at(-1)) settings.first = seq.frames[0];
      if (settings.last == null || settings.last < seq.frames[0] || settings.last > seq.frames.at(-1)) settings.last = seq.frames.at(-1);
      setField(firstInput, settings.first);
      setField(lastInput, settings.last);
      frameNote.textContent = on ? `of ${seq.name}, frames ${seq.frames[0]} to ${seq.frames.at(-1)}` : '';
    } else {
      setField(firstInput, '');
      setField(lastInput, '');
      frameNote.textContent = on ? 'no sequence is loaded' : '';
    }
  }
  frameModeSelect.addEventListener('change', () => { settings.frameMode = frameModeSelect.value; persist(); syncFrameInputs(); updateEstimate(); place(); });
  firstInput.addEventListener('change', () => { settings.first = Number(firstInput.value); persist(); updateEstimate(); });
  lastInput.addEventListener('change', () => { settings.last = Number(lastInput.value); persist(); updateEstimate(); });
  trackTyping(firstInput);
  trackTyping(lastInput);

  // --- File type ---

  const fileTypeSelect = h('select', { doc: 'render.fileType' }, h('option', { value: 'exr-half' }, 'EXR half'), h('option', { value: 'exr-float' }, 'EXR float'));
  fileTypeSelect.value = settings.fileType;
  fileTypeSelect.addEventListener('change', () => { settings.fileType = fileTypeSelect.value; persist(); });
  const pngCheck = h('input', { type: 'checkbox', checked: settings.png, doc: 'render.png' });
  pngCheck.addEventListener('change', () => { settings.png = pngCheck.checked; persist(); });

  // --- Layers ---

  const ghostListBody = h('div', { class: 'rd-ghostlist hidden' });
  const ghostToggle = h('button', { class: 'btn flat', type: 'button', doc: 'render.ghostList' }, 'Ghosts …');
  ghostToggle.addEventListener('click', () => {
    ghostListOpen = !ghostListOpen;
    ghostListBody.classList.toggle('hidden', !ghostListOpen);
    place();
  });

  const layersBody = h('div', { class: 'rd-layers' });

  function layerCheck(label, key, flags) {
    const enabledInRig = key === 'perGhost' ? flags.ghosts : flags[key];
    const hint = enabledInRig === false ? layerHint(key) : '';
    const checked = !!settings.layers[key] && enabledInRig !== false;
    const input = h('input', {
      type: 'checkbox',
      checked,
      disabled: enabledInRig === false,
      title: hint,
      doc: `render.layers.${key}`,
      onchange: (e) => { settings.layers[key] = e.target.checked; persist(); updateEstimate(); },
    });
    return h('label', { class: 'rd-check' + (enabledInRig === false ? ' off' : ''), title: hint, doc: `render.layers.${key}` }, input, label);
  }

  function layerHint(key) {
    const r = REQUESTS.find((q) => q.key === (key === 'perGhost' ? 'ghosts' : key));
    return r ? r.hint : '';
  }

  function ghostIdList() {
    return app.ghosts.map((g) => g.id);
  }

  function rebuildGhostList() {
    ghostListBody.textContent = '';
    const ids = ghostIdList();
    const allBtn = h('button', { class: 'btn flat', type: 'button', doc: 'render.ghostsAll' }, 'All');
    const noneBtn = h('button', { class: 'btn flat', type: 'button', doc: 'render.ghostsNone' }, 'None');
    allBtn.addEventListener('click', () => { settings.layers.perGhost = 'all'; persist(); rebuildGhostList(); updateEstimate(); });
    noneBtn.addEventListener('click', () => { settings.layers.perGhost = []; persist(); rebuildGhostList(); updateEstimate(); });
    ghostListBody.append(h('div', { class: 'rd-row' }, allBtn, noneBtn));
    const selected = settings.layers.perGhost === 'all' ? new Set(ids) : new Set(settings.layers.perGhost);
    for (const g of app.ghosts) {
      const input = h('input', {
        type: 'checkbox',
        checked: selected.has(g.id) && g.enabled,
        disabled: !g.enabled,
        title: g.enabled ? '' : `ghosts.overrides["${g.id}"].enabled is off in the rig`,
        doc: 'render.ghost',
        onchange: (e) => {
          const cur = new Set(settings.layers.perGhost === 'all' ? ids : settings.layers.perGhost);
          if (e.target.checked) cur.add(g.id); else cur.delete(g.id);
          settings.layers.perGhost = ids.every((id) => cur.has(id)) ? 'all' : [...cur];
          persist();
          updateEstimate();
        },
      });
      ghostListBody.append(h('label', { class: 'rd-check' + (g.enabled ? '' : ' off') }, input, g.id));
    }
    if (!app.ghosts.length) ghostListBody.append(h('div', { class: 'dim' }, 'This lens has no ghost paths.'));
  }

  function rebuildLayers() {
    layersBody.textContent = '';
    const flags = artifactFlags(app.rig);
    flags.plate = !!app.plate;
    layersBody.append(...REQUESTS.map((r) => layerCheck(r.label, r.key, flags)));
    rebuildGhostList();
  }

  // --- STMaps ---

  const monoCheck = h('input', { type: 'checkbox', checked: settings.stmaps.mono, doc: 'render.stmaps.mono', onchange: (e) => { settings.stmaps.mono = e.target.checked; persist(); updateEstimate(); } });
  const chromaticCheck = h('input', { type: 'checkbox', checked: settings.stmaps.chromatic, doc: 'render.stmaps.chromatic', onchange: (e) => { settings.stmaps.chromatic = e.target.checked; persist(); updateEstimate(); } });

  // --- Ghost resolution ---

  const ghostScaleInput = h('input', { type: 'number', step: 0.0625, min: 0.0625, max: 1, doc: 'render.ghostScaleOverride' });
  const ghostScaleReset = h('button', { class: 'btn flat', type: 'button', doc: 'render.ghostScaleInherit' }, 'Inherit');
  ghostScaleInput.addEventListener('change', () => {
    const v = Number(ghostScaleInput.value);
    settings.ghostScaleOverride = Number.isFinite(v) ? Math.min(1, Math.max(1 / 16, v)) : null;
    persist();
  });
  trackTyping(ghostScaleInput);
  ghostScaleReset.addEventListener('click', () => {
    settings.ghostScaleOverride = null;
    persist();
    syncGhostScale();
  });
  function syncGhostScale() {
    const rigScale = app.rig?.render?.ghostScale ?? 0.25;
    setField(ghostScaleInput, settings.ghostScaleOverride ?? rigScale);
    ghostScaleInput.title = settings.ghostScaleOverride == null ? `Inherits render.ghostScale (${fmt(rigScale)}) from the rig` : 'Overrides render.ghostScale for this render only';
  }

  // --- Estimate ---

  const estimateEl = h('div', { class: 'rd-estimate' });
  function updateEstimate() {
    const frames = frameCountOf(app, settings);
    const perFrame = layerCount(settings.layers, ghostIdList());
    const stmapCount = (settings.stmaps.mono ? 2 : 0) + (settings.stmaps.chromatic ? 2 : 0);
    const parts = [];
    if (perFrame && frames) parts.push(`${perFrame} layer${perFrame === 1 ? '' : 's'} per frame × ${frames} frame${frames === 1 ? '' : 's'} = ${perFrame * frames} render${perFrame * frames === 1 ? '' : 's'}`);
    if (stmapCount) parts.push(`${stmapCount} STMap file${stmapCount === 1 ? '' : 's'}`);
    estimateEl.textContent = parts.length ? parts.join(', plus ') : 'Nothing selected to render.';
  }

  // --- Presets ---

  function applyPreset(name) {
    const p = PRESETS[name];
    settings.frameMode = p.frameMode;
    settings.layers = { ...settings.layers, ...p.layers };
    settings.stmaps = { ...p.stmaps };
    persist();
    refresh();
  }

  const presetsRow = h('div', { class: 'rd-presets' },
    h('button', { class: 'btn flat', type: 'button', onclick: () => applyPreset('beauty'), doc: 'render.preset.beauty' }, 'Beauty'),
    h('button', { class: 'btn flat', type: 'button', onclick: () => applyPreset('ghostLayers'), doc: 'render.preset.ghostLayers' }, 'Ghost layers'),
    h('button', { class: 'btn flat', type: 'button', onclick: () => applyPreset('stmaps'), doc: 'render.preset.stmaps' }, 'STMaps'),
    h('button', { class: 'btn flat', type: 'button', onclick: () => applyPreset('sequence'), doc: 'render.preset.sequence' }, 'Sequence'),
  );

  // --- Progress and results ---

  const stageEl = h('div', { class: 'rd-stage' }, 'Ready');
  const barFill = h('div', { class: 'fill' });
  const bar = h('div', { class: 'rd-bar' }, barFill);
  const frameMeta = h('span', {});
  const layerMeta = h('span', {});
  const elapsedMeta = h('span', {});
  const etaMeta = h('span', {});
  const progressBox = h('div', { class: 'rd-progress hidden' },
    stageEl, bar,
    h('div', { class: 'rd-meta' }, frameMeta, layerMeta, elapsedMeta, etaMeta),
  );

  const resultsFiles = h('div', { class: 'files' });
  const resultsBox = h('div', { class: 'rd-results hidden' }, h('div', {}, 'Wrote:'), resultsFiles);

  function paintProgress(p) {
    stageEl.textContent = p.message || p.stage || '';
    // frame and layer are counts to show, not necessarily indices (runRender's frame is the frame number, which can run far past frameCount for a sequence), so the bar's fill comes from elapsed and eta instead.
    frameMeta.textContent = p.frameCount ? `Frame ${p.frame} of ${p.frameCount}` : '';
    layerMeta.textContent = p.layerCount ? `Layer ${p.layer} of ${p.layerCount}` : '';
    elapsedMeta.textContent = `elapsed ${fmtTime(p.elapsedMs)}`;
    etaMeta.textContent = `eta ${fmtTime(p.etaMs)}`;
    const pct = p.etaMs == null || p.elapsedMs == null ? null : p.elapsedMs / (p.elapsedMs + p.etaMs);
    barFill.style.width = pct == null ? '100%' : `${Math.round(Math.min(1, Math.max(0, pct)) * 100)}%`;
  }

  function paintResults(files, dir) {
    resultsFiles.textContent = files.length ? `${dir}\n` + files.join('\n') : 'No files were written.';
    resultsBox.classList.remove('hidden');
  }

  // --- Run and Cancel ---

  const runBtn = h('button', { class: 'btn', type: 'button', doc: 'render.run' }, 'Run');
  const cancelBtn = h('button', { class: 'btn flat', type: 'button', doc: 'render.cancel' }, 'Cancel');
  const buttonsRow = h('div', { class: 'rd-buttons' }, runBtn, cancelBtn);

  function setBusy(on) {
    busy = on;
    runBtn.disabled = on;
    outputDirInput.disabled = on;
    patternInput.disabled = on;
    browseBtn.disabled = on;
    frameModeSelect.disabled = on;
    fileTypeSelect.disabled = on;
    pngCheck.disabled = on;
    ghostScaleInput.disabled = on;
    ghostScaleReset.disabled = on;
    monoCheck.disabled = on;
    chromaticCheck.disabled = on;
    cancelBtn.textContent = on ? 'Cancel (Escape)' : 'Close';
    progressBox.classList.toggle('hidden', !on);
    if (on) resultsBox.classList.add('hidden');
    syncFrameInputs();
    place();
  }

  function toOptions(signal) {
    const ids = ghostIdList();
    const perGhost = settings.layers.perGhost === 'all' ? 'all' : settings.layers.perGhost.filter((id) => ids.includes(id));
    return {
      outputDir: settings.outputDir,
      pattern: patternWithExt(settings.pattern),
      frames: settings.frameMode === 'sequence' ? { first: Number(settings.first), last: Number(settings.last) } : null,
      fileType: settings.fileType,
      png: settings.png,
      layers: { ...settings.layers, perGhost },
      stmaps: { ...settings.stmaps },
      ghostScale: settings.ghostScaleOverride,
      signal,
    };
  }

  async function run() {
    if (busy) return;
    // Inside the desktop shell the native engine writes the files, so only the browser path needs the sidecar's /api/exr/write.
    const native = isNative();
    // A copy of the app without serve.py (the web version) has no way to write files.
    if (!native && !sidecar.available) { app.status(sidecar.server ? 'Render needs the sidecar: start serve.py so /api/exr/write is available' : 'Render writes files in the desktop app; the web version cannot write them', true); return; }
    if (!app.rig || app.error) { app.status('Render needs a valid rig', true); return; }
    if (settings.frameMode === 'sequence' && !app.sequence) { app.status('Render needs a loaded sequence for a frame range', true); return; }
    const ctrl = new AbortController();
    abortCtrl = ctrl;
    const t0 = performance.now();
    setBusy(true);
    stageEl.textContent = native ? 'Starting (native engine)' : 'Starting';
    // Both runRender and runRenderFallback report their own elapsedMs and etaMs, so paintProgress takes p as is.
    const onProgress = (p) => paintProgress(p);
    try {
      const options = toOptions(ctrl.signal);
      const jobsMod = await import('./jobs.js');
      const result = typeof jobsMod.runRender === 'function'
        ? await jobsMod.runRender(app, options, onProgress)
        : await runRenderFallback(app, options, onProgress);
      const secs = ((performance.now() - t0) / 1000).toFixed(1);
      paintResults(result.files || [], settings.outputDir);
      const by = native ? ' with the native engine' : '';
      app.status(ctrl.signal.aborted
        ? `Render stopped after ${secs} s, ${(result.files || []).length} file(s) written${by}`
        : `Render wrote ${(result.files || []).length} file(s)${by} in ${secs} s`);
    } catch (err) {
      console.error(err);
      app.status(`Render failed: ${err.message}`, true);
    } finally {
      setBusy(false);
      abortCtrl = null;
    }
  }
  runBtn.addEventListener('click', run);
  cancelBtn.addEventListener('click', () => {
    if (busy && abortCtrl) abortCtrl.abort();
    else close?.();
  });

  // --- Layout ---

  panel.append(
    presetsRow,
    h('div', { class: 'rd-body' },
      h('div', { class: 'rd-section' },
        h('div', { class: 'shead' }, 'Output'),
        props([
          ['Output folder', h('div', { class: 'rd-row' }, outputDirInput, browseBtn)],
          ['File name pattern', patternInput],
          ['Frames', h('div', { class: 'rd-row' }, frameModeSelect, firstInput, lastInput, frameNote)],
          ['File type', h('div', { class: 'rd-row' }, fileTypeSelect, h('label', { class: 'rd-check' }, pngCheck, 'PNG preview'))],
          ['Ghost resolution', h('div', { class: 'rd-row' }, ghostScaleInput, ghostScaleReset)],
        ]),
      ),
      h('div', { class: 'rd-section' },
        h('div', { class: 'shead' }, 'Layers'),
        layersBody,
        h('div', { class: 'rd-row' }, ghostToggle),
        ghostListBody,
      ),
      h('div', { class: 'rd-section' },
        h('div', { class: 'shead' }, 'STMaps'),
        h('div', { class: 'rd-layers' },
          h('label', { class: 'rd-check' }, monoCheck, 'Mono (550 nm)'),
          h('label', { class: 'rd-check' }, chromaticCheck, 'Chromatic (red, green, blue)'),
        ),
      ),
      estimateEl,
      buttonsRow,
    ),
    progressBox,
    resultsBox,
  );

  function refresh() {
    setField(outputDirInput, settings.outputDir);
    setField(patternInput, settings.pattern);
    frameModeSelect.value = settings.frameMode;
    fileTypeSelect.value = settings.fileType;
    pngCheck.checked = settings.png;
    monoCheck.checked = settings.stmaps.mono;
    chromaticCheck.checked = settings.stmaps.chromatic;
    syncFrameInputs();
    syncGhostScale();
    rebuildLayers();
    updateEstimate();
    place();
  }

  app.on((kinds) => {
    if (busy || !isOpen()) return;
    if (kinds.has('rig') || kinds.has('emitters') || kinds.has('plate') || kinds.has('frame')) refresh();
  });

  refresh();

  return {
    isBusy: () => busy,
    cancel: () => { if (busy && abortCtrl) abortCtrl.abort(); },
    refresh,
  };
}
