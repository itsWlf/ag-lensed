// Sources pane: shows the plate with the extracted emitters overlaid, and the extraction controls.
// PNG, JPG, and HDR decode in the browser and are extracted with core/sources.js.
// EXR and USD are read by the sidecar from a path on disk: a file chosen in a browser is uploaded to the sidecar's plates folder first, and Browse opens a file dialog on the server machine.
// The Input section's source row takes the path of an image, an image sequence, or a video, and the sidecar reads it.
// A browsed or typed mp4, mov, mxf, mkv, or webm video (one chosen in a browser is uploaded first) opens as a sequence of its frames, which the sidecar decodes as they are asked for (video.py); the video row shows its format and sets the color space it is encoded in (color.py).
// With no plate loaded, clicking or dragging places a single test emitter, inside the frame or in the overscan border around it (sources.overscan).
// Emitters off the frame are drawn dashed, and those beyond the border as a marker on the border pointing toward them.
// Frame sequences (several numbered browser images, or an EXR whose name has a frame number) get frame controls, and with sources.track.enabled the emitters of each frame go through core/track.js.
// Carried emitters, which have left the plate and are continued along their velocity (docs/TRACKING.md), are drawn as hollow violet circles with their velocity vector.
// With no plate loaded, a USD stage that authors a time code range opens as a sequence of its integer time codes, whose frame is the time passed to /api/usd/emitters.
// A stage opened over a plate or plate sequence leaves it loaded; the Sources choice (sources.mode, sourceChoice.js) says whether the plate's sources, the stage's lights, or both are emitted.
// The pane publishes app.frameProvider, which reads any frame's plate and emitters without changing the app's current frame, for the playback caches (host/web/play/sourceCache.js).
// In a host window (setHost, from app.js openLink) the Input section is replaced by a read only block for the node's Sources choice (panes/hostSources.js), and no file can be opened.
// The pane has two tabs (ui/tabs.js), Quick and Sources: the quick panel (panes/quickbar.js), which app.js mounts in quickDock, and the sections; the selected tab is saved per viewer, and a jump to a section selects the Sources tab.
// The sections are built by sourcesInput.js, sourcesDepth.js, sourcesDetection.js, sourcesSequence.js, sourcesHostBlock.js, sourcesManual.js, and sourcesFlicker.js, which share one object (pane) for the controls, state, and functions they use from each other.
// This file keeps the header, the layout, the emission, the source map, and the listeners.

import { fieldPosition, imageScale } from '../../../core/sources.js';
import { rotate } from '../../../core/track.js';
import { h, iconButton, icon, ICONS, fmt } from '../ui/dom.js';
import { emittedSources, hostUsdKey, hostReadsScene } from './hostSources.js';
import { modeChoice, readsPlate, readsScene } from './sourceChoice.js';
import { installInput, BROWSER_TYPES, EXR_TYPES, SIDECAR_IMAGE_TYPES, USD_TYPES, VIDEO_TYPES } from './sourcesInput.js';
import { installDetection } from './sourcesDetection.js';
import { installSequence } from './sourcesSequence.js';
import { installHostBlock } from './sourcesHostBlock.js';
import { installManual, DEG, pixelToDir } from './sourcesManual.js';
import { installDepth } from './sourcesDepth.js';
import { installFlicker } from './sourcesFlicker.js';
import { createTabs } from '../ui/tabs.js';

const COLOR_SEEN = '#e0a13a';
const COLOR_OFF = '#5fb4d9';
const COLOR_CARRIED = '#c08cf0';
// Track paths drawn in the preview after a track: frames where the source was seen, and frames where it was carried forward or backward.
const COLOR_PATH_SEEN = 'rgba(224, 161, 58, 0.55)';
const COLOR_PATH_CARRIED = 'rgba(192, 140, 240, 0.55)';

// Maps an emitter direction to plate pixel coordinates through a pinhole of the image scale and the sensor to pixel convention.
// `efl` is {x, y}, the image scale of the two sections (efl() below), as in fieldPosition of core/sources.js.
function dirToPixel(dir, efl, sensor, width, height) {
  if (!(dir[2] < 0)) return null;
  const x = (efl.x * dir[0]) / dir[2];
  const y = (efl.y * dir[1]) / dir[2];
  return [(0.5 - x / sensor.width) * width, (0.5 + y / sensor.height) * height];
}

// mapRoot is the pane the source map (the plate with its sources) draws in, beside the lens diagram; without it the map sits under the sections.
export function createSourcesPane(root, app, mapRoot = null) {
  // The object the section modules share: each adds the controls, state, and functions the others use.
  const pane = {};
  Object.assign(pane, { efl, emitTest, emittedFor, emissionSignature, setInputEmitters, setStageEmitters, setFrameEmitters, hasPlate, choiceInput, withInFrame, draw });

  const fileLabel = h('span', { class: 'dim', style: { overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', minWidth: '0' } }, 'no plate');
  pane.fileLabel = fileLabel;
  // The header shows the emitter total only, at a fixed width, so its text never wraps and moves the panes below; off frame and carried counts are in its tooltip and the status line.
  const countLabel = h('span', { class: 'num', style: { minWidth: '4ch', whiteSpace: 'nowrap' } }, '0');
  // The file name takes the header's width left and truncates, so a long name never pushes the panes below down.
  fileLabel.classList.add('grow');
  const openBtn = iconButton('folder', '', () => pane.openPicked(), { doc: 'src.open' });
  pane.openBtn = openBtn;
  const clearBtn = iconButton('clear', '', () => pane.clearPlate(), { doc: 'src.clear' });
  pane.clearBtn = clearBtn;
  const header = h('header', null,
    openBtn,
    clearBtn,
    fileLabel,
    h('span', { class: 'hdr-icon', title: 'Number of sources emitted' }, icon(ICONS.extract)), countLabel,
  );
  root.append(header);
  // Sources extracted from the plate or the sequence frame, kept apart from the manual source so either can be switched off.
  pane.inputList = [];
  // The open USD stage, {path}, or null, and the emitters of its lights at the current frame; a stage opens over a loaded plate or sequence and leaves it loaded.
  pane.stage = null;
  pane.stageList = [];
  // Whether the input's sources are emitted (scene emitters.plate); the manual source is independent of it.
  pane.plateOn = app.scene.emitters.plate !== false;

  // The sections, in the order their construction reads each other: the host block takes the lens fit of the Input section, and app.sources of the manual section takes setHost.
  installInput(pane, app);
  installDetection(pane, app);
  installSequence(pane, app);
  installHostBlock(pane, app);
  installManual(pane, app);
  installDepth(pane, app);
  installFlicker(pane, app);
  const rows = h('div', { class: 'sources-groups' }, pane.hostGroup.el, pane.inputGroup.el, pane.depthGroup.el, pane.detectGroup.el, pane.sequenceGroup.el, pane.testGroup.el, pane.flickerGroup.el, pane.frameGroup.el);

  // Where the quick panel docks (panes/quickbar.js, mounted by app.js): the Quick tab.
  const quickDock = h('div', { class: 'quick-dock' });
  // The pane shows one tab at a time, Quick or Sources, each over the pane's full height with its own scroll; the tab strip leads the header.
  const tabs = createTabs([
    { id: 'quick', label: 'Quick', panel: quickDock, doc: 'src.tab.quick' },
    { id: 'sources', label: 'Sources', panel: rows, doc: 'src.tab.sources' },
  ], { key: 'sources', label: 'Quick and sources' });
  header.prepend(tabs.strip);
  const canvas = h('canvas', { class: 'fill' });
  const body = h('div', { class: 'body' }, canvas);
  const hoverText = h('span', { class: 'num' });
  const sizeText = h('span', { class: 'num', style: { marginLeft: 'auto' } });
  if (mapRoot) {
    mapRoot.append(h('header', null, h('h2', null, 'Source map')), body, h('div', { class: 'footer' }, hoverText, sizeText));
    root.append(quickDock, rows);
  } else root.append(quickDock, rows, body, h('div', { class: 'footer' }, hoverText, sizeText));

  const ctx = canvas.getContext('2d');
  let frame = null;
  let queued = false;
  let hoverIndex = -1;

  // Focal lengths {x, y} of the plate pinhole: the image scale across and down for a source at sources.assumedDistanceMm (imageScale in core/sources.js), NaN without a paraxial trace.
  function efl() {
    if (!app.paraxial || !app.rig) return { x: NaN, y: NaN };
    const [across, down] = imageScale(app.rig, app.rig.sources.assumedDistanceMm);
    return { x: Math.abs(across), y: Math.abs(down) };
  }

  // Emits the sources of the Sources choice when they are on, plus the manual source when it is on; in a host window, only the node's Sources choice (hostSources.js emittedSources).
  function emitTest() {
    pane.testAngle.textContent = `${fmt(pane.test.xDeg, 2)}, ${fmt(pane.test.yDeg, 2)} deg`;
    setEmitters(emittedFor(pane.inputList, pane.stageList));
  }

  // The emitters emitted for the plate's sources and the stage's lights of one frame: the current frame's (emitTest) or any other frame's (frameProvider.emittersAt).
  // In a host window the scene's lights are the host's (hostList).
  function emittedFor(input, stage = []) {
    return emittedSources(pane.hostKind, {
      input, usd: pane.host ? pane.hostList : stage, mode: app.rig?.sources.mode, manual: pane.manualEmitters(), plateOn: pane.plateOn, manualOn: true,
      enabled: app.scene.emitters.enabled !== false, carried: pane.host?.carried || [], radiusDeg: app.rig?.sources?.track?.matchRadiusDeg ?? 1,
    });
  }

  // The settings emittedFor reads besides the frame's sources: the Sources switch, whether the input's sources are emitted, the manual source, the open stage, and a host's Sources choice.
  function emissionSignature() {
    return JSON.stringify([pane.hostKind, pane.plateOn, app.scene.emitters.enabled !== false, pane.manualEmitters(), pane.stage?.path ?? null]);
  }

  // Replaces the plate's sources and emits them with the stage's lights and the manual source.
  function setInputEmitters(list) {
    pane.inputList = list;
    emitTest();
  }

  // Replaces the stage's lights and emits them with the plate's sources and the manual source.
  function setStageEmitters(list) {
    pane.stageList = list;
    emitTest();
  }

  // Replaces the plate's sources and the stage's lights of the current frame at once.
  function setFrameEmitters(plate, stage) {
    pane.inputList = plate;
    pane.stageList = stage;
    emitTest();
  }

  // Whether a plate or a plate sequence is loaded: a USD stage's own sequence has no plate.
  function hasPlate() {
    return !!app.plate || (!!app.sequence && app.sequence.kind !== 'usd');
  }

  // What the Sources choice (sources.mode, sourceChoice.js modeChoice) reads that is loaded: {plate, stage}, each true when the choice reads it and it is loaded.
  function choiceInput() {
    const kind = modeChoice(app.rig?.sources.mode);
    return { plate: readsPlate(kind) && (hasPlate() || pane.inputList.length > 0), stage: readsScene(kind) && !!pane.stage };
  }

  // Whether an emitter's direction falls on the frame; emitters from the sidecar carry no inFrame flag, so it is computed here when missing.
  function inFrameOf(em) {
    if (typeof em.inFrame === 'boolean') return em.inFrame;
    const f = efl();
    return Number.isFinite(f.y) ? fieldPosition(em.dir, app.rig, f.y, f.x).inFrame : true;
  }

  function withInFrame(list) {
    return list.map((em) => (typeof em.inFrame === 'boolean' ? em : { ...em, inFrame: inFrameOf(em) }));
  }

  // Hands emitters to the app with an inFrame flag on each.
  function setEmitters(list) {
    app.setEmitters(withInFrame(list));
  }

  function overscan() {
    const o = app.rig?.sources?.overscan;
    return typeof o === 'number' && o >= 0 ? o : 0;
  }

  function frameSize() {
    if (app.plate) return [app.plate.width, app.plate.height];
    return [app.rig.sensor.cols, app.rig.sensor.rows];
  }

  function draw() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      paint();
    });
  }

  // Draws a line with an arrowhead from (x0, y0) to (x1, y1).
  function arrow(x0, y0, x1, y1) {
    const a = Math.atan2(y1 - y0, x1 - x0);
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.moveTo(x1, y1);
    ctx.lineTo(x1 - 6 * Math.cos(a - 0.45), y1 - 6 * Math.sin(a - 0.45));
    ctx.moveTo(x1, y1);
    ctx.lineTo(x1 - 6 * Math.cos(a + 0.45), y1 - 6 * Math.sin(a + 0.45));
    ctx.stroke();
  }

  function paint() {
    const rect = body.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const W = Math.max(1, Math.round(rect.width * dpr));
    const H = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== W || canvas.height !== H) {
      canvas.width = W;
      canvas.height = H;
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, W, H);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (rect.width < 10 || rect.height < 10 || !app.rig) return;
    const [fw, fh] = frameSize();
    const o = overscan();
    const pad = 10;
    // The view fits the frame plus the overscan border on every side.
    const s = Math.min((rect.width - 2 * pad) / (fw * (1 + 2 * o)), (rect.height - 2 * pad) / (fh * (1 + 2 * o)));
    const x0 = (rect.width - fw * s) / 2;
    const y0 = (rect.height - fh * s) / 2;
    const ox = o * fw * s;
    const oy = o * fh * s;
    frame = { x0, y0, s, fw, fh, o };
    sizeText.textContent = o > 0 ? `${fw} x ${fh}, overscan ${fmt(o, 3)}` : `${fw} x ${fh}`;

    // Overscan border: where off frame emitters are shown and the test emitter can be placed.
    if (o > 0) {
      ctx.fillStyle = '#1a1e23';
      ctx.fillRect(x0 - ox, y0 - oy, fw * s + 2 * ox, fh * s + 2 * oy);
      ctx.setLineDash([3, 4]);
      ctx.strokeStyle = '#4c5560';
      ctx.lineWidth = 1;
      ctx.strokeRect(x0 - ox - 0.5, y0 - oy - 0.5, fw * s + 2 * ox + 1, fh * s + 2 * oy + 1);
      ctx.setLineDash([]);
    }
    ctx.fillStyle = '#0d0d0d';
    ctx.fillRect(x0, y0, fw * s, fh * s);
    if (app.plate?.display) {
      ctx.imageSmoothingQuality = 'high';
      ctx.drawImage(app.plate.display, x0, y0, fw * s, fh * s);
    }
    ctx.strokeStyle = '#5a5a5a';
    ctx.lineWidth = 1;
    ctx.strokeRect(x0 - 0.5, y0 - 0.5, fw * s + 1, fh * s + 1);

    // Center cross.
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.12)';
    ctx.beginPath();
    ctx.moveTo(x0 + (fw * s) / 2 - 6, y0 + (fh * s) / 2);
    ctx.lineTo(x0 + (fw * s) / 2 + 6, y0 + (fh * s) / 2);
    ctx.moveTo(x0 + (fw * s) / 2, y0 + (fh * s) / 2 - 6);
    ctx.lineTo(x0 + (fw * s) / 2, y0 + (fh * s) / 2 + 6);
    ctx.stroke();

    const f = efl();
    if (!Number.isFinite(f.y)) return;
    const sensor = app.rig.sensor;
    const pitch = sensor.width / fw;
    const left = x0 - ox;
    const right = x0 + fw * s + ox;
    const top = y0 - oy;
    const bottom = y0 + fh * s + oy;
    // Track paths of the last Track run, one polyline per track over the whole sequence.
    if (pane.useTrack() && app.sequence) {
      const paths = new Map();
      for (const g of app.sequence.frames) {
        for (const em of pane.seqCache.tracked.get(g) || []) {
          const p = dirToPixel(em.dir, f, sensor, fw, fh);
          if (!p) continue;
          if (!paths.has(em.trackId)) paths.set(em.trackId, []);
          paths.get(em.trackId).push([x0 + p[0] * s, y0 + p[1] * s, !!em.carried]);
        }
      }
      ctx.lineWidth = 1;
      for (const pts of paths.values()) {
        for (let k = 1; k < pts.length; k++) {
          ctx.strokeStyle = pts[k][2] || pts[k - 1][2] ? COLOR_PATH_CARRIED : COLOR_PATH_SEEN;
          ctx.beginPath();
          ctx.moveTo(pts[k - 1][0], pts[k - 1][1]);
          ctx.lineTo(pts[k][0], pts[k][1]);
          ctx.stroke();
        }
      }
    }
    app.emitters.forEach((em, i) => {
      const p = dirToPixel(em.dir, f, sensor, fw, fh);
      if (!p) return;
      const px = x0 + p[0] * s;
      const py = y0 + p[1] * s;
      const hover = i === hoverIndex;
      const off = !inFrameOf(em);
      const color = em.carried ? COLOR_CARRIED : (off ? COLOR_OFF : COLOR_SEEN);
      ctx.strokeStyle = hover ? '#ffffff' : color;
      ctx.fillStyle = ctx.strokeStyle;
      ctx.lineWidth = hover ? 1.5 : 1;
      if (px < left || px > right || py < top || py > bottom) {
        // Beyond the border: a triangle on the border pointing toward the emitter.
        const cx = x0 + (fw * s) / 2;
        const cy = y0 + (fh * s) / 2;
        const dx = px - cx;
        const dy = py - cy;
        const k = Math.min((right - cx) / Math.abs(dx || 1e-9), (bottom - cy) / Math.abs(dy || 1e-9));
        const bx = cx + dx * k;
        const by = cy + dy * k;
        const a = Math.atan2(dy, dx);
        ctx.beginPath();
        ctx.moveTo(bx, by);
        ctx.lineTo(bx - 9 * Math.cos(a - 0.4), by - 9 * Math.sin(a - 0.4));
        ctx.lineTo(bx - 9 * Math.cos(a + 0.4), by - 9 * Math.sin(a + 0.4));
        ctx.closePath();
        if (em.carried) ctx.stroke();
        else ctx.fill();
        return;
      }
      const rpx = Math.max(3, ((em.angularRadius || 0) * f.y / pitch) * s);
      if (off && !em.carried) ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.arc(px, py, rpx, 0, 2 * Math.PI);
      if (!em.carried) {
        // Seen emitters are filled lightly so the hollow carried ones stand apart.
        ctx.globalAlpha = 0.2;
        ctx.fill();
        ctx.globalAlpha = 1;
      }
      ctx.lineWidth = em.carried ? (hover ? 2.5 : 2) : ctx.lineWidth;
      ctx.stroke();
      ctx.setLineDash([]);
      // Velocity: where the emitter moves in one frame.
      if (em.velocity) {
        const q = dirToPixel(rotate(em.dir, em.velocity), f, sensor, fw, fh);
        if (q) {
          ctx.lineWidth = 1;
          ctx.globalAlpha = em.carried ? 1 : 0.6;
          arrow(px, py, x0 + q[0] * s, y0 + q[1] * s);
          ctx.globalAlpha = 1;
        }
      }
    });

    // Angular position of the test emitter, next to it.
    if (!app.plate && !app.sequence && pane.test.on && app.emitters.length === 1) {
      const p = dirToPixel(app.emitters[0].dir, f, sensor, fw, fh);
      if (p) {
        const px = x0 + p[0] * s;
        const py = y0 + p[1] * s;
        const label = `${fmt(pane.test.xDeg, 2)}, ${fmt(pane.test.yDeg, 2)} deg`;
        ctx.font = '11px ui-monospace, monospace';
        ctx.fillStyle = 'rgba(230, 230, 230, 0.85)';
        const w = ctx.measureText(label).width;
        const lx = Math.min(rect.width - w - 4, Math.max(4, px + 10));
        const ly = Math.min(rect.height - 4, Math.max(12, py - 8));
        ctx.fillText(label, lx, ly);
      }
    }
  }

  function emitterAt(e) {
    if (!frame) return -1;
    const r = canvas.getBoundingClientRect();
    const px = e.clientX - r.left;
    const py = e.clientY - r.top;
    const f = efl();
    if (!Number.isFinite(f.y)) return -1;
    let best = -1;
    let bestD = 8;
    app.emitters.forEach((em, i) => {
      const p = dirToPixel(em.dir, f, app.rig.sensor, frame.fw, frame.fh);
      if (!p) return;
      const d = Math.hypot(frame.x0 + p[0] * frame.s - px, frame.y0 + p[1] * frame.s - py);
      if (d < bestD) {
        bestD = d;
        best = i;
      }
    });
    return best;
  }

  canvas.addEventListener('pointermove', (e) => {
    const i = emitterAt(e);
    if (i !== hoverIndex) {
      hoverIndex = i;
      draw();
    }
    const em = app.emitters[i];
    if (em) {
      const fe = efl();
      const fp = fieldPosition(em.dir, app.rig, fe.y, fe.x);
      const rad = em.radiance.map((v) => fmt(v, 3)).join(' ');
      const where = inFrameOf(em) ? '' : '  off frame';
      const edge = em.edge ? `  edge, ${fmt(100 * (em.hiddenFraction || 0), 0)}% hidden` : '';
      const tracked = Number.isInteger(em.trackId) ? `  track ${em.trackId}` : '';
      const carried = em.carried ? `, carried ${em.carriedFrames} frames${em.carryFade < 1 ? `, faded to ${fmt(100 * em.carryFade, 0)}%` : ''}` : '';
      const speed = em.velocity ? `  ${fmt(Math.hypot(...em.velocity) / DEG, 3)} deg/frame` : '';
      hoverText.textContent = `#${i}${tracked}${carried}  ${fmt(fp.deg[0], 2)}, ${fmt(fp.deg[1], 2)} deg  field ${fmt(fp.fieldDeg, 2)} deg${where}${edge}${speed}  radiance ${rad}  radius ${fmt(em.angularRadius / DEG, 4)} deg`;
    } else if (frame) {
      const r = canvas.getBoundingClientRect();
      const col = (e.clientX - r.left - frame.x0) / frame.s;
      const row = (e.clientY - r.top - frame.y0) / frame.s;
      const inside = col >= 0 && row >= 0 && col < frame.fw && row < frame.fh;
      const inBorder = col >= -frame.o * frame.fw && row >= -frame.o * frame.fh && col < (1 + frame.o) * frame.fw && row < (1 + frame.o) * frame.fh;
      const f = efl();
      let text = '';
      if ((inside || inBorder) && Number.isFinite(f.y)) {
        const d = pixelToDir(col, row, f, app.rig.sensor, frame.fw, frame.fh);
        const fp = fieldPosition(d, app.rig, f.y, f.x);
        text = `${Math.floor(col)}, ${Math.floor(row)}  ${fmt(fp.deg[0], 2)}, ${fmt(fp.deg[1], 2)} deg${inside ? '' : '  overscan'}`;
      }
      hoverText.textContent = text;
    }
  });
  canvas.addEventListener('pointerleave', () => {
    hoverIndex = -1;
    hoverText.textContent = '';
    draw();
  });

  // Placing the test emitter, anywhere in the frame or its overscan border.
  canvas.addEventListener('pointerdown', (e) => {
    if (!frame || e.button !== 0) return;
    if (!Number.isFinite(efl().y)) return;
    const place = (ev) => {
      const r = canvas.getBoundingClientRect();
      const o = frame.o;
      const col = Math.min((1 + o) * frame.fw, Math.max(-o * frame.fw, (ev.clientX - r.left - frame.x0) / frame.s));
      const row = Math.min((1 + o) * frame.fh, Math.max(-o * frame.fh, (ev.clientY - r.top - frame.y0) / frame.s));
      pane.placeManual(col, row, frame.fw, frame.fh);
    };
    canvas.setPointerCapture(e.pointerId);
    place(e);
    const move = (ev) => place(ev);
    const up = () => {
      canvas.removeEventListener('pointermove', move);
      canvas.removeEventListener('pointerup', up);
    };
    canvas.addEventListener('pointermove', move);
    canvas.addEventListener('pointerup', up);
  });

  app.on((kinds) => {
    if (kinds.has('scene')) {
      // A scene was loaded (app.js loadSceneText) or restored by undo; resync the test row and re-emit it.
      const manual = app.scene.emitters.manual[0];
      if (manual) {
        Object.assign(pane.test, manual);
        if (manual.spectrum === undefined) delete pane.test.spectrum;
      } else {
        // A scene with an empty emitters.manual list has the manual source off.
        pane.test.on = false;
      }
      pane.testSpectrum.value = pane.test.spectrum || 'smooth';
      pane.plateOn = app.scene.emitters.plate !== false;
      pane.testOn.checked = pane.test.on;
      pane.testIntensity.set(pane.test.intensity);
      pane.testSize.set(pane.test.sizeDeg);
      emitTest();
    }
    if (kinds.has('rig')) {
      pane.thresholdField.set(app.doc.sources.threshold);
      pane.minPixelsField.set(app.doc.sources.minPixels);
      pane.gainField.set(app.doc.sources.gain);
      pane.maxEmittersField.set(app.doc.sources.maxEmitters);
      pane.distanceField.set(app.doc.sources.assumedDistanceMm);
      pane.overscanField.set(app.doc.sources.overscan);
      pane.modeSel.value = app.doc.sources.mode;
      pane.usdFitSel.value = app.doc.camera.fit;
      pane.syncOcclusion();
      pane.refreshLensNote();
      pane.plateSqueezeSel.value = app.doc.sources.plateSqueeze;
      pane.syncTrack();
      pane.syncRows();
      if (app.plate || app.sequence) pane.scheduleExtract();
      emitTest();
    }
    if (kinds.has('frame')) {
      if (app.sequence) pane.loadFrame();
      else pane.showSequenceRows(false);
    }
    if (pane.host) {
      pane.syncHost();
      if (hostReadsScene(pane.hostKind) && kinds.has('rig') && hostUsdKey(app.rig) !== pane.hostKey) pane.requestHostUsd();
    }
    if (kinds.has('emitters')) {
      const off = app.emitters.filter((em) => !inFrameOf(em)).length;
      const carried = app.emitters.filter((em) => em.carried).length;
      const parts = [`${app.emitters.length} emitters`];
      if (off) parts.push(`${off} off frame`);
      if (carried) parts.push(`${carried} carried`);
      countLabel.textContent = String(app.emitters.length);
      countLabel.title = parts.join(', ');
    }
    draw();
  });
  new ResizeObserver(() => draw()).observe(body);

  pane.syncTrack();
  pane.syncRows();
  emitTest();

  return {
    accepts: (ext) => BROWSER_TYPES.includes(ext) || EXR_TYPES.includes(ext) || SIDECAR_IMAGE_TYPES.includes(ext) || USD_TYPES.includes(ext) || VIDEO_TYPES.includes(ext),
    openFile: pane.openFile,
    openFiles: pane.openFiles,
    resize: draw,
    quickDock,
    tabs,
    setSidecar: () => pane.syncRows(),
    // Scene files (core/scene.js inputs; app.js loadSceneDoc, sceneDocument, newScene, and the missing files bar).
    sceneInputs: pane.sceneInputs,
    openSceneInputs: pane.openSceneInputs,
    openUsdPath: pane.openUsdPath,
    clearInputs: pane.clearInputs,
  };
}
