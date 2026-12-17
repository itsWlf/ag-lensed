// Packs a normalized lens into the buffers kernels/trace.wgsl reads.
// Glass dispersion stays in core/: indices are evaluated on the CPU per wavelength and uploaded.

import { mediumIndices, asphereRhoScale, asphereTerms, asphereOddTerms, asphereA2Term, ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS } from '../../../core/trace.js';
import { layerIndex, resolveCoating, tableLayer } from '../../../core/coatings.js';
import { isAir } from '../../../core/glass.js';
import { stopIndex } from '../../../core/prescription.js';
import { WALL_SURFACE_DEFAULTS, wallCells } from '../../../core/wallsurface.js';
import { FIGURE_DEFAULTS } from '../../../core/rig.js';

// Byte size of the Surface struct in trace.wgsl.
export const SURFACE_BYTES = 160;

// The rms height of the unit value noise of a figure's irregularity, FIGURE_NOISE_RMS of engine/lensed-core/src/trace.rs.
export const FIGURE_NOISE_RMS = 0.21441821196143747;

// Byte size of the LensInfo uniform in trace.wgsl.
export const LENS_INFO_BYTES = 96;

// Flag bit marking a reflecting encounter, ENCOUNTER_REFLECT in trace.wgsl.
export const ENCOUNTER_REFLECT = 0x80000000;
// Bits 20 to 30 of an encounter's code hold its groove order as an 11 bit two's complement integer, 0 everywhere but a grooved wall's encounter, ENCOUNTER_ORDER_* in kernels/trace.wgsl.
export const ENCOUNTER_ORDER_SHIFT = 20;
export const ENCOUNTER_ORDER_MASK = 0x7ff;

// Surface kinds, SURFACE_SPHERE through SURFACE_WALL in trace.wgsl.
const SURFACE_KIND = { sphere: 0, flat: 1, stop: 2, asphere: 3, cylinder: 4, biconic: 5, wall: 6 };

// Coating kinds, COATING_NONE through COATING_TABLE in trace.wgsl.
const COATING_KIND = { none: 0, quarterwave: 1, stack: 2, table: 3 };

// Returns the stack and table coatings of a lens in surface order as [{surface, coating}], with presets resolved.
// Entry c of the coatings table belongs to the c-th surface with a stack or table coating.
function stackCoatings(lens) {
  const out = [];
  lens.surfaces.forEach((s, k) => {
    const c = resolveCoating(s.coating);
    if (c && (c.type === 'stack' || c.type === 'table')) out.push({ surface: k, coating: c });
  });
  return out;
}

// Returns the packed Surface array as an ArrayBuffer.
// Words 8 to 11 hold the asphere conic, the cylinder power direction (cos axis, sin axis), and the asphere rhoScale (asphereRhoScale in core/trace.js).
// Words 12 to 21 hold the normalized asphere terms B4 to B22 (asphereTerms in core/trace.js), rounded to float32 from float64.
// A biconic holds radiusX in word 1, conicX in word 8, its frame rotation (cos axis, sin axis) in words 9 and 10, and radiusY and conicY in words 12 and 13.
// Word 22 holds the coatings table entry of a stack or table coating (packCoatings), and word 23 is zero.
// Words 24 to 33 hold the normalized odd asphere terms C3 to C21 (asphereOddTerms in core/trace.js), word 34 the normalized A2 term B2 (asphereA2Term), both rounded to float32 from float64, and word 35 is zero.
// With lens.walls, entry surface count is a zero entry for the sensor plane (trace.wgsl reads it from LensInfo) and entry surface count + 1 + n is wall n, the encounter index of core/trace.js encounterSurface: kind 6, its radius in word 1, zStartMm in word 2, its length zEndMm - zStartMm in word 3, the index of its dielectric (from its normal incidence reflectance) in word 6, its rms roughness in nanometers in word 7, its surface (core/wallsurface.js) as wavinessRad, wavinessMm, grooveMm, and grooveDepthUm in words 12 to 15, its seed in word 22, and its lattice cell count around the circumference (wallCells) in word 23.
export function packSurfaces(lens) {
  const coated = stackCoatings(lens);
  const stackIndex = new Map(coated.map((e, c) => [e.surface, c]));
  const tables = new Set(coated.filter((e) => e.coating.type === 'table').map((e) => e.surface));
  const surfaces = lens.surfaces;
  const walls = lens.walls || [];
  const entries = surfaces.length + (walls.length ? 1 + walls.length : 0);
  const buf = new ArrayBuffer(entries * SURFACE_BYTES);
  const u = new Uint32Array(buf);
  const f = new Float32Array(buf);
  surfaces.forEach((s, k) => {
    const o = k * (SURFACE_BYTES / 4);
    if (!(s.type in SURFACE_KIND)) throw new Error(`packSurfaces: unsupported surface type ${s.type}`);
    u[o] = SURFACE_KIND[s.type];
    const curved = s.type === 'sphere' || s.type === 'asphere' || s.type === 'cylinder';
    f[o + 1] = curved ? s.radius : 0;
    f[o + 2] = s.vertexZ;
    f[o + 3] = s.thickness;
    f[o + 4] = s.semiDiameter;
    const quarter = s.coating && s.coating.type === 'quarterwave';
    const stack = stackIndex.has(k);
    u[o + 5] = stack ? (tables.has(k) ? COATING_KIND.table : COATING_KIND.stack) : (quarter ? COATING_KIND.quarterwave : COATING_KIND.none);
    if (stack) u[o + 22] = stackIndex.get(k);
    f[o + 6] = quarter ? s.coating.n : 0;
    f[o + 7] = quarter ? (s.coating.lambda === undefined ? 550 : s.coating.lambda) : 0;
    if (s.type === 'asphere') {
      f[o + 8] = s.conic || 0;
      f[o + 11] = asphereRhoScale(s);
      const b = asphereTerms(s);
      for (let i = 0; i < ASPHERE_MAX_COEFFICIENTS; i++) f[o + 12 + i] = b[i];
      const odd = asphereOddTerms(s);
      for (let i = 0; i < ASPHERE_MAX_ODD_COEFFICIENTS; i++) f[o + 24 + i] = odd[i];
      f[o + 34] = asphereA2Term(s);
    }
    // The figure error (surface.figure): its seed in word 35, its ripple amplitude in mm, ripple wavenumber, irregularity amplitude (rms over FIGURE_NOISE_RMS) in mm, and inverse cell length in words 36 to 39.
    if (s.figure) {
      const fig = { ...FIGURE_DEFAULTS, ...s.figure };
      u[o + 35] = fig.seed;
      const period = fig.ringsPeriodMm;
      const cell = fig.irregularityMm;
      if (period > 0) {
        f[o + 36] = (fig.ringsNm || 0) * 1e-6;
        f[o + 37] = (2 * Math.PI) / period;
      }
      if (cell > 0) {
        f[o + 38] = ((fig.irregularityNm || 0) * 1e-6) / FIGURE_NOISE_RMS;
        f[o + 39] = 1 / cell;
      }
    }
    if (s.type === 'cylinder' || s.type === 'biconic') {
      const a = s.axis || 0;
      f[o + 9] = Math.cos(a);
      f[o + 10] = Math.sin(a);
    }
    if (s.type === 'biconic') {
      f[o + 1] = s.radiusX || 0;
      f[o + 8] = s.conicX || 0;
      f[o + 12] = s.radiusY || 0;
      f[o + 13] = s.conicY || 0;
    }
  });
  walls.forEach((w, n) => {
    const o = (surfaces.length + 1 + n) * (SURFACE_BYTES / 4);
    const root = Math.sqrt(w.reflectance);
    u[o] = SURFACE_KIND.wall;
    f[o + 1] = w.radiusMm;
    f[o + 2] = w.zStartMm;
    f[o + 3] = w.zEndMm - w.zStartMm;
    f[o + 4] = w.radiusMm;
    f[o + 6] = (1 + root) / (1 - root);
    f[o + 7] = w.roughnessNm;
    f[o + 12] = w.wavinessRad || 0;
    f[o + 13] = w.wavinessMm || WALL_SURFACE_DEFAULTS.wavinessMm;
    f[o + 14] = w.grooveMm || WALL_SURFACE_DEFAULTS.grooveMm;
    f[o + 15] = w.grooveDepthUm || 0;
    u[o + 22] = (w.seed ?? WALL_SURFACE_DEFAULTS.seed) >>> 0;
    u[o + 23] = wallCells({ radiusMm: w.radiusMm, wavinessMm: w.wavinessMm || WALL_SURFACE_DEFAULTS.wavinessMm });
  });
  return buf;
}

// Returns the coatings table trace.wgsl reads through coatingWord as a Float32Array, with counts, offsets, and flags as whole numbers.
// packMedia appends it to the medium indices, so the trace bind group keeps its five bindings and the ghost grid pipeline stays within the default limit of 8 storage buffers per shader stage.
// Word c is the offset o of entry c, for each of the C stack and table coatings in surface order.
// A stack's entry holds at o the layer count L, at o + 1 the value 1 when the substrate is the medium after the surface and 0 when it is the medium in front (core/trace.js arrivesFromOuter), at o + 2 + l the thickness of layer l in nanometers, and at o + 2 + L + w * L + l the index of layer l at lambdas[w].
// A table's entry holds at o + w the offset of a one layer stack entry for lambdas[w], which follow it in wavelength order: the equivalent layer of the table at lambdas[w] on the substrate's index there (tableLayer in core/coatings.js), its index in every index word.
// A lens without stack or table coatings gets an empty table.
export function packCoatings(lens, lambdas) {
  const stacks = stackCoatings(lens);
  const waves = lambdas.length;
  const sizes = stacks.map((e) => (e.coating.type === 'table' ? waves * (1 + 3 + waves) : 2 + e.coating.layers.length * (1 + waves)));
  const total = stacks.length + sizes.reduce((a, b) => a + b, 0);
  const f = new Float32Array(total);
  let o = stacks.length;
  stacks.forEach((e, c) => {
    const flag = isAir(lens.surfaces[e.surface].glass) ? 0 : 1;
    f[c] = o;
    if (e.coating.type === 'table') {
      lambdas.forEach((lambda, w) => {
        const sub = o + waves + w * (3 + waves);
        const media = mediumIndices(lens, lambda);
        const layer = tableLayer(e.coating, flag ? media[e.surface + 1] : media[e.surface], lambda);
        f[o + w] = sub;
        f[sub] = 1;
        f[sub + 1] = flag;
        f[sub + 2] = layer.thicknessNm;
        f.fill(layer.n, sub + 3, sub + 3 + waves);
      });
    } else {
      const layers = e.coating.layers;
      const count = layers.length;
      f[o] = count;
      f[o + 1] = flag;
      layers.forEach((layer, l) => {
        f[o + 2 + l] = layer.thicknessNm;
        lambdas.forEach((lambda, w) => { f[o + 2 + count + w * count + l] = layerIndex(layer, lambda); });
      });
    }
    o += sizes[c];
  });
  return f;
}

// Returns medium indices for every wavelength, laid out as media[w * (surfaceCount + 1) + k], followed by the coatings table of packCoatings.
export function packMedia(lens, lambdas) {
  const stride = lens.surfaces.length + 1;
  const table = packCoatings(lens, lambdas);
  const out = new Float32Array(lambdas.length * stride + table.length);
  lambdas.forEach((lambda, w) => out.set(mediumIndices(lens, lambda), w * stride));
  out.set(table, lambdas.length * stride);
  return out;
}

// Returns the LensInfo uniform as an ArrayBuffer.
// The sensor reflectance and IR cut filter come from lens.sensorPlane, attached by normalizeRig; both are 0 for a lens without it, and the filter's reflectance is 0 when it is off.
// The iris front face comes from lens.irisFace, attached by normalizeRig when iris.faceReflectance is above 0; its words are 0 without it.
export function packLensInfo(lens, waveCount, sensorZ) {
  const buf = new ArrayBuffer(LENS_INFO_BYTES);
  const u = new Uint32Array(buf);
  const f = new Float32Array(buf);
  const stop = stopIndex(lens.surfaces);
  u[0] = lens.surfaces.length;
  u[1] = stop;
  u[2] = waveCount;
  f[4] = sensorZ;
  f[5] = stop >= 0 ? lens.surfaces[stop].semiDiameter : 0;
  const plane = lens.sensorPlane;
  f[6] = plane ? plane.reflectance : 0;
  const ir = plane && plane.irCut;
  f[8] = ir && ir.enabled ? ir.reflectance : 0;
  f[9] = ir ? ir.edgeNm : 0;
  f[10] = ir ? ir.widthNm : 1;
  const area = plane && plane.activeArea;
  if (area) {
    f[12] = area.halfWidth;
    f[13] = area.halfHeight;
    f[14] = area.x;
    f[15] = area.y;
  }
  // Word 11 is the number of walls of lens.walls, whose entries follow the sensor plane entry in the Surface array (packSurfaces).
  f[11] = (lens.walls || []).length;
  // The iris front face (lens.irisFace): the blade count in word 3, the face reflectance in word 7 (0 without a face), and in words 16 to 19 the barrel radius over the stop semi diameter, the iris rotation, roundness, and scale.
  const face = lens.irisFace;
  if (face && stop >= 0) {
    u[3] = face.blades;
    f[7] = face.reflectance;
    f[16] = face.barrelRadius / lens.surfaces[stop].semiDiameter;
    f[17] = face.rotation;
    f[18] = face.roundness;
    f[19] = face.scale;
  }
  // Words 20 and 21 are the lens hood's front opening (lens.hoodAperture, core/rig.js hoodAperture): its z and radius in mm; a radius of 0 is no hood.
  if (lens.hoodAperture) {
    f[20] = lens.hoodAperture.z;
    f[21] = lens.hoodAperture.radius;
  }
  return buf;
}

// Encodes an encounter sequence from core/trace.js encounterSequence as u32 codes: the surface index in bits 0 to 19, the groove order (11 bit two's complement, 0 when absent) in bits 20 to 30, and ENCOUNTER_REFLECT in bit 31.
export function encodeEncounters(sequence) {
  return sequence.map((e) => (e.surface | (((e.order || 0) & ENCOUNTER_ORDER_MASK) << ENCOUNTER_ORDER_SHIFT) | (e.reflect ? ENCOUNTER_REFLECT : 0)) >>> 0);
}

// Creates a GPU buffer holding `data` (an ArrayBuffer or typed array), padded to a multiple of 16 bytes.
export function createBufferWith(device, data, usage, label) {
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  const size = Math.max(16, Math.ceil(bytes.byteLength / 16) * 16);
  const buffer = device.createBuffer({ size, usage: usage | GPUBufferUsage.COPY_DST, label, mappedAtCreation: true });
  new Uint8Array(buffer.getMappedRange()).set(bytes);
  buffer.unmap();
  return buffer;
}

// Fetches a WGSL file from kernels/ by name.
export async function loadKernel(name) {
  const url = new URL(`../../../kernels/${name}`, import.meta.url);
  const res = await fetch(url, { cache: 'no-store' });
  if (!res.ok) throw new Error(`kernel ${name}: HTTP ${res.status}`);
  return res.text();
}

// Creates a shader module and rejects with the compiler messages when it has errors.
export async function compileModule(device, code, label) {
  const module = device.createShaderModule({ code, label });
  const info = await module.getCompilationInfo();
  const errors = info.messages.filter((m) => m.type === 'error');
  if (errors.length) {
    const text = errors.map((m) => `${label}:${m.lineNum}:${m.linePos} ${m.message}`).join('\n');
    throw new Error(`WGSL compile failed\n${text}`);
  }
  return module;
}
