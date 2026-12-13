// The focus picker's geometry (docs/schema/depthoffield.md, Focus picker): where a frame point lies on the plate, and the focus distance that brings a plate depth into focus.
// A plate depth is measured along the optical axis from the plate camera center, the 550 nm paraxial entrance pupil of the lens focused at infinity with its iris open, which keeps its distance in front of the sensor plane as the focus changes (dof_shot of engine/lensed-pack/src/stages/depth_of_field.rs).
// sensor.focusDistanceMm is measured from the first surface vertex (docs/schema/sensor.md), so the two differ by the distance from that vertex to the plate camera center at the focus reached.

import { normalizeRig, AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { lensSqueeze, paraxialTrace } from './sensor.js';

// The focus distance the rig reads as infinity, the default of sensor.focusDistanceMm; a picked depth at or past it, or one at infinity, sets it.
export const FOCUS_INFINITY_MM = 1e9;

// Steps of the fixed point solve in focusForDepth, and the relative change that ends it.
export const FOCUS_SOLVE_STEPS = 16;
export const FOCUS_SOLVE_TOLERANCE = 1e-9;

// The rig document with the sensor focused at focusMm, normalized: the sensor z and the first vertex z it reaches.
function focusedAt(doc, focusMm, z = doc.sensor.z) {
  const posed = structuredClone(doc);
  posed.sensor.focusDistanceMm = focusMm;
  posed.sensor.z = z;
  return normalizeRig(posed);
}

// The plate camera of a rig document, as dof_shot: its center's distance in front of the sensor plane in mm (anchorMm), the x z section efl of the lens focused at infinity (eflMm), the plate's horizontal focal length (depthOfField.plateFocalMm, else that efl), and the scale [across, down] from frame shares to plate shares (scale).
// The plate's vertical focal length is the horizontal one times the lens squeeze (lensSqueeze), and the frame's pinhole has eflX across and eflY down.
// As in dof_shot, the lens state at infinity leaves out the walls, the barrel, and the hood, which take no part in its paraxial values.
export function plateCamera(doc) {
  const { walls, barrel, hood, ...bare } = doc.lens;
  const rest = focusedAt({ ...doc, lens: bare }, FOCUS_INFINITY_MM, 'auto');
  const para = paraxialTrace(rest.lens, AUTO_FOCUS_LAMBDA_NM);
  const efl = Math.abs(para.eflX);
  const plateFocal = doc.depthOfField?.plateFocalMm > 0 ? doc.depthOfField.plateFocalMm : efl;
  const scale = [plateFocal / efl, (plateFocal * lensSqueeze(rest.lens)) / Math.abs(para.eflY)];
  return { anchorMm: rest.sensor.z - para.entrancePupilZ, eflMm: efl, plateFocalMm: plateFocal, scale };
}

// The depth from the plate camera center of the plane a rig document is focused on, as dof_frame computes focus_depth.
export function focusDepth(doc, camera = plateCamera(doc)) {
  const r = normalizeRig(doc);
  const zCam = r.sensor.z - camera.anchorMm;
  return r.sensor.focusDistanceMm + zCam - r.lens.surfaces[0].vertexZ;
}

// The sensor.focusDistanceMm that focuses a rig document on a plate depth in mm, the inverse of focusDepth.
// The plate camera center moves with the sensor, so the distance is solved by fixed point steps from the depth; a focus the lens cannot reach throws the error normalizeRig gives.
export function focusForDepth(doc, depthMm, camera = plateCamera(doc)) {
  if (!(depthMm > 0) || depthMm >= FOCUS_INFINITY_MM) return FOCUS_INFINITY_MM;
  let focus = depthMm;
  for (let i = 0; i < FOCUS_SOLVE_STEPS; i++) {
    const r = focusedAt(doc, focus);
    const next = depthMm - (r.sensor.z - camera.anchorMm) + r.lens.surfaces[0].vertexZ;
    if (!(next > 0)) throw new Error(`a depth of ${depthMm} mm lies behind the first lens vertex`);
    const done = Math.abs(next - focus) <= FOCUS_SOLVE_TOLERANCE * Math.max(1, next);
    focus = next;
    if (done) break;
  }
  return Math.min(focus, FOCUS_INFINITY_MM);
}

// The plate point under a frame point, as fractions (u, v) of the plate's width and height from its top left corner.
// col and row are in sensor pixels from the frame's top left; the plate covers the frame plus `overscan` of its size on each side, through a pinhole of the plate's focal lengths where the frame's pinhole has the lens's efls at infinity.
// scale is their ratio per axis, [across, down] or one number for both, 1 for a plate that is the frame.
// Distortion and focus breathing are not applied.
export function frameToPlate(col, row, cols, rows, { overscan = 0, scale = 1 } = {}) {
  const span = 1 + 2 * overscan;
  const [sx, sy] = Array.isArray(scale) ? scale : [scale, scale];
  return { u: 0.5 + ((col / cols - 0.5) * sx) / span, v: 0.5 + ((row / rows - 0.5) * sy) / span };
}

// The focus a sampled depth sets: {focusMm, infinity}; a depth that is null, not finite, not positive, or at least FOCUS_INFINITY_MM sets infinity.
export function pickedFocus(doc, depthMm, camera) {
  if (depthMm === null || !(depthMm > 0) || !Number.isFinite(depthMm) || depthMm >= FOCUS_INFINITY_MM) return { focusMm: FOCUS_INFINITY_MM, infinity: true };
  const focusMm = focusForDepth(doc, depthMm, camera);
  return { focusMm, infinity: focusMm >= FOCUS_INFINITY_MM };
}
