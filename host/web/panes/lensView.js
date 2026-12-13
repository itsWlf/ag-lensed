// Lens cross section: z horizontal (scene on the left), y vertical, fitted to the pane.
// Draws surfaces to their semi diameters, glass regions, the stop blades, the walls of lens.walls, the sensor, a direct path ray fan, and the hovered or selected ghost fan.
// Every surface is drawn from its sag in the y z plane (x = 0), so an asphere shows its profile and a cylinder with its axis along y is a flat line; cylinders and biconics carry a text marker.

import { isAir } from '../../../core/glass.js';
import { surfaceSagZ } from '../../../core/trace.js';
import { irisScale, rayFan } from './lensFan.js';
import { ghostPathOf } from '../../../core/ghosts.js';
import { h, fmt, prefs } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';

const HOVER_PX = 6;

const COLORS = {
  axis: '#3c3c3c',
  glass: 'rgba(140, 160, 180, 0.13)',
  surface: '#8c8c8c',
  surfaceHover: '#e0a13a',
  surfaceSel: '#b78434',
  stop: '#c9c9c9',
  sensor: '#c9c9c9',
  label: '#6f6f6f',
  labelHi: '#e0a13a',
  ray: 'rgba(150, 185, 210, 0.75)',
  rayDead: 'rgba(150, 185, 210, 0.18)',
  ghost: 'rgba(220, 110, 150, 0.85)',
  ghostDead: 'rgba(220, 110, 150, 0.16)',
  text: '#8a8a8a',
};

// Surface sag: z of the surface at height y in the y z plane, from core/trace.js surfaceSagZ.
// Heights where the surface is not defined (past a sphere's radius or a conic's edge) are clamped toward the axis until it is.
function sagZ(s, y) {
  let z = surfaceSagZ(s, 0, y);
  let h = y;
  for (let i = 0; i < 40 && !Number.isFinite(z); i++) {
    h *= 0.98;
    z = surfaceSagZ(s, 0, h);
  }
  return Number.isFinite(z) ? z : s.vertexZ;
}

// True when a surface is curved in the y z plane.
function curvedInSection(s) {
  if (s.type === 'asphere') return true;
  if (s.type === 'biconic') return Math.abs(surfaceSagZ(s, 0, s.semiDiameter * 0.5) - s.vertexZ) > 0 || !Number.isFinite(surfaceSagZ(s, 0, s.semiDiameter * 0.5));
  if ((s.type !== 'sphere' && s.type !== 'cylinder') || !s.radius) return false;
  return s.type === 'sphere' || Math.abs(Math.sin(s.axis || 0)) > 1e-9;
}

// Samples a surface profile from -h to +h.
function profile(s, h, steps = 48) {
  const pts = [];
  if (!curvedInSection(s)) return [[s.vertexZ, -h], [s.vertexZ, h]];
  for (let i = 0; i <= steps; i++) {
    const y = -h + (2 * h * i) / steps;
    pts.push([sagZ(s, y), y]);
  }
  return pts;
}

function distToSegment(px, py, ax, ay, bx, by) {
  const dx = bx - ax;
  const dy = by - ay;
  const l2 = dx * dx + dy * dy;
  let t = l2 > 0 ? ((px - ax) * dx + (py - ay) * dy) / l2 : 0;
  t = Math.max(0, Math.min(1, t));
  return Math.hypot(px - ax - t * dx, py - ay - t * dy);
}

export function createLensView(root, app) {
  let fieldDeg = prefs.get('lens.field', 10);
  let rayCount = prefs.get('lens.rays', 11);
  const fieldField = scrub({
    value: fieldDeg, step: 0.1, digits: 2, min: -89, max: 89, doc: 'lens.view.field',
    onChange: (v) => { fieldDeg = v; prefs.set('lens.field', v); draw(); },
  });
  const raysField = scrub({
    value: rayCount, integer: true, step: 0.2, min: 1, max: 101, doc: 'lens.view.rays',
    onChange: (v) => { rayCount = v; prefs.set('lens.rays', v); draw(); },
  });
  root.append(h('header', null,
    h('h2', null, 'Lens'),
    h('span', { class: 'grow' }),
    h('span', { class: 'label' }, 'field'), fieldField.el,
    h('span', { class: 'label' }, 'rays'), raysField.el,
  ));
  const canvas = h('canvas', { class: 'fill' });
  const body = h('div', { class: 'body' }, canvas);
  const readout = h('span', { class: 'num' });
  const hoverText = h('span', { class: 'num', style: { marginLeft: 'auto' } });
  root.append(body, h('div', { class: 'footer' }, readout, hoverText));

  const ctx = canvas.getContext('2d');
  let xf = null;
  let hitShapes = [];
  let queued = false;

  function draw() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      paint();
    });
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
    const rig = app.rig;
    if (!rig || rect.width < 10 || rect.height < 10) return;
    const lens = rig.lens;
    const surfaces = lens.surfaces;
    const sensorZ = typeof rig.sensor.z === 'number' ? rig.sensor.z : NaN;
    const par = app.paraxial;
    const iris = irisScale(rig, par);

    // Bounds in lens millimeters.
    let zMin = 0;
    let zMax = Number.isFinite(sensorZ) ? sensorZ : 0;
    let yMax = rig.sensor.height / 2;
    for (const s of surfaces) {
      const sd = s.semiDiameter;
      const zEdge = sagZ(s, sd);
      zMin = Math.min(zMin, s.vertexZ, zEdge);
      zMax = Math.max(zMax, s.vertexZ, zEdge);
      yMax = Math.max(yMax, sd * (s.type === 'stop' ? 1.25 : 1));
    }
    const length = Math.max(1, zMax - zMin);
    const zStart = zMin - 0.18 * length;
    const zEnd = zMax + 0.04 * length;
    yMax *= 1.12;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const pad = 14;
    const cw = rect.width - 2 * pad;
    const ch = rect.height - 2 * pad;
    const scale = Math.min(cw / (zEnd - zStart), ch / (2 * yMax));
    const ox = pad + (cw - scale * (zEnd - zStart)) / 2 - scale * zStart;
    const oy = pad + ch / 2;
    xf = { scale, ox, oy };
    const X = (z) => ox + z * scale;
    const Y = (y) => oy - y * scale;

    // Optical axis.
    ctx.strokeStyle = COLORS.axis;
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 4]);
    ctx.beginPath();
    ctx.moveTo(X(zStart), Y(0));
    ctx.lineTo(X(zEnd), Y(0));
    ctx.stroke();
    ctx.setLineDash([]);

    // Glass regions between a surface and the next when the medium after the surface is glass.
    ctx.fillStyle = COLORS.glass;
    for (let k = 0; k < surfaces.length - 1; k++) {
      const a = surfaces[k];
      const b = surfaces[k + 1];
      if (isAir(a.glass)) continue;
      const pa = profile(a, a.semiDiameter);
      const pb = profile(b, b.semiDiameter).reverse();
      ctx.beginPath();
      pa.forEach(([z, y], i) => (i ? ctx.lineTo(X(z), Y(y)) : ctx.moveTo(X(z), Y(y))));
      for (const [z, y] of pb) ctx.lineTo(X(z), Y(y));
      ctx.closePath();
      ctx.fill();
    }

    // Surfaces, the stop, and their hover shapes.
    hitShapes = [];
    const v = app.view;
    surfaces.forEach((s, k) => {
      const hot = k === v.hoverSurface;
      const sel = k === v.selSurface;
      if (s.type === 'stop') {
        const open = s.semiDiameter * iris;
        const outer = s.semiDiameter * 1.25;
        ctx.strokeStyle = hot ? COLORS.surfaceHover : sel ? COLORS.surfaceSel : COLORS.stop;
        ctx.lineWidth = 3;
        ctx.beginPath();
        ctx.moveTo(X(s.vertexZ), Y(open));
        ctx.lineTo(X(s.vertexZ), Y(outer));
        ctx.moveTo(X(s.vertexZ), Y(-open));
        ctx.lineTo(X(s.vertexZ), Y(-outer));
        ctx.stroke();
        ctx.lineWidth = 1;
        ctx.setLineDash([2, 3]);
        ctx.beginPath();
        ctx.moveTo(X(s.vertexZ), Y(s.semiDiameter));
        ctx.lineTo(X(s.vertexZ), Y(-s.semiDiameter));
        ctx.stroke();
        ctx.setLineDash([]);
        hitShapes.push({ k, pts: [[s.vertexZ, -outer], [s.vertexZ, outer]] });
      } else {
        const pts = profile(s, s.semiDiameter);
        ctx.strokeStyle = hot ? COLORS.surfaceHover : sel ? COLORS.surfaceSel : COLORS.surface;
        ctx.lineWidth = hot || sel ? 2 : 1.25;
        ctx.beginPath();
        pts.forEach(([z, y], i) => (i ? ctx.lineTo(X(z), Y(y)) : ctx.moveTo(X(z), Y(y))));
        ctx.stroke();
        hitShapes.push({ k, pts });
        if (s.type === 'cylinder' || s.type === 'biconic') {
          ctx.fillStyle = hot || sel ? COLORS.labelHi : COLORS.label;
          ctx.font = '9px ' + getComputedStyle(document.body).getPropertyValue('--mono');
          ctx.textAlign = 'center';
          ctx.fillText(s.type, X(sagZ(s, -s.semiDiameter)), Y(-s.semiDiameter) + 11);
        }
      }
      ctx.fillStyle = hot || sel ? COLORS.labelHi : COLORS.label;
      ctx.font = '10px ' + getComputedStyle(document.body).getPropertyValue('--mono');
      ctx.textAlign = 'center';
      const top = s.type === 'stop' ? s.semiDiameter * 1.25 : s.semiDiameter;
      ctx.fillText(String(k), X(sagZ(s, top)), Y(top) - 5);
    });

    // Walls (lens.walls), dashed at their radius above and below the axis.
    ctx.strokeStyle = COLORS.stop;
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 3]);
    for (const w of rig.lens.walls || []) {
      ctx.beginPath();
      for (const sgn of [1, -1]) {
        ctx.moveTo(X(w.zStartMm), Y(sgn * w.radiusMm));
        ctx.lineTo(X(w.zEndMm), Y(sgn * w.radiusMm));
      }
      ctx.stroke();
    }
    ctx.setLineDash([]);

    // Sensor.
    if (Number.isFinite(sensorZ)) {
      const hh = rig.sensor.height / 2;
      ctx.strokeStyle = COLORS.sensor;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(X(sensorZ), Y(-hh));
      ctx.lineTo(X(sensorZ), Y(hh));
      ctx.stroke();
      ctx.fillStyle = COLORS.label;
      ctx.textAlign = 'center';
      ctx.fillText('sensor', X(sensorZ), Y(-hh) + 13);
    }

    // Ray fans: the direct path fan whatever the render switches, and the hovered or selected ghost's fan.
    let fanError = null;
    const fan = (path, live, dead) => {
      for (const r of rayFan(rig, par, app.lambdaNm, fieldDeg, rayCount, path, zStart)) {
        ctx.strokeStyle = r.alive ? live : dead;
        ctx.beginPath();
        r.pts.forEach((p, j) => (j ? ctx.lineTo(X(p[2]), Y(p[1])) : ctx.moveTo(X(p[2]), Y(p[1]))));
        ctx.stroke();
      }
    };
    ctx.lineWidth = 1;
    try {
      fan(null, COLORS.ray, COLORS.rayDead);
      const gid = v.hoverGhost || v.selGhost;
      const ghost = gid && app.ghosts.find((g) => g.id === gid);
      if (ghost) fan(ghostPathOf(ghost), COLORS.ghost, COLORS.ghostDead);
    } catch (err) {
      fanError = err.message;
    }

    const ghostShown = v.hoverGhost || v.selGhost;
    const parts = [];
    if (par) {
      parts.push(`efl ${fmt(par.efl, 2)}`);
      if (par.eflX !== undefined && Math.abs(par.eflX - par.efl) > 1e-9 * Math.abs(par.efl)) {
        parts.push(`efl x ${fmt(par.eflX, 2)}`, `squeeze ${fmt(par.efl / par.eflX, 3)}`);
      }
      parts.push(`f/${fmt(rig.iris.fNumber, 2)}`);
      parts.push(`ep ${fmt(2 * par.entrancePupilRadius * iris, 2)}`);
    }
    if (Number.isFinite(sensorZ)) parts.push(`sensor z ${fmt(sensorZ, 3)}`);
    parts.push(`${fmt(app.lambdaNm, 1)} nm`);
    if (ghostShown) parts.push(`ghost ${ghostShown}`);
    if (fanError) parts.push(fanError);
    readout.textContent = parts.join('   ');
  }

  function surfaceAt(e) {
    if (!xf) return -1;
    const r = canvas.getBoundingClientRect();
    const px = e.clientX - r.left;
    const py = e.clientY - r.top;
    let best = -1;
    let bestD = HOVER_PX;
    for (const shape of hitShapes) {
      for (let i = 1; i < shape.pts.length; i++) {
        const [z0, y0] = shape.pts[i - 1];
        const [z1, y1] = shape.pts[i];
        const d = distToSegment(px, py, xf.ox + z0 * xf.scale, xf.oy - y0 * xf.scale, xf.ox + z1 * xf.scale, xf.oy - y1 * xf.scale);
        if (d < bestD) {
          bestD = d;
          best = shape.k;
        }
      }
    }
    return best;
  }

  function describe(k) {
    const s = app.rig.lens.surfaces[k];
    if (!s) return '';
    const glass = typeof s.glass === 'string' ? s.glass : s.glass?.sellmeier ? 'Sellmeier' : `n ${fmt(s.glass?.n, 4)}`;
    let r = s.type === 'sphere' ? `R ${fmt(s.radius, 3)}` : s.type;
    if (s.type === 'asphere') r = `asphere R ${fmt(s.radius, 3)} k ${fmt(s.conic, 4)}`;
    if (s.type === 'cylinder') r = `cylinder R ${fmt(s.radius, 3)} axis ${fmt(((s.axis || 0) * 180) / Math.PI, 2)} deg`;
    if (s.type === 'biconic') r = `biconic Rx ${fmt(s.radiusX, 3)} Ry ${fmt(s.radiusY, 3)} axis ${fmt(((s.axis || 0) * 180) / Math.PI, 2)} deg`;
    return `#${k}  ${r}  t ${fmt(s.thickness, 3)}  ${glass}  sd ${fmt(s.semiDiameter, 3)}`;
  }

  canvas.addEventListener('pointermove', (e) => {
    const k = surfaceAt(e);
    canvas.style.cursor = k >= 0 ? 'pointer' : 'default';
    if (k !== app.view.hoverSurface) app.setView({ hoverSurface: k });
  });
  canvas.addEventListener('pointerleave', () => {
    if (app.view.hoverSurface !== -1) app.setView({ hoverSurface: -1 });
  });
  canvas.addEventListener('click', (e) => {
    const k = surfaceAt(e);
    app.setView({ selSurface: k });
  });

  app.on((kinds) => {
    if (kinds.has('rig') || kinds.has('view')) {
      const k = app.view.hoverSurface;
      hoverText.textContent = k >= 0 ? describe(k) : '';
      draw();
    }
  });
  new ResizeObserver(() => draw()).observe(body);

  return { resize: draw };
}
