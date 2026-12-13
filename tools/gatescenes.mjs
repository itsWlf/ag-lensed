// The scenes of the engine equivalence gate and the numbers a renderer gives for them (referenceStats), for tools/refs.mjs and tools/enginebench.mjs.
// Scenes: emitter (one test emitter), field (three test emitters at different fields with starburst.fieldDependent on), edge (two test emitters with the edge flare mechanisms on: the iris front face, two walls, and the edge scatter), lamps (three test emitters with the sodium, led, and fluorescent spectra of core/spectra.js), plate (the synthetic window plate as the plate layer), relensed (the window plate relensed), many (emitters on a spiral), textured (the test emitter with texture images in sensor.dust and four contamination components, without the sensor response).
// engine/lensed-pack/src/gate.rs builds the same scenes in Rust.
// The module imports nothing from Node, so a page loads it.

import { normalizeRig } from '../core/rig.js';
import { emittersFromLuminance } from '../core/sources.js';

// Artifact sections a gate scene can enable.
export const STAGE_FLAGS = ['starburst', 'glare', 'lensBlur', 'contamination', 'bloom', 'halation', 'sensorDust', 'response'];

// The renderLayers request of an export: every layer, every ghost, float32, as LayerRequest::all of engine/lensed-gpu/src/engine.rs.
export const EXPORT_REQUEST = {
  beauty: true, primary: true, plate: true, ghosts: true, barrel: true, starburst: true, glare: true, contamination: true, edgeScatter: true, bloom: true, halation: true, dust: true, response: true, perGhost: 'all', half: false,
};

// Emitter at a field angle in degrees, with a uniform radiance and an angular radius in degrees.
export function emitterAt(xDeg, yDeg, radiusDeg, radiance = 24) {
  const deg = Math.PI / 180;
  const tx = Math.tan(xDeg * deg);
  const ty = Math.tan(yDeg * deg);
  const l = Math.hypot(tx, ty, 1);
  return { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [radiance, radiance, radiance], angularRadius: radiusDeg * deg };
}

// `count` emitters on a spiral over the field.
export function manyEmitters(count, radiusDeg) {
  const list = [];
  for (let k = 0; k < count; k++) {
    const r = 18 * Math.sqrt((k + 0.5) / count);
    const t = k * 2.39996;
    list.push(emitterAt(r * Math.cos(t), 0.66 * r * Math.sin(t), radiusDeg, 4));
  }
  return list;
}

// Synthetic plate: black, with a bright window [x0, y0, w, h] of value L and a dark cross inside it.
export function windowPlate(width, height, [x0, y0, w, h], L, cross, bar = 4, margin = 4) {
  const data = new Float32Array(width * height * 3);
  const cx = x0 + Math.round(w / 3);
  const cy = y0 + Math.round(h / 3);
  for (let y = y0; y < y0 + h; y++) {
    for (let x = x0; x < x0 + w; x++) {
      const inCross = cross && ((Math.abs(x - cx) < bar / 2 && y >= y0 + margin && y < y0 + h - margin) || (Math.abs(y - cy) < bar / 2 && x >= x0 + margin && x < x0 + w - margin));
      if (inCross) continue;
      const o = (y * width + x) * 3;
      data[o] = data[o + 1] = data[o + 2] = L;
    }
  }
  return { width, height, data };
}

// Fields in degrees (across, down) of the emitters of the field scene, mirrored in engine/lensed-pack/src/gate.rs.
export const FIELD_EMITTERS = [[6, 4], [-12, 7], [15, -9]];

// Fields in degrees (across, down) of the emitters of the edge scene, its iris face, and its walls (for the Double Gauss: one in the air gap after surface 4 and a mount throat), mirrored in engine/lensed-pack/src/gate.rs.
export const EDGE_EMITTERS = [[9, 4], [-16, 10]];
export const EDGE_IRIS = { fNumber: 8, faceReflectance: 0.05, barrelRadius: 'auto' };
export const EDGE_WALLS = [{ radiusMm: 9.5, zStartMm: 11.5, zEndMm: 16.5 }, { radiusMm: 13, zStartMm: 33, zEndMm: 60, reflectance: 0.08, roughnessNm: 30, finish: 'anodized' }];
// The rim finish of the edge scene (lens.edgeFinish), which turns the edge scatter on.
export const EDGE_FINISH = 'inked';

// The rig of the edge scene: the scene rig with the edge flare mechanisms on (docs/schema/iris.md and docs/schema/walls.md, iris.faceReflectance and lens.walls).
export function edgeRig(raw, stages = STAGE_FLAGS) {
  const lens = { ...raw.lens, walls: EDGE_WALLS.map((w) => ({ ...w })), edgeFinish: EDGE_FINISH };
  return sceneRig({ ...raw, lens, iris: { ...(raw.iris || {}), ...EDGE_IRIS } }, 'emitters', stages);
}

// Dust, scratch, and sensor dust parameters of the gate scenes (sceneRig), mirrored in engine/lensed-pack/src/gate.rs.
export const GATE_DUST = { level: 500, minSizeUm: 25 };
export const GATE_SCRATCHES = { count: 4, lengthMm: 12, widthUm: 10, angleSpread: 20, arcRadiusMm: 25, strength: 0.6 };
export const GATE_SENSOR_DUST = { level: 300, minSizeUm: 8, distanceMm: 2 };

// The texture image of the textured scene, a path from the repository root, mirrored in engine/lensed-pack/src/gate.rs.
export const GATE_TEXTURE = 'tests/fixtures/dust/spots.png';

// The rig of the textured scene: the emitter scene's rig without the sensor response section, with GATE_TEXTURE in sensor.dust.texture and in four contamination textures (front dust and smudge, rear scratches and haze).
export function texturedRig(raw, stages = STAGE_FLAGS) {
  const n = sceneRig(raw, 'emitters', stages.filter((s) => s !== 'response'));
  n.contamination.front.dust.texture = GATE_TEXTURE;
  n.contamination.front.smudge.texture = GATE_TEXTURE;
  n.contamination.rear.scratches.texture = GATE_TEXTURE;
  n.contamination.rear.haze.texture = GATE_TEXTURE;
  n.sensor.dust.texture = GATE_TEXTURE;
  return n;
}

// A normalized rig with the primary and ghost layers on, render.primarySource set, and the artifact sections in `stages` enabled.
export function sceneRig(raw, primarySource, stages = STAGE_FLAGS) {
  const on = new Set(stages);
  const n = normalizeRig(raw);
  n.render.primary = true;
  n.render.ghosts = true;
  n.render.primarySource = primarySource;
  n.starburst.enabled = on.has('starburst');
  n.glare.enabled = on.has('glare');
  n.lensBlur.enabled = on.has('lensBlur');
  for (const side of ['front', 'rear']) for (const k of ['dust', 'scratches', 'smudge', 'haze']) n.contamination[side][k].enabled = on.has('contamination');
  // The gate scenes fix the dust and scratch parameters (GATE_DUST, GATE_SCRATCHES), so the comparisons do not move when the defaults are tuned; dense dust puts many speck edges across the iris mask, where a sample a last bit away lands on the other side.
  for (const side of ['front', 'rear']) {
    Object.assign(n.contamination[side].dust, GATE_DUST);
    Object.assign(n.contamination[side].scratches, GATE_SCRATCHES);
  }
  n.sensor.bloom.enabled = on.has('bloom');
  n.sensor.halation.enabled = on.has('halation');
  n.sensor.dust.enabled = on.has('sensorDust');
  Object.assign(n.sensor.dust, GATE_SENSOR_DUST);
  for (const k of ['olpf', 'mosaic', 'noise', 'grain', 'highlights']) n.sensor[k].enabled = on.has('response');
  return n;
}

// The scene `name` of a raw rig: {rig, emitters, plate, frame}, the scenes of the engine equivalence.
export function scene(name, raw, { stages = STAGE_FLAGS, emitters = 512, frame = 3 } = {}) {
  const base = normalizeRig(raw);
  const pw = Math.round(base.sensor.cols / 2);
  const ph = Math.round(base.sensor.rows / 2);
  const plate = () => windowPlate(pw, ph, [Math.round(pw * 0.55), Math.round(ph * 0.3), Math.round(pw * 0.12), Math.round(ph * 0.1)], 8, true);
  if (name === 'emitter') return { rig: sceneRig(raw, 'emitters', stages), emitters: [emitterAt(6, 4, 0.3, 24)], plate: null, frame };
  if (name === 'field') {
    const rig = sceneRig(raw, 'emitters', stages);
    rig.starburst.fieldDependent = true;
    return { rig, emitters: FIELD_EMITTERS.map(([x, y]) => emitterAt(x, y, 0.3, 24)), plate: null, frame };
  }
  if (name === 'lamps') return { rig: sceneRig(raw, 'emitters', stages), emitters: ['sodium', 'led', 'fluorescent'].map((s, k) => ({ ...emitterAt(6 - 5 * k, 4, 0.3, 24), spectrum: s })), plate: null, frame };
  if (name === 'edge') return { rig: edgeRig(raw, stages), emitters: EDGE_EMITTERS.map(([x, y]) => emitterAt(x, y, 0.3, 24)), plate: null, frame };
  if (name === 'textured') return { rig: texturedRig(raw, stages), emitters: [emitterAt(6, 4, 0.3, 24)], plate: null, frame };
  if (name === 'many') return { rig: sceneRig(raw, 'emitters', stages), emitters: manyEmitters(emitters, 0.3), plate: null, frame };
  if (name === 'plate' || name === 'relensed') {
    const rig = sceneRig(raw, name === 'plate' ? 'none' : 'relensed', stages);
    const p = plate();
    return { rig, emitters: emittersFromLuminance(p, rig), plate: p, frame };
  }
  throw new Error(`unknown scene ${name}`);
}

// Sum and peak of a float array.
export function floatStats(data) {
  let sum = 0;
  let peak = 0;
  for (let i = 0; i < data.length; i++) {
    sum += data[i];
    if (data[i] > peak) peak = data[i];
  }
  return { sum, peak };
}

// Renders a scene with an engine renderer (host/web/gpu/renderer.js createRenderer) and returns the sum and peak of every renderLayers layer at its own resolution, keyed beauty, primary, ..., ghost:<id>.
// This is the browser side of the equivalence gate in engine/lensed-gpu/tests.
export async function referenceStats(renderer, sc) {
  renderer.setPlate(sc.plate);
  renderer.setRig(sc.rig);
  renderer.setEmitters(sc.emitters);
  renderer.setFrame(sc.frame);
  // Stages that compile their pipelines on first use (the sensor response) draw from the second frame on, so a frame is drawn first.
  renderer.render({});
  await renderer.readback();
  const img = await renderer.renderLayers({ ...EXPORT_REQUEST, frame: sc.frame });
  const layers = {};
  for (const l of img.layers) {
    const key = l.key === 'ghost' ? `ghost:${l.id}` : l.key;
    layers[key] = l.data ? { ...floatStats(new Float32Array(l.data.buffer, l.data.byteOffset, l.data.byteLength / 4)), width: l.width, height: l.height } : null;
  }
  const st = renderer.stats;
  return {
    width: img.width, height: img.height, ghostWidth: img.ghostWidth, ghostHeight: img.ghostHeight, emitters: sc.emitters.length,
    primaryMeshes: st.primaryMeshes, ghostMeshes: st.ghostMeshes, layerFormat: st.layerFormat, layers,
  };
}
