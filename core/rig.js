// @ts-check
// Rig documents: defaults, validation, and normalization.
// The functions call the Rust core (engine/lensed-core/src/rig.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS } from './trace.js';
import { WALL_SURFACE_DEFAULTS } from './wallsurface.js';
import { lensHandle } from './handles.js';
import { LENSED_VERSION } from './version.js';
import { wasm } from './wasm.js';

// Schema version 1: every rig and scene document carries `lensed: 1`.
// core/migrate.js upgrades an older document to this version before normalizeRig validates it.
// A field added with a default keeps the version; a change of what a stored value means raises it by one, with a step in core/migrate.js (docs/ARCHITECTURE.md, Schema version).
export const RIG_VERSION = 1;

// Values of render.colorspace, the working space colors are accumulated and composited in.
// "rec709" is linear Rec. 709 (the only space before this field existed; see core/migrate.js).
// "acescg" is ACEScg (AP1 primaries, D60 white); the composite display transform and export metadata for it are applied by the renderer (docs/schema/render.md, "Working space").
export const COLORSPACES = ['rec709', 'acescg'];

// Wavelength in nanometers at which `sensor.z: "auto"` is focused, from docs/schema/sensor.md.
export const AUTO_FOCUS_LAMBDA_NM = 550;

// Surface types the tracer supports, in both core/trace.js and kernels/trace.wgsl.
export const SURFACE_TYPES = ['sphere', 'flat', 'stop', 'asphere', 'cylinder', 'biconic'];

// Normalization pads asphere coefficients to at least this many entries, A4 to A10.
export const ASPHERE_COEFFICIENTS = 4;

// Largest number of asphere coefficients a rig accepts, A4 to A22, from core/trace.js.
export { ASPHERE_MAX_COEFFICIENTS };

// Largest number of odd asphere coefficients a rig accepts, A3 to A21, from core/trace.js.
export { ASPHERE_MAX_ODD_COEFFICIENTS };
// How a plate's pixels relate to the sensor (sources.plateSqueeze): "squeezed" as the anamorphic lens recorded them, one sensor pixel per plate pixel; "desqueezed" stretched across by the lens squeeze, which is also every spherical image.
export const PLATE_SQUEEZES = ['desqueezed', 'squeezed'];

// Values of sources.mode: the plate's luminance, a position pass, a USD stage's lights, or the plate's luminance and the stage's lights together.
export const SOURCE_MODES = ['luminance', 'position', 'usd', 'luminance+usd'];
// The camera.fit choices: the lens is mapped to a 3D camera's field, or the sensor is the physical one (core/sensor.js cameraSensorWidth).
export const CAMERA_FITS = ['camera', 'physical'];

// Values of render.primarySource: the primary layer shows nothing of its own (the loaded plate is always its own layer, drawn independent of this field),
// the emitters re-rendered through the direct path, or the plate warped through the lens by the chromatic distort STMaps.
export const PRIMARY_SOURCES = ['none', 'emitters', 'relensed'];

// Values of render.flareOutput and render.plateEffectsOutput, the scale of the resolution the flare layers and the plate effects are drawn at.
export const OUTPUT_SCALES = [1, 0.5, 0.25, 0.125];

// Values of render.outputFilter, the filter that upsamples them to the output size (core/resample.js).
export const OUTPUT_FILTERS = ['hermite', 'cubic'];

// Smallest sensor.halation.radiusPx: below 2 pixels the pixel center samples of the halation kernel no longer sum to its energy within 0.1 percent (core/sensorstage.js).
export const HALATION_MIN_RADIUS_PX = 2;

// Largest sensor.olpf.spacingPx, the spot separation of the optical low pass filter in pixels.
export const RESPONSE_MAX_OLPF_PX = 4;

// Largest lensBlur.fieldSamples entry.
export const LENS_BLUR_MAX_FIELD_SAMPLES = 33;

// Range of lensBlur.pupilSamples, the rays per axis of the pupil grid of each field node.
export const LENS_BLUR_MIN_PUPIL_SAMPLES = 8;
export const LENS_BLUR_MAX_PUPIL_SAMPLES = 512;

// Largest lensBlur.maxRadiusPx: a kernel of (2 R + 1)^2 taps must fit the 2048 texel depth limit of a WebGPU 3D texture (PSF_MAX_RADIUS_PX in core/psf.js).
export const LENS_BLUR_MAX_RADIUS_PX = 22;

// What the lens blur reads outside the frame (lensBlur.edge): "black" reads nothing, "repeat" reads the nearest edge pixel.
export const LENS_BLUR_EDGES = ['black', 'repeat'];

// Values of depthOfField.mode: "draft" sends every plate pixel through the interpolated kernels, "full" also sends the pixels over exactThreshold whose kernel radius exceeds exactBlurPx through their own traced splat.
export const DEPTH_OF_FIELD_MODES = ['draft', 'full'];

// Values of depthOfField.quality, lowest first: each rung sets mode and the sample fields (DEPTH_OF_FIELD_RUNGS); "custom" keeps the fields as set.
export const DEPTH_OF_FIELD_QUALITIES = ['preview', 'low', 'medium', 'high', 'full', 'custom'];

// depthOfField.quality of a rig whose document has no depthOfField section; a section that names no quality is "custom".
export const DEPTH_OF_FIELD_DEFAULT_QUALITY = 'medium';

// The fields each rung of depthOfField.quality sets, lowest first (docs/schema/depthoffield.md, Quality).
export const DEPTH_OF_FIELD_RUNGS = [
  { mode: 'draft', bandPx: 4, nodePx: 1024, pupilSamples: 48, maxConvRadiusPx: 16, exactThreshold: 4, exactBlurPx: 1, quality: 'preview' },
  { mode: 'draft', bandPx: 2, nodePx: 384, pupilSamples: 48, maxConvRadiusPx: 32, exactThreshold: 4, exactBlurPx: 1, quality: 'low' },
  { mode: 'draft', bandPx: 1, nodePx: 256, pupilSamples: 64, maxConvRadiusPx: 64, exactThreshold: 4, exactBlurPx: 1, quality: 'medium' },
  { mode: 'draft', bandPx: 1, nodePx: 192, pupilSamples: 128, maxConvRadiusPx: 64, exactThreshold: 4, exactBlurPx: 1, quality: 'high' },
  { mode: 'full', bandPx: 1, nodePx: 192, pupilSamples: 128, maxConvRadiusPx: 64, exactThreshold: 4, exactBlurPx: 1, quality: 'full' },
];

// The fields a depthOfField.quality rung sets, without its name; null for "custom".
/** @param {string} quality */
export function depthOfFieldRung(quality) {
  const r = DEPTH_OF_FIELD_RUNGS.find((x) => x.quality === quality);
  if (!r) return null;
  const { quality: _name, ...fields } = r;
  return fields;
}

// Range of depthOfField.nodePx, the spacing of the field nodes in output pixels.
export const DEPTH_OF_FIELD_MIN_NODE_PX = 16;
export const DEPTH_OF_FIELD_MAX_NODE_PX = 1024;

// Range of depthOfField.pupilSamples, the rays per axis of each kernel's pupil grid.
export const DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES = 16;
export const DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES = 512;

// Range of depthOfField.maxConvRadiusPx, the largest kernel radius in convolution pixels.
export const DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX = 16;
export const DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX = 1024;


// Largest depthOfField.plateOverscan, the share of the frame's width and height the plate layers extend past each edge.
export const DEPTH_OF_FIELD_MAX_OVERSCAN = 1;

// Finishes of an element rim or a wall (lens.edgeFinish, surface.edgeFinish, lens.walls[n].finish), core/edgescatter.js EDGE_FINISH_PRESETS.
export const EDGE_FINISHES = ['none', 'ground', 'inked', 'anodized'];

// Defaults of a surface's figure error (surface.figure, docs/schema/surfaces.md), those of Figure in engine/lensed-core/src/lens.rs, which tests/shims.test.js compares.
export const FIGURE_DEFAULTS = { ringsNm: 0, ringsPeriodMm: 0.5, irregularityNm: 0, irregularityMm: 2, seed: 1 };

// Range of edgeScatter.pupilSamples, the rays per axis of the entrance plane grid each emitter traces for the rim and wall ledger.
export const EDGE_SCATTER_MIN_PUPIL_SAMPLES = 8;
export const EDGE_SCATTER_MAX_PUPIL_SAMPLES = 512;

// Largest edgeScatter.maxSamples, the cap on the scattered samples of one emitter.
export const EDGE_SCATTER_MAX_SAMPLES = 1000000;

// Largest ghosts.gridSize and ghosts.culledGridSize: a wavy wall path takes twice the grid, and one mesh of a 1024 grid outgrows the largest GPU buffer (lensed-gpu trace.rs).
export const MAX_GRID_SIZE = 512;

// Largest render.wavelengths, the spectral samples of a render.
export const MAX_WAVELENGTHS = 256;

// Largest count of a contamination layer's scratches (count) or smudge ridges (ridgeCount).
export const MAX_CONTAMINATION_COUNT = 10000;

// Range of edgeScatter.neighbors, the k of the k nearest landed samples that set a sample's footprint (core/edgescatter.js sampleSigmas).
export const EDGE_SCATTER_MAX_NEIGHBORS = 64;

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

// Returns "i-j" for a two reflection ghost, with the smaller index first.
export function ghostId(i, j) {
  return i < j ? `${i}-${j}` : `${j}-${i}`;
}

// Largest number of plates in sensor.stack.
export const SENSOR_STACK_MAX_PLATES = 8;

// Default plate of sensor.stack: 1 mm of N-BK7, uncoated, 0.5 mm in front of the next plate or the sensor; semiDiameterMm null takes half the sensor diagonal.
export function defaultPlate() {
  return { thicknessMm: 1, glass: 'N-BK7', coating: { type: 'none' }, gapMm: 0.5, semiDiameterMm: null };
}

// Values of sensor.dust.display: multiply every layer by the sensor dust gain map, or draw the gain map itself into the primary layer.
export const SENSOR_DUST_DISPLAYS = ['apply', 'map'];

// The default rig as JSON text, read from the module once.
let defaultRigText = null;

// Returns a complete rig with a simple lens: a front stop and an N-BK7 biconvex singlet of about 50 mm focal length.
export function defaultRig() {
  defaultRigText ??= wasm().rig_default();
  return JSON.parse(defaultRigText);
}

// Defaults of the fields of one entry of lens.walls a document may leave out (docs/schema/walls.md).
// reflectance 0.053 is the normal incidence reflectance of a dielectric of index 1.6, about that of an anodic aluminum oxide film; roughnessNm 55 is the rms roughness of a Gaussian surface with the 44.1 nm Ra reported for black anodized 6061 aluminum (rms = Ra sqrt(pi / 2)); both are assumptions, not measurements of a lens barrel.
// The surface fields (wavinessRad, wavinessMm, grooveMm, grooveDepthUm, grooveOrders, seed) default to the smooth cylinder, WALL_SURFACE_DEFAULTS in core/wallsurface.js.
export const WALL_DEFAULTS = { reflectance: 0.053, roughnessNm: 55, ...WALL_SURFACE_DEFAULTS };

// Defaults of lens.barrel, the one barrel object from which the walls are derived when the rig has no lens.walls list (docs/schema/barrel.md).
// reflectance and roughnessNm are those of WALL_DEFAULTS; clearanceMm 1 is the clearance of the rig panel's wall button, not a measurement.
// lens.barrel.throat, the mount throat's own fields, has its defaults in THROAT_DEFAULTS, which normalization fills in.
export const BARREL_DEFAULTS = { enabled: false, gain: 1, clearanceMm: 1, reflectance: WALL_DEFAULTS.reflectance, roughnessNm: WALL_DEFAULTS.roughnessNm, finish: 'none', ...WALL_SURFACE_DEFAULTS };

// The fields of lens.barrel.throat, the wall behind the last surface, that it takes in place of the barrel's when enabled is true.
export const THROAT_FIELDS = ['clearanceMm', 'reflectance', 'roughnessNm', 'finish', 'wavinessRad', 'wavinessMm', 'grooveMm', 'grooveDepthUm', 'grooveOrders'];

// Defaults of lens.barrel.throat: off, so the throat takes the barrel's fields, and otherwise the barrel's defaults.
export const THROAT_DEFAULTS = { enabled: false, ...Object.fromEntries(THROAT_FIELDS.map((k) => [k, BARREL_DEFAULTS[k]])) };

// The gain of the barrel layer, which holds every wall path (core/ghosts.js isWallGhostId), of a normalized rig's lens: lens.barrel.gain, or 1 for a wall list with no lens.barrel.
export function barrelGain(lens) {
  return lens && isObject(lens.barrel) ? lens.barrel.gain : 1;
}

// Defaults of lens.hood, the lens hood in front of the first surface (docs/schema/hood.md): off, 50 mm long, its opening derived ("auto") so it clears the frame's field of view by 2 degrees.
// lengthMm 50 and marginDeg 2 are assumptions, not a measured hood.
export const HOOD_DEFAULTS = { enabled: false, lengthMm: 50, openingRadiusMm: 'auto', marginDeg: 2 };

// The aperture a hood stands for, {z, radius, pupilZ, pupilRadius}: its front opening, lengthMm in front of the first surface's vertex, with the entrance pupil at the rig's f-number for hoodPassFraction.
// The hood is a tube or cone from the first surface's rim to the opening; a straight ray that passes the first surface inside its rim and the opening inside its radius stays inside the convex tube between them, so the opening alone decides.
// "auto" sets the radius to the first surface's semi diameter plus lengthMm tan(theta + marginDeg), with tan(theta) = hypot(half width / |eflX|, half height / |efl|) the frame corner's field: the hood passes every ray bound for the frame and cuts light from further out.
export function hoodAperture(lens, sensor, hood, fNumber) {
  const v = lensHandle(lens).hood_aperture(sensor.width, sensor.height, JSON.stringify(hood), fNumber);
  return { z: v[0], radius: v[1], pupilZ: v[2], pupilRadius: v[3] };
}

// Samples per side of the square grid over the entrance pupil that hoodPassFraction counts on, the same in every engine.
export const HOOD_PASS_SAMPLES = 32;

// The share of an emitter's light the hood lets through, in [0, 1], among the light that reaches the first surface inside its rim: rays of the parallel beam from direction `dir` (toward the source, dir[2] < 0) through a HOOD_PASS_SAMPLES square grid of points on the entrance pupil disk, counting those that cross the first surface's vertex plane inside its semi diameter, and among them those that also cross the hood's opening inside its radius.
// The front rim alone vignettes the beam off axis (the cat's eye), so the share is taken among the rays it lets through; when none does (a source far outside the field), it is the share of the whole beam that crosses the opening, so the hood still cuts the layers that are not traced. 1 without a hood.
// The layers that are not traced (glare, starburst without field dependence, lens contamination, halation) take it as a factor on the emitter's light; the traced paths cut at the opening ray by ray (core/trace.js).
export function hoodPassFraction(lens, dir) {
  if (!lens.hoodAperture || !(dir[2] < 0)) return 1;
  return lensHandle(lens).hood_pass_fraction(dir[0], dir[1], dir[2]);
}

// The emitters with their light scaled by hoodPassFraction; the list itself when the lens has no hood.
export function hoodScaledEmitters(lens, emitters) {
  if (!lens.hoodAperture || !Array.isArray(emitters)) return emitters;
  return emitters.map((e) => {
    const f = hoodPassFraction(lens, e.dir);
    return f === 1 ? e : { ...e, radiance: e.radiance.map((v) => v * f) };
  });
}

// The walls lens.barrel stands for, on a laid out surface list (with the sensor stack plates) and the sensor plane z: one wall per air gap between two surfaces, radius the larger semi diameter of the two plus clearanceMm, from the rim of the first surface to the rim of the second (each rim at its vertex z plus its sag at the semi diameter).
// Lengths are written to 1e-4 mm: radii rounded, starts rounded up and ends rounded down, so a wall stays inside its gap.
// Behind the last surface the mount throat runs from its rim to the sensor, at the larger of the last semi diameter and the frame's half diagonal plus clearanceMm, so it never cuts light bound for the frame (light from inside the last rim toward the frame stays inside that radius).
// Every wall takes the barrel's reflectance, roughnessNm, finish, and surface fields; wall n's seed is the barrel's seed plus n, so the walls do not repeat one waviness.
// The mount throat takes the fields of lens.barrel.throat (THROAT_FIELDS, its clearance included) in place of the barrel's when throat.enabled is true.
export function barrelWalls(surfaces, sensor, barrel) {
  return JSON.parse(wasm().rig_barrel_walls(JSON.stringify(surfaces), sensor.width, sensor.height, sensor.z, JSON.stringify(barrel)));
}

// Returns the air gap a wall of lens.walls lies in: the index k of the surface whose vertex plane begins the gap, the largest k with vertexZ <= zStartMm, or -1 before the first surface.
// The gap after the last surface reaches the sensor (the mount throat).
// `surfaces` must have vertexZ laid out.
export function wallGap(surfaces, wall) {
  const vertexZ = new Float64Array(surfaces.length);
  for (let i = 0; i < surfaces.length; i++) vertexZ[i] = surfaces[i].vertexZ;
  return wasm().rig_wall_gap(vertexZ, wall.zStartMm);
}

// True when a member of `v`, at any depth, holds undefined, which JSON text leaves out.
function hasUndefinedMember(v) {
  if (v === null || typeof v !== 'object') return false;
  return Object.values(v).some((x) => x === undefined || hasUndefinedMember(x));
}

// The result of `check` (a validation of JSON text) for a document whose members may hold undefined.
// A member that holds undefined is reported as an unknown field when it is not a field of the schema, as one with a value would be: the unknown field warnings come from the document with those members written as null.
function validatedWithUndefined(doc, check) {
  const result = JSON.parse(check(JSON.stringify(doc)));
  if (!hasUndefinedMember(doc)) return result;
  const probe = JSON.parse(check(JSON.stringify(doc, (_k, v) => (v === undefined ? null : v))));
  const kept = (w) => result.warnings.includes(w) || w.endsWith(': unknown field') || w.startsWith('meta.writtenBy: ');
  return { ...result, warnings: probe.warnings.filter(kept) };
}

// Returns {ok, errors, warnings} for a rig against the current schema; missing sections and fields that have defaults are not errors.
// A field this build does not know is a warning, not an error: one "<path>: unknown field" line per field in document order, then, when there is one and the document records its writer, "meta.writtenBy: written by <writer>".
// The field is kept as it is.
// A document at an older known schema version is not migrated here, so its old field values are checked against the current schema as is; migrate it with core/migrate.js (or call normalizeRig, which migrates first) before validating it this way.
// A document whose version is newer than this build knows is rejected with a clear message.
export function validateRig(rig) {
  if (!isObject(rig)) return { ok: false, errors: ['rig: must be an object'], warnings: [] };
  return validatedWithUndefined(rig, (text) => wasm().rig_validate(text));
}

// Returns the document with meta.writtenBy set to "<host> <version>", the host and the version of the build that writes it (core/version.js).
// A scene's inline rig takes it too; the input is not changed.
export function withWrittenBy(doc, host) {
  if (!isObject(doc)) return doc;
  const out = { ...doc, meta: { ...(isObject(doc.meta) ? doc.meta : {}), writtenBy: `${host} ${LENSED_VERSION}` } };
  if (out.kind === 'scene' && isObject(out.rig) && typeof out.rig.path !== 'string') out.rig = withWrittenBy(out.rig, host);
  return out;
}

// The active area of the sensor plane for core/trace.js: {halfWidth, halfHeight, x, y} in mm when sensor.activeArea is enabled, null for the plane without an edge.
export function activeArea(sensor) {
  const a = sensor.activeArea;
  if (!a || !a.enabled) return null;
  return { halfWidth: 0.5 * (a.widthMm ?? sensor.width), halfHeight: 0.5 * (a.heightMm ?? sensor.height), x: a.offsetXMm, y: a.offsetYMm };
}

// Whether a rig document's own wall list (lens.walls) is the list its barrel derives (barrelWalls): the same walls with the same fields once both are normalized, apart from the seed.
// A derived wall takes the barrel's seed plus its index, and a list written with one seed for every wall is such a copy too, so the seed alone does not tell a copy from a list of the rig's own.
// A document made from the rig gives such a list back to the barrel (docFromRig in host/web/app.js), so switching the barrel off or removing walls takes effect.
export function wallsAreBarrels(rig) {
  const lens = rig?.lens;
  if (!isObject(lens?.barrel) || !Array.isArray(lens.walls) || lens.walls.length === 0) return false;
  let own;
  let derived;
  try {
    own = normalizeRig({ ...rig, lens: { ...lens, barrel: { ...lens.barrel, enabled: true } } }).lens.walls;
    const { walls, ...rest } = lens;
    derived = normalizeRig({ ...rig, lens: { ...rest, barrel: { ...lens.barrel, enabled: true } } }).lens.walls;
  } catch {
    return false;
  }
  const key = (w) => JSON.stringify(Object.keys(w).filter((k) => k !== 'seed').sort().map((k) => [k, w[k]]));
  return own.length === derived.length && own.every((w, n) => key(w) === key(derived[n]));
}

// Returns a new rig migrated to the current schema version, with defaults filled, `vertexZ` on every surface, and `sensor.z` resolved when it is "auto".
// Auto focus places the sensor on the image of an axial object at sensor.focusDistanceMm, at 550 nm, on the plane of sensor.focusPlane: least RMS spot through the iris ("best") or the paraxial image ("paraxial").
// The sensor stack plates are laid out as surfaces marked `plate` behind the lens, and an enabled barrel stands for the walls when the rig has no lens.walls list.
// The document crosses to the module as JSON text, so the result holds what JSON holds.
// Three parts are attached to the lens and are not enumerable, so they never serialize into a rig document: lens.sensorPlane ({z, reflectance, irCut, activeArea}, the sensor plane for ghost paths that reflect at the sensor), lens.hoodAperture (the hood's front opening while lens.hood is enabled), and lens.irisFace (the iris front face while iris.faceReflectance is above 0).
// lens.wallsFromBarrel, not enumerable either, marks walls derived from the barrel, so a document made from the normalized rig leaves them to the barrel.
// Throws on invalid input with a message naming the field.
export function normalizeRig(rig) {
  if (!isObject(rig)) throw new Error('rig: must be an object');
  const r = JSON.parse(wasm().rig_normalize(JSON.stringify(rig)));
  return attachLensParts(r.rig, r);
}

// Attaches to the lens of a normalized rig the parts the module returned beside it, {sensorPlane, hoodAperture, irisFace, wallsFromBarrel}, none of them enumerable, and returns the rig.
export function attachLensParts(rig, parts) {
  if (parts.wallsFromBarrel) Object.defineProperty(rig.lens, 'wallsFromBarrel', { value: true, enumerable: false });
  Object.defineProperty(rig.lens, 'sensorPlane', { value: parts.sensorPlane, enumerable: false, writable: true, configurable: true });
  if (parts.hoodAperture) Object.defineProperty(rig.lens, 'hoodAperture', { value: parts.hoodAperture, enumerable: false, writable: true, configurable: true });
  if (parts.irisFace) Object.defineProperty(rig.lens, 'irisFace', { value: parts.irisFace, enumerable: false, writable: true, configurable: true });
  return rig;
}
