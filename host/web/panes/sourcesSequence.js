// Sequence and tracking section of the sources pane (panes/sourcesPane.js): the frame and track rows, the per frame caches, the Track run, and app.frameProvider.
// A USD stage open over a plate sequence is read at the time code of each frame's number; its lights are not tracked.

import { emittersFromLuminance } from '../../../core/sources.js';
import { applyCutoff } from '../../../core/track.js';
import { h, button, iconButton } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';
import { group, props } from '../ui/layout.js';
import { sidecar } from '../io/sidecar.js';
import { baseName } from './sourcesInput.js';
import { SOURCE_MODE_LABELS, modeChoice, plateMode, readsScene } from './sourceChoice.js';

// Share of the Track progress bar given to frame extraction; tracking in the worker fills the rest.
const TRACK_EXTRACT_SHARE = 0.3;

// Adds the Sequence and tracking section to pane, the object the modules of the sources pane share.
export function installSequence(pane, app) {
  Object.assign(pane, { showSequenceRows, startSequence, openBrowserSequence, refreshSequence, useTrack, loadFrame, syncTrack });

  // Frame and track rows, shown for a sequence: stepping, the frame number, and the tracking settings (sources.track).
  const frameField = scrub({
    value: 0, integer: true, step: 0.2, digits: 0, doc: 'src.sequence.frame',
    onChange: (v) => app.setFrame(v),
  });
  const frameRange = h('span', { class: 'num dim', style: { whiteSpace: 'nowrap' } });
  const trackOn = h('input', {
    type: 'checkbox', disabled: true, doc: 'sources.track.enabled',
    onchange: (e) => app.edit((d) => { d.sources.track.enabled = e.target.checked; }, 'sources.track.enabled'),
  });
  const trackField = (key, opts) => scrub({
    value: app.doc.sources.track[key], ...opts,
    onChange: (v) => app.edit((d) => { d.sources.track[key] = v; }, 'sources.track.' + key),
  });
  const matchField = trackField('matchRadiusDeg', { doc: 'sources.track.matchRadiusDeg', log: true, digits: 3, min: 1e-3, max: 90 });
  const carryField = trackField('maxCarryFrames', { doc: 'sources.track.maxCarryFrames', integer: true, step: 0.5, min: 0, max: 100000 });
  const fadeField = trackField('fadeStartFrames', { doc: 'sources.track.fadeStartFrames', integer: true, step: 0.5, min: 0, max: 100000 });
  const trackFlag = (key, doc) => h('input', {
    type: 'checkbox', doc,
    onchange: (e) => app.edit((d) => { d.sources.track[key] = e.target.checked; }, 'sources.track.' + key),
  });
  const motionOn = trackFlag('cameraMotion', 'sources.track.cameraMotion');
  const backwardOn = trackFlag('backward', 'sources.track.backward');
  const dampingField = trackField('damping', { doc: 'sources.track.damping', step: 0.002, digits: 3, min: 0, max: 1 });
  const frameRow = h('div', { class: 'row hidden' },
    iconButton('first', '', () => app.setFrame(app.sequence?.frames[0]), { doc: 'src.sequence.first' }),
    iconButton('prev', '', () => app.stepFrame(-1), { doc: 'src.sequence.prev' }),
    frameField.el,
    iconButton('next', '', () => app.stepFrame(1), { doc: 'src.sequence.next' }),
    iconButton('last', '', () => app.setFrame(app.sequence?.frames.at(-1)), { doc: 'src.sequence.last' }),
    frameRange);
  const trackRow = h('div', { class: 'hidden' }, props([
    ['track out of frame', trackOn],
    ['match (deg)', matchField.el],
    ['max carry (frames)', carryField.el],
    ['fade after (frames)', fadeField.el],
    ['damping', dampingField.el],
    ['camera motion', motionOn],
    ['backward', backwardOn],
  ]));
  const trackButton = button('Track', () => runTrack(), { class: 'btn', doc: 'src.sequence.track' });
  const trackProgress = h('progress', { max: 1, value: 0, class: 'track-progress hidden' });
  const trackState = h('span', { class: 'dim', style: { whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', minWidth: '0' } }, 'not tracked');
  const trackRunRow = h('div', { class: 'row hidden' }, trackButton, trackProgress, trackState);
  const sequenceGroup = group('src.sequence', 'Sequence and tracking');
  sequenceGroup.body.append(h('div', { class: 'sources-rows' }, frameRow, trackRunRow), trackRow);
  sequenceGroup.el.classList.add('hidden');
  // Per frame caches of a sequence: raw extracted emitters, tracked emitters, each valid for one signature.
  // plates holds the plate object of each frame read, so a frame's linear image is read once (host/web/gpu/plate.js caches it per plate object); the playback source cache releases them.
  // pending holds raw extractions in flight, so concurrent reads of a frame share one sidecar call.
  // stage holds the lights of a USD stage open over a plate sequence, read at the time code of the frame number, valid for stageSig, with stagePending its reads in flight.
  const seqCache = { raw: new Map(), rawSig: '', tracked: new Map(), trackSig: '', plate: null, token: 0, plates: new Map(), pending: new Map(), stage: new Map(), stageSig: '', stagePending: new Map() };

  function showSequenceRows(on) {
    frameRow.classList.toggle('hidden', !on);
    trackRow.classList.toggle('hidden', !on);
    trackRunRow.classList.toggle('hidden', !on);
    sequenceGroup.el.classList.toggle('hidden', !on);
  }

  // Starts a sequence: {kind, name, frames, files (browser) or pattern (exr)}, at `at` or its first frame.
  function startSequence(seq, at) {
    seqCache.raw.clear();
    seqCache.tracked.clear();
    seqCache.trackGen = (seqCache.trackGen || 0) + 1;
    seqCache.trackedReady = false;
    syncTrackButton();
    seqCache.plates.clear();
    seqCache.pending.clear();
    seqCache.stage.clear();
    seqCache.stagePending.clear();
    const extractSig = pane.extractionSignature() + pane.exrSignature();
    seqCache.rawSig = extractSig + pane.lensSignature(app.rig);
    seqCache.trackSig = extractSig + trackSignature();
    seqCache.stageSig = stageSignature();
    seqCache.plate = null;
    // A USD stage's own sequence is named by the stage (pane.stage).
    if (seq.kind === 'usd') pane.labelInputs('');
    else pane.labelInputs(seq.name, seq.pattern || seq.name);
    showSequenceRows(true);
    frameRange.textContent = `${seq.frames[0]} to ${seq.frames.at(-1)}, ${seq.frames.length} frames`;
    app.setSequence(seq, at);
  }

  function openBrowserSequence(group) {
    pane.note('');
    pane.exr.info = null;
    pane.chanRow.classList.add('hidden');
    pane.videoOptsRow.classList.add('hidden');
    app.setPlate(null);
    startSequence({ kind: 'browser', name: group.name, frames: group.frames, files: group.files });
    app.status(`Opened sequence ${group.name}, ${group.frames.length} frames`);
  }

  // The sensor fields the tracker's field reach also reads, beyond sensorFormat: its resolved z position, the lens's back focal distance for the rig's focus distance.
  function sensorGeometry(r) {
    const { width, height, cols, rows, z, focusDistanceMm } = r.sensor;
    return [width, height, cols, rows, z, focusDistanceMm];
  }

  // Everything a Track run needs besides the raw emitters: the matching and carrying settings.
  // The lens, iris, and which paths are drawn are left out: the worker tracks every carried source regardless of them (host/web/trackWorker.js runs with options.cutoff false), so changing them does not discard the run.
  // A source's direction, velocity, radiance, size, and carried state describe the scene, not the glass; cutoffSignature below covers what a rig change does affect, the live field reach of a carried source.
  function trackSignature() {
    const { enabled, ...track } = app.rig.sources.track;
    return JSON.stringify(track);
  }

  // Everything a stage's lights depend on: the open stage, the rig's sources (sources.usd among them), the sensor, the camera, and the lens, whose entrance pupil the emitters are moved to.
  function stageSignature() {
    return JSON.stringify([pane.stage?.path ?? null]) + pane.extractionSignature() + pane.lensSignature(app.rig);
  }

  // Fields core/track.js applyCutoff reads besides a carried emitter's own direction: the lens, the iris, and which paths are drawn.
  // Included in frameProvider.signature() so the playback cache (host/web/play/sourceCache.js) reloads a frame when one of them changes the carried sources it shows, even though the tracked run itself (trackSignature) did not change.
  function cutoffSignature() {
    const r = app.rig;
    const surfaces = r.lens.surfaces.map(({ coating, ...rest }) => rest);
    const drawn = Object.entries(r.ghosts.overrides || {}).filter(([, o]) => o && o.enabled === false).map(([id]) => id).sort();
    return JSON.stringify([surfaces, sensorGeometry(r), r.iris.fNumber, r.render.primary, r.render.ghosts, r.ghosts.maxReflections, drawn]);
  }

  // Sequences.

  // Clears the per frame caches whose signature changed and reloads the current frame's emitters.
  // trackSig does not include the lens (lensSignature): a rig, iris, or ghost change reloads the frame (its carried sources are re-evaluated, trackedAt applyCutoff) without discarding the tracked cache itself.
  function refreshSequence() {
    const extractSig = pane.extractionSignature() + pane.exrSignature();
    const rawSig = extractSig + pane.lensSignature(app.rig);
    const trackSig = extractSig + trackSignature();
    let changed = false;
    if (rawSig !== seqCache.rawSig) {
      seqCache.raw.clear();
      seqCache.rawSig = rawSig;
      changed = true;
    }
    if (trackSig !== seqCache.trackSig) {
      seqCache.tracked.clear();
      seqCache.trackGen = (seqCache.trackGen || 0) + 1;
      seqCache.trackedReady = false;
      syncTrackButton();
      seqCache.trackSig = trackSig;
      changed = true;
    }
    const stageSig = stageSignature();
    if (stageSig !== seqCache.stageSig) {
      seqCache.stage.clear();
      seqCache.stageSig = stageSig;
      changed = true;
    }
    if (changed) loadFrame();
  }

  // The plate of one frame: decoded in the browser, or a sidecar preview for an EXR.
  async function framePlate(seq, f) {
    if (seqCache.plate?.frame === f && seqCache.plate.sequence === seq) return seqCache.plate;
    const kept = seqCache.plates.get(f);
    if (kept && kept.sequence === seq) {
      seqCache.plate = kept;
      return kept;
    }
    let plate;
    if (seq.kind === 'usd') {
      return null;
    } else if (seq.kind === 'browser') {
      const file = seq.files.get(f);
      const image = await pane.decodeBrowserFile(file);
      plate = { name: file.name, kind: 'browser', frame: f, sequence: seq, ...image };
    } else {
      plate = { name: baseName(seq.pattern), kind: 'exr', path: seq.pattern, frame: f, sequence: seq, width: seq.width, height: seq.height, display: null, colorspace: pane.colorspaceOf(pane.exr.info), inputSpace: pane.exr.inputSpace, video: !!seq.video };
    }
    seqCache.plate = plate;
    seqCache.plates.set(f, plate);
    return plate;
  }

  // Raw emitters of one frame, extracted once per signature.
  // `shown` marks a read for the frame on screen (loadFrame), which a later frame supersedes; any other read is kept (queueStageRead).
  function rawAt(seq, f, shown = false) {
    if (seqCache.raw.has(f)) return Promise.resolve(seqCache.raw.get(f));
    const sig = seqCache.rawSig;
    let p = seqCache.pending.get(f);
    if (p && !shown && seq.kind === 'usd') keepStageRead(seq.path, f, sig);
    if (!p) {
      p = extractFrame(seq, f, shown).then((list) => {
        if (seqCache.rawSig === sig && app.sequence === seq) seqCache.raw.set(f, list);
        return list;
      }).finally(() => {
        if (seqCache.pending.get(f) === p) seqCache.pending.delete(f);
      });
      seqCache.pending.set(f, p);
    }
    return p;
  }

  // The sources of one frame: a USD sequence's lights at time code f, or the plate's sources in the mode the Sources choice reads the plate in (plateMode), none when it reads no plate.
  async function extractFrame(seq, f, shown = false) {
    let list;
    const mode = plateMode(app.rig.sources.mode);
    if (seq.kind === 'usd') {
      list = await queueStageRead(seq.path, f, seqCache.rawSig, shown);
    } else if (!mode) {
      list = [];
    } else if (seq.kind === 'browser') {
      if (mode !== 'luminance') {
        pane.note(`Sources is ${SOURCE_MODE_LABELS[app.rig.sources.mode]}. A browser decoded sequence extracts its sources from luminance only.`);
        list = [];
      } else {
        const image = seqCache.plate?.frame === f ? seqCache.plate : await pane.decodeBrowserFile(seq.files.get(f));
        list = emittersFromLuminance({ width: image.width, height: image.height, data: image.data }, app.rig);
      }
    } else {
      list = (await pane.exrEmitters(f)).emitters || [];
    }
    return pane.withInFrame(list);
  }

  // The emitters of the lights of the stage at path at time code `time`, with the rig's camera prim and light choices (sources.usd).
  async function stageEmitters(path, time) {
    const { camera, lights, includeDome } = pane.usdSettings();
    const res = await sidecar.usdEmitters(path, app.rig, camera, { lights, includeDome, time });
    return res.emitters || [];
  }

  // Stage reads of the sequence go to the sidecar one at a time, so the read of the frame on screen never shares the sidecar with a playback fill read.
  // A request for a frame already queued or in flight under the same signature joins it.
  // The next read is the frame on screen when it is queued, else the oldest; a queued read only the screen asked for, of a frame no longer shown, or one of an older signature, is dropped and rejects as superseded.
  const stageQueue = [];
  let stageRunning = null;

  function stageReadCurrent(e) {
    return e.sig === seqCache.rawSig || e.sig === seqCache.stageSig;
  }

  function findStageRead(key) {
    return stageRunning?.key === key ? stageRunning : stageQueue.find((e) => e.key === key);
  }

  // The emitters of the stage at path at time code `time`, read through the queue under signature `sig`; `shown` as in rawAt.
  function queueStageRead(path, time, sig, shown = false) {
    const key = JSON.stringify([sig, path, time]);
    const same = findStageRead(key);
    if (same) {
      if (!shown) same.keep = true;
      return same.promise;
    }
    const e = { key, path, time, sig, keep: !shown };
    e.promise = new Promise((resolve, reject) => { e.resolve = resolve; e.reject = reject; });
    stageQueue.push(e);
    pumpStageReads();
    return e.promise;
  }

  // Marks a queued or running read as wanted by a caller other than the screen, so a frame change does not drop it.
  function keepStageRead(path, time, sig) {
    const same = findStageRead(JSON.stringify([sig, path, time]));
    if (same) same.keep = true;
  }

  function pumpStageReads() {
    if (stageRunning) return;
    for (let i = stageQueue.length - 1; i >= 0; i--) {
      const e = stageQueue[i];
      if (stageReadCurrent(e) && (e.keep || e.time === app.frame)) continue;
      stageQueue.splice(i, 1);
      const err = new Error(`the stage read of frame ${e.time} was superseded`);
      err.superseded = true;
      e.reject(err);
    }
    if (!stageQueue.length) return;
    const shown = stageQueue.findIndex((e) => e.time === app.frame);
    const [e] = stageQueue.splice(shown < 0 ? 0 : shown, 1);
    stageRunning = e;
    if (e.time === app.frame) app.status(`Frame ${e.time}: reading the stage lights${app.rig.sources.usd?.occlusion !== false ? ' with occlusion' : ''}`, false, 'extract');
    stageEmitters(e.path, e.time).then(e.resolve, e.reject).finally(() => {
      stageRunning = null;
      pumpStageReads();
    });
  }

  // The lights of the stage open over a plate sequence at frame f, read at time code f, once per stageSignature; none when no stage is open or the Sources choice reads no stage.
  // A time code the stage has no sample at is read as usd-core reads it: interpolated between samples, or held at the nearest one.
  function stageAt(seq, f, shown = false) {
    if (seq.kind === 'usd' || !pane.stage || !readsScene(modeChoice(app.rig.sources.mode))) return Promise.resolve([]);
    if (seqCache.stage.has(f)) return Promise.resolve(seqCache.stage.get(f));
    const sig = seqCache.stageSig;
    let p = seqCache.stagePending.get(f);
    if (p && !shown) keepStageRead(pane.stage.path, f, sig);
    if (!p) {
      p = queueStageRead(pane.stage.path, f, sig, shown).then((list) => {
        const kept = pane.withInFrame(list);
        if (seqCache.stageSig === sig && app.sequence === seq) seqCache.stage.set(f, kept);
        return kept;
      }).finally(() => {
        if (seqCache.stagePending.get(f) === p) seqCache.stagePending.delete(f);
      });
      seqCache.stagePending.set(f, p);
    }
    return p;
  }

  // The plate's sources and the stage's lights of frame f, {plate, stage}: a USD sequence's frame is all stage, a plate sequence's frame has its raw or tracked sources and the lights of a stage open over it.
  async function sourcesAt(seq, f, shown = false) {
    if (seq.kind === 'usd') return { plate: [], stage: await rawAt(seq, f, shown) };
    const [plate, stage] = await Promise.all([useTrack() ? trackedAt(seq, f) : rawAt(seq, f), stageAt(seq, f, shown)]);
    return { plate, stage };
  }

  // Whether the current frame's emitters are the tracked ones: sources.track.enabled, and a Track run for the current sequence and settings.
  function useTrack() {
    return !!app.rig.sources.track.enabled && !!seqCache.trackedReady;
  }

  // Tracked emitters of one frame from the last Track run, or the frame's raw emitters when it has none.
  // The run keeps every carried source regardless of the lens (host/web/trackWorker.js), so applyCutoff (core/track.js) is reapplied here for the rig that is active now.
  // A rig, iris, or ghost edit since the Track run changes what this returns without discarding or redoing the run: a carried source dropped by one lens resumes when a wider one reaches it again.
  async function trackedAt(seq, f) {
    const list = seqCache.tracked.get(f);
    return list ? applyCutoff(list, app.rig) : rawAt(seq, f);
  }

  // Track button: extracts every frame (cached per signature) with a progress bar, runs trackSequence over the whole sequence (core/track.js), keeps the result for the current settings, and turns sources.track.enabled on.
  // Pressing it while it runs cancels it; a tracking or extraction edit discards the result, and the button must be pressed again.
  // Tracking runs in host/web/trackWorker.js, so the page stays responsive; cancelling terminates the worker.
  let trackRun = null;
  async function runTrack() {
    const seq = app.sequence;
    if (!seq) return;
    if (trackRun) {
      trackRun.cancelled = true;
      if (trackRun.cancel) trackRun.cancel();
      return;
    }
    const run = { cancelled: false, gen: seqCache.trackGen || 0 };
    trackRun = run;
    trackButton.textContent = 'Cancel';
    trackProgress.classList.remove('hidden');
    const frames = seq.frames.slice();
    const raws = [];
    const t0 = performance.now();
    try {
      for (let k = 0; k < frames.length; k++) {
        if (run.cancelled || app.sequence !== seq) throw new Error('cancelled');
        trackState.textContent = `extracting frame ${frames[k]} (${k + 1} of ${frames.length})`;
        trackProgress.value = (TRACK_EXTRACT_SHARE * k) / frames.length;
        raws.push(await rawAt(seq, frames[k]));
      }
      trackState.textContent = `tracking ${frames.length} frames`;
      trackProgress.value = TRACK_EXTRACT_SHARE;
      if (run.cancelled || app.sequence !== seq) throw new Error('cancelled');
      // The run always tracks with carrying on: sources.track.enabled only chooses whether its result is used, and is not part of trackSignature.
      const rig = structuredClone(app.rig);
      rig.sources.track.enabled = true;
      const lists = await trackInWorker(run, frames, raws, rig, (k, n) => {
        trackProgress.value = TRACK_EXTRACT_SHARE + ((1 - TRACK_EXTRACT_SHARE) * k) / n;
        const pass = k <= n / 2 || !app.rig.sources.track.backward ? 'forward' : 'backward';
        trackState.textContent = `tracking ${frames.length} frames, ${pass} pass`;
      });
      if (run.gen !== (seqCache.trackGen || 0)) throw new Error('settings changed while tracking; press Track again');
      seqCache.tracked.clear();
      frames.forEach((g, k) => seqCache.tracked.set(g, lists[k]));
      seqCache.trackedReady = true;
      seqCache.trackSummary = summarizeTracks(lists, (performance.now() - t0) / 1000);
      trackProgress.value = 1;
      if (!app.rig.sources.track.enabled) app.edit((d) => { d.sources.track.enabled = true; }, 'sources.track.enabled');
      else loadFrame();
    } catch (err) {
      if (err.message !== 'cancelled') app.status(`Track: ${err.message}`, true);
    } finally {
      trackRun = null;
      trackButton.textContent = 'Track';
      trackProgress.classList.add('hidden');
      syncTrackButton();
      pane.draw();
    }
  }

  // Runs trackSequence in host/web/trackWorker.js and resolves with its lists; run.cancel terminates the worker and rejects with "cancelled".
  // The worker is kept between runs, so core/track.js keeps its field tables (the slow part, about 30 s for a 2x anamorphic lens) for the same lens and sensor; a cancel or an error starts a new one next time.
  // onProgress(k, n) follows trackSequence's own progress over both passes.
  let trackWorker = null;
  let trackRunId = 0;
  function trackInWorker(run, frames, raws, rig, onProgress) {
    return new Promise((resolve, reject) => {
      if (!trackWorker) trackWorker = new Worker(new URL('../trackWorker.js', import.meta.url), { type: 'module' });
      const worker = trackWorker;
      const id = ++trackRunId;
      const drop = () => {
        worker.terminate();
        if (trackWorker === worker) trackWorker = null;
      };
      const finish = () => { worker.onmessage = null; worker.onerror = null; run.cancel = null; };
      run.cancel = () => { finish(); drop(); reject(new Error('cancelled')); };
      worker.onmessage = (event) => {
        const m = event.data;
        if (m.id !== id) return;
        if (m.type === 'progress') onProgress(m.k, m.n);
        else if (m.type === 'done') { finish(); resolve(m.lists); }
        else if (m.type === 'error') { finish(); drop(); reject(new Error(m.message)); }
      };
      worker.onerror = (event) => { finish(); drop(); reject(new Error(event.message || 'track worker failed')); };
      worker.postMessage({ type: 'track', id, frames, raws, rig });
    });
  }

  // One line describing a Track run: tracks, frames, carried sources, and time.
  function summarizeTracks(lists, seconds) {
    const ids = new Set();
    let forward = 0;
    let backward = 0;
    for (const list of lists) {
      for (const e of list) {
        ids.add(e.trackId);
        if (e.carriedBackward) backward++;
        else if (e.carried) forward++;
      }
    }
    return `${ids.size} tracks over ${lists.length} frames, ${forward} carried forward, ${backward} back (${seconds.toFixed(1)} s)`;
  }

  // Enables the checkbox only when a Track run matches the current settings, and states why when it does not.
  function syncTrackButton() {
    const ready = !!seqCache.trackedReady;
    trackOn.disabled = !ready;
    if (trackRun) return;
    if (ready) trackState.textContent = seqCache.trackSummary || 'tracked';
    else if (app.rig?.sources.track.enabled) trackState.textContent = 'not tracked for these settings: press Track';
    else trackState.textContent = 'not tracked';
  }

  // Whether frame f's sources need a stage read the caches do not hold: a USD sequence's frame, or the lights of a stage open over a plate sequence.
  function needsStageRead(seq, f) {
    if (seq.kind === 'usd') return !seqCache.raw.has(f);
    return !!pane.stage && readsScene(modeChoice(app.rig.sources.mode)) && !seqCache.stage.has(f);
  }

  // Loads the current frame of the sequence: its plate, then its emitters, tracked when sources.track.enabled is set.
  async function loadFrame() {
    const seq = app.sequence;
    if (!seq) return;
    const f = app.frame;
    const token = ++seqCache.token;
    frameField.set(f);
    if (seq.kind === 'usd') pane.usdFrameField.set(f);
    try {
      const plate = await framePlate(seq, f);
      if (token !== seqCache.token) return;
      if (app.plate !== plate) {
        app.setPlate(plate);
        // The display preview is read when playback is not running, so playback reads only what the renderer needs.
        if (plate && seq.kind === 'exr' && !plate.display && !app.playback?.playing) pane.loadExrPreview(f);
      }
      if (needsStageRead(seq, f) && stageRunning && stageRunning.time !== f) app.status(`Frame ${f}: waiting for the stage read of frame ${stageRunning.time}`, false, 'extract');
      const t0 = performance.now();
      const { plate: list, stage } = await sourcesAt(seq, f, true);
      if (token !== seqCache.token || !list) return;
      pane.setFrameEmitters(list, stage);
      const carried = list.filter((e) => e.carried).length;
      const lights = seq.kind !== 'usd' && stage.length ? `, ${stage.length} stage lights` : '';
      app.status(`Frame ${f}: ${seq.kind === 'usd' ? stage.length : list.length} emitters${carried ? `, ${carried} carried` : ''}${lights} (${(performance.now() - t0).toFixed(0)} ms)`, false, 'extract');
    } catch (err) {
      if (token !== seqCache.token || err.superseded) return;
      app.status(`Frame ${f}: ${err.message}`, true, 'extract');
    }
  }

  // Per frame provider for the playback caches (host/web/play/sourceCache.js): frame f's plate and emitters, read without changing the current frame.
  // Emitter reads are serialized, since tracking walks forward through the frames before f and shares seqCache with loadFrame.
  // emittersAt(f) is what the app emits at frame f: the sources of the Sources choice, the frame's extracted or tracked plate sources and the lights of the open stage at time code f, when they are on, with the manual source when it is on (emittedFor).
  // signature() changes whenever an extraction, tracking, or emission setting changes the emitters of any frame; while tracked, that includes cutoffSignature, since trackedAt reapplies the field reach of the current rig on every read.
  let providerQueue = Promise.resolve();
  const frameProvider = {
    signature() {
      return (useTrack() ? seqCache.trackSig + ':tracked:' + cutoffSignature() : seqCache.rawSig) + pane.emissionSignature();
    },
    fps() {
      return app.sequence?.fps ?? null;
    },
    async plateAt(f) {
      const seq = app.sequence;
      return seq ? framePlate(seq, f) : null;
    },
    // A read queued under a signature that changed before its turn returns nothing without asking the sidecar: the playback cache drops what it made under the old signature.
    emittersAt(f) {
      const seq = app.sequence;
      const sig = frameProvider.signature();
      const run = providerQueue.then(async () => {
        if (!seq || app.sequence !== seq || frameProvider.signature() !== sig) return [];
        const { plate, stage } = await sourcesAt(seq, f);
        return plate ? pane.withInFrame(pane.emittedFor(plate, stage)) : [];
      });
      providerQueue = run.catch(() => {});
      return run;
    },
    release(f) {
      const plate = seqCache.plates.get(f);
      if (plate && plate !== app.plate) seqCache.plates.delete(f);
    },
  };
  app.frameProvider = frameProvider;

  function syncTrack() {
    const t = app.doc.sources?.track;
    if (!t) return;
    trackOn.checked = !!t.enabled && !!seqCache.trackedReady;
    syncTrackButton();
    matchField.set(t.matchRadiusDeg);
    carryField.set(t.maxCarryFrames);
    fadeField.set(t.fadeStartFrames);
    dampingField.set(t.damping);
    motionOn.checked = !!t.cameraMotion;
    backwardOn.checked = !!t.backward;
  }

  Object.assign(pane, { trackRow, sequenceGroup, seqCache });
}
