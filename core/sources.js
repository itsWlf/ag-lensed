// @ts-check
// Source extraction: reduces a plate or a world position pass to a list of emitters.
// The functions call the Rust core (engine/lensed-core/src/sources.rs) through the WebAssembly module of core/wasm.js.
// A rig crosses as JSON text, an image as its size and a Float32Array of its values, and emitters as JSON text or as flat numbers.
// Pure module, no DOM, no fetch.

import { normalizeRig } from './rig.js';
import { wasm } from './wasm.js';

// The values of an image as a Float32Array.
const floats = (data) => (data instanceof Float32Array ? data : Float32Array.from(data));

// Returns the image scale [across, down] in mm of a rig for a source at distanceMm (undefined or Infinity for infinity): the height on the sensor, per unit slope of the direction from the first vertex, of the paraxial chief ray through the entrance pupil center, at 550 nm.
// A frame point (x, y) mm from the center sees the direction (-x / across, -y / down, -1); with the sensor on the back focal plane and the source at infinity the scale is [eflX, efl].
// Each section's sensor plane lies sensor.z minus the y z section's back focal plane z behind its back focal plane, or sensor.z minus focusZ(focusDistanceMm) when that distance is 1e8 mm or more; a distance of 1e8 mm or more is a source at infinity (engine/lensed-core/src/sensor.rs image_scale).
// The results are kept per rig object while its JSON text is unchanged.
const scales = new WeakMap();
export function imageScale(rig, distanceMm) {
  const d = typeof distanceMm === 'number' && Number.isFinite(distanceMm) ? distanceMm : NaN;
  const text = JSON.stringify(rig);
  let kept = scales.get(rig);
  if (!kept || kept.text !== text) scales.set(rig, (kept = { text, byDistance: new Map() }));
  let k = kept.byDistance.get(d);
  if (!k) {
    const v = wasm().sources_image_scale(text, d);
    k = [v[0], v[1]];
    kept.byDistance.set(d, k);
  }
  return k;
}

// The emitter of a disk of `radiusPx` pixels around continuous plate pixel (col, row) of a plate of width by height pixels covering the full sensor, of the given linear plate value: the direction of its center through a pinhole of the image scale at sources.assumedDistanceMm (imageScale), the angular radius of the disk's solid angle there, and the value as a radiance, the value times across times down over eflX times efl.
// A host's manual source on its frame (the OpenFX plugin's light slots) is this emitter, so it is the same whether or not the plate's sources are extracted alongside it.
export function platePixelEmitter(rig, width, height, col, row, radiusPx, radiance) {
  return JSON.parse(wasm().sources_plate_pixel_emitter(JSON.stringify(rig), width, height, col, row, radiusPx, radiance[0], radiance[1], radiance[2]));
}

// The sources of a host's Plate + 3D choice: the scene's emitters, and each plate emitter that lies further than radiusDeg beyond the disk of every scene emitter.
// A plate emitter within radiusDeg plus a scene emitter's angular radius of its direction is the same light, which draws once, from the scene; the other plate emitters (practicals, reflections) are kept.
// The plate's emitters come first, in their order, then the scene's.
export function mergeSceneSources(plate, scene, radiusDeg) {
  const dirs = plate.flatMap((e) => e.dir);
  const lights = scene.flatMap((e) => [...e.dir, e.angularRadius || 0]);
  const keep = wasm().sources_scene_keeps(Float64Array.from(dirs), Float64Array.from(lights), radiusDeg);
  return [...plate.filter((_, i) => keep[i] === 1), ...scene];
}

// Returns where a unit direction (lens frame, pointing from the lens toward the emitter) falls on the frame through a pinhole of the image scale of a plate covering the full sensor.
// `efl` and `eflX` default to the image scale down and across for a source at rig.sources.assumedDistanceMm (imageScale); `rig` must be normalized when efl is passed, and eflX defaults to efl then.
// sensor is the image point [x, y] in mm, inverted as on the physical sensor: x = eflX dir[0] / dir[2], y = efl dir[1] / dir[2].
// deg is [atan2(dir[0], -dir[2]), atan2(dir[1], -dir[2])] in degrees, the horizontal and vertical angles the UI shows, and fieldDeg is the angle from the axis.
// inFrame is true when the image point lies on the sensor, and inOverscan when it lies within sources.overscan times the sensor width and height beyond each edge.
// A direction at or behind the lens plane has sensor null and both flags false.
export function fieldPosition(dir, rig, efl, eflX) {
  const r = efl === undefined ? normalizeRig(rig) : rig;
  const scale = efl === undefined ? imageScale(r, r.sources.assumedDistanceMm) : null;
  const f = scale ? scale[1] : efl;
  const fx = scale ? scale[0] : eflX === undefined ? efl : eflX;
  const p = wasm().sources_field_position(dir[0], dir[1], dir[2], f, fx, r.sensor.width, r.sensor.height, r.sources.overscan);
  return { sensor: p[0] ? [p[1], p[2]] : null, deg: [p[3], p[4]], fieldDeg: p[5], inFrame: p[6] === 1, inOverscan: p[7] === 1 };
}

// Extracts emitters from a linear RGB plate {width, height, data: Float32Array}, three or more channels per pixel, row 0 at the top.
// A value that is not finite is read by the plate rule of plate_value in engine/lensed-core/src/sources.rs: NaN and negative infinity as 0, positive infinity as 65504 (docs/INPUTS.md, Plate values).
// Pixels with Rec. 709 luminance >= sources.threshold are grouped into 4 connected components; components smaller than sources.minPixels are dropped.
// The plate is assumed to cover the full sensor, and its own width and height set the pixel size.
// Direction: the component's centroid (mean pixel center) mapped to the sensor, then through a pinhole of the image scale for a source at sources.assumedDistanceMm (imageScale), [across, down].
// Each pixel's solid angle is its sensor area times cos^3 of its field angle over across times down, and the component's solid angle is their sum.
// Radiance: the sum of pixel value times pixel solid angle, divided by the component's solid angle, times across times down over eflX times efl.
// angularRadius: the radius of a disk with the component's solid angle, sqrt(omega / pi).
// Emitters are ordered by luminance times solid angle, brightest first, and capped at sources.maxEmitters.
// Each emitter also carries `pixel`, the centroid [col, row] in continuous pixel coordinates (pixel centers at i + 0.5), and `pixelCount`, for display.
// `bbox` is the component's pixel bounding box [colMin, rowMin, colMax, rowMax] in the same continuous coordinates, from the first pixel's left and top edges to the last pixel's right and bottom edges; the renderer reads the source's own pixels inside it as its footprint kernel.
// Each emitter carries `inFrame` (fieldPosition of its direction), `edge` (the component touches the plate edge), and `hiddenFraction`.
// Edge rule: a component touching the plate edge is taken as a disk clipped by the plate (docs/EDGE.md).
// Its `pixel` and direction move to the estimated disk center, which can lie outside the plate, and its solid angle is the visible one times the disk area over the visible pixel count.
// Its radiance is ring weighted: each pixel's solid angle is divided by the fraction of its ring around the estimated center that lies inside the plate, so radiance stays the mean over whole rings.
// hiddenFraction is 1 - visible pixels / disk area, and 0 for components that do not touch the edge.
export function emittersFromLuminance(image, rig) {
  return JSON.parse(wasm().sources_from_luminance(JSON.stringify(rig), image.width, image.height, floats(image.data)));
}

// A 3D scene's camera projects through one point, which in a real lens is the entrance pupil (the image of the stop through the elements in front of it), while emitters sit at dir times distanceMm from the first surface vertex (kernels/ghost_grid.wgsl).
// Returns the emitters of a 3D scene measured from the camera's center moved to that frame: each emitter at distance d along dir from the pupil is at d * dir + [0, 0, z] from the vertex, with z the paraxial entrance pupil position of the y z section behind the first vertex.
// Without it a light a few entrance pupil distances away, such as one 12 cm in front of a 35 mm lens whose pupil is 35 mm behind its front vertex, lands 20 percent nearer the frame center than the scene camera images it.
// Emitters without a finite distance are returned unchanged; `rig` may be a rig document or a normalized rig.
export function fromEntrancePupil(emitters, rig) {
  const flat = emitters.flatMap((e) => [...e.dir, typeof e.distanceMm === 'number' ? e.distanceMm : NaN]);
  const moved = wasm().sources_from_entrance_pupil(JSON.stringify(rig), Float64Array.from(flat));
  if (!moved.length) return emitters;
  return emitters.map((e, i) => {
    const o = i * 4;
    const dir = [moved[o], moved[o + 1], moved[o + 2]];
    if (Object.is(moved[o + 3], flat[o + 3]) && dir.every((v, k) => v === e.dir[k])) return e;
    return { ...e, dir, distanceMm: moved[o + 3] };
  });
}

// Extracts emitters from a world space position pass and a linear RGB color pass of the same size.
// `positions` and `colors` are {width, height, data}, three or more channels per pixel, row 0 at the top.
// `cameraToWorld` is a 4x4 row major array; translation in elements 3, 7, 11 means column vectors (p' = M p), translation in elements 12, 13, 14 means row vectors (p' = p M, the USD layout).
// Pixels are thresholded and clustered on color luminance exactly as in emittersFromLuminance, skipping pixels whose position is not finite.
// Each position is transformed to camera space and scaled by camera.sceneUnitToMm; distances are from the camera's center, which a renderer moves to the lens's entrance pupil (fromEntrancePupil).
// Direction and distance come from the mean camera space position of the component; radiance and angularRadius follow emittersFromLuminance, with the image scale for a source at sources.assumedDistanceMm.
// Components touching the plate edge are flagged with `edge` but not extrapolated, since their positions are measured; `inFrame` follows fieldPosition and `hiddenFraction` is 0.
export function emittersFromPositions(positions, colors, cameraToWorld, rig) {
  if (positions.width !== colors.width || positions.height !== colors.height) {
    throw new Error('emittersFromPositions: positions and colors must have the same size');
  }
  return JSON.parse(wasm().sources_from_positions(JSON.stringify(rig), colors.width, colors.height, floats(positions.data), positions.width, positions.height, floats(colors.data), Float64Array.from(cameraToWorld)));
}
