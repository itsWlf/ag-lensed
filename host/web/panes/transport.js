// Transport bar of the viewport for a frame sequence: play, pause, step, in and out points, loop, frame rate, and a scrub bar that shows the cache.
// The scrub bar draws each frame cached at full quality in green, at draft quality in dark green, cached under settings that have since changed in brown, and a blue line under each frame whose sources are loaded.
// Keys while the viewport or the sources pane has focus: space plays and pauses, Home and End go to the in and out points; the arrow keys step (app.js).
// The Playback panel edits the view settings of host/web/play/controller.js, saved under lensed.playback, and shows the cache memory in use.

import { h, button, iconButton, setIcon, select } from '../ui/dom.js';
import { FILL_MODES, PRECISIONS } from '../play/schedule.js';
import { QUALITY_FULL, QUALITY_DRAFT } from '../play/keys.js';

const MB = 1024 * 1024;

// Scrub bar colors, by frame state.
const COLORS = { full: '#5f9e4f', draft: '#3b6532', stale: '#6b5528', sourced: '#4a7fb0', outside: 'rgba(0, 0, 0, 0.45)' };

// Creates the bar for the viewport pane, the scrub bar over a row of controls, and returns {el, paint}.
export function createTransport(app, playback) {
  const playBtn = iconButton('play', '', () => playback.toggle(), { doc: 'transport.play' });
  const loopBtn = iconButton('loop', '', () => playback.set({ loop: !playback.settings.loop }), { doc: 'transport.loop' });
  const frameText = h('span', { class: 'num tp-frame', title: 'Current frame' });
  const canvas = h('canvas', { class: 'tp-scrub', title: 'Scrub bar; green: cached at full quality, dark green: at draft quality, brown: under changed settings, blue line: sources loaded' });
  const fpsField = h('input', { type: 'number', class: 'num', min: 1, max: 1000, step: 1, style: { width: '52px' }, doc: 'transport.fps' });
  const fpsSource = h('span', { class: 'num dim', title: 'Frame rate of the source' });
  const effText = h('span', { class: 'num tp-eff', title: 'Effective playback frame rate over the last second' });
  const memText = h('span', { class: 'num dim tp-mem', title: 'GPU memory of cached frames over the cache budget, and cached frames' });
  const settingsBtn = iconButton('settings', '', () => {}, { doc: 'transport.settings' });
  const controls = h('div', { class: 'tp-row' },
    iconButton('first', '', () => playback.jump(-1), { doc: 'transport.first' }),
    iconButton('prev', '', () => playback.step(-1), { doc: 'transport.prev' }),
    playBtn,
    iconButton('next', '', () => playback.step(1), { doc: 'transport.next' }),
    iconButton('last', '', () => playback.jump(1), { doc: 'transport.last' }),
    loopBtn,
    frameText,
    h('span', { class: 'grow' }),
    iconButton('markIn', '', () => playback.setIn(app.frame), { doc: 'transport.markIn' }),
    iconButton('markOut', '', () => playback.setOut(app.frame), { doc: 'transport.markOut' }),
    iconButton('clear', '', () => playback.clearInOut(), { doc: 'transport.clearInOut' }),
    h('span', { class: 'label' }, 'fps'), fpsField, fpsSource,
    effText,
    memText,
    settingsBtn,
  );
  const el = h('div', { class: 'transport hidden' }, canvas, controls);

  fpsField.addEventListener('change', () => {
    const v = Number(fpsField.value);
    playback.set({ fps: fpsField.value === '' || !(v > 0) ? null : v });
  });

  const panel = createSettingsPanel(settingsBtn, playback);

  // Scrubbing: a press pauses and moves to the frame under the pointer, and a drag follows it.
  canvas.addEventListener('pointerdown', (e) => {
    if (!app.sequence) return;
    e.preventDefault();
    canvas.setPointerCapture(e.pointerId);
    playback.pause();
    const move = (ev) => {
      const f = frameAt(ev.clientX);
      if (f !== null) app.setFrame(f);
    };
    move(e);
    const up = () => {
      canvas.removeEventListener('pointermove', move);
      canvas.removeEventListener('pointerup', up);
      canvas.removeEventListener('pointercancel', up);
    };
    canvas.addEventListener('pointermove', move);
    canvas.addEventListener('pointerup', up);
    canvas.addEventListener('pointercancel', up);
  });

  function frameAt(clientX) {
    const frames = app.sequence ? app.sequence.frames : [];
    if (!frames.length) return null;
    const r = canvas.getBoundingClientRect();
    const i = Math.floor(((clientX - r.left) / Math.max(1, r.width)) * frames.length);
    return frames[Math.max(0, Math.min(frames.length - 1, i))];
  }

  function paint() {
    const seq = app.sequence;
    el.classList.toggle('hidden', !seq || !playback.active);
    if (!seq || !playback.active) return;
    const s = playback.settings;
    setIcon(playBtn, playback.playing ? 'pause' : 'play');
    playBtn.classList.toggle('on', playback.playing);
    loopBtn.classList.toggle('on', s.loop);
    frameText.textContent = String(app.frame);
    if (document.activeElement !== fpsField) fpsField.value = s.fps ?? '';
    fpsField.placeholder = String(playback.fps);
    const src = playback.sourceFps;
    fpsSource.textContent = src ? `src ${+src.toFixed(3)}` : 'src none';
    const st = playback.stats;
    effText.textContent = playback.playing || st.fps ? `${st.fps.toFixed(1)} fps` : '';
    memText.textContent = `${Math.round(st.bytes / MB)} / ${Math.round(st.budgetBytes / MB)} MB, ${st.frames} fr${st.format ? (st.format === 'rgba16float' ? ' half' : ' float') : ''}`;
    panel.refresh(st);

    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
    const hgt = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width !== w || canvas.height !== hgt) {
      canvas.width = w;
      canvas.height = hgt;
    }
    const ctx = canvas.getContext('2d');
    const css = getComputedStyle(document.documentElement);
    ctx.fillStyle = css.getPropertyValue('--bg0').trim() || '#161616';
    ctx.fillRect(0, 0, w, hgt);
    const frames = seq.frames;
    const n = frames.length;
    const cell = w / n;
    const [inF, outF] = playback.inOut;
    const sourcedH = Math.max(2, Math.round(3 * dpr));
    for (let i = 0; i < n; i++) {
      const f = frames[i];
      const state = playback.frameState(f);
      const x0 = Math.floor(i * cell);
      const x1 = Math.max(x0 + 1, Math.floor((i + 1) * cell));
      const color = state.rank === QUALITY_FULL ? COLORS.full : state.rank === QUALITY_DRAFT ? COLORS.draft : state.stale ? COLORS.stale : null;
      if (color) {
        ctx.fillStyle = color;
        ctx.fillRect(x0, 0, x1 - x0, hgt - sourcedH);
      }
      if (state.sourced) {
        ctx.fillStyle = COLORS.sourced;
        ctx.fillRect(x0, hgt - sourcedH, x1 - x0, sourcedH);
      }
    }
    ctx.fillStyle = COLORS.outside;
    if (inF !== null) {
      const i = frames.findIndex((f) => f >= inF);
      ctx.fillRect(0, 0, Math.floor(Math.max(0, i) * cell), hgt);
    }
    if (outF !== null) {
      let i = n - 1;
      while (i > 0 && frames[i] > outF) i--;
      const x = Math.floor((i + 1) * cell);
      ctx.fillRect(x, 0, w - x, hgt);
    }
    const accent = css.getPropertyValue('--accent').trim() || '#e0a13a';
    const pi = frames.indexOf(app.frame);
    if (pi >= 0) {
      ctx.fillStyle = accent;
      ctx.fillRect(Math.floor(pi * cell), 0, Math.max(Math.round(2 * dpr), Math.floor(cell)), hgt);
    }
    const target = st.fillTarget;
    const ti = target === null ? -1 : frames.indexOf(target);
    if (ti >= 0 && ti !== pi) {
      ctx.fillStyle = 'rgba(255, 255, 255, 0.5)';
      ctx.fillRect(Math.floor(ti * cell), 0, Math.max(1, Math.floor(cell)), Math.round(3 * dpr));
    }
  }

  let queued = false;
  function requestPaint() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      paint();
    });
  }

  playback.on(requestPaint);
  app.on(requestPaint);
  new ResizeObserver(requestPaint).observe(canvas);
  setInterval(() => { if (playback.playing) requestPaint(); }, 250);

  // Space, Home, and End while the viewport or the sources pane has focus.
  window.addEventListener('keydown', (e) => {
    if (!app.sequence || !playback.active || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key !== ' ' && e.key !== 'Home' && e.key !== 'End') return;
    const t = e.target;
    if (t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement) return;
    if (!(t instanceof Element) || !t.closest('#pane-viewport, #pane-sources, #pane-map')) return;
    // The keys of a focused tab (ui/tabs.js) move between the tabs.
    if (t.closest('[role="tab"]')) return;
    e.preventDefault();
    if (e.key === ' ') playback.toggle();
    else playback.jump(e.key === 'Home' ? -1 : 1);
  });

  requestPaint();
  return { el, paint: requestPaint };
}

// Playback settings panel on a bar button, saved through playback.set to lensed.playback.
function createSettingsPanel(btn, playback) {
  const panel = h('div', { class: 'layers-panel draft-panel playback-panel hidden' });
  document.body.append(panel);
  const isOpen = () => !panel.classList.contains('hidden');
  const close = () => {
    panel.classList.add('hidden');
    btn.classList.remove('on');
  };
  btn.addEventListener('click', () => {
    if (isOpen()) return close();
    panel.classList.remove('hidden');
    btn.classList.add('on');
    const r = btn.getBoundingClientRect();
    panel.style.left = `${Math.round(Math.max(4, Math.min(r.left, window.innerWidth - panel.offsetWidth - 4)))}px`;
    panel.style.top = `${Math.round(Math.max(4, r.top - panel.offsetHeight - 2))}px`;
    sync();
  });
  document.addEventListener('pointerdown', (e) => {
    if (isOpen() && !panel.contains(e.target) && !btn.contains(e.target)) close();
  });

  const number = (key, attrs) => {
    const el = h('input', { type: 'number', class: 'num', style: { width: '72px' }, ...attrs });
    el.addEventListener('change', () => playback.set({ [key]: Number(el.value) }));
    return el;
  };
  const fill = select(FILL_MODES.map((m) => [m, m]), playback.settings.fill, (v) => playback.set({ fill: v }), { doc: 'transport.fill' });
  const precision = select(PRECISIONS.map((m) => [m, m]), playback.settings.precision, (v) => playback.set({ precision: v }), { doc: 'transport.precision' });
  const cacheMB = number('cacheMB', { min: 16, step: 256, doc: 'transport.cacheMB' });
  const sourceMB = number('sourceMB', { min: 16, step: 256, doc: 'transport.sourceMB' });
  const prefetch = number('prefetch', { min: 0, step: 1, doc: 'transport.prefetch' });
  const headroom = number('cullHeadroom', { min: 0, max: 24, step: 0.5, doc: 'transport.cullHeadroom' });
  const usage = h('div', { class: 'num dim', style: { whiteSpace: 'pre', lineHeight: '1.5' } });
  const row = (label, el) => h('div', { class: 'ly-row' }, h('span', { class: 'label', style: { width: '120px' } }, label), el);
  panel.append(
    row('background fill', fill), row('cache MB', cacheMB), row('precision', precision), row('source MB', sourceMB),
    row('prefetch frames', prefetch), row('cull headroom', headroom),
    h('div', { class: 'ly-row' }, button('Flush cache', () => playback.flush(), { class: 'btn', doc: 'transport.flush' })),
    usage,
  );

  function sync() {
    const s = playback.settings;
    fill.value = s.fill;
    precision.value = s.precision;
    cacheMB.value = s.cacheMB;
    sourceMB.value = s.sourceMB;
    prefetch.value = s.prefetch;
    headroom.value = s.cullHeadroom;
  }
  sync();

  return {
    refresh(st) {
      if (!isOpen()) return;
      const per = st.frames ? st.bytes / st.frames : 0;
      usage.textContent = [
        `cache ${(st.bytes / MB).toFixed(0)} MB of ${(st.budgetBytes / MB).toFixed(0)} MB, ${st.frames} frames`,
        `per frame ${(per / MB).toFixed(1)} MB${st.format ? (st.format === 'rgba16float' ? ', half' : ', float') : ''}, pooled ${(st.pooledBytes / MB).toFixed(0)} MB`,
        `sources ${(st.sourceBytes / MB).toFixed(0)} MB, ${st.sourceFrames} frames`,
        `last capture ${st.captureMs.toFixed(1)} ms, present ${st.presentMs.toFixed(1)} ms`,
      ].join('\n');
      if (document.activeElement && panel.contains(document.activeElement)) return;
      sync();
    },
  };
}
