// The viewport's frame progress (docs/MODULES.md, Frame progress): what is being computed, how far along it is, and whether the image shown is the final frame of the current settings, a draft of it, or stale.
// createFrameProgress() holds the state, describeProgress(state, now) turns it into the label, the tooltip, and the bar, and mountFrameProgress(label, bar, model) keeps two elements showing it.
// Nothing here measures the GPU: a fraction comes from the native engine's report of the parts it submitted (lensed_core::progress), or from the playback cache's count of cached frames.

// Milliseconds a piece of work runs before the label and the bar show it, so a fast frame leaves the label on the last frame's time.
export const SHOW_DELAY_MS = 250;

// Milliseconds between two refreshes of the label and the bar while work is in progress.
export const TICK_MS = 100;

// Short names of the engine stages (engine/lensed-gpu registry Stage::id) as the label shows them.
export const STAGE_NAMES = {
  plate: 'plate',
  depthOfField: 'depth of field',
  lensBlur: 'lens blur',
  primary: 'primary',
  ghosts: 'ghosts',
  starburst: 'starburst',
  glare: 'glare',
  dust: 'contamination',
  edgeScatter: 'edge scatter',
  sensorStage: 'sensor',
  sensorDust: 'sensor dust',
  response: 'response',
};

// What a loading phase reads, as the label shows it.
export const LOAD_NAMES = { plate: 'plate', depth: 'depth layers', frame: 'frame' };

// Creates the state of the indicator.
// Frames are tickets: request() opens one, report() records what its engine reports, and painted(), failed(), canceled(), or dropped() closes it.
// edit() counts an input change; a frame requested before the last edit is stale once painted.
// onChange, when given, is called after every change of the state.
export function createFrameProgress({ now = () => performance.now(), onChange = null } = {}) {
  let edits = 0;
  let nextId = 0;
  // Frames requested and not yet closed, by ticket: the edits counted when requested, the time requested, and the last report.
  const flight = new Map();
  // Reads outside a frame (the plate, the depth layers), by name, with the time each started.
  const loads = new Map();
  // The ticket of the frame shown, the edits counted when it was requested, whether it is a draft that a full frame follows, and its text and tooltip.
  let shownId = -1;
  let shownEdits = -1;
  let shownDraft = false;
  let done = null;
  // The last failure, until a frame is painted.
  let error = null;
  let wasCanceled = false;
  // The background fill of the playback cache: {ready, total} frames of the range, or null.
  let fill = null;

  const changed = () => { if (onChange) onChange(); };

  return {
    // Counts an input change: the frame shown no longer shows the current settings.
    edit() {
      edits++;
      changed();
    },
    // Opens a frame and returns its ticket.
    request() {
      const id = nextId++;
      flight.set(id, { edits, since: now(), report: null });
      changed();
      return id;
    },
    // Records what the engine reports for a frame: {phase, stage, step, done, planned, finished} as lensed_core::progress::Report::to_json gives it.
    report(id, report) {
      const f = flight.get(id);
      if (!f) return;
      f.report = report || null;
      changed();
    },
    // Closes a frame that was painted: text is the label once no work shows, title its tooltip, and draft true when a full quality frame of the same settings follows it.
    // A frame older than the one shown only closes.
    painted(id, { text, title = '', draft = false }) {
      const f = flight.get(id);
      flight.delete(id);
      if (f && id > shownId) {
        shownId = id;
        shownEdits = f.edits;
        shownDraft = !!draft;
        done = { text, title };
        error = null;
        wasCanceled = false;
      }
      changed();
    },
    // Closes a frame that failed; the message stays until a frame is painted.
    failed(id, message) {
      flight.delete(id);
      error = String(message || 'failed');
      changed();
    },
    // Closes a frame whose result will not be shown.
    canceled(id) {
      if (!flight.delete(id)) return;
      wasCanceled = true;
      changed();
    },
    // Closes a frame that a later one replaced, without a change of what is shown.
    dropped(id) {
      if (flight.delete(id)) changed();
    },
    // Starts and ends a read outside a frame, named by a key of LOAD_NAMES.
    loading(name) {
      if (!loads.has(name)) loads.set(name, now());
      changed();
    },
    loaded(name) {
      if (loads.delete(name)) changed();
    },
    // Sets the background fill of the playback cache, {ready, total}, or null when none runs.
    setFill(next) {
      fill = next && next.total > 0 ? { ready: Math.min(next.ready, next.total), total: next.total } : null;
      changed();
    },
    // The open tickets, oldest first.
    get open() {
      return [...flight.keys()];
    },
    get state() {
      // The newest open frame with a report that names a phase, else the oldest open frame.
      let work = null;
      for (const [id, f] of flight) {
        if (f.report && f.report.phase) work = { id, ...f };
        else if (!work) work = { id, ...f };
      }
      const since = Math.min(...[...flight.values()].map((f) => f.since), ...loads.values());
      let shown = 'none';
      if (done) shown = shownDraft ? 'draft' : shownEdits < edits ? 'stale' : 'final';
      return {
        busy: flight.size > 0 || loads.size > 0,
        since: Number.isFinite(since) ? since : null,
        work,
        loads: [...loads.keys()],
        shown,
        done,
        error,
        canceled: wasCanceled,
        fill,
      };
    },
  };
}

// The fraction of a report's planned parts done, or null when it plans none.
export function reportFraction(r) {
  if (!r || !(r.planned > 0)) return null;
  return Math.min(1, Math.max(0, r.done / r.planned));
}

// The label of the work a report describes: "packing", "rendering ghosts 45%", "loading depth layers"; "rendering" for a frame with no report.
export function workLabel(r) {
  if (!r || !r.phase) return 'rendering';
  if (r.phase === 'loading') return `loading ${LOAD_NAMES[r.stage] || r.stage || 'inputs'}`;
  if (r.phase !== 'rendering') return r.phase;
  const parts = ['rendering'];
  if (r.stage) parts.push(STAGE_NAMES[r.stage] || r.stage);
  if (r.step) parts.push(r.step);
  const f = reportFraction(r);
  if (f !== null) parts.push(`${Math.floor(f * 100)}%`);
  return parts.join(' ');
}

// The tooltip sentence of the work a report describes, saying what its fraction counts.
function workTitle(r) {
  if (!r || !r.phase) return 'Rendering the frame; the engine reports no parts for it.';
  if (r.phase === 'loading') return `Reading the ${LOAD_NAMES[r.stage] || r.stage || 'inputs'} of the frame.`;
  if (r.phase === 'packing') return 'Packing the scene on the CPU: field probes, meshes, and the stage tables that changed.';
  if (r.phase === 'uploading') return 'Uploading the packed scene to the GPU engine.';
  if (r.phase === 'finishing') return 'Waiting for the GPU to finish the submitted work and reading the frame back.';
  const name = STAGE_NAMES[r.stage] || r.stage || 'the frame';
  if (!(r.planned > 0)) return `Rendering ${name}${r.step ? `, step ${r.step}` : ''}; this step reports no parts.`;
  const counted = r.finished ? 'finished on the GPU' : 'submitted to the GPU';
  return `Rendering ${name}${r.step ? `, step ${r.step}` : ''}: ${r.done} of ${r.planned} parts ${counted}.`;
}

// What the shown image is, as the tooltip ends.
const SHOWN_TITLES = {
  none: 'No frame is shown yet.',
  final: 'The image shown is the final frame of the current settings.',
  draft: 'The image shown is a draft; the full quality frame follows.',
  stale: 'The image shown is from before the last change.',
};

// Turns the state into what the indicator shows: {label, title, bar, shown}.
// bar is null when no work shows, else {fraction}, null for an indeterminate bar, with fill true when it counts the playback cache's frames in place of the frame's work.
// Work shows once it has run for SHOW_DELAY_MS; until then the label keeps the last frame's text.
export function describeProgress(state, now = performance.now()) {
  const showsWork = state.busy && state.since !== null && now - state.since >= SHOW_DELAY_MS;
  const tag = state.shown === 'draft' ? 'draft' : state.shown === 'stale' ? 'stale' : '';
  if (showsWork) {
    const loadOnly = !state.work && state.loads.length;
    const report = state.work && state.work.report && state.work.report.phase ? state.work.report : null;
    const label = loadOnly ? `loading ${LOAD_NAMES[state.loads[0]] || state.loads[0]}` : workLabel(report);
    const title = loadOnly ? `Reading the ${LOAD_NAMES[state.loads[0]] || state.loads[0]}.` : workTitle(report);
    return {
      label: [tag, label].filter(Boolean).join('  '),
      title: `${title} ${SHOWN_TITLES[state.shown]}`,
      bar: { fraction: loadOnly ? null : reportFraction(report) },
      shown: state.shown,
    };
  }
  if (state.error) return { label: 'failed', title: `The last frame failed: ${state.error}`, bar: null, shown: state.shown };
  if (state.canceled) return { label: 'canceled', title: `The last frame was canceled. ${SHOWN_TITLES[state.shown]}`, bar: null, shown: state.shown };
  const text = state.done ? state.done.text : '';
  const base = state.done && state.done.title ? `${state.done.title}. ` : '';
  if (state.fill && state.fill.ready < state.fill.total) {
    return {
      label: [text, `${state.fill.ready}/${state.fill.total} cached`].filter(Boolean).join('  '),
      title: `${base}The playback cache holds ${state.fill.ready} of the ${state.fill.total} frames of the range; the background fill renders the rest.`,
      bar: { fraction: state.fill.ready / state.fill.total, fill: true },
      shown: state.shown,
    };
  }
  // The frame's own text names its quality; a stale frame says so once no frame is on its way.
  const prefix = !state.busy && state.shown === 'stale' ? 'stale' : '';
  return { label: [prefix, text].filter(Boolean).join('  '), title: `${base}${SHOWN_TITLES[state.shown]}`, bar: null, shown: state.shown };
}

// Keeps `label` (the text) and `bar` (an element holding one child, the fill) showing the model's state, and refreshes them every TICK_MS while work is in progress.
// The bar is always laid out; it shows by its class (busy, indeterminate, and fill for the playback cache's count, drawn in the scrub bar's cached color), so it never moves the layout, and the label carries its text equivalent.
// Returns {update()}, which refreshes them now.
export function mountFrameProgress(label, bar, model, { now = () => performance.now(), tick = true } = {}) {
  const fillEl = bar.firstChild;
  bar.setAttribute('role', 'progressbar');
  bar.setAttribute('aria-valuemin', '0');
  bar.setAttribute('aria-valuemax', '100');
  let timer = 0;
  function update() {
    const state = model.state;
    const d = describeProgress(state, now());
    label.textContent = d.label;
    label.title = d.title;
    label.classList.toggle('stale', d.shown === 'stale' || d.shown === 'draft');
    label.classList.toggle('error', d.label === 'failed');
    const on = d.bar !== null;
    bar.classList.toggle('busy', on);
    bar.classList.toggle('indeterminate', on && d.bar.fraction === null);
    bar.classList.toggle('fill', on && !!d.bar.fill);
    fillEl.style.width = on && d.bar.fraction !== null ? `${(d.bar.fraction * 100).toFixed(1)}%` : '';
    bar.setAttribute('aria-valuetext', d.label);
    if (on && d.bar.fraction !== null) bar.setAttribute('aria-valuenow', String(Math.round(d.bar.fraction * 100)));
    else bar.removeAttribute('aria-valuenow');
    clearTimeout(timer);
    timer = 0;
    if (tick && state.busy) timer = setTimeout(update, TICK_MS);
  }
  update();
  return { update };
}
