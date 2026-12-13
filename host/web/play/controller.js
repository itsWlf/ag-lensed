// Sequence playback: the transport, the per frame source cache, the per frame render cache, and the background fill (docs/RENDERING.md, Sequence playback).
// While a sequence is open the viewport draws every frame through draw(): the frame's sources come from the source cache, the stages its cache entry lacks are captured (renderer.capture), and the entry is composited (renderer.present).
// A post change (exposure, the starburst and glare gains, bloom, halation, the view gains) therefore recomposites the cached layers without a retrace, and a rig change retraces only the stages whose key changed (host/web/play/keys.js).
// In idle time the fill renders uncached frames from the playhead on, in the order of fillOrder, within the cache budget, so that playback reaches the frame rate once the range is cached.
// Every renderer call made while a sequence is open runs through one queue (exclusive), since the fill and the viewport share the renderer and switch its emitters, plate, and draft quality.
// Settings are view settings saved under lensed.playback with the prefs helper of host/web/ui/dom.js; in and out points are saved per sequence name under lensed.playback.ranges.
// Nothing here is written to the rig, except sources.usd.frame when playback of a USD stage stops.

import { prefs } from '../ui/dom.js';
import { rigStageKeys, frameStageKeys, missingStages, stageProvisional, stageSize, sizeMatches, qualityRank, STAGES, QUALITY_DRAFT, QUALITY_FULL, QUALITY_REAL } from './keys.js';
import { cachedStages, plateStages } from '../gpu/artifacts/registry.js';

// Cached stages that read the plate (the traced layers and the plate layer), and the traced ones.
const PLATE_STAGES = plateStages();
const TRACED_STAGES = cachedStages('traced');
import {
  playbackSettings, rangeFrames, nextFrame, fillOrder, frameBytes, useHalf, evictionOrder, fillPlan, measuredFps, DEFAULT_FPS,
} from './schedule.js';
import { createSourceCache } from './sourceCache.js';
import { createFrameCache } from './frameCache.js';

const MB = 1024 * 1024;

// Most sequences whose in and out points are remembered.
const RANGES_KEPT = 50;

// A frame whose draw has not finished after this long no longer holds back the next one.
const DRAW_TIMEOUT_MS = 2000;

// While paused, the background fill starts once the viewport has drawn nothing for this long.
export const FILL_QUIET_MS = 500;

// Creates the playback controller of the app.
// imageOf(plate) returns the linear image of a plate (host/web/gpu/plate.js plateImage); quietMs is the fill's quiet period (FILL_QUIET_MS).
// The viewport attaches its renderer with attach(renderer, device) and calls draw() for every frame while active is true.
// The sources pane publishes its frame provider as app.frameProvider.
export function createPlayback(app, { imageOf, quietMs = FILL_QUIET_MS }) {
  let settings = playbackSettings(prefs.get('playback', null));
  let renderer = null;
  let device = null;
  let frames = null;
  let sources = null;
  let sequence = null;
  // The rig last set on the renderer, with the layer panel folded in, and its stage keys.
  let liveRig = null;
  let rigKeys = null;
  // The viewport's draft settings for the current frame (null for full quality) and its draft panel settings, for the draft fill.
  let liveQuality = null;
  let draftBase = null;
  // What the renderer currently holds, to switch it only when needed.
  const bound = { emitters: undefined, image: undefined };
  let playing = false;
  let raf = 0;
  let lastAdvance = 0;
  let drawPending = 0;
  const shown = [];
  let lastShownFps = 0;
  let queue = Promise.resolve();
  let fillTimer = 0;
  let filling = false;
  // A fill step asked for while one ran, taken when it ends.
  let fillRequested = false;
  let fillTarget = null;
  // True once the fill found every frame it can hold ready; a capture by the viewport or a change of the range, the settings, or the cache clears it.
  let fillDone = false;
  // Viewport draws begun and not finished, whether the last one was a draft a full quality frame follows, and when the last one ended.
  let drawsRunning = 0;
  let interim = false;
  let lastDrawEnd = 0;
  const listeners = new Set();
  let notifyQueued = false;
  let lastCaptureMs = 0;
  let lastPresentMs = 0;
  let ranges = prefs.get('playback.ranges', {}) || {};
  // The viewport's request for a new frame, set by attach.
  let redraw = null;

  function active() {
    return !!(renderer && sequence && sources && app.sequence === sequence && rigKeys);
  }

  function provider() {
    return app.frameProvider || null;
  }

  // Runs fn after every renderer call queued before it.
  function exclusive(fn) {
    const run = queue.then(fn, fn);
    queue = run.catch(() => {});
    return run;
  }

  function notify() {
    if (notifyQueued) return;
    notifyQueued = true;
    requestAnimationFrame(() => {
      notifyQueued = false;
      for (const fn of listeners) {
        try { fn(); } catch (err) { console.error(err); }
      }
    });
  }

  function save() {
    prefs.set('playback', settings);
  }

  // The in and out points of the current sequence, [inFrame, outFrame], each null when unset.
  function inOut() {
    const r = sequence ? ranges[sequence.name] : null;
    return Array.isArray(r) ? [r[0] ?? null, r[1] ?? null] : [null, null];
  }

  function setInOut(inFrame, outFrame) {
    if (!sequence) return;
    if (inFrame !== null && outFrame !== null && inFrame > outFrame) [inFrame, outFrame] = [outFrame, inFrame];
    const next = { ...ranges };
    delete next[sequence.name];
    if (inFrame !== null || outFrame !== null) next[sequence.name] = [inFrame, outFrame];
    const names = Object.keys(next);
    while (names.length > RANGES_KEPT) delete next[names.shift()];
    ranges = next;
    prefs.set('playback.ranges', ranges);
    fillDone = false;
    notify();
    scheduleFill();
  }

  function range() {
    if (!sequence) return [];
    const [a, b] = inOut();
    const list = rangeFrames(sequence.frames, a, b);
    return list.length ? list : sequence.frames.slice();
  }

  function sourceFps() {
    const p = provider();
    const f = p && p.fps ? p.fps() : null;
    return typeof f === 'number' && f > 0 ? f : null;
  }

  function fps() {
    return settings.fps || sourceFps() || DEFAULT_FPS;
  }

  // The draft settings the fill and playback render with: the viewport's draft settings at full resolution, or null for full quality.
  // At the real quality the fill renders real frames, so they match the viewport's.
  // Cached frames keep the sensor resolution; a draft's render.patternScale and render.ghostScale can still give its pattern and ghost layers other sizes than a full frame's.
  function fillQuality() {
    return qualityAt(fillRank());
  }

  function fillRank() {
    if (settings.fill === 'draft') return QUALITY_DRAFT;
    return liveQuality && liveQuality.quality === 'real' ? QUALITY_REAL : QUALITY_FULL;
  }

  // The draft settings a request of quality rank `rank` draws at: the draft panel settings at full resolution, the viewport's real settings, or null for full quality.
  function qualityAt(rank) {
    if (rank === QUALITY_DRAFT) return { ...(draftBase || {}), mode: 'always', resolution: 1 };
    if (rank === QUALITY_REAL) return liveQuality && liveQuality.quality === 'real' ? liveQuality : { quality: 'real' };
    return null;
  }

  // The request of a frame with sources `source` drawn at draft settings q (null for full quality), with the layer sizes the renderer draws at with q.
  function wantFor(source, q) {
    return {
      keys: frameStageKeys(rigKeys, source),
      quality: qualityRank(q),
      exposure: liveRig.render.exposure,
      minEnergy: liveRig.ghosts.minEnergy,
      sizes: renderer.layerSizes ? renderer.layerSizes(q) : null,
    };
  }

  // The source part of a cached frame: from the source cache, or the entry's own record when the source signature has not changed since it was drawn.
  function sourceOf(f, entry) {
    const s = sources.peek(f);
    if (s) return s;
    const p = provider();
    if (entry && p && entry.sourceSig === p.signature()) return entry.source;
    return null;
  }

  // Highest quality rank the cached frame serves under the current rig and sources: 0 when it serves none.
  function cachedRank(f) {
    if (!rigKeys || !frames) return 0;
    const entry = frames.peek(f);
    if (!entry) return 0;
    const source = sourceOf(f, entry);
    if (!source) return 0;
    for (const rank of [QUALITY_FULL, QUALITY_DRAFT]) {
      if (missingStages(entry.stages, wantFor(source, qualityAt(rank))).size === 0) return rank;
    }
    return 0;
  }

  // True when the cached frame serves a request of quality rank `rank`, at the layer sizes that rank draws at.
  function ready(f, rank) {
    if (!rigKeys || !frames) return false;
    const entry = frames.peek(f);
    const source = entry ? sourceOf(f, entry) : null;
    if (!source) return false;
    return missingStages(entry.stages, wantFor(source, qualityAt(rank))).size === 0;
  }

  // Layout of a cache entry for the renderer's current layer sizes; captureInto sets the draft settings of its capture first, so they are the sizes the capture draws at.
  function layoutFor(source) {
    const stats = renderer.stats;
    const [cols, rows] = stats.layerSize;
    const [gc, gr] = stats.ghostLayerSize;
    const patternSize = (stats.patternLayerSize || stats.layerSize).slice();
    const floatBytes = frameBytes({ cols, rows, ghostCols: gc, ghostRows: gr, patternCols: patternSize[0], patternRows: patternSize[1], plate: !!source.plateId, half: false });
    const half = useHalf(settings.precision, settings.cacheMB * MB, floatBytes, range().length);
    return {
      layerSize: [cols, rows],
      ghostSize: [gc, gr],
      patternSize,
      format: half || !stats.float32Blendable ? 'rgba16float' : 'rgba32float',
      layerFormat: stats.layerFormat,
      plate: !!source.plateId,
    };
  }

  // True when every layer of a layout has a size.
  function layoutSized(layout) {
    return [layout.layerSize, layout.ghostSize, layout.patternSize].every((size) => size[0] > 0 && size[1] > 0);
  }

  // Switches the renderer to frame data `source`; withPlate false keeps the plate the renderer holds, for stages that do not read it.
  function bind(source, withPlate = true) {
    if (bound.emitters !== source.emitters) {
      renderer.setEmitters(source.emitters);
      bound.emitters = source.emitters;
    }
    const image = source.image || null;
    if (withPlate && bound.image !== image) {
      renderer.setPlate(image);
      bound.image = image;
    }
  }

  // Captures the stages of frame f that `want` finds missing, at draft settings q, and records them on its entry with the size each layer is drawn at.
  // The draft settings are set before the entry is laid out, so its textures have the sizes the capture draws at.
  // Only the primary, ghost, and plate stages read the plate, so a starburst or glare capture leaves the renderer's plate as it is.
  // protect is the frames the budget never evicts for this capture, the frame itself and the playhead by default.
  async function captureInto(f, source, q, want, protect = new Set([f, app.frame])) {
    renderer.setDraft(q);
    renderer.setCullHeadroom(settings.cullHeadroom);
    let layout = layoutFor(source);
    // Before the engine has packed its first scene it reports no layer size, so the layout waits for the scene it is drawing.
    if (!layoutSized(layout) && renderer.applied) {
      await renderer.applied();
      layout = layoutFor(source);
    }
    if (!layoutSized(layout)) throw new Error('playback cache: the renderer reports no layer size');
    const entry = frames.ensure(f, layout);
    const missing = missingStages(entry.stages, want);
    if (!missing.size) return entry;
    bind(source, PLATE_STAGES.some((n) => missing.has(n)));
    const t0 = performance.now();
    const result = await renderer.capture(entry.slots, missing, f);
    lastCaptureMs = performance.now() - t0;
    const rank = qualityRank(q);
    const drawn = { layerSize: layout.layerSize, ghostLayerSize: layout.ghostSize, patternLayerSize: layout.patternSize };
    for (const name of missing) {
      entry.stages[name] = { key: want.keys[name], quality: rank, provisional: stageProvisional(name, result), cullExposure: result.cullExposure, size: stageSize(name, drawn) };
    }
    if (missing.has('plate')) entry.plate = result.plate;
    entry.emitters = source.emitters;
    entry.source = { emitterKey: source.emitterKey, plateId: source.plateId, emitters: source.emitters };
    const p = provider();
    entry.sourceSig = p ? p.signature() : '';
    enforceBudget(protect);
    return entry;
  }

  function enforceBudget(protect) {
    const budget = settings.cacheMB * MB;
    const order = fillOrder(range(), app.frame, settings.loop);
    for (const f of evictionOrder(frames.entries, order, budget, protect)) frames.delete(f);
    if (frames.bytes + frames.pooledBytes > budget) frames.drain();
  }

  // Draws the current frame of the sequence; called by the viewport for every frame while active is true.
  // view is {rig, quality, draft, gains, onPhase}: the rig to set on the renderer when it changed (else null), the viewport's draft settings for this frame (null for full), its draft panel settings, the layer panel's view gains, and an optional onPhase(phase) called with "loading" before the frame's sources are read and "rendering" before its stages are captured.
  // view.interim is true for a draft frame that a full quality frame of the same settings follows (the interactive draft mode); the background fill waits for that frame.
  // Resolves to {captured, ms} or null when a newer frame was requested meanwhile.
  async function draw(view) {
    drawsRunning++;
    interim = !!view.interim;
    try {
      const out = await drawFrame(view);
      if (out && out.captured) fillDone = false;
      return out;
    } finally {
      drawsRunning--;
      lastDrawEnd = performance.now();
      scheduleFill();
    }
  }

  // The draft settings frame f is drawn at: the fill's quality while playing, else the viewport's.
  // A paused draft request is drawn at full quality when the frame's cache entry serves full quality, since a capture at draft would replace a better frame.
  function drawQuality(entry, source) {
    if (playing && settings.fill !== 'off') return fillQuality();
    const q = liveQuality;
    if (!playing && q && qualityRank(q) === QUALITY_DRAFT && entry && source && !missingStages(entry.stages, wantFor(source, null)).size) return null;
    return q;
  }

  async function drawFrame(view) {
    const onPhase = view.onPhase || (() => {});
    if (view.rig) {
      await exclusive(() => {
        renderer.setRig(view.rig);
        liveRig = view.rig;
        rigKeys = rigStageKeys(view.rig);
      });
    }
    liveQuality = view.quality ? { ...view.quality, resolution: 1 } : null;
    draftBase = view.draft || draftBase;
    if (!sequence || app.sequence !== sequence) reset();
    if (!active()) return null;
    const f = app.frame;
    sources.setPriority(fillOrder(range(), f, settings.loop));
    // A frame cached under the current sources needs no read; any other frame reads its sources first.
    const cached = frames.peek(f);
    let source = sourceOf(f, cached);
    if (!source || !cached || missingStages(cached.stages, wantFor(source, drawQuality(cached, source))).size) {
      try {
        onPhase('loading');
        source = await sources.get(f);
      } catch (err) {
        drawPending = 0;
        throw err;
      }
    }
    if (app.frame !== f || !active()) return null;
    const out = await exclusive(async () => {
      if (!active()) return null;
      renderer.setViewGains(view.gains);
      let entry = frames.get(f);
      const q = drawQuality(entry, source);
      const want = wantFor(source, q);
      let captured = false;
      const t0 = performance.now();
      if (!entry || missingStages(entry.stages, want).size) {
        // A paused frame cached at a lower quality shows at once, then again at the requested quality, when its layers have the sizes the renderer draws at now.
        const drawing = renderer.stats;
        if (entry && !playing && STAGES.every((n) => entry.stages[n] && entry.stages[n].key === want.keys[n] && sizeMatches(n, entry.stages[n], drawing))) {
          await renderer.present(entry.slots, { emitters: entry.emitters, plate: entry.plate, number: f });
        }
        // A source taken from the entry's own record carries no plate image, so a capture reads the frame's sources first.
        if (!('image' in source)) {
          onPhase('loading');
          source = await sources.get(f);
        }
        onPhase('rendering');
        entry = await captureInto(f, source, q, want);
        captured = true;
      }
      // The entry serves the request at the sizes the renderer draws at with q, so the renderer presents it at q.
      renderer.setDraft(q);
      const t1 = performance.now();
      await renderer.present(entry.slots, { emitters: entry.emitters, plate: entry.plate, number: f });
      lastPresentMs = performance.now() - t1;
      return { captured, ms: performance.now() - t0 };
    });
    drawPending = 0;
    notify();
    return out;
  }

  // Resolves to the linear readback of the current frame (renderer.readback), with the renderer switched to its sources.
  function readback() {
    return exclusive(async () => {
      const s = sources && sources.peek(app.frame);
      if (s) bind(s);
      if (renderer.setFrame) renderer.setFrame(app.frame);
      return renderer.readback();
    });
  }

  // Background fill.

  function scheduleFill(delay = 0) {
    if (fillTimer || settings.fill === 'off') return;
    fillTimer = setTimeout(() => {
      fillTimer = 0;
      fillStep();
    }, delay);
  }

  // Milliseconds the fill waits before its next step, or -1 while it waits for the viewport's next draw.
  // While paused it waits for a viewport draw in progress, for the full quality frame that follows a draft one, and for the quiet period after the last draw; while playing it never waits.
  function fillWait() {
    if (playing) return 0;
    if (drawsRunning || interim) return -1;
    return Math.max(0, quietMs - (performance.now() - lastDrawEnd));
  }

  // Bytes of one frame laid out at draft settings q (null for full quality): the layer sizes the renderer draws at with q, at the precision layoutFor picks.
  function fillFrameBytes(q, order) {
    const stats = renderer.stats;
    const sizes = (renderer.layerSizes && renderer.layerSizes(q)) || stats;
    const [cols, rows] = sizes.layerSize;
    const [gc, gr] = sizes.ghostLayerSize;
    const [pc, pr] = sizes.patternLayerSize || sizes.layerSize;
    const first = sources.peek(order[0]);
    const plate = first ? !!first.plateId : !!app.plate;
    const floatBytes = frameBytes({ cols, rows, ghostCols: gc, ghostRows: gr, patternCols: pc, patternRows: pr, plate, half: false });
    const half = useHalf(settings.precision, settings.cacheMB * MB, floatBytes, order.length) || !stats.float32Blendable;
    return frameBytes({ cols, rows, ghostCols: gc, ghostRows: gr, patternCols: pc, patternRows: pr, plate, half });
  }

  // Renders the first frame of the fill order the cache lacks, within the budget (fillPlan), then schedules the next.
  // The capture protects every frame before its target in the fill order, so the fill evicts only frames later in the order or outside the range.
  async function fillStep() {
    if (filling) {
      fillRequested = true;
      return;
    }
    if (!active()) return;
    const wait = fillWait();
    if (wait < 0) return;
    if (wait > 0) {
      scheduleFill(wait);
      return;
    }
    const order = fillOrder(range(), app.frame, settings.loop);
    sources.setPriority(order);
    sources.prefetch(order, settings.prefetch + 1);
    if (settings.fill === 'off') return;
    filling = true;
    let again = false;
    try {
      const q = fillQuality();
      const rank = qualityRank(q);
      const target = fillPlan(order, {
        ready: (f) => ready(f, rank),
        bytesOf: (f) => frames.peek(f).bytes,
        perFrame: fillFrameBytes(q, order),
        budgetBytes: settings.cacheMB * MB,
      });
      fillTarget = target;
      fillDone = target === null;
      if (target === null) return;
      const protect = new Set(order.slice(0, order.indexOf(target) + 1));
      protect.add(app.frame);
      const source = await sources.get(target);
      if (!active()) return;
      await exclusive(async () => {
        if (!active()) return;
        again = true;
        // A viewport draw that began meanwhile goes first.
        if (fillWait() !== 0) return;
        const want = wantFor(source, q);
        const entry = frames.peek(target);
        const missing = entry ? missingStages(entry.stages, want) : new Set(STAGES);
        if (!missing.size) return;
        const traced = TRACED_STAGES.some((n) => missing.has(n));
        bind(source, PLATE_STAGES.some((n) => missing.has(n)));
        renderer.setDraft(q);
        renderer.setCullHeadroom(settings.cullHeadroom);
        // Field probes matter only to the traced layers.
        if (traced) await renderer.settled();
        await captureInto(target, source, q, want, protect);
        if (device) await device.queue.onSubmittedWorkDone();
      });
    } catch (err) {
      console.error(err);
      app.status(`Playback fill: ${err.message}`, true);
      fillTimer = setTimeout(() => { fillTimer = 0; fillStep(); }, 1000);
    } finally {
      filling = false;
      notify();
    }
    if (again || fillRequested) {
      fillRequested = false;
      scheduleFill(0);
    }
  }

  // Transport.

  function play() {
    if (!active() || playing) return;
    playing = true;
    fillDone = false;
    shown.length = 0;
    lastAdvance = performance.now();
    const r = range();
    if (!r.includes(app.frame)) app.setFrame(r[0]);
    raf = requestAnimationFrame(tick);
    notify();
    scheduleFill();
  }

  function pause() {
    if (!playing) return;
    playing = false;
    cancelAnimationFrame(raf);
    lastShownFps = 0;
    if (sequence && sequence.kind === 'usd') {
      const f = app.frame;
      app.edit((d) => { if (d.sources.usd) d.sources.usd.frame = f; }, 'sources.usd.frame');
    }
    notify();
    // The paused frame is drawn again at the viewport's own quality.
    if (redraw) redraw();
  }

  function tick(now) {
    if (!playing) return;
    raf = requestAnimationFrame(tick);
    if (!active()) {
      pause();
      return;
    }
    if (drawPending && now - drawPending < DRAW_TIMEOUT_MS) return;
    const interval = 1000 / fps();
    if (now - lastAdvance < interval - 2) return;
    const next = nextFrame(range(), app.frame, settings.loop);
    if (next === null) {
      pause();
      return;
    }
    sources.prefetch(fillOrder(range(), next, settings.loop), settings.prefetch + 1);
    if (settings.fill !== 'off' && !ready(next, fillRank())) {
      scheduleFill();
      return;
    }
    lastAdvance = now - lastAdvance > 2 * interval ? now : lastAdvance + interval;
    shown.push(now);
    while (shown.length > 240) shown.shift();
    drawPending = now;
    app.setFrame(next);
  }

  function step(delta) {
    pause();
    app.stepFrame(delta);
  }

  // Moves to the in point (or the first frame) for which -1, the out point (or the last frame) for which 1.
  function jump(which) {
    pause();
    const r = range();
    if (r.length) app.setFrame(which < 0 ? r[0] : r[r.length - 1]);
  }

  // Clears every cache and stops playback; called when the sequence changes.
  function reset() {
    fillDone = false;
    if (playing) {
      playing = false;
      cancelAnimationFrame(raf);
    }
    if (frames) frames.clear();
    if (sources) sources.clear();
    sequence = app.sequence || null;
    bound.emitters = undefined;
    bound.image = undefined;
    const p = provider();
    sources = p ? createSourceCache({ provider: p, imageOf, budgetBytes: settings.sourceMB * MB }) : null;
    notify();
  }

  function set(patch) {
    fillDone = false;
    const before = settings;
    settings = playbackSettings({ ...settings, ...patch });
    save();
    if (sources && settings.sourceMB !== before.sourceMB) sources.setBudget(settings.sourceMB * MB);
    if (frames && settings.precision !== before.precision) frames.clear();
    if (frames && settings.cacheMB !== before.cacheMB) enforceBudget(new Set([app.frame]));
    notify();
    scheduleFill();
  }

  // Drops every cached frame, keeping the sources.
  function flush() {
    fillDone = false;
    exclusive(() => { if (frames) frames.clear(); }).then(() => { notify(); scheduleFill(); });
  }

  app.on((kinds) => {
    if (kinds.has('frame') && app.sequence !== sequence) {
      exclusive(() => reset());
    }
  });

  return {
    // Attaches the viewport's renderer and device; onRedraw asks the viewport for a new frame.
    attach(r, d, onRedraw) {
      renderer = r;
      device = d;
      redraw = onRedraw || null;
      frames = createFrameCache(d);
      reset();
    },
    draw,
    readback,
    play,
    pause,
    toggle() {
      if (playing) pause();
      else play();
    },
    step,
    jump,
    set,
    flush,
    setIn(f) { setInOut(f, inOut()[1]); },
    setOut(f) { setInOut(inOut()[0], f); },
    clearInOut() { setInOut(null, null); },
    on(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    // True while a sequence is open and the renderer is attached: the viewport then draws through draw().
    get active() {
      return !!(renderer && app.sequence && app.frameProvider);
    },
    get playing() {
      return playing;
    },
    // True once the background fill has every frame the cache budget holds ready, and renders nothing until something changes.
    get fillDone() {
      return fillDone;
    },
    get settings() {
      return settings;
    },
    get inOut() {
      return inOut();
    },
    get range() {
      return range();
    },
    get fps() {
      return fps();
    },
    get sourceFps() {
      return sourceFps();
    },
    // Rank each frame of the sequence is cached at (keys.js QUALITY_DRAFT or QUALITY_FULL), 0 when not cached or stale, and whether its sources are loaded.
    frameState(f) {
      const entry = frames ? frames.peek(f) : null;
      return { rank: cachedRank(f), stale: !!entry && cachedRank(f) === 0, sourced: !!(sources && sources.has(f)) };
    },
    // The stages frame f would draw again at the given quality rank, for the transport's tooltip and for checks; null without an entry or its sources.
    missing(f, rank = QUALITY_FULL) {
      const entry = frames ? frames.peek(f) : null;
      const source = entry ? sourceOf(f, entry) : null;
      if (!entry || !source || !rigKeys) return null;
      return [...missingStages(entry.stages, wantFor(source, qualityAt(rank)))];
    },
    get stats() {
      const now = performance.now();
      const effective = playing ? measuredFps(shown, now) : lastShownFps;
      if (playing) lastShownFps = effective;
      return {
        frames: frames ? frames.entries.length : 0,
        bytes: frames ? frames.bytes : 0,
        pooledBytes: frames ? frames.pooledBytes : 0,
        budgetBytes: settings.cacheMB * MB,
        format: frames && frames.entries.length ? frames.entries[frames.entries.length - 1].format : null,
        sourceBytes: sources ? sources.usage.bytes : 0,
        sourceFrames: sources ? sources.usage.frames : 0,
        fps: effective,
        fillTarget: settings.fill === 'off' ? null : fillTarget,
        captureMs: lastCaptureMs,
        presentMs: lastPresentMs,
      };
    },
  };
}
