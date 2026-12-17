// Viewport: hosts the WebGPU renderer canvas with pan and zoom, and the layer state (panes/layers.js) that the quick panel (panes/quickbar.js) edits.
// The quick panel is docked in the left column (app.js); the viewport's stage holds it only while that column is collapsed, when it floats over the image.
// When WebGPU or the renderer is unavailable the pane shows a message and the rest of the app keeps working.
// The loaded plate is passed to the renderer as a linear image (plateImage in host/web/gpu/plate.js); it is always its own layer in the composite (panes/layers.js),
// independent of render.primarySource, which only governs what else the primary layer shows on top of it.
// render.exposure scales the primary and ghost layers (and everything that adds into them: bloom, halation, starburst, glare); the plate keeps its own view only gain (panes/layers.js).
// Draft quality (host/web/gpu/draft.js) is a view setting saved to localStorage under lensed.draft, edited in the Draft panel, and never written to the rig.
// In the interactive mode a rig or emitter change that follows another within idleMs draws draft, and the frame is drawn at full quality once idleMs pass without a change; a single change draws at full quality.
// Desqueeze is a view setting saved to localStorage under lensed.desqueeze: when on, the canvas is stretched horizontally by the lens's nominal squeeze (nominalSqueeze in core/sensor.js) times the sensor pixel's width over its height, so an anamorphic frame shows as it will look after desqueeze; renders and exports keep the frame's pixels.
// A desqueezed plate (sources.plateSqueeze) already has pixels 1 / squeeze as wide as tall on the sensor, so the stretch is 1 for it.
// The frame text shows the frame time, the emitter count, the quality (draft or full), "probing" while ghosts are placed from field probes that have not arrived yet, and "building lens blur" while the lens blur atlas is built.
// The frame progress (ui/frameProgress.js) drives the frame text and the bar along the top edge of the image: a frame that takes longer than SHOW_DELAY_MS shows what is computed and how far along it is, and the text says whether the image is a draft or stale.
// The native engine's progress is read from the frame server while a native frame is in flight (docs/APP.md, Frame progress); the browser engine reports packing and rendering without a fraction.
// While a frame sequence is open, every frame is drawn through the playback controller (host/web/play/controller.js), which caches each frame's layers and composites post changes without a retrace; the transport bar (panes/transport.js) sits above the footer.
// In a sequence the draft quality keeps the sensor resolution, so every cached frame has one size.
// Inside the desktop shell the frames come from the native engine (docs/APP.md, Native viewport): each frame request carries the view and what changed of the scene, and each frame arrives display encoded at the displayed size and is drawn on a 2D canvas that pans and zooms as the WebGPU canvas does.
// The native toggle in the header and View > Native viewport switch between the two engines at runtime; native is the default once its engine starts, and the browser engine draws when it cannot start, after a failed frame, and while a sequence is open (the playback cache is the browser engine's).

import { h, button, iconButton, fmt, select, prefs } from '../ui/dom.js';
import { costLabel } from '../ui/costs.js';
import { nominalSqueeze } from '../../../core/sensor.js';
import { createLayerPanel, layerKey } from './layers.js';
import { DRAFT_MODES, QUALITIES, draftSettings, isReal, upstreamKey } from '../gpu/draft.js';
import { createPlayback } from '../play/controller.js';
import { createTransport } from './transport.js';
import { isNative, onAction, createNativeViewport } from '../io/native.js';
import { createFrameProgress, mountFrameProgress, TICK_MS } from '../ui/frameProgress.js';
import { QUALITY_DRAFT, QUALITY_FULL } from '../play/keys.js';
import { stageToFrame } from './focusPick.js';
import { depthReadError } from './sourcesDepth.js';
import { dofError, nativeFailureAction } from './nativeFailure.js';

// Milliseconds an exposure must rest before the native scene is packed again at it, since ghost culling (ghosts.minEnergy) reads render.exposure.
const NATIVE_SETTLE_MS = 250;
// Longest time a native frame request waits for the frame before it to be painted before the viewport takes the next change.
const NATIVE_WAIT_MS = 250;

export function createViewport(root, app) {
  const peakText = h('span', { class: 'num dim', style: { flexBasis: '92px' }, title: 'Brightest pixel of the last frame read back, linear before exposure, and its level in stops' });
  const draftBtn = iconButton('draft', '', () => {}, { doc: 'viewport.draft' });
  let desqueezeOn = prefs.get('desqueeze', true) !== false;
  let squeeze = 1;
  const desqueezeBtn = iconButton('desqueeze', '', () => {
    desqueezeOn = !desqueezeOn;
    prefs.set('desqueeze', desqueezeOn);
    updateSqueeze(true);
    app.documentChanged?.();
  }, { doc: 'viewport.desqueeze' });
  // View transform of the canvas, a view setting saved to localStorage under lensed.display: 'rolloff' (the default) rolls highlights off to white and desaturates colors outside the display range, 'clip' clips each channel (rolloff in kernels/composite.wgsl).
  let display = prefs.get('display', 'rolloff') === 'clip' ? 'clip' : 'rolloff';
  const displayBtn = iconButton('rolloff', '', () => {
    setDisplay(display === 'rolloff' ? 'clip' : 'rolloff');
    app.documentChanged?.();
  }, { cls: display === 'rolloff' ? 'on' : '', doc: 'viewport.display' });
  function setDisplay(next) {
    display = next;
    prefs.set('display', display);
    displayBtn.classList.toggle('on', display === 'rolloff');
    progress.edit();
    requestFrame();
  }
  // The viewer settings a scene file keeps (docs/SCENE.md, view.display and view.desqueeze): set from an opened scene, read for a saved one.
  app.viewportView = {
    get: () => ({ display, desqueeze: desqueezeOn }),
    set(view) {
      if ((view.display === 'rolloff' || view.display === 'clip') && view.display !== display) setDisplay(view.display);
      if (typeof view.desqueeze === 'boolean' && view.desqueeze !== desqueezeOn) {
        desqueezeOn = view.desqueeze;
        prefs.set('desqueeze', desqueezeOn);
        updateSqueeze(true);
      }
    },
  };
  // The host's display transform (app.setHostView, from a host link's view LUT): while it is on, the canvas shows the frame as the host's viewer does, drawn by the browser engine.
  let hostView = null;
  let hostViewOn = true;
  let hostViewApplied = null;
  const hostViewBtn = button('host view', () => {
    hostViewOn = !hostViewOn;
    hostViewBtn.classList.toggle('on', hostViewOn);
    progress.edit();
    requestFrame();
  }, { class: 'btn flat hidden on', doc: 'viewport.hostView' });
  app.setHostView = (view) => {
    hostView = view || null;
    hostViewApplied = null;
    hostViewBtn.classList.toggle('hidden', !hostView);
    if (hostView) {
      hostViewBtn.textContent = hostView.name || 'host view';
      hostViewBtn.title = `Shows the frame through the viewer transform of ${hostView.host || 'the host'}, ${hostView.name || 'its display'} (view only)`;
    }
    requestFrame();
  };
  // The squeeze in effect, beside the desqueeze icon while it stretches the view.
  const squeezeText = h('span', { class: 'num btn-note' });
  desqueezeBtn.append(squeezeText);
  // The frame text and the progress bar show the frame progress (ui/frameProgress.js): the last frame's time, emitter count, and quality, or the work in progress and whether the image shown is a draft or stale.
  const frameText = h('span', { class: 'num frame-text', doc: 'viewport.progress' }, '');
  const progressBar = h('div', { class: 'vp-progress' }, h('div', { class: 'vp-progress-fill' }));
  let progressView = null;
  const progress = createFrameProgress({ onChange: () => progressView?.update() });
  const nativeBtn = button('native', () => setNativeMode(!nativeMode), { class: 'btn flat hidden', doc: 'viewport.native' });
  root.append(h('header', null,
    h('h2', null, 'Viewport'),
    peakText,
    draftBtn,
    desqueezeBtn,
    displayBtn,
    hostViewBtn,
    h('span', { class: 'grow' }),
    iconButton('fit', '', () => fit(), { doc: 'viewport.fit' }),
    button('1:1', () => zoomTo(1), { class: 'btn flat', doc: 'viewport.oneToOne' }),
    nativeBtn,
    frameText,
  ));
  // The layer state (visibility, solo, view gain) is edited in the quick panel (panes/quickbar.js, app.quickbar, mounted by app.js).
  // onChange fires for every change to that state, including ones that do not go through one of the panel's own rows (the number key shortcuts, and a row the rig panel defaults on), so it also refreshes the panel.
  const layers = createLayerPanel(app, { onChange: () => { dirtyRig = true; progress.edit(); requestFrame(); app.quickbar?.refresh(); } });
  // The layer state, for other panes and for automation (plugins/nuke/tests drive the app through window.lensed).
  app.layers = layers;
  const draftPanel = createDraftPanel(draftBtn, () => { noteChange(); progress.edit(); requestFrame(); });

  const canvas = h('canvas', { class: 'gpu' });
  // The native engine's frames, display encoded at the displayed size and stretched by CSS to the layout size of the WebGPU canvas.
  const nativeCanvas = h('canvas', { class: 'gpu hidden' });
  const stage = h('div', { class: 'viewport-stage' }, canvas, nativeCanvas);
  const message = h('div', { class: 'viewport-msg hidden' });
  const body = h('div', { class: 'body' }, stage, message, progressBar);
  progressView = mountFrameProgress(frameText, progressBar, progress);
  const resText = h('span', { class: 'num' });
  const zoomText = h('span', { class: 'num' });
  const cursorText = h('span', { class: 'num' });
  // Sequence playback, attached to the renderer once it starts; the transport bar shows while a sequence is open.
  const playback = createPlayback(app, { imageOf: (plate) => (plateImage ? plateImage(plate) : Promise.resolve(null)) });
  app.playback = playback;
  const transport = createTransport(app, playback);
  root.append(body, transport.el, h('div', { class: 'footer' }, resText, zoomText, h('span', { class: 'grow' }), cursorText));

  const gpuIndicator = document.getElementById('ind-gpu');

  let renderer = null;
  let device = null;
  let failed = null;
  let dirtyRig = true;
  let dirtyEmitters = true;
  let frameQueued = false;
  let rendering = false;
  const view = { scale: 1, tx: 0, ty: 0, fitted: false };
  let peakTimer = 0;
  let plateImage = null;
  // The plate image last decoded (plateImage of gpu/plate.js), which the browser engine is given only while it draws: while the native engine draws, the browser engine holds no plate on the GPU.
  let browserPlate = null;
  // The plate last given to the browser engine, undefined when the playback controller gave it another since.
  let browserPlateSent = null;
  // True from a rig or emitter change until the draft idle time has passed without another.
  let interacting = false;
  let idleTimer = 0;
  let lastChangeAt = -Infinity;
  // True while the last frame was drawn through the playback controller, which then owns the renderer's emitters and plate.
  let viaPlayback = false;
  // The native viewport (host/web/io/native.js) once its engine has started, whether it draws, what it was last sent, the size and times of its last frame, and the exposure last seen with the time it changed.
  let native = null;
  let nativeMode = false;
  // Native frames that failed since the last one painted (nativeFailureAction).
  let nativeFailures = 0;
  let nativeSent = {};
  let nativeShown = { width: 0, height: 0 };
  let nativeStats = null;
  // The paint of the last native frame whose pixels are still arriving, the number of frames requested, and the number of the last one painted.
  let nativeArriving = null;
  let nativeRequested = 0;
  let nativePainted = 0;
  let exposureSeen = null;
  let exposureMovedAt = -Infinity;
  // upstreamKey of the rig at the last rig change, which tells a finishing edit from others.
  let rigKeySeen = null;
  // The frame progress ticket of each native frame in flight, by the frame number the frame server knows it by (native.lastSeq), and the timer of the next progress read.
  const nativeTickets = new Map();
  let progressPoll = 0;

  // Starts or extends the interactive draft period.
  // A single change (a checkbox, a typed value) draws at full quality; draft starts with the second change inside idleMs, so only drags and scrubs draw draft.
  function noteChange() {
    const d = draftPanel.settings;
    clearTimeout(idleTimer);
    if (d.mode !== 'interactive') {
      interacting = false;
      return;
    }
    const now = performance.now();
    interacting = now - lastChangeAt < d.idleMs;
    lastChangeAt = now;
    idleTimer = setTimeout(() => {
      interacting = false;
      requestFrame();
    }, d.idleMs);
  }

  // The draft settings for the next frame, or null for full quality: the fast quality draws every frame draft, the real quality every frame real, and the normal quality follows the mode.
  function frameDraft() {
    const d = draftPanel.settings;
    if (d.quality === 'fast' || d.quality === 'real') return d;
    if (d.mode === 'always' || (d.mode === 'interactive' && interacting)) return d;
    return null;
  }

  // The quality label of the frame text: full, draft, or real.
  function qualityLabel(q) {
    return q ? (isReal(q) ? 'real' : 'draft') : 'full';
  }

  // True when a frame drawn with the draft settings q is followed by a full quality frame of the same settings: the interactive mode of the normal quality.
  function fullFollows(q) {
    const d = draftPanel.settings;
    return !!q && !isReal(q) && d.quality === 'normal' && d.mode === 'interactive';
  }

  // Exposure is edited through the quick panel (panes/quickbar.js), which binds its own scrub field to render.exposure.

  function syncControls() {
    const { cols, rows } = app.rig.sensor;
    resText.textContent = `${cols} x ${rows}`;
  }

  function showMessage(text) {
    message.textContent = text;
    message.classList.remove('hidden');
    canvas.classList.add('hidden');
    stage.style.cursor = 'default';
  }

  function sizeCanvas() {
    const { cols, rows } = app.rig.sensor;
    if (canvas.width !== cols || canvas.height !== rows) {
      canvas.width = cols;
      canvas.height = rows;
      canvas.style.height = rows + 'px';
      updateSqueeze(true);
    } else {
      updateSqueeze(false);
    }
  }

  // Horizontal stretch of the view: the lens squeeze times the sensor pixel's width over its height, 1 when desqueeze is off or the frame is already desqueezed.
  function viewSqueeze() {
    if (!desqueezeOn) return 1;
    const s = app.rig.sensor;
    const m = nominalSqueeze(app.rig.lens) * ((s.width / s.cols) / (s.height / s.rows));
    return Number.isFinite(m) && m > 0 && Math.abs(m - 1) > 1e-3 ? m : 1;
  }

  // Applies the squeeze to the canvas width; refits when the displayed shape changed or `force` is set.
  function updateSqueeze(force) {
    const next = viewSqueeze();
    const changed = Math.abs(next - squeeze) > 1e-6;
    squeeze = next;
    desqueezeBtn.classList.toggle('on', desqueezeOn);
    squeezeText.textContent = desqueezeOn && squeeze !== 1 ? `${fmt(squeeze, 2)}x` : '';
    canvas.style.width = app.rig.sensor.cols * squeeze + 'px';
    nativeCanvas.style.width = canvas.style.width;
    nativeCanvas.style.height = canvas.style.height;
    if (force || changed) fit();
  }

  function applyView() {
    canvas.style.transform = `translate(${view.tx}px, ${view.ty}px) scale(${view.scale})`;
    canvas.style.imageRendering = view.scale >= 2 ? 'pixelated' : 'auto';
    nativeCanvas.style.transform = canvas.style.transform;
    nativeCanvas.style.imageRendering = canvas.style.imageRendering;
    zoomText.textContent = Math.round(view.scale * 100) + '%';
    // A native frame is drawn at the displayed size, so a zoom that changes that size draws again.
    if (nativeActive()) {
      const size = nativeDisplaySize();
      if (size.width !== nativeShown.width || size.height !== nativeShown.height) requestFrame();
    }
  }

  function fit() {
    const r = stage.getBoundingClientRect();
    const { cols, rows } = app.rig.sensor;
    if (r.width < 4 || r.height < 4) return;
    view.scale = Math.min((r.width - 16) / (cols * squeeze), (r.height - 16) / rows);
    view.tx = (r.width - cols * squeeze * view.scale) / 2;
    view.ty = (r.height - rows * view.scale) / 2;
    view.fitted = true;
    applyView();
  }

  function zoomTo(scale, cx, cy) {
    const r = stage.getBoundingClientRect();
    cx ??= r.width / 2;
    cy ??= r.height / 2;
    const k = scale / view.scale;
    view.tx = cx - (cx - view.tx) * k;
    view.ty = cy - (cy - view.ty) * k;
    view.scale = scale;
    view.fitted = false;
    applyView();
  }

  stage.addEventListener('wheel', (e) => {
    if (failed && !nativeActive()) return;
    e.preventDefault();
    const r = stage.getBoundingClientRect();
    const factor = Math.pow(1.0015, -e.deltaY);
    zoomTo(Math.min(64, Math.max(0.02, view.scale * factor)), e.clientX - r.left, e.clientY - r.top);
  }, { passive: false });

  // The frame point under a pointer event, in sensor pixels (stageToFrame of panes/focusPick.js).
  const framePoint = (ev) => stageToFrame(ev.clientX, ev.clientY, stage.getBoundingClientRect(), view, squeeze);

  stage.addEventListener('pointerdown', (e) => {
    if ((failed && !nativeActive()) || (e.button !== 0 && e.button !== 1)) return;
    e.preventDefault();
    stage.setPointerCapture(e.pointerId);
    // While the focus picker is armed, a left click sets the focus from the depth under it (panes/focusPick.js), and Shift keeps the picker armed.
    if (e.button === 0 && !e.altKey && app.focusPicker?.armed) {
      app.focusPicker.pick(framePoint(e), e.shiftKey);
      return;
    }
    // While the manual source is on, a left drag moves it; Alt left drag and middle drag pan, as in a compositor's viewer.
    if (e.button === 0 && !e.altKey && app.sources?.manualActive) {
      const place = (ev) => {
        const { col, row } = framePoint(ev);
        const { cols, rows } = app.rig.sensor;
        app.sources.placeManual(col, row, cols, rows);
      };
      place(e);
      const done = () => {
        stage.removeEventListener('pointermove', place);
        stage.removeEventListener('pointerup', done);
        stage.removeEventListener('pointercancel', done);
      };
      stage.addEventListener('pointermove', place);
      stage.addEventListener('pointerup', done);
      stage.addEventListener('pointercancel', done);
      return;
    }
    stage.classList.add('panning');
    const start = { x: e.clientX, y: e.clientY, tx: view.tx, ty: view.ty };
    const move = (ev) => {
      view.tx = start.tx + ev.clientX - start.x;
      view.ty = start.ty + ev.clientY - start.y;
      view.fitted = false;
      applyView();
    };
    const up = () => {
      stage.classList.remove('panning');
      stage.removeEventListener('pointermove', move);
      stage.removeEventListener('pointerup', up);
      stage.removeEventListener('pointercancel', up);
    };
    stage.addEventListener('pointermove', move);
    stage.addEventListener('pointerup', up);
    stage.addEventListener('pointercancel', up);
  });
  stage.addEventListener('dblclick', () => fit());
  stage.addEventListener('pointermove', (e) => {
    const point = framePoint(e);
    const { col, row } = point;
    const { cols, rows } = app.rig.sensor;
    cursorText.textContent = col >= 0 && row >= 0 && col < cols && row < rows ? `${Math.floor(col)}, ${Math.floor(row)}` : '';
    // The armed focus picker shows the depth under the pointer in the status line.
    if (app.focusPicker?.armed) app.focusPicker.hover(point);
  });
  // The stage shows the picking cursor while the focus picker is armed.
  app.onFocusPick = (on) => stage.classList.toggle('picking', !!on);
  app.onFocusPick(!!app.focusPicker?.armed);
  stage.addEventListener('pointerleave', () => { cursorText.textContent = ''; });

  // Frame text while the lens blur atlas is built in its worker; the frame is drawn without blur until it arrives.
  function blurText(stats) {
    return stats.lensBlur === 'building' ? '  building lens blur' : '';
  }

  function requestFrame() {
    if ((!renderer && !nativeActive()) || frameQueued) return;
    frameQueued = true;
    // A native frame is painted with putImageData whenever it arrives, so it starts at once instead of waiting for the next animation frame.
    if (nativeActive() && !playback.active) setTimeout(drawFrame, 0);
    else requestAnimationFrame(drawFrame);
  }

  async function drawFrame() {
    frameQueued = false;
    if ((!renderer && !nativeActive()) || rendering) {
      if (renderer || nativeActive()) requestFrame();
      return;
    }
    rendering = true;
    // The frame progress ticket of a browser engine or sequence frame, closed when it is painted.
    let ticket = null;
    // The background fill's count goes with the sequence.
    if (!playback.active && progress.state.fill) progress.setFill(null);
    try {
      const quality = frameDraft();
      const drawsNative = nativeActive() && !playback.active;
      if (renderer && hostView && hostViewApplied !== hostView && renderer.setHostView) {
        hostViewApplied = hostView;
        await renderer.setHostView(hostView);
      }
      if (renderer && renderer.setDisplay) renderer.setDisplay(hostView && hostViewOn ? 'host' : display);
      showCanvas(drawsNative);
      if (!playback.active) syncBrowserPlate(drawsNative);
      if (drawsNative) {
        await drawNativeFrame();
      } else if (!renderer) {
        // The browser engine did not start, and the native engine does not draw sequences.
      } else if (playback.active) {
        ticket = progress.request();
        await drawSequenceFrame(quality, ticket);
        ticket = null;
      } else {
        ticket = progress.request();
        if (viaPlayback) leavePlayback();
        if (renderer.setDraft) renderer.setDraft(quality);
        if (dirtyRig || dirtyEmitters) progress.report(ticket, { phase: 'packing' });
        if (dirtyRig) {
          dirtyRig = false;
          sizeCanvas();
          await renderer.setRig(layers.applyToRig(app.rig));
        }
        if (dirtyEmitters) {
          dirtyEmitters = false;
          await renderer.setEmitters(app.emitters);
        }
        renderer.setViewGains(layers.renderGains());
        if (renderer.setFrame) renderer.setFrame(app.frameNumber());
        progress.report(ticket, { phase: 'rendering' });
        const t0 = performance.now();
        await renderer.render();
        if (device) await device.queue.onSubmittedWorkDone();
        const ms = performance.now() - t0;
        const stats = renderer.stats;
        progress.painted(ticket, {
          text: `${ms.toFixed(1)} ms  ${app.emitters.length} em  ${qualityLabel(quality)}${stats.provisional ? '  probing' : ''}${blurText(stats)}`,
          title: 'Frame time from submit to GPU completion, emitter count, and quality',
          draft: fullFollows(quality),
        });
        ticket = null;
      }
    } catch (err) {
      if (nativeActive() && !playback.active) {
        rendering = false;
        nativeFailed(err, ticket);
        return;
      }
      console.error(err);
      progress.failed(ticket, err.message);
      app.status('Render failed: ' + err.message, true);
    } finally {
      rendering = false;
    }
    if (dirtyRig || dirtyEmitters) requestFrame();
    else if (!playback.playing) schedulePeak();
  }

  // True when the native engine draws the viewport.
  // The native engine draws while it is chosen, except while the host's display transform shows, which only the browser engine draws.
  function nativeActive() {
    return nativeMode && native !== null && !(hostView && hostViewOn && renderer);
  }

  // Shows the native canvas or the WebGPU canvas; the message about a browser engine that did not start shows only while the browser engine is the one drawing.
  function showCanvas(drawsNative) {
    nativeCanvas.classList.toggle('hidden', !drawsNative);
    if (drawsNative) {
      canvas.classList.add('hidden');
      message.classList.add('hidden');
    } else if (failed) {
      showMessage(failed + '\n\nThe lens view, rig panel, and sources still work.');
    } else {
      canvas.classList.remove('hidden');
    }
  }

  // The size a native frame is drawn at: the displayed size in device pixels, at most the sensor size.
  function nativeDisplaySize() {
    const { cols, rows } = app.rig.sensor;
    const k = Math.min(1, view.scale * (window.devicePixelRatio || 1));
    return { width: Math.max(1, Math.round(cols * k)), height: Math.max(1, Math.round(rows * k)) };
  }

  // The view the native engine draws with: render.exposure, the layer panel's gains, no isolated ghost (as the browser engine's render() above), the display size, and whether the frame is a draft one (a label: the draft settings go with the scene, nativeScenePatch), and the view transform.
  function nativeView() {
    const q = frameDraft();
    return { exposure: app.rig.render.exposure, layerGains: layers.renderGains(), isolate: null, ...nativeDisplaySize(), draft: !!q && !isReal(q), display };
  }

  // True when an exposure the native scene was not packed at has rested for NATIVE_SETTLE_MS.
  function exposureSettled() {
    return nativeSent.exposure !== undefined && app.rig.render.exposure !== nativeSent.exposure && performance.now() - exposureMovedAt >= NATIVE_SETTLE_MS;
  }

  // The scene change for the native engine's next frame, or null: the rig (with the layer panel folded in), the draft settings of the Draft panel (null for full quality), the emitters, and the frame number, each only when its value differs from what was sent.
  // The shell drafts the rig with lensed_pack::draft, as the browser engine's packer does (setDraft).
  // An exposure change alone is a view change; the rig follows once the exposure has rested for NATIVE_SETTLE_MS, when ghost culling depends on it.
  function nativeScenePatch() {
    const patch = {};
    if (app.rig.render.exposure !== exposureSeen) {
      exposureSeen = app.rig.render.exposure;
      exposureMovedAt = performance.now();
    }
    // The quality changes between frames on its own (the idle time, the Draft panel), so the draft settings are sent again when they differ from the last ones sent.
    const q = frameDraft();
    const qualityKey = JSON.stringify(q);
    if (dirtyRig || nativeSent.rig === undefined || exposureSettled() || qualityKey !== nativeSent.quality) {
      if (dirtyRig) sizeCanvas();
      dirtyRig = false;
      if (qualityKey !== nativeSent.quality) {
        patch.draft = q || null;
        nativeSent.quality = qualityKey;
      }
      const rig = layers.applyToRig(app.rig);
      const exposure = rig.render.exposure;
      const key = JSON.stringify({ ...rig, render: { ...rig.render, exposure: 0 } });
      // The real quality culls no ghost (lensed_pack::draft::real_rig).
      const culls = rig.ghosts.minEnergy > 0 && !isReal(q);
      const rested = performance.now() - exposureMovedAt >= NATIVE_SETTLE_MS;
      if (key !== nativeSent.rig || nativeSent.exposure === undefined || (culls && exposure !== nativeSent.exposure && rested)) {
        patch.rig = rig;
        nativeSent.rig = key;
        nativeSent.exposure = exposure;
      } else if (culls && exposure !== nativeSent.exposure) {
        setTimeout(requestFrame, NATIVE_SETTLE_MS + 10);
      }
    }
    // The sources pane sets the emitters again on every rig edit, so they are compared by value and sent only when they differ.
    if (dirtyEmitters || nativeSent.emitters === undefined) {
      dirtyEmitters = false;
      const key = JSON.stringify(app.emitters);
      if (key !== nativeSent.emitters) {
        patch.emitters = app.emitters;
        nativeSent.emitters = key;
      }
    }
    const frame = app.frameNumber();
    if (frame !== nativeSent.frame) {
      patch.frame = frame;
      nativeSent.frame = frame;
    }
    return Object.keys(patch).length ? patch : null;
  }

  // Draws one frame with the native engine: the scene change goes with the frame request, and the pixels are painted when they arrive.
  // Two frames may be in flight, so the shell draws the next frame while the pixels of the last one travel: this returns once the frame before this one has been painted, or after NATIVE_WAIT_MS, so a long frame does not hold back the next change, which cancels it in the shell.
  // The frame's progress ticket is read from the frame server while the frame is in flight (pollNativeProgress).
  async function drawNativeFrame() {
    const scene = nativeScenePatch();
    const seq = ++nativeRequested;
    const q = frameDraft();
    const ticket = progress.request();
    const request = native.frame(nativeView(), scene);
    const serverSeq = native.lastSeq;
    nativeTickets.set(serverSeq, ticket);
    pollNativeProgress();
    const paint = request.then(({ arrived }) => arrived).then((f) => paintNative(f, seq, ticket, q));
    const previous = nativeArriving;
    nativeArriving = paint;
    // A frame drawn at another frame number after a depth layers read failed asks for the layers again, so a frame whose files read clears the error.
    const moved = !!scene && 'frame' in scene;
    paint.then(
      () => {
        nativeTickets.delete(serverSeq);
        if (nativeArriving === paint) nativeArriving = null;
        if (moved && app.depthError) loadDepth();
      },
      (err) => {
        nativeTickets.delete(serverSeq);
        if (nativeArriving === paint) nativeArriving = null;
        nativeFailed(err, ticket);
      },
    );
    if (previous) await Promise.race([previous.catch(() => {}), new Promise((r) => setTimeout(r, NATIVE_WAIT_MS))]);
  }

  // Reads the native engine's progress every TICK_MS while a native frame is in flight and hands it to the ticket of the frame it names.
  function pollNativeProgress() {
    if (progressPoll || !native) return;
    progressPoll = setTimeout(async () => {
      progressPoll = 0;
      if (!native || !nativeTickets.size) return;
      let report = null;
      try {
        report = await native.progress();
      } catch {
        // A read that fails leaves the bar as it is; the next one asks again.
      }
      if (report && nativeTickets.has(report.seq)) progress.report(nativeTickets.get(report.seq), report);
      if (report !== null && nativeTickets.size) pollNativeProgress();
    }, TICK_MS);
  }

  // Paints a native frame unless a later one was painted already or the shell canceled it (f null), and closes its progress ticket.
  // q is the draft settings the frame was requested with.
  function paintNative(f, seq, ticket, q) {
    if (!f || seq < nativePainted || !nativeActive()) {
      progress.dropped(ticket);
      return;
    }
    nativePainted = seq;
    nativeFailures = 0;
    app.status.clear('native');
    if (nativeCanvas.width !== f.width || nativeCanvas.height !== f.height) {
      nativeCanvas.width = f.width;
      nativeCanvas.height = f.height;
    }
    nativeCanvas.getContext('2d').putImageData(new ImageData(f.pixels, f.width, f.height), 0, 0);
    nativeShown = { width: f.width, height: f.height };
    nativeStats = f;
    progress.painted(ticket, {
      text: `${f.ms.toFixed(1)} ms  ${app.emitters.length} em  native ${qualityLabel(q)}`,
      title: `Native engine ${native.engine}: ${f.width} x ${f.height}, pack ${f.packMs.toFixed(1)} ms, upload ${f.uploadMs.toFixed(1)} ms, draw and read back ${f.renderMs.toFixed(1)} ms, transfer and paint ${(f.ms - f.nativeMs).toFixed(1)} ms`,
      draft: fullFollows(q),
    });
    if (!playback.playing) schedulePeak();
  }

  // The sentence a fallback status adds while the rig's depth of field is on, which the browser engine does not draw.
  function noDepthOfField() {
    return app.rig?.depthOfField?.enabled ? ' Depth of field is not drawn.' : '';
  }

  // Has the next native frame send the whole scene again.
  function resendNative() {
    nativeSent = {};
    dirtyRig = true;
    dirtyEmitters = true;
  }

  // A native frame failed: what follows is nativeFailureAction's, and after "browser" the native toggle switches back.
  // A depth layers read that failed (depthReadError) is reported in the status bar and the depth notes instead, and the next frame draws without the layers.
  function nativeFailed(err, ticket = null) {
    const depthError = depthReadError(err);
    if (depthError !== null) {
      progress.dropped(ticket);
      depthFailed(depthError);
      if (nativeActive()) requestFrame();
      return;
    }
    console.error(err);
    if (!nativeActive()) {
      progress.dropped(ticket);
      return;
    }
    progress.failed(ticket, err.message);
    const action = nativeFailureAction(err, ++nativeFailures);
    if (action === 'keep') {
      nativeFailures = 0;
      resendNative();
      app.status(`Depth of field was not drawn: ${dofError(err)}`, true, 'native');
      return;
    }
    if (action === 'retry') {
      resendNative();
      app.status(`The native viewport failed and starts again (${err.message})`, true, 'native');
      requestFrame();
      return;
    }
    app.status(`The native viewport failed (${err.message}); the viewport draws with the browser engine. The native toggle switches back.${noDepthOfField()}`, true);
    setNativeMode(false);
  }

  // Switches the viewport between the native and the browser engine; the engine switched to is sent the whole scene again.
  function setNativeMode(on) {
    nativeMode = !!on && native !== null;
    nativeBtn.classList.toggle('on', nativeMode);
    native?.setMode(nativeMode);
    gpuIndicator.textContent = nativeMode ? 'native' : 'WebGPU';
    nativeFailures = 0;
    resendNative();
    // A native frame still in flight when the native engine is switched off is not shown.
    if (!nativeMode) {
      for (const ticket of nativeTickets.values()) progress.canceled(ticket);
      nativeTickets.clear();
    }
    showCanvas(nativeActive() && !playback.active);
    requestFrame();
  }

  // Starts the native engine inside the shell and makes it the viewport's engine; when it cannot start, the browser engine keeps drawing and the status bar says why.
  async function startNative() {
    if (!isNative()) return;
    const api = createNativeViewport();
    nativeBtn.classList.remove('hidden');
    onAction('native-viewport', () => (native ? setNativeMode(!nativeMode) : api.setMode(false)));
    // The shell's View menu: Fit and Actual size (one sensor pixel per screen pixel, about the stage center).
    onAction('fit', () => fit());
    onAction('actual-size', () => zoomTo(1));
    try {
      const { engine } = await api.begin();
      api.engine = engine;
      native = api;
      nativeBtn.title = `Draws the viewport with the native engine (${engine}) when on, or the browser WebGPU engine when off`;
      if (plateImage && app.plate) loadPlate();
      if (app.depth) loadDepth();
      setNativeMode(true);
    } catch (err) {
      nativeBtn.disabled = true;
      nativeBtn.title = `The native engine did not start: ${err.message}`;
      api.setMode(false);
      app.status(`The native viewport did not start (${err.message}); the viewport draws with the browser engine.${noDepthOfField()}`, true);
    }
  }

  // Draws the current sequence frame through the playback cache: the rig goes to the controller when it changed, and the controller sets the emitters, plate, and quality.
  // ticket is the frame's progress ticket: the controller reports reading the frame's sources and capturing its stages.
  async function drawSequenceFrame(quality, ticket) {
    const rigChanged = dirtyRig || !viaPlayback;
    if (dirtyRig) sizeCanvas();
    dirtyRig = false;
    dirtyEmitters = false;
    viaPlayback = true;
    const t0 = performance.now();
    const out = await playback.draw({
      rig: rigChanged ? layers.applyToRig(app.rig) : null,
      quality,
      interim: fullFollows(quality),
      draft: draftPanel.settings,
      gains: layers.renderGains(),
      onPhase: (phase) => progress.report(ticket, phase === 'loading' ? { phase: 'loading', stage: 'frame' } : { phase: 'rendering' }),
    });
    if (!out) {
      progress.dropped(ticket);
      return;
    }
    if (device) await device.queue.onSubmittedWorkDone();
    const ms = performance.now() - t0;
    const stats = renderer.stats;
    const traced = out.captured ? (stats.quality || (stats.draft ? 'draft' : 'full')) : 'cached';
    progress.painted(ticket, {
      text: `${ms.toFixed(1)} ms  ${app.emitters.length} em  ${traced}${stats.provisional && out.captured ? '  probing' : ''}${blurText(stats)}`,
      title: 'Frame time from the request to GPU completion, emitter count, and quality, or cached for a frame the playback cache held',
      draft: out.captured && fullFollows(quality),
    });
  }

  // The frames of the playback range the cache holds at the fill's quality or better, while the background fill runs, else null.
  // A fill that holds every frame its budget allows is done, so the count leaves the bar.
  function fillCount() {
    if (!playback.active || playback.settings.fill === 'off' || playback.fillDone) return null;
    const range = playback.range;
    const rank = playback.settings.fill === 'draft' ? QUALITY_DRAFT : QUALITY_FULL;
    let ready = 0;
    for (const f of range) if (playback.frameState(f).rank >= rank) ready++;
    return { ready, total: range.length };
  }

  // Gives the renderer back the app's own emitters, plate, and culling after a sequence closes.
  function leavePlayback() {
    viaPlayback = false;
    browserPlateSent = undefined;
    dirtyRig = true;
    dirtyEmitters = true;
    if (renderer.setCullHeadroom) renderer.setCullHeadroom(0);
    loadPlate();
  }

  // Gives the browser engine the decoded plate while it draws and no plate while the native engine draws, so its GPU holds no copy of a plate it does not draw.
  function syncBrowserPlate(drawsNative) {
    if (!renderer || playback.active) return;
    const wanted = drawsNative ? null : browserPlate;
    if (browserPlateSent === wanted) return;
    browserPlateSent = wanted;
    renderer.setPlate(wanted);
  }

  // Passes the app's plate to the renderer once its linear image is available; EXR plates are read from the sidecar first.
  // The native engine gets the same image.
  async function loadPlate() {
    if ((!renderer && !native) || !plateImage) return;
    // In a sequence the playback controller reads each frame's plate itself.
    if (playback.active) {
      requestFrame();
      return;
    }
    const plate = app.plate;
    if (!plate) {
      browserPlate = null;
      syncBrowserPlate(nativeActive());
      if (native) await native.setPlate(null).catch((err) => app.status(`Native viewport plate: ${err.message}`, true, 'plate'));
      requestFrame();
      return;
    }
    const slow = plate.kind === 'exr';
    if (slow) app.status(`Reading ${plate.name} for the primary layer`, false, 'plate');
    progress.loading('plate');
    try {
      const image = await plateImage(plate);
      if (app.plate !== plate) return;
      browserPlate = image;
      syncBrowserPlate(nativeActive());
      if (native) await native.setPlate(image);
      if (slow) app.status(image ? `Primary layer: ${plate.name}, ${image.width} x ${image.height}` : `${plate.name} has no image for the primary layer`, false, 'plate');
    } catch (err) {
      if (app.plate === plate) app.status(`Plate for the primary layer: ${err.message}`, true, 'plate');
      return;
    } finally {
      progress.loaded('plate');
    }
    requestFrame();
  }

  // Sends the depth layers (app.depth) to the native engine, which reads them at its frame; the browser engine does not render them.
  // A read that fails leaves the native engine without the layers, which the status bar and the depth notes report (depthFailed).
  async function loadDepth() {
    if (!native) return;
    const spec = app.depth;
    progress.loading('depth');
    try {
      if (spec) app.status(`Reading ${spec.layers.length} depth layers`, false, 'depth');
      await native.setDepth(spec);
      if (app.depth === spec) app.setDepthError?.(null);
      if (spec && app.depth === spec) app.status(`Depth layers: ${spec.layers.length}`, false, 'depth');
    } catch (err) {
      if (app.depth === spec) depthFailed(depthReadError(err) ?? err.message);
    } finally {
      progress.loaded('depth');
    }
    requestFrame();
  }

  // Reports a depth layers read that failed: the status bar's "Depth layers:" line and app.depthError, which the depth notes read (panes/sourcesDepth.js depthMissing).
  function depthFailed(message) {
    app.setDepthError?.(message);
    app.status(`Depth layers: ${message}`, true, 'depth');
  }

  // Reads the frame back once the view has been idle for a moment and shows its brightest pixel value.
  function schedulePeak() {
    clearTimeout(peakTimer);
    peakTimer = setTimeout(measurePeak, 400);
  }

  async function measurePeak() {
    const drawsNative = nativeActive() && !playback.active;
    if ((!renderer && !drawsNative) || rendering || frameQueued || dirtyRig || dirtyEmitters || playback.playing) return;
    // While a native frame is in flight the peak waits for its paint (paintNative), since a readback would draw the frame again.
    if (drawsNative && nativeTickets.size) return;
    // A native readback runs in the shell, where the next frame request cancels it, so it does not hold back the frames.
    const holds = !drawsNative;
    if (holds) rendering = true;
    try {
      let peak = 0;
      if (drawsNative) {
        ({ peak } = await native.readback(nativeView(), 0));
      } else {
        const { data } = playback.active && viaPlayback ? await playback.readback() : await renderer.readback();
        for (let i = 0; i < data.length; i++) if (data[i] > peak) peak = data[i];
      }
      const text = peak > 0 ? `peak ${fmt(peak, 3)} (${fmt(Math.log2(peak), 1)} st)` : 'peak 0';
      peakText.textContent = text;
    } catch (err) {
      peakText.textContent = '';
      if (err?.code !== 'canceled') console.error(err);
    } finally {
      if (holds) rendering = false;
    }
    if (dirtyRig || dirtyEmitters) requestFrame();
  }

  async function start() {
    sizeCanvas();
    startNative();
    let createRenderer;
    let requestRendererDevice;
    try {
      ({ createRenderer, requestRendererDevice } = await import('../gpu/renderer.js'));
      ({ plateImage } = await import('../gpu/plate.js'));
    } catch (err) {
      return fail(`The GPU renderer module did not load.\n${err.message}`);
    }
    try {
      device = await requestRendererDevice();
    } catch (err) {
      return fail(err.message);
    }
    try {
      const context = canvas.getContext('webgpu');
      if (!context) throw new Error('canvas.getContext("webgpu") returned null');
      renderer = await createRenderer(device, context);
    } catch (err) {
      console.error(err);
      renderer = null;
      return fail(`The renderer failed to start.\n${err.message}`);
    }
    // An engine that fails to start (its module, its pipelines, or its creation) leaves the viewport as a renderer that never started does.
    const started = renderer;
    started.ready.then(null, (err) => {
      if (renderer !== started) return;
      renderer = null;
      gpuIndicator.classList.remove('on');
      started.destroy();
      fail(`The renderer failed to start.\n${err.message}`);
    });
    gpuIndicator.classList.add('on');
    gpuIndicator.title = 'WebGPU renderer running';
    // While a sequence is open the playback controller's captures wait for the scene they draw, so a scene the engine finishes packing asks for no new frame.
    renderer.onChange = () => { if (!playback.active) requestFrame(); };
    playback.attach(renderer, device, () => requestFrame());
    // The engine is timed and cached on the device it draws with.
    if (renderer.ownDevice) {
      renderer.ownDevice().then((own) => {
        if (!own || !renderer) return;
        device = own;
        playback.attach(renderer, own, () => requestFrame());
      }, () => {});
    }
    dirtyRig = true;
    dirtyEmitters = true;
    requestFrame();
    loadPlate();
  }

  function fail(text) {
    failed = text;
    gpuIndicator.classList.add('off');
    gpuIndicator.title = text;
    if (nativeActive()) return;
    progress.failed(null, text);
    showMessage(text + '\n\nThe lens view, rig panel, and sources still work.');
  }

  app.on((kinds) => {
    // The stage shows a crosshair while a left drag moves the manual source instead of panning.
    stage.classList.toggle('manual-on', !!app.sources?.manualActive);
    if (kinds.has('rig')) {
      syncControls();
      dirtyRig = true;
    }
    if (kinds.has('emitters')) dirtyEmitters = true;
    if (kinds.has('plate')) loadPlate();
    if (kinds.has('depth')) loadDepth();
    // A rig edit only the finishing stages read starts no draft period (upstreamKey); the native engine reads the exposure as a view setting (nativeScenePatch).
    let upstream = kinds.has('emitters');
    if (kinds.has('rig')) {
      const key = upstreamKey(app.rig, !nativeActive());
      upstream ||= key !== rigKeySeen;
      rigKeySeen = key;
    }
    if (upstream) noteChange();
    if (kinds.has('rig') || kinds.has('emitters') || kinds.has('plate') || kinds.has('depth')) progress.edit();
    requestFrame();
  });

  // The background fill's count of cached frames follows every change of the playback cache.
  playback.on(() => progress.setFill(fillCount()));

  // Number keys 1 to 9 toggle a layer row's visibility when the viewport has focus, in the quick panel's row order.
  root.addEventListener('keydown', (e) => layerKey(e, layers));

  new ResizeObserver(() => { if (view.fitted) fit(); }).observe(stage);

  // The viewport's engine, for automated checks over the shell's debug port (docs/APP.md, Native viewport): mode is "native" or "browser", setMode(name) switches, native is the page side of the native viewport, lastNativeFrame the last native frame painted, nativeView the view a native frame is drawn with, idle() resolves once no frame is pending (a draft frame's full quality frame after the idle time included), and readback() resolves to the sum and peak of the linear composite at exposure 0 from the engine drawing now.
  app.viewportEngine = {
    get mode() {
      return nativeActive() ? 'native' : 'browser';
    },
    setMode: (name) => setNativeMode(name === 'native'),
    get native() {
      return native;
    },
    get lastNativeFrame() {
      return nativeStats;
    },
    // The view the native engine draws with now (nativeView), view transform included.
    get nativeView() {
      return nativeView();
    },
    // The frame progress (ui/frameProgress.js): its state, with the frame text and the bar as shown now.
    get progress() {
      return { ...progress.state, label: frameText.textContent, title: frameText.title, bar: progressBar.classList.contains('busy') ? { indeterminate: progressBar.classList.contains('indeterminate'), width: progressBar.firstChild.style.width } : null };
    },
    // The rim loss ledger of the browser engine's current emitters (renderer.stats.rimLoss), or an empty list before the renderer starts.
    get rimLoss() {
      return renderer ? renderer.stats.rimLoss : [];
    },
    async idle(timeoutMs = 30000) {
      const end = performance.now() + timeoutMs;
      while (rendering || frameQueued || dirtyRig || dirtyEmitters || interacting || nativeArriving || (nativeActive() && exposureSettled())) {
        if (performance.now() > end) throw new Error('viewport: still drawing');
        await new Promise((r) => setTimeout(r, 10));
      }
    },
    async readback() {
      await this.idle();
      if (nativeActive()) {
        const { width, height, sum, peak } = await native.readback(nativeView(), 0);
        return { engine: 'native', width, height, sum, peak };
      }
      const { width, height, data } = await renderer.readback();
      let sum = 0;
      let peak = 0;
      for (let i = 0; i < data.length; i++) {
        sum += data[i];
        if (data[i] > peak) peak = data[i];
      }
      return { engine: 'browser', width, height, sum, peak };
    },
  };

  syncControls();
  applyView();
  start();

  return {
    resize() { if (view.fitted) fit(); },
    // Where the quick panel floats while the left column is collapsed (app.js).
    stage,
  };
}

// Draft settings panel on a top bar button: the mode and the four draft settings of host/web/gpu/draft.js, saved to localStorage under lensed.draft.
// onChange is called after every edit.
// Returns {settings}, the current valid settings.
function createDraftPanel(button, onChange) {
  let settings = draftSettings(prefs.get('draft', null));
  const panel = h('div', { class: 'layers-panel draft-panel hidden' });
  document.body.append(panel);
  const isOpen = () => !panel.classList.contains('hidden');
  const close = () => {
    panel.classList.add('hidden');
    button.classList.remove('on');
  };
  button.addEventListener('click', () => {
    if (isOpen()) return close();
    panel.classList.remove('hidden');
    button.classList.add('on');
    const r = button.getBoundingClientRect();
    panel.style.left = `${Math.round(Math.max(4, Math.min(r.left, window.innerWidth - panel.offsetWidth - 4)))}px`;
    panel.style.top = `${Math.round(r.bottom + 2)}px`;
  });
  document.addEventListener('pointerdown', (e) => {
    if (isOpen() && !panel.contains(e.target) && !button.contains(e.target)) close();
  });

  function set(patch) {
    settings = draftSettings({ ...settings, ...patch });
    prefs.set('draft', settings);
    sync();
    onChange();
  }

  const number = (key, attrs) => {
    const el = h('input', { type: 'number', class: 'num', style: { width: '64px' }, ...attrs });
    el.addEventListener('change', () => set({ [key]: Number(el.value) }));
    return el;
  };
  const qualitySelect = select(QUALITIES.map((m) => [m, m]), settings.quality, (v) => set({ quality: v }), { doc: 'viewport.draft.quality' });
  const modeSelect = select(DRAFT_MODES.map((m) => [m, m]), settings.mode, (v) => set({ mode: v }), { doc: 'viewport.draft.mode' });
  const grid = number('gridSize', { min: 2, step: 1, doc: 'viewport.draft.gridSize' });
  const culled = number('culledGridSize', { min: 0, step: 1, doc: 'viewport.draft.culledGridSize' });
  const waves = number('wavelengths', { min: 1, step: 1, doc: 'viewport.draft.wavelengths' });
  const scale = number('resolution', { min: 0.05, max: 1, step: 0.05, doc: 'viewport.draft.resolution' });
  const pattern = number('patternScale', { min: 0.0625, max: 1, step: 0.05, doc: 'viewport.draft.patternScale' });
  const ghostScale = number('ghostScale', { min: 0.0625, max: 1, step: 0.0625, doc: 'viewport.draft.ghostScale' });
  const idle = number('idleMs', { min: 0, step: 50, doc: 'viewport.draft.idleMs' });
  const realWaves = number('realWavelengths', { min: 1, step: 1, doc: 'viewport.draft.realWavelengths' });
  const row = (label, el) => h('div', { class: 'ly-row' }, h('span', { class: 'label', style: { width: '120px' } }, label), el);
  panel.append(row(costLabel('quality', 'draft.quality.real'), qualitySelect), row('mode', modeSelect), row('grid size', grid), row('culled grid size', culled), row('wavelengths', waves), row('resolution', scale), row('pattern scale', pattern), row('ghost scale', ghostScale), row('idle ms', idle), row('real wavelengths', realWaves));

  function sync() {
    qualitySelect.value = settings.quality;
    modeSelect.value = settings.mode;
    grid.value = settings.gridSize;
    culled.value = settings.culledGridSize;
    waves.value = settings.wavelengths;
    scale.value = settings.resolution;
    pattern.value = settings.patternScale;
    ghostScale.value = settings.ghostScale;
    idle.value = settings.idleMs;
    realWaves.value = settings.realWavelengths;
    modeSelect.disabled = settings.quality !== 'normal';
    button.classList.toggle('on', settings.quality !== 'normal' || settings.mode !== 'off');
    button.title = settings.quality === 'normal'
      ? `Opens the draft settings; draft while editing: ${settings.mode} (view only)`
      : `Opens the draft settings; quality: ${settings.quality} (view only)`;
  }
  sync();

  return {
    get settings() {
      return settings;
    },
  };
}
