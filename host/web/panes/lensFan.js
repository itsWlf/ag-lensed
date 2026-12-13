// Ray fans of the lens view (panes/lensView.js): the direct path fan and the fan of a ghost path, traced in the y z plane from a point at the focus distance.
// Pure module, no DOM.

import { irisEdgeRadius } from '../../../core/iris.js';
import {
  mediumIndices, encounterSequence, encounterSurface, intersectSurface, intersectWall, surfaceNormal, refract, reflect, propagateToZ,
} from '../../../core/trace.js';

const DEG = Math.PI / 180;

function normalize(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}

// Traces one ray and returns every hit point, so the fan can be drawn segment by segment.
// The loop follows core/trace.js traceRay step for step, since traceRay only returns the last hit.
export function tracePolyline(lens, n, origin, dir, path) {
  const pts = [origin];
  let p = origin;
  let d = normalize(dir);
  for (const e of encounterSequence(lens, path)) {
    // A sensor reflection ghost visits the sensor plane as a flat mirror (encounterSurface).
    const s = encounterSurface(lens, e.surface);
    if (s.type === 'wall') {
      // A wall of lens.walls, as traceRay: met from inside within its z range, reflected about the inward radial normal.
      const tw = intersectWall(s.radius, p, d);
      if (tw < 0) return { pts, alive: false };
      const hw = [p[0] + tw * d[0], p[1] + tw * d[1], p[2] + tw * d[2]];
      pts.push(hw);
      p = hw;
      if (hw[2] < s.wall.zStartMm || hw[2] > s.wall.zEndMm) return { pts, alive: false };
      d = normalize(reflect(d, [-hw[0] / s.radius, -hw[1] / s.radius, 0]));
      continue;
    }
    const t = intersectSurface(s, p, d, e.forward);
    if (t < 0) return { pts, alive: false };
    const hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
    pts.push(hit);
    p = hit;
    if (e.reflect && s.type === 'stop') {
      // The iris front face (lens.irisFace), as traceRay: a flat mirror between the iris edge and the barrel radius.
      const face = lens.irisFace;
      const r = Math.hypot(hit[0], hit[1]);
      if (!face || r > face.barrelRadius || r <= irisEdgeRadius(face, face.scale, Math.atan2(hit[1], hit[0])) * s.semiDiameter) return { pts, alive: false };
      d = normalize(reflect(d, [0, 0, -1]));
      continue;
    }
    if (hit[0] * hit[0] + hit[1] * hit[1] > s.semiDiameter * s.semiDiameter) return { pts, alive: false };
    const nBefore = e.forward ? n[e.surface] : n[e.surface + 1];
    const nAfter = e.forward ? n[e.surface + 1] : n[e.surface];
    if (s.type === 'stop' && nBefore === nAfter) continue;
    const normal = surfaceNormal(s, hit);
    if (e.reflect) {
      d = normalize(reflect(d, normal));
    } else {
      const out = refract(d, normal, nBefore, nAfter);
      if (!out) return { pts, alive: false };
      d = normalize(out);
    }
  }
  return { pts, alive: true, pos: p, dir: d };
}

// Iris opening radius as a fraction of the stop semi diameter.
// The entrance pupil diameter at f-number N is efl / N, and the full stop gives the paraxial entrance pupil radius.
export function irisScale(rig, paraxial) {
  if (!paraxial || !(paraxial.entrancePupilRadius > 0) || !(rig.iris.fNumber > 0)) return 1;
  // An iris mechanism's scale for the rig's f-number, written by normalization (lens.irisScale), takes the place of the rule.
  if (rig.lens.irisScale > 0) return Math.min(1, rig.lens.irisScale);
  // A lens that focuses by its groups keeps the wide open f-number of its prescription without travel (lens.focus.openFNumber).
  const held = rig.lens.focus && rig.lens.focus.openFNumber;
  if (held > 0) return Math.max(0, Math.min(1, held / rig.iris.fNumber));
  const want = Math.abs(paraxial.efl) / (2 * rig.iris.fNumber);
  return Math.max(0, Math.min(1, want / paraxial.entrancePupilRadius));
}

// The rays of a fan: `rays` rays across the entrance pupil from the object point at sensor.focusDistanceMm in front of the first vertex, on the chief ray at `fieldDeg` through the entrance pupil center, along `path` (null for the direct path).
// Each ray is its points in lens millimeters and whether it reaches the sensor plane, where a live ray ends.
// A ray whose object point lies before zStart starts where it crosses zStart.
export function rayFan(rig, paraxial, lambdaNm, fieldDeg, rays, path = null, zStart = -Infinity) {
  const sensorZ = typeof rig.sensor.z === 'number' ? rig.sensor.z : NaN;
  if (!paraxial || !Number.isFinite(sensorZ) || !(paraxial.entrancePupilRadius > 0)) return [];
  const lens = rig.lens;
  const n = mediumIndices(lens, lambdaNm);
  const epr = paraxial.entrancePupilRadius * irisScale(rig, paraxial);
  const theta = fieldDeg * DEG;
  const chief = [0, -Math.sin(theta), Math.cos(theta)];
  const zObject = lens.surfaces[0].vertexZ - rig.sensor.focusDistanceMm;
  const s = (zObject - paraxial.entrancePupilZ) / chief[2];
  const object = [0, s * chief[1], zObject];
  const count = Math.max(1, rays | 0);
  const out = [];
  for (let i = 0; i < count; i++) {
    const u = count === 1 ? 0 : -1 + (2 * i) / (count - 1);
    const target = [0, u * epr * 0.999, paraxial.entrancePupilZ];
    const d = [0, target[1] - object[1], target[2] - object[2]];
    const len = Math.hypot(d[1], d[2]);
    const dir = [0, d[1] / len, d[2] / len];
    const t = zObject < zStart ? (zStart - object[2]) / dir[2] : 0;
    const origin = [0, object[1] + t * dir[1], object[2] + t * dir[2]];
    const r = tracePolyline(lens, n, origin, dir, path);
    const pts = r.pts.slice();
    if (r.alive) {
      const end = propagateToZ(r.pos, r.dir, sensorZ);
      if (end) pts.push(end);
    }
    out.push({ pts, alive: r.alive });
  }
  return out;
}
