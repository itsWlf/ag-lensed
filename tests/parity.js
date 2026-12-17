// Parity test: traces a fixed set of rays with core/trace.js and with kernels/trace.wgsl and compares them.
// Loads lenses/dgauss.50mm.json when present, otherwise defaultRig().
// A second rig made from it by surfaceTypesRig adds asphere and cylinder surfaces and an IR cut filter on the sensor plane, and a third made by highOrderRig makes its first and last spheres aspheres with every term from A4 to A22; all three rigs must pass.
// A fifth rig made by biconicRig turns its first and last spheres into biconics and puts a biconic pair in front, with a ghost that reflects at a biconic.
// A rig made by figureRig gives every surface but the stop a figure error, ripple and irregularity.
// A rig made by oddAsphereRig gives its first and last spheres odd asphere terms A3 to A21 and the first an A2 term, and puts a plate with an asphere on a plano base in front, with a ghost that reflects at an asphere.
// A sixth rig made by sensorStackRig adds two sensor stack plates and an active area smaller than the sensor, with a ghost that reflects at a plate face and a sensor reflection ghost cut by the active area.
// Asphere rim check: the sag and slope of HIGH_ORDER_SURFACE (A4 to A22, semi diameter 60 mm), and of the same surface with the odd terms ODD_RIM_MM and the A2 term A2_RIM_MM, from asphereSag in trace.wgsl against core/trace.js at SAG_POINTS heights out to the rim, within SAG_THRESHOLD_MM.
// Rays per rig: the direct path and up to three ghost paths, plus the best sensor reflection ghost on both rigs and on the second rig the best ghost reflecting at an asphere and at a cylinder, five wavelengths, 200 rays in total.
// The position threshold is 1e-3 mm, from docs/MODULES.md.
// Energy check: the brightest lens ghost of one emitter is rendered with render.ghostScale 1 and 0.25, read back, and summed.
// The two sums must agree within 2 percent, since ghost pixel values are irradiance and the composite upsamples bilinearly.
// Sensor stage check: the halation of one emitter is rendered on its own, read back, and summed times the pixel area, and must match the energy core/sensorstage.js documents within 1 percent.
// Bloom is checked in emitter mode on one emitter and in plate mode on a synthetic plate: the primary layer is read back alone, and the bloom layer read back alone must sum to gain times the summed excess of the primary layer over the threshold within 1 percent.
// The plate check also reads the bloom profile around a light 1 stop and one 10 stops over the threshold, at 0, 10, and 40 pixels from its center.
// Plate pass check: the plate drawn at twice its resolution must keep its integral within 1 percent.
// Coating checks: a fourth rig gives every air to glass surface of the base rig a multilayer preset (STACK_PRESETS in turn), and its ray throughput must match within THROUGHPUT_REL_THRESHOLD relative.
// fresnelR in trace.wgsl is also evaluated for every stack surface of that rig at COATING_ANGLES_DEG, every wavelength, and both directions of travel, and must match fresnel in core/trace.js within COATING_R_THRESHOLD.
// Radiance check: on the default singlet rig, an emitter of radiance RADIANCE_EMITTER.radiance at the field and size of RADIANCE_EMITTER must render no primary or ghost pixel above that radiance, within 1 percent (the brightness theorem).
// The in focus double Gauss primary of an on axis emitter must keep its energy within 1 percent with the radiance cap on and off, and against a point emitter of the same flux (angular radius below a pixel), and the singlet primary with the cap on and off.
// The radius of that double Gauss disc, from the area of its pixels above half its peak, must be efl tan a within 5 percent (the extended source footprint, kernels/ghost_quads.wgsl).
// Layer stack check (host/web/panes/layers.js): with a plate loaded and the view exposure stacked to 6 stops through readback(), a plate pixel away from any source must be unchanged, and the same pixel must read 0 with the plate view switched off.
// Soloing one ghost by enabling only its rig.ghosts.overrides entry, as the layer panel does, must read back the same energy as the renderer's own isolate option for that ghost.
// Stage checks (tests/parity_stages.js): kernels/psf.wgsl, kernels/resample.wgsl, kernels/response.wgsl, and the patterns of kernels/contamination.wgsl drawn through the engine against applyPsf, resample, sensorResponse, and dustHaloAt and scatterValueAt of core/.
// Culled ghosts check (ghosts.culledGridSize): with one dim source on the base rig, the ghost layer with the culled pairs drawn on the coarse grid must hold at least CULLED_MIN_FRACTION of the unculled energy and more than with them dropped, and the brightest kept ghost isolated must read back the same with and without the coarse range.

import { defaultRig, normalizeRig } from '../core/rig.js';
import { traceRay, encounterSequence, propagateToZ, asphereSag, fresnel, mediumIndices, arrivesFromOuter } from '../core/trace.js';
import { isAir } from '../core/glass.js';
import { layoutSurfaces } from '../core/prescription.js';
import { enumerateGhosts, ghostIrisBlur, ghostPath, ghostPathOf, isWallGhostId } from '../core/ghosts.js';
import { irisEdgeRadius, irisScale as irisScaleOf, irisArea } from '../core/iris.js';
import { edgeScatterSplats, patternLayerSize } from '../core/edgescatter.js';
import { paraxialTrace } from '../core/sensor.js';
import { wavelengthSamples, spectralRGBWeights, rgbToSpectrumWeights, luminance } from '../core/color.js';
import { emitterFactor, sensorStageGeometry } from '../core/sensorstage.js';
import { REC709_LUMA } from '../core/color.js';
import { starburstTexture, starburstFieldPlace, starburstCutGrid, starburstCutMask, starburstBucketAzimuth, starburstTexelMm, chiefRayImage, deliveredShare } from '../core/starburst.js';
import { emitterLayerColor } from '../core/spectra.js';
import { createRenderer, requestRendererDevice } from '../host/web/gpu/renderer.js';
import {
  packSurfaces, packMedia, packLensInfo, encodeEncounters, createBufferWith, loadKernel, compileModule,
} from '../host/web/gpu/lensBuffers.js';
import { loadWasm } from '../host/web/wasmLoader.js';
import { lensBlurCheck, resampleCheck, responseCheck, contaminationCheck, PSF_TOLERANCE, RESAMPLE_TOLERANCE, RESPONSE_TOLERANCE, RESPONSE_MISMATCH_FRACTION, RESPONSE_AHD_MISMATCH_FRACTION, CONTAMINATION_TOLERANCE } from './parity_stages.js';

await loadWasm();

const RAY_COUNT = 200;
const WAVELENGTHS = 5;
const GHOST_PATHS = 3;
const POSITION_THRESHOLD_MM = 1e-3;
const ENERGY_TOLERANCE = 0.02;
const ENERGY_SCALES = [1, 0.25];
const SENSOR_STAGE_TOLERANCE = 0.01;
const RADIANCE_TOLERANCE = 0.01;
// Presets given in turn to the air to glass surfaces of the stack coated rig.
const STACK_PRESETS = ['multicoat-1970s', 'broadband-modern', 'vintage-amber-double', 'nanostructure-graded', 'qhq-broadband'];
// Largest relative throughput error per ray on the stack coated rig.
const THROUGHPUT_REL_THRESHOLD = 1e-3;
// Incidence angles of the fresnelR check, and its largest absolute reflectance error.
const COATING_ANGLES_DEG = [0, 10, 20, 30, 40, 50, 60, 70, 80];
const COATING_R_THRESHOLD = 1e-5;
// Largest relative error of the double Gauss disc radius against efl tan a.
const DISC_RADIUS_TOLERANCE = 0.05;

// Asphere for the rim check: paraboloid base, semi diameter 60 mm, and the sag contribution at the rim of each term from A4 to A22 in millimeters.
const HIGH_ORDER_RIM_MM = [0.8, -0.3, 0.12, -0.05, 0.03, -0.02, 0.015, -0.01, 0.008, -0.004];
const HIGH_ORDER_SURFACE = { type: 'asphere', radius: 150, conic: -1, semiDiameter: 60, thickness: 0, glass: 'air', coating: { type: 'none' } };
// Sag contribution at the rim of each odd term from A3 to A21 and of the A2 term, in millimeters, for the odd term rim check.
const ODD_RIM_MM = [0.6, -0.25, 0.1, -0.05, 0.03, -0.02, 0.012, -0.008, 0.005, -0.003];
const A2_RIM_MM = 0.5;
const SAG_POINTS = 601;
const SAG_THRESHOLD_MM = 1e-4;

// Sag contribution at the rim of each term from A4 to A22 in millimeters for the first and last aspheres of highOrderRig.
const RIG_RIM_MM = [[0.05, -0.03, 0.02, -0.015, 0.012, -0.01, 0.008, -0.006, 0.005, -0.004], [-0.04, 0.025, -0.02, 0.015, -0.01, 0.008, -0.006, 0.005, -0.004, 0.003]];

// Coefficients A4 to A22 in millimeter units whose terms contribute rim[j] millimeters at the semi diameter.
function coefficientsFromRim(rim, semiDiameter) {
  return rim.map((b, j) => b / semiDiameter ** (2 * j + 4));
}

// Odd coefficients A3 to A21 in millimeter units whose terms contribute rim[j] millimeters at the semi diameter.
function oddCoefficientsFromRim(rim, semiDiameter) {
  return rim.map((b, j) => b / semiDiameter ** (2 * j + 3));
}

// Sag contribution at the rim of each odd term from A3 to A21 in millimeters for the first and last aspheres of oddAsphereRig, and of the A2 term of the first.
const RIG_ODD_RIM_MM = [[0.04, -0.03, 0.02, -0.015, 0.012, -0.01, 0.008, -0.006, 0.005, -0.004], [-0.03, 0.02, -0.015, 0.012, -0.01, 0.008, -0.006, 0.005, -0.004, 0.003]];
const RIG_A2_RIM_MM = 0.06;

// Emitter for the radiance check: field angles in degrees, gray radiance, and angular radius in degrees.
const RADIANCE_EMITTER = { xDeg: 15.7, yDeg: 9.6, radiance: 24, radiusDeg: 0.5 };

// Emitter for the energy part of the radiance check: on axis, same radiance and size.
const AXIS_EMITTER = { xDeg: 0, yDeg: 0, radiance: 24, radiusDeg: 0.5 };

// Emitter for the sensor stage check: field angles in degrees, radiance per channel, and angular radius in degrees.
const SENSOR_STAGE_EMITTER = { xDeg: 3, yDeg: 2, radiance: [20000, 10000, 5000], radiusDeg: 0.05 };

// Synthetic plate for the bloom check: half the sensor resolution, a dark background, and square lights {col, row, size, stops} with stops over the bloom threshold.
const BLOOM_PLATE = {
  scale: 0.5,
  background: 0.02,
  lights: [{ col: 240, row: 320, size: 2, stops: 1 }, { col: 720, row: 320, size: 2, stops: 10 }, { col: 480, row: 120, size: 6, stops: 4 }],
};

// Distances in sensor pixels at which the bloom profile is read.
const PROFILE_PX = [0, 10, 40];

// Emitter for the energy check: field angles in degrees, gray radiance, and angular radius in degrees.
const ENERGY_EMITTER = { xDeg: 3, yDeg: 2, radiance: 8, radiusDeg: 0.1 };
// Culled ghosts check: a dim source, so ghosts.minEnergy culls most pairs, the minEnergy used, the coarse grid size, and the least share of the unculled ghost energy the coarse grid must draw.
const CULLED_EMITTER = { xDeg: 12, yDeg: 5, radiance: 0.5, radiusDeg: 0.3 };
const CULLED_MIN_ENERGY = 1e-5;
const CULLED_GRID_SIZE = 8;
const CULLED_MIN_FRACTION = 0.9;
// Edge diffraction check (ghosts.edgeDiffraction): the ghost layer energy with it on must match the energy with it off within DIFFRACTION_ENERGY_TOLERANCE, and the edge energy (the summed squared difference between neighboring pixels, which a ramp over n pixels divides by n where a step keeps it) of the drawn ghost with the largest iris blur, isolated, must fall below DIFFRACTION_VARIATION_MAX of its sharp edge energy.
const DIFFRACTION_EMITTER = { xDeg: 12, yDeg: 5, radiance: 300, radiusDeg: 0.3 };
const DIFFRACTION_ENERGY_TOLERANCE = 0.01;
const DIFFRACTION_VARIATION_MAX = 0.9;
// Grid level of detail check (ghosts.cellPixels): with one bright source and no culling, the ghost layer at the default cell allowance must hold the energy of the layer with every pair on the full grid within LOD_ENERGY_TOLERANCE, differ from it by at most LOD_PEAK_TOLERANCE of its peak anywhere, and trace some pairs on a coarser grid.
const LOD_EMITTER = { xDeg: 12, yDeg: 5, radiance: 300, radiusDeg: 0.3 };
const LOD_ENERGY_TOLERANCE = 0.01;
const LOD_PEAK_TOLERANCE = 0.05;
// Field dependent starburst check: one source off axis on the double Gauss wide open, the pattern at the lens rigs' size.
const FIELD_STARBURST_EMITTER = { xDeg: 11, yDeg: 5, radiance: 300, radiusDeg: 0.3 };
const FIELD_STARBURST_SIZE = 40;
// Largest relative error of the drawn energy ratio against the JavaScript reference, largest orientation error in degrees, and largest relative error of the anisotropy.
const FIELD_STARBURST_ENERGY_TOLERANCE = 0.02;
const FIELD_STARBURST_ANGLE_TOLERANCE_DEG = 2;
const FIELD_STARBURST_ANISOTROPY_TOLERANCE = 0.05;
// Line spectrum layer check: a sodium source and the largest chromaticity difference of its layers from its traced color.
const SODIUM_EMITTER = { xDeg: 6, yDeg: 4, radiance: 300, radiusDeg: 0.3 };
const SODIUM_CHROMA_TOLERANCE = 2e-3;
// Edge flare paths check: one source on the iris face rig, the wavelength count it is drawn at, the CPU grid per side, and the largest relative error of a path's energy over the direct path's against the CPU trace.
const EDGE_FLARE_EMITTER = { xDeg: 9, yDeg: 4, radiance: 300, radiusDeg: 0.5 };
const EDGE_FLARE_WAVELENGTHS = 3;
const EDGE_FLARE_GRID = 240;
const EDGE_FLARE_TOLERANCE = 0.02;
// The mount throat's wall path again with the throat wavy (lens.walls[n].wavinessRad), drawn as facet cells (kernels/ghost_grid.wgsl): its energy over the direct path's against the CPU trace of the same surface ray by ray (cpuPathEnergy with wallFacets), within ROUGH_WALL_TOLERANCE.
// The splats spread a ray's light over the region its neighbors land in, part of which falls past the frame edge, where the CPU trace counts the ray as landed or not; so the tolerance is wide.
// No pixel of the wall path's image may exceed ROUGH_WALL_DOT_LIMIT times the mean of its window (isolatedPeakRatio): a wavy wall gives a spray of soft streaks, not dots or blocks.
const ROUGH_WALL_WAVINESS = 0.08;
const ROUGH_WALL_TOLERANCE = 0.2;
const ROUGH_WALL_DOT_LIMIT = 3;
// The GPU's image of the wavy wall path must match the same surface traced ray by ray on the CPU and binned (cpuPathImage): the Pearson correlation of the two images, blurred by ROUGH_WALL_BLUR_PX, over the frame, at least ROUGH_WALL_CORRELATION.
// The CPU image samples the pupil box the probe pass finds live at ROUGH_WALL_IMAGE_GRID by ROUGH_WALL_IMAGE_GRID rays.
const ROUGH_WALL_CORRELATION = 0.85;
const ROUGH_WALL_BLUR_PX = 6;
const ROUGH_WALL_IMAGE_GRID = 1000;
// Walls of the walls rig and the edge flare check (lens.walls on the double Gauss): a wall in the air gap after surface 4, and a mount throat.
const PARITY_WALLS = [{ radiusMm: 9.5, zStartMm: 11.5, zEndMm: 16.5 }, { radiusMm: 13, zStartMm: 33, zEndMm: 60 }];
// Surface of the wavy, grooved walls rig: a waviness of 0.02 rad over 1 mm, and on the throat grooves of 0.1 mm pitch and 0.5 um amplitude with orders to 3.
const PARITY_WALL_SURFACE = { wavinessRad: 0.02, wavinessMm: 1, grooveMm: 0.1, grooveDepthUm: 0.5, grooveOrders: 3 };
// Relative tolerance of the barrel and edge scatter layer split (layerSplitCheck): the same draw read back twice, and a gain of 2, which the float layers carry within rounding.
const LAYER_SPLIT_TOLERANCE = 1e-4;

// Source of the wall path check, near the field edge, where light behind the last surface meets the throat.
const WALL_EMITTER = { xDeg: 17, yDeg: 5, radiance: 300, radiusDeg: 0.3 };
// Finishes of the edge scatter check (lens.edgeFinish on the walls rig, and the throat's finish), and its tolerance on the scatter energy over the direct path's.
const EDGE_SCATTER_FINISH = 'inked';
const EDGE_SCATTER_WALL_FINISH = 'anodized';
const EDGE_SCATTER_TOLERANCE = 0.01;
// Isolated peaks in the edge scatter layer of one source: the largest ratio of a pixel, per channel, to the mean of the window of 2 EDGE_SCATTER_DOT_WINDOW + 1 pattern layer pixels around it, over the pixels at least EDGE_SCATTER_DOT_FLOOR of the channel's peak.
// One splat of 2 pixels alone gives about 9 (the dots of a sample drawn at the smallest footprint); a smooth layer gives about 1.
const EDGE_SCATTER_DOT_WINDOW = 7;
const EDGE_SCATTER_DOT_FLOOR = 0.01;
const EDGE_SCATTER_DOT_LIMIT = 3;

// Rays sample the entrance pupil out to this fraction of its radius, and field angles out to this fraction of the half diagonal field.
const PUPIL_FRACTION = 0.8;
const FIELD_FRACTION = 0.7;

const log = document.getElementById('log');
const verdict = document.getElementById('verdict');
const energyVerdict = document.getElementById('energy');
const sensorVerdict = document.getElementById('sensor');
const radianceVerdict = document.getElementById('radiance');
const layersVerdict = document.getElementById('layers');
const culledVerdict = document.getElementById('culled');
const diffractionVerdict = document.getElementById('diffraction');
const lodVerdict = document.getElementById('lod');
const fieldStarburstVerdict = document.getElementById('fieldStarburst');
const sodiumVerdict = document.getElementById('sodium');
const edgeFlaresVerdict = document.getElementById('edgeFlares');
const lensBlurVerdict = document.getElementById('lensBlur');
const resampleVerdict = document.getElementById('resample');
const responseVerdict = document.getElementById('response');
const contaminationVerdict = document.getElementById('contamination');

function print(line) {
  log.textContent += `${line}\n`;
}

const PARITY_KERNEL = /* wgsl */ `
struct ParityRay {
  origin: vec3f,
  wave: u32,
  dir: vec3f,
  path: u32,
};

struct ParityPath {
  encStart: u32,
  encCount: u32,
  pad0: u32,
  pad1: u32,
};

struct ParityOut {
  pos: vec3f,
  alive: u32,
  sensor: vec3f,
  throughput: f32,
  dir: vec3f,
  sensorHit: u32,
  stopUV: vec2f,
  pad0: vec2f,
};

@group(1) @binding(0) var<storage, read> rays: array<ParityRay>;
@group(1) @binding(1) var<storage, read> paths: array<ParityPath>;
@group(1) @binding(2) var<storage, read_write> results: array<ParityOut>;

@compute @workgroup_size(64)
fn parity(@builtin(global_invocation_id) gid: vec3u) {
  let i = gid.x;
  if (i >= arrayLength(&rays)) {
    return;
  }
  let ray = rays[i];
  let path = paths[ray.path];
  let r = traceRay(ray.origin, ray.dir, ray.wave, path.encStart, path.encCount, true, vec2f(0.0));
  let s = propagateToZ(r.pos, r.dir, lensInfo.sensorZ);
  var out: ParityOut;
  out.pos = r.pos;
  out.alive = select(0u, 1u, r.alive);
  out.sensor = s.xyz;
  out.sensorHit = select(0u, 1u, s.w != 0.0);
  out.throughput = r.throughput;
  out.dir = r.dir;
  out.stopUV = r.stopUV;
  results[i] = out;
}
`;

async function loadRig() {
  try {
    const res = await fetch('../lenses/dgauss.50mm.json', { cache: 'no-store' });
    if (res.ok) return { rig: await res.json(), source: 'lenses/dgauss.50mm.json' };
  } catch (err) {
    void err;
  }
  return { rig: defaultRig(), source: 'defaultRig()' };
}

// Deterministic rays: sunflower points on the entrance pupil, field angles on a spiral, backed off to in front of the first surface.
function makeRayGeometry(lens, para, rig, count) {
  const sd0 = lens.surfaces[0].semiDiameter;
  const startZ = -2 * sd0;
  const halfDiagonal = 0.5 * Math.hypot(rig.sensor.width, rig.sensor.height);
  const tanMax = FIELD_FRACTION * halfDiagonal / Math.abs(para.efl);
  const golden = Math.PI * (3 - Math.sqrt(5));
  const out = [];
  for (let i = 0; i < count; i++) {
    const rr = PUPIL_FRACTION * para.entrancePupilRadius * Math.sqrt((i + 0.5) / count);
    const a = i * golden;
    const qx = rr * Math.cos(a);
    const qy = rr * Math.sin(a);
    const ft = tanMax * ((i * 7) % count) / count;
    const fa = i * 2.399 + 1.0;
    const dir = [ft * Math.cos(fa), ft * Math.sin(fa), 1];
    const s = (startZ - para.entrancePupilZ) / dir[2];
    out.push({ origin: [qx + s * dir[0], qy + s * dir[1], startZ], dir });
  }
  return out;
}

// Rig with every surface type: the first and last spheres become even aspheres, and a reverse Galilean cylinder pair with a 1.5 squeeze goes in front.
// The cylinder axes are turned 0.2 rad from y so both components of the power direction are exercised.
function surfaceTypesRig(base) {
  const rig = structuredClone(base);
  // An IR cut filter with its edge inside the traced band, so the sensor reflection ghost's throughput differs at every wavelength.
  rig.sensor = { ...rig.sensor, irCut: { enabled: true, edgeNm: 560, widthNm: 30, reflectance: 0.8 } };
  const surfaces = rig.lens.surfaces;
  const spheres = surfaces.map((x, k) => (x.type === 'sphere' ? k : -1)).filter((k) => k >= 0);
  const first = spheres[0];
  const last = spheres[spheres.length - 1];
  surfaces[first] = { ...surfaces[first], type: 'asphere', conic: -0.4, coefficients: [-2e-6, 1e-9, 0, 0] };
  surfaces[last] = { ...surfaces[last], type: 'asphere', conic: 1.2, coefficients: [3e-6, -4e-9, 0, 0] };
  const glass = { n: 1.5, v: 60 };
  const coating = { type: 'quarterwave', n: 1.38, lambda: 550 };
  // Plano concave cylinder of focal length -40, an air gap of -40 + 60 mm, and a plano convex cylinder of focal length 60.
  const front = [
    { type: 'flat', radius: 0, thickness: 2, glass, semiDiameter: 16, coating },
    { type: 'cylinder', radius: 20, axis: 0.2, thickness: 20, glass: 'air', semiDiameter: 16, coating },
    { type: 'cylinder', radius: 30, axis: 0.2, thickness: 4, glass, semiDiameter: 16, coating },
    { type: 'flat', radius: 0, thickness: 3, glass: 'air', semiDiameter: 16, coating },
  ];
  rig.lens.surfaces = [...front, ...surfaces];
  rig.name = `${base.name || 'unnamed'} with aspheres and cylinders`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig with a two plate sensor stack (sensor.stack) and an active area of 0.4 times the sensor, off center (sensor.activeArea), so sensor ghost rays land on both sides of its edge and a ghost reflects at a plate face.
function sensorStackRig(base) {
  const rig = structuredClone(base);
  rig.sensor = {
    ...rig.sensor,
    stack: [
      { thicknessMm: 1.45, glass: 'N-BK7', coating: { type: 'preset', name: 'broadband-modern' }, gapMm: 0.5, semiDiameterMm: null },
      { thicknessMm: 0.8, glass: { n: 1.52, v: 60 }, coating: { type: 'quarterwave', n: 1.38, lambda: 550 }, gapMm: 0.4, semiDiameterMm: null },
    ],
    activeArea: { enabled: true, widthMm: 0.4 * rig.sensor.width, heightMm: 0.4 * rig.sensor.height, offsetXMm: 1.5, offsetYMm: -1 },
  };
  rig.name = `${base.name || 'unnamed'} with a sensor stack`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig whose first and last spheres become biconics, radiusX 1.15 times the sphere radius and radiusY the sphere radius, with conics and the frame turned 0.25 rad, behind a front pair of biconics with different radii in x and y.
function biconicRig(base) {
  const rig = structuredClone(base);
  const surfaces = rig.lens.surfaces;
  const spheres = surfaces.map((x, k) => (x.type === 'sphere' ? k : -1)).filter((k) => k >= 0);
  [spheres[0], spheres[spheres.length - 1]].forEach((k, i) => {
    const { radius, ...rest } = surfaces[k];
    surfaces[k] = { ...rest, type: 'biconic', radius: 0, radiusX: 1.15 * radius, radiusY: radius, conicX: i ? -0.5 : -0.3, conicY: i ? -0.2 : 0, axis: 0.25 };
  });
  const glass = { n: 1.5, v: 60 };
  const coating = { type: 'quarterwave', n: 1.38, lambda: 550 };
  const front = [
    { type: 'flat', radius: 0, thickness: 2, glass, semiDiameter: 16, coating },
    { type: 'biconic', radius: 0, radiusX: 20, radiusY: 60, conicX: 0, conicY: 0, axis: 0.25, thickness: 20, glass: 'air', semiDiameter: 16, coating },
    { type: 'biconic', radius: 0, radiusX: 30, radiusY: -80, conicX: -0.4, conicY: 0, axis: 0.25, thickness: 4, glass, semiDiameter: 16, coating },
    { type: 'flat', radius: 0, thickness: 3, glass: 'air', semiDiameter: 16, coating },
  ];
  rig.lens.surfaces = [...front, ...surfaces];
  rig.name = `${base.name || 'unnamed'} with biconics`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig with an iris front face (iris.faceReflectance), stopped down so the face covers most of the stop, and a barrel radius beyond the stop's semi diameter.
function irisFaceRig(base) {
  const rig = structuredClone(base);
  const stop = rig.lens.surfaces.find((s) => s.type === 'stop');
  rig.iris = { ...rig.iris, fNumber: 8, faceReflectance: 0.2, barrelRadius: stop.semiDiameter * 1.15 };
  rig.name = `${base.name || 'unnamed'} with an iris face`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig with walls (lens.walls): one in the air gap after surface 4 of the double Gauss and a mount throat behind the last surface, close enough to the beam that light near the field edge meets it.
function wallsRig(base) {
  const rig = structuredClone(base);
  rig.lens.walls = PARITY_WALLS.map((w) => ({ ...w }));
  rig.name = `${base.name || 'unnamed'} with walls`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig with wall surfaces (core/wallsurface.js) on the walls of the walls rig: waviness on both, and grooves on the throat, so the ray parity covers the wavy normal and a groove order on both sides.
function wallSurfaceRig(base) {
  const rig = wallsRig(base);
  rig.lens.walls = rig.lens.walls.map((w, n) => ({ ...w, ...PARITY_WALL_SURFACE, seed: 3 + n, grooveDepthUm: n === 1 ? PARITY_WALL_SURFACE.grooveDepthUm : 0 }));
  rig.name = `${base.name || 'unnamed'} with wavy, grooved walls`;
  return rig;
}

// Rig with lens.barrel enabled at a clearance of 0.25 mm and no wall list, so the walls are derived (core/rig.js barrelWalls) and traced on both sides as walls (the GPU takes the normalized rig's walls); the rays of the ray parity stay inside the rims, so they check the walls blocking nothing they should not, and the wall paths themselves are checked on the walls rig.
function barrelRig(base) {
  const rig = structuredClone(base);
  delete rig.lens.walls;
  rig.lens.barrel = { enabled: true, clearanceMm: 0.25 };
  rig.name = `${base.name || 'unnamed'} with a barrel`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig whose first and last spheres become even aspheres with every term from A4 to A22, from RIG_RIM_MM.
function highOrderRig(base) {
  const rig = structuredClone(base);
  const surfaces = rig.lens.surfaces;
  const spheres = surfaces.map((x, k) => (x.type === 'sphere' ? k : -1)).filter((k) => k >= 0);
  [spheres[0], spheres[spheres.length - 1]].forEach((k, i) => {
    surfaces[k] = { ...surfaces[k], type: 'asphere', conic: 0, coefficients: coefficientsFromRim(RIG_RIM_MM[i], surfaces[k].semiDiameter) };
  });
  rig.name = `${base.name || 'unnamed'} with A4 to A22 aspheres`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig whose first and last spheres become aspheres with every odd term from A3 to A21 (RIG_ODD_RIM_MM), the first also with an A2 term (RIG_A2_RIM_MM), behind a front plate whose first face is an asphere on a plano base (radius 0) with an A2 term, an odd term, and an even term.
function oddAsphereRig(base) {
  const rig = structuredClone(base);
  const surfaces = rig.lens.surfaces;
  const spheres = surfaces.map((x, k) => (x.type === 'sphere' ? k : -1)).filter((k) => k >= 0);
  [spheres[0], spheres[spheres.length - 1]].forEach((k, i) => {
    const sd = surfaces[k].semiDiameter;
    surfaces[k] = { ...surfaces[k], type: 'asphere', conic: 0, coefficients: [0, 0, 0, 0], oddCoefficients: oddCoefficientsFromRim(RIG_ODD_RIM_MM[i], sd) };
    if (i === 0) surfaces[k].a2 = RIG_A2_RIM_MM / (sd * sd);
  });
  const glass = { n: 1.5, v: 60 };
  const coating = { type: 'quarterwave', n: 1.38, lambda: 550 };
  const front = [
    { type: 'asphere', radius: 0, conic: 0, coefficients: [2e-6, 0, 0, 0], oddCoefficients: [-1.5e-5], a2: 2.5e-3, thickness: 3, glass, semiDiameter: 18, coating },
    { type: 'flat', radius: 0, thickness: 3, glass: 'air', semiDiameter: 18, coating },
  ];
  rig.lens.surfaces = [...front, ...surfaces];
  rig.name = `${base.name || 'unnamed'} with odd term and plano base aspheres`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

// Rig whose surfaces other than the stop carry a figure error (surface.figure): an 80 nm ripple of period 0.7 mm and a 100 nm rms irregularity of cell 1.5 mm, seeded per surface.
function figureRig(base) {
  const rig = structuredClone(base);
  rig.lens.surfaces = rig.lens.surfaces.map((s, k) => (s.type === 'stop' ? s : { ...s, figure: { ringsNm: 80, ringsPeriodMm: 0.7, irregularityNm: 100, irregularityMm: 1.5, seed: k + 3 } }));
  rig.name = `${base.name || 'unnamed'} with figure errors`;
  return rig;
}

// A measured reflectance table for the coating check: a broadband curve with a rise to the blue and the red, its ends held outside 400 to 700 nm.
const TABLE_COATING = { type: 'table', wavelengthsNm: [400, 450, 500, 550, 600, 650, 700], reflectance: [0.025, 0.006, 0.003, 0.002, 0.003, 0.008, 0.03], source: 'parity check' };

// Rig whose first air to glass surface (one side air, the other glass, the stop excluded) and every cemented surface (glass on both sides) carry TABLE_COATING, and whose other air to glass surfaces carry the presets of STACK_PRESETS in turn.
function stackRig(base) {
  const rig = structuredClone(base);
  const surfaces = rig.lens.surfaces;
  let p = 0;
  let table = false;
  surfaces.forEach((s, k) => {
    const before = k === 0 ? 'air' : surfaces[k - 1].glass;
    if (s.type === 'stop') return;
    if (!isAir(before) && !isAir(s.glass)) s.coating = structuredClone(TABLE_COATING);
    else if (isAir(before) !== isAir(s.glass) && !table) {
      s.coating = structuredClone(TABLE_COATING);
      table = true;
    } else if (isAir(before) !== isAir(s.glass)) s.coating = { type: 'preset', name: STACK_PRESETS[p++ % STACK_PRESETS.length] };
  });
  rig.name = `${base.name || 'unnamed'} with multilayer coatings`;
  if (rig.ghosts) rig.ghosts.overrides = {};
  return rig;
}

const COATING_KERNEL = /* wgsl */ `
struct CoatIn {
  n1: f32,
  n2: f32,
  cosI: f32,
  wave: u32,
  surface: u32,
  forward: u32,
  pad0: u32,
  pad1: u32,
};

@group(1) @binding(0) var<storage, read> coatIn: array<CoatIn>;
@group(1) @binding(1) var<storage, read_write> coatOut: array<f32>;

@compute @workgroup_size(64)
fn parityCoating(@builtin(global_invocation_id) gid: vec3u) {
  let i = gid.x;
  if (i >= arrayLength(&coatIn)) {
    return;
  }
  let c = coatIn[i];
  coatOut[i] = fresnelR(c.n1, c.n2, c.cosI, surfaces[c.surface], waves[c.wave], c.wave, c.forward != 0u);
}
`;

// Evaluates fresnelR of trace.wgsl for every stack or table coated surface of a rig and compares it with fresnel of core/trace.js at the same float32 inputs.
async function coatingCheck(device, traceSource, rawRig) {
  const rig = normalizeRig(rawRig);
  const lens = rig.lens;
  const lambdas = wavelengthSamples(WAVELENGTHS);
  const cases = [];
  lens.surfaces.forEach((s, k) => {
    if (s.coating.type !== 'stack' && s.coating.type !== 'table') return;
    lambdas.forEach((lambda, w) => {
      const n = mediumIndices(lens, lambda);
      for (const forward of [true, false]) {
        const n1 = Math.fround(forward ? n[k] : n[k + 1]);
        const n2 = Math.fround(forward ? n[k + 1] : n[k]);
        for (const a of COATING_ANGLES_DEG) {
          const cosI = Math.fround(Math.cos(a * Math.PI / 180));
          const want = fresnel(n1, n2, cosI, s.coating, lambda, arrivesFromOuter(s, forward)).R;
          cases.push({ n1, n2, cosI, w, k, forward, want, a, lambda });
        }
      }
    });
  });
  const inBuf = new ArrayBuffer(cases.length * 32);
  const f = new Float32Array(inBuf);
  const u = new Uint32Array(inBuf);
  cases.forEach((c, i) => {
    f[i * 8] = c.n1;
    f[i * 8 + 1] = c.n2;
    f[i * 8 + 2] = c.cosI;
    u[i * 8 + 3] = c.w;
    u[i * 8 + 4] = c.k;
    u[i * 8 + 5] = c.forward ? 1 : 0;
  });
  const module = await compileModule(device, `${traceSource}\n${COATING_KERNEL}`, 'trace.wgsl + coating');
  const pipeline = device.createComputePipeline({ layout: 'auto', compute: { module, entryPoint: 'parityCoating' } });
  const STORAGE = GPUBufferUsage.STORAGE;
  const buffers = {
    surfaces: createBufferWith(device, packSurfaces(lens), STORAGE, 'coating surfaces'),
    waves: createBufferWith(device, new Float32Array(lambdas), STORAGE, 'coating waves'),
    media: createBufferWith(device, packMedia(lens, lambdas), STORAGE, 'coating media'),
    info: createBufferWith(device, packLensInfo(lens, lambdas.length, rig.sensor.z), GPUBufferUsage.UNIFORM, 'coating lensInfo'),
    input: createBufferWith(device, inBuf, STORAGE, 'coating cases'),
    out: device.createBuffer({ size: cases.length * 4, usage: STORAGE | GPUBufferUsage.COPY_SRC }),
    read: device.createBuffer({ size: cases.length * 4, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST }),
  };
  const g0 = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [
      { binding: 0, resource: { buffer: buffers.surfaces } },
      { binding: 1, resource: { buffer: buffers.media } },
      { binding: 3, resource: { buffer: buffers.waves } },
      { binding: 4, resource: { buffer: buffers.info } },
    ],
  });
  const g1 = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(1),
    entries: [{ binding: 0, resource: { buffer: buffers.input } }, { binding: 1, resource: { buffer: buffers.out } }],
  });
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginComputePass();
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, g0);
  pass.setBindGroup(1, g1);
  pass.dispatchWorkgroups(Math.ceil(cases.length / 64));
  pass.end();
  encoder.copyBufferToBuffer(buffers.out, 0, buffers.read, 0, cases.length * 4);
  device.queue.submit([encoder.finish()]);
  await buffers.read.mapAsync(GPUMapMode.READ);
  const got = new Float32Array(buffers.read.getMappedRange().slice(0));
  buffers.read.unmap();
  for (const b of Object.values(buffers)) b.destroy();
  let maxAbs = 0;
  let maxRel = 0;
  let worst = null;
  cases.forEach((c, i) => {
    const d = Math.abs(got[i] - c.want);
    if (d > maxAbs) {
      maxAbs = d;
      worst = c;
    }
    if (c.want > 1e-4) maxRel = Math.max(maxRel, d / c.want);
  });
  const presets = [...new Set(lens.surfaces.filter((s) => s.coating.type === 'stack' || s.coating.type === 'table').map((s) => (s.coating.type === 'table' ? 'table' : s.coating.preset)))];
  print(`coating check: ${cases.length} cases on ${presets.join(', ')}, max reflectance error ${maxAbs.toExponential(3)} absolute, ${maxRel.toExponential(3)} relative where R > 1e-4`);
  if (worst) print(`coating check: worst at surface ${worst.k}, ${worst.a} deg, ${worst.lambda} nm, ${worst.forward ? 'forward' : 'backward'}, R ${worst.want.toExponential(4)}`);
  print('');
  return { pass: maxAbs < COATING_R_THRESHOLD, cases: cases.length, maxAbs, maxRel };
}

const SAG_KERNEL = /* wgsl */ `
@group(1) @binding(0) var<storage, read> sagRho: array<f32>;
@group(1) @binding(1) var<storage, read_write> sagOut: array<vec2f>;

@compute @workgroup_size(64)
fn paritySag(@builtin(global_invocation_id) gid: vec3u) {
  let i = gid.x;
  if (i >= arrayLength(&sagRho)) {
    return;
  }
  let g = asphereSag(surfaces[0], sagRho[i]);
  sagOut[i] = g.xy;
}
`;

// Evaluates the sag and slope of an asphere on the GPU at SAG_POINTS heights from 0 to the semi diameter and compares them with core/trace.js in float64 at the same float32 rho.
// The surface is HIGH_ORDER_SURFACE with every term from A4 to A22, and with `odd` also the odd terms ODD_RIM_MM and the A2 term A2_RIM_MM.
async function asphereRimCheck(device, traceSource, odd = false) {
  const sd0 = HIGH_ORDER_SURFACE.semiDiameter;
  const surface = { ...HIGH_ORDER_SURFACE, coefficients: coefficientsFromRim(HIGH_ORDER_RIM_MM, sd0) };
  if (odd) {
    surface.oddCoefficients = oddCoefficientsFromRim(ODD_RIM_MM, sd0);
    surface.a2 = A2_RIM_MM / (sd0 * sd0);
  }
  const label = odd ? 'A2 to A22 with odd terms' : 'A4 to A22';
  const lens = { surfaces: layoutSurfaces([surface]) };
  const sd = surface.semiDiameter;
  const rho = new Float32Array(SAG_POINTS);
  for (let i = 0; i < SAG_POINTS; i++) {
    const r = Math.fround(sd * i / (SAG_POINTS - 1));
    rho[i] = r * r;
  }
  const module = await compileModule(device, `${traceSource}\n${SAG_KERNEL}`, 'trace.wgsl + sag');
  const pipeline = device.createComputePipeline({ layout: 'auto', compute: { module, entryPoint: 'paritySag' } });
  const STORAGE = GPUBufferUsage.STORAGE;
  const buffers = {
    surfaces: createBufferWith(device, packSurfaces(lens), STORAGE, 'sag surfaces'),
    rho: createBufferWith(device, rho, STORAGE, 'sag rho'),
    out: device.createBuffer({ size: SAG_POINTS * 8, usage: STORAGE | GPUBufferUsage.COPY_SRC }),
    read: device.createBuffer({ size: SAG_POINTS * 8, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST }),
  };
  const g0 = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer: buffers.surfaces } }] });
  const g1 = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(1),
    entries: [{ binding: 0, resource: { buffer: buffers.rho, size: SAG_POINTS * 4 } }, { binding: 1, resource: { buffer: buffers.out } }],
  });
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginComputePass();
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, g0);
  pass.setBindGroup(1, g1);
  pass.dispatchWorkgroups(Math.ceil(SAG_POINTS / 64));
  pass.end();
  encoder.copyBufferToBuffer(buffers.out, 0, buffers.read, 0, SAG_POINTS * 8);
  device.queue.submit([encoder.finish()]);
  await buffers.read.mapAsync(GPUMapMode.READ);
  const out = new Float32Array(buffers.read.getMappedRange().slice(0));
  buffers.read.unmap();
  for (const b of Object.values(buffers)) b.destroy();

  let maxSag = 0;
  let maxSlopeRel = 0;
  let rimSag = 0;
  for (let i = 0; i < SAG_POINTS; i++) {
    const g = asphereSag(surface, rho[i]);
    const dSag = Math.abs(out[2 * i] - g.sag);
    maxSag = Math.max(maxSag, dSag);
    maxSlopeRel = Math.max(maxSlopeRel, Math.abs(out[2 * i + 1] - g.slope) / Math.abs(g.slope));
    if (i === SAG_POINTS - 1) rimSag = dSag;
  }
  const rim = asphereSag(surface, sd * sd);
  print(`asphere rim check: ${label}, semi diameter ${sd} mm, rim sag ${rim.sag.toFixed(6)} mm, ${SAG_POINTS} heights`);
  print(`asphere rim check: max sag error ${maxSag.toExponential(3)} mm, at the rim ${rimSag.toExponential(3)} mm, max relative slope error ${maxSlopeRel.toExponential(3)}`);
  print('');
  return { pass: maxSag < SAG_THRESHOLD_MM, maxSag, rimSag, maxSlopeRel };
}

// Type of the surface an encounter index names, "sensor" for the sensor plane one past the last surface.
function encounterType(lens, k) {
  return k < lens.surfaces.length ? lens.surfaces[k].type : 'sensor';
}

// Picks the ghost paths with the most surviving rays so the comparison has data, plus the best path reflecting at each surface type in `mustReflectAt` ("sensor" for the sensor plane).
function pickPaths(lens, geometry, mustReflectAt) {
  const ghosts = enumerateGhosts(lens).map((g) => {
    let alive = 0;
    for (const ray of geometry) if (traceRay(lens, ray.origin, ray.dir, 550, ghostPathOf(g)).alive) alive++;
    return { ...g, alive };
  });
  ghosts.sort((a, b) => b.alive - a.alive || a.id.localeCompare(b.id));
  const chosen = ghosts.slice(0, GHOST_PATHS);
  for (const type of mustReflectAt) {
    // The kind "plate" is a face of a sensor stack plate (a surface marked plate by normalizeRig).
    const kind = (k) => (type === 'plate' ? (lens.surfaces[k] && lens.surfaces[k].plate !== undefined ? 'plate' : null) : encounterType(lens, k));
    // The kind "wallorder" is a wall path of a groove order other than 0.
    const g = ghosts.find((x) => x.alive > 0 && (x.wallAt !== undefined ? type === 'wall' || (type === 'wallorder' && x.order) : x.reflectAt.some((k) => kind(k) === type)));
    if (g && !chosen.includes(g)) chosen.push(g);
  }
  return [{ id: 'direct', path: null }, ...chosen.map((g) => ({ id: g.id, path: ghostPathOf(g) }))];
}

// Traces RAY_COUNT rays with core/trace.js and with trace.wgsl through one rig and compares them.
// With `throughputThreshold` set, the largest relative throughput error must also stay below it.
async function rayParity(device, module, rawRig, source, mustReflectAt, throughputThreshold = null) {
  const rig = normalizeRig(rawRig);
  const lens = rig.lens;
  const lambdas = wavelengthSamples(WAVELENGTHS);
  const para = paraxialTrace(lens, 550);
  const types = [...new Set(lens.surfaces.map((x) => x.type))].join(', ');
  print(`rig: ${source} (${rig.name || 'unnamed'}), ${lens.surfaces.length} surfaces (${types}), sensor z ${rig.sensor.z.toFixed(4)} mm`);
  if (para.eflX !== para.eflY) print(`efl x ${para.eflX.toFixed(4)} mm, efl y ${para.eflY.toFixed(4)} mm, eflX / eflY ${(para.eflX / para.eflY).toFixed(4)}`);
  print(`wavelengths: ${lambdas.join(', ')} nm`);

  const geometry = makeRayGeometry(lens, para, rig, RAY_COUNT);
  const paths = pickPaths(lens, geometry, mustReflectAt);
  print(`paths: ${paths.map((p) => p.id).join(', ')}`);

  // Round robin over (path, wavelength) so every combination gets rays.
  const rays = geometry.map((g, i) => {
    const combo = i % (paths.length * lambdas.length);
    return { ...g, path: Math.floor(combo / lambdas.length), wave: combo % lambdas.length };
  });

  const cpu = rays.map((r) => {
    const res = traceRay(lens, r.origin, r.dir, lambdas[r.wave], paths[r.path].path);
    const sensor = res.alive ? propagateToZ(res.pos, res.dir, rig.sensor.z) : null;
    return { ...res, sensor };
  });

  const codes = [];
  const pathTable = new Uint32Array(paths.length * 4);
  paths.forEach((p, k) => {
    const enc = encodeEncounters(encounterSequence(lens, p.path));
    pathTable[k * 4] = codes.length;
    pathTable[k * 4 + 1] = enc.length;
    codes.push(...enc);
  });

  const rayBuf = new ArrayBuffer(rays.length * 32);
  const rf = new Float32Array(rayBuf);
  const ru = new Uint32Array(rayBuf);
  rays.forEach((r, i) => {
    const o = i * 8;
    rf.set(r.origin, o);
    ru[o + 3] = r.wave;
    rf.set(r.dir, o + 4);
    ru[o + 7] = r.path;
  });

  const STORAGE = GPUBufferUsage.STORAGE;
  const buffers = {
    surfaces: createBufferWith(device, packSurfaces(lens), STORAGE, 'surfaces'),
    media: createBufferWith(device, packMedia(lens, lambdas), STORAGE, 'media'),
    encounters: createBufferWith(device, new Uint32Array(codes), STORAGE, 'encounters'),
    waves: createBufferWith(device, new Float32Array(lambdas), STORAGE, 'waves'),
    info: createBufferWith(device, packLensInfo(lens, lambdas.length, rig.sensor.z), GPUBufferUsage.UNIFORM, 'lensInfo'),
    rays: device.createBuffer({ size: rayBuf.byteLength, usage: STORAGE | GPUBufferUsage.COPY_DST }),
    paths: createBufferWith(device, pathTable, STORAGE, 'paths'),
    out: device.createBuffer({ size: rays.length * 64, usage: STORAGE | GPUBufferUsage.COPY_SRC }),
    read: device.createBuffer({ size: rays.length * 64, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST }),
  };
  device.queue.writeBuffer(buffers.rays, 0, rayBuf);

  const pipeline = device.createComputePipeline({ layout: 'auto', compute: { module, entryPoint: 'parity' } });
  const g0 = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [
      { binding: 0, resource: { buffer: buffers.surfaces } },
      { binding: 1, resource: { buffer: buffers.media } },
      { binding: 2, resource: { buffer: buffers.encounters } },
      { binding: 3, resource: { buffer: buffers.waves } },
      { binding: 4, resource: { buffer: buffers.info } },
    ],
  });
  const g1 = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(1),
    entries: [
      { binding: 0, resource: { buffer: buffers.rays } },
      { binding: 1, resource: { buffer: buffers.paths } },
      { binding: 2, resource: { buffer: buffers.out } },
    ],
  });
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginComputePass();
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, g0);
  pass.setBindGroup(1, g1);
  pass.dispatchWorkgroups(Math.ceil(rays.length / 64));
  pass.end();
  encoder.copyBufferToBuffer(buffers.out, 0, buffers.read, 0, rays.length * 64);
  device.queue.submit([encoder.finish()]);
  await buffers.read.mapAsync(GPUMapMode.READ);
  const raw = buffers.read.getMappedRange().slice(0);
  buffers.read.unmap();
  for (const b of Object.values(buffers)) b.destroy();
  const of = new Float32Array(raw);
  const ou = new Uint32Array(raw);

  let compared = 0;
  let aliveMismatch = 0;
  let maxPos = 0;
  let maxSensor = 0;
  let maxThroughputAbs = 0;
  let maxThroughputRel = 0;
  let maxStopUV = 0;
  const perPath = paths.map(() => ({ compared: 0, maxPos: 0, maxSensor: 0 }));
  rays.forEach((r, i) => {
    const o = i * 16;
    const gAlive = ou[o + 3] === 1;
    const c = cpu[i];
    if (gAlive !== c.alive) {
      aliveMismatch++;
      print(`alive mismatch at ray ${i} (path ${paths[r.path].id}, ${lambdas[r.wave]} nm): cpu ${c.alive}, gpu ${gAlive}`);
      return;
    }
    if (!c.alive) return;
    compared++;
    const gp = [of[o], of[o + 1], of[o + 2]];
    const gs = [of[o + 4], of[o + 5], of[o + 6]];
    const gt = of[o + 7];
    const guv = [of[o + 12], of[o + 13]];
    const dPos = Math.hypot(gp[0] - c.pos[0], gp[1] - c.pos[1], gp[2] - c.pos[2]);
    const dSensor = c.sensor ? Math.hypot(gs[0] - c.sensor[0], gs[1] - c.sensor[1]) : 0;
    const dT = Math.abs(gt - c.throughput);
    const dTRel = c.throughput > 0 ? dT / c.throughput : 0;
    const dUV = c.stopUV ? Math.hypot(guv[0] - c.stopUV[0], guv[1] - c.stopUV[1]) : 0;
    maxPos = Math.max(maxPos, dPos);
    maxSensor = Math.max(maxSensor, dSensor);
    maxThroughputAbs = Math.max(maxThroughputAbs, dT);
    maxThroughputRel = Math.max(maxThroughputRel, dTRel);
    maxStopUV = Math.max(maxStopUV, dUV);
    const pp = perPath[r.path];
    pp.compared++;
    pp.maxPos = Math.max(pp.maxPos, dPos);
    pp.maxSensor = Math.max(pp.maxSensor, dSensor);
  });

  print('');
  paths.forEach((p, k) => {
    const pp = perPath[k];
    const at = p.path ? `  reflects at ${p.path.wallAt !== undefined ? `wall ${p.path.wallAt}` : p.path.reflectAt.map((j) => encounterType(lens, j)).join(' and ')}` : '';
    print(`${p.id.padEnd(7)} alive ${String(pp.compared).padStart(3)}  max last surface error ${pp.maxPos.toExponential(3)} mm  max sensor error ${pp.maxSensor.toExponential(3)} mm${at}`);
  });
  print('');
  print(`rays: ${rays.length}, alive on both: ${compared}, alive mismatches: ${aliveMismatch}`);
  print(`max position error at the last surface: ${maxPos.toExponential(3)} mm`);
  print(`max position error on the sensor: ${maxSensor.toExponential(3)} mm`);
  print(`max throughput error: ${maxThroughputAbs.toExponential(3)} absolute, ${maxThroughputRel.toExponential(3)} relative`);
  print(`max stop UV error: ${maxStopUV.toExponential(3)}`);
  print('');

  const throughputOk = throughputThreshold === null || maxThroughputRel < throughputThreshold;
  if (throughputThreshold !== null) print(`throughput threshold: ${throughputThreshold} relative, ${throughputOk ? 'met' : 'exceeded'}`);
  const ok = Math.max(maxPos, maxSensor) < POSITION_THRESHOLD_MM && aliveMismatch === 0 && compared > 0 && throughputOk;
  return {
    pass: ok, source, paths: paths.map((p) => p.id), rays: rays.length, compared, aliveMismatch,
    maxPos, maxSensor, maxThroughputAbs, maxThroughputRel, maxStopUV,
  };
}

// Layer stack checks (host/web/panes/layers.js, renderer.setViewGains): the plate layer never scales with render.exposure and switches off on its own,
// and soloing one ghost through rig.ghosts.overrides, as the layer panel does, reads back the same energy as the renderer's own isolate option.
async function layerStackCheck(device, rawRig) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const base = normalizeRig(rawRig);

  // A uniform plate under one disc emitter toward a corner of the field, read back at a pixel in the opposite corner, away from its image.
  const n = structuredClone(base);
  n.render.primary = true;
  n.render.ghosts = false;
  n.render.primarySource = 'none';
  n.starburst.enabled = false;
  n.glare.enabled = false;
  n.sensor.bloom.enabled = false;
  n.sensor.halation.enabled = false;
  const plateValue = 0.2;
  const pw = Math.max(1, Math.round(n.sensor.cols / 4));
  const ph = Math.max(1, Math.round(n.sensor.rows / 4));
  const plate = { width: pw, height: ph, data: new Float32Array(pw * ph * 3).fill(plateValue) };
  renderer.setRig(n);
  renderer.setEmitters([emitterAt(RADIANCE_EMITTER)]);
  renderer.setPlate(plate);

  const sampleAt = (image, x, y) => {
    const o = (y * image.width + x) * 3;
    return [image.data[o], image.data[o + 1], image.data[o + 2]];
  };
  const corner = [4, 4];

  renderer.setViewGains({ plate: { on: true, gain: 1 } });
  const low = await renderer.readback({ exposure: 0 });
  const high = await renderer.readback({ exposure: 6 });
  renderer.setViewGains({ plate: { on: false, gain: 1 } });
  const off = await renderer.readback({ exposure: 0 });

  const atLow = sampleAt(low, ...corner);
  const atHigh = sampleAt(high, ...corner);
  const atOff = sampleAt(off, ...corner);
  const exposureError = Math.max(...atLow.map((v, c) => Math.abs(atHigh[c] - v) / (v || 1)));
  const offError = Math.max(...atOff);
  print(`layer stack: plate pixel at (${corner.join(', ')}), plate on, at +0 stops ${atLow.map((v) => v.toExponential(4)).join(', ')}, at +6 stops ${atHigh.map((v) => v.toExponential(4)).join(', ')}, relative change ${exposureError.toExponential(3)}`);
  print(`layer stack: the same pixel, plate off, at +0 stops ${atOff.map((v) => v.toExponential(4)).join(', ')}`);
  print(`layer stack: whole frame sum, plate on, at +0 stops ${sumImage(low).toExponential(5)}, at +6 stops ${sumImage(high).toExponential(5)} (the emitter's primary image does scale, elsewhere in the frame)`);

  // Ghost solo through overrides, against the renderer's render({isolate}) option.
  const g = structuredClone(base);
  g.render.primary = false;
  g.render.ghosts = true;
  g.ghosts.minEnergy = 0;
  g.starburst.enabled = false;
  g.glare.enabled = false;
  g.sensor.bloom.enabled = false;
  g.sensor.halation.enabled = false;
  renderer.setPlate(null);
  renderer.setViewGains({ plate: { on: true, gain: 1 } });
  renderer.setRig(g);
  renderer.setEmitters([emitterAt(ENERGY_EMITTER)]);
  // The Rust engine packs a scene change in a Worker, and its stats are those of the scene it holds.
  await renderer.settled();
  const ghost = renderer.stats.ghosts.filter((x) => x.enabled).sort((a, b) => b.energy - a.energy)[0];
  if (!ghost) return { pass: false, exposureError, offError, soloError: Infinity, ghost: 'none' };
  renderer.render({ isolate: ghost.id });
  const isolated = await renderer.readback({ exposure: 0 });
  const overrides = {};
  for (const x of renderer.stats.ghosts) overrides[x.id] = { enabled: x.id === ghost.id, gain: 1, tint: [1, 1, 1] };
  renderer.setRig({ ...g, ghosts: { ...g.ghosts, overrides } });
  renderer.render({});
  const soloed = await renderer.readback({ exposure: 0 });
  const isolatedSum = sumImage(isolated);
  const soloedSum = sumImage(soloed);
  const soloError = Math.abs(soloedSum - isolatedSum) / (isolatedSum || 1);
  print(`layer stack: ghost ${ghost.id} isolated sum ${isolatedSum.toExponential(5)}, soloed through overrides sum ${soloedSum.toExponential(5)}, relative error ${soloError.toExponential(3)}`);

  const pass = exposureError < 1e-5 && offError < 1e-6 && soloError < SENSOR_STAGE_TOLERANCE;
  return { pass, exposureError, offError, soloError, ghost: ghost.id };
}

async function main() {
  const { rig: rawRig, source } = await loadRig();
  const device = await requestRendererDevice();
  const traceSource = await loadKernel('trace.wgsl');
  const module = await compileModule(device, `${traceSource}\n${PARITY_KERNEL}`, 'trace.wgsl + parity');

  const results = [
    await rayParity(device, module, rawRig, source, ['sensor']),
    await rayParity(device, module, surfaceTypesRig(rawRig), `${source} with aspheres and cylinders`, ['asphere', 'cylinder', 'sensor']),
    await rayParity(device, module, highOrderRig(rawRig), `${source} with A4 to A22 aspheres`, ['asphere']),
    await rayParity(device, module, oddAsphereRig(rawRig), `${source} with odd term and plano base aspheres`, ['asphere', 'sensor']),
    await rayParity(device, module, stackRig(rawRig), `${source} with multilayer coatings`, ['sensor'], THROUGHPUT_REL_THRESHOLD),
    await rayParity(device, module, biconicRig(rawRig), `${source} with biconics`, ['biconic', 'sensor']),
    await rayParity(device, module, sensorStackRig(rawRig), `${source} with a sensor stack and an active area`, ['plate', 'sensor']),
    await rayParity(device, module, irisFaceRig(rawRig), `${source} with an iris face`, ['stop']),
    await rayParity(device, module, wallsRig(rawRig), `${source} with walls`, ['wall', 'sensor']),
    await rayParity(device, module, barrelRig(rawRig), `${source} with a barrel`, ['sensor']),
    await rayParity(device, module, wallSurfaceRig(rawRig), `${source} with wavy, grooved walls`, ['wall', 'wallorder']),
    await rayParity(device, module, figureRig(rawRig), `${source} with figure errors`, ['sensor']),
  ];
  const rimCheck = await asphereRimCheck(device, traceSource);
  const oddRimCheck = await asphereRimCheck(device, traceSource, true);
  const coating = await coatingCheck(device, traceSource, stackRig(rawRig));
  const pass1 = results.every((r) => r.pass) && rimCheck.pass && oddRimCheck.pass && coating.pass;
  const worst = Math.max(...results.map((r) => Math.max(r.maxPos, r.maxSensor)));
  const aliveMismatch = results.reduce((a, r) => a + r.aliveMismatch, 0);
  const compared = results.reduce((a, r) => a + r.compared, 0);
  verdict.textContent = pass1
    ? `PASS: max position error ${worst.toExponential(3)} mm < ${POSITION_THRESHOLD_MM} mm on ${results.length} rigs, A4 to A22 sag error ${rimCheck.maxSag.toExponential(3)} mm and with odd and A2 terms ${oddRimCheck.maxSag.toExponential(3)} mm < ${SAG_THRESHOLD_MM} mm, coating reflectance error ${coating.maxAbs.toExponential(3)} < ${COATING_R_THRESHOLD}`
    : `FAIL: max position error ${worst.toExponential(3)} mm, alive mismatches ${aliveMismatch}, compared ${compared}, A4 to A22 sag error ${rimCheck.maxSag.toExponential(3)} mm, with odd and A2 terms ${oddRimCheck.maxSag.toExponential(3)} mm, coating reflectance error ${coating.maxAbs.toExponential(3)}`;
  verdict.className = pass1 ? 'pass' : 'fail';
  const most = (key) => Math.max(...results.map((r) => r[key]));
  window.parityResult = {
    pass: pass1, source, rays: results.reduce((a, r) => a + r.rays, 0), compared, aliveMismatch,
    maxPos: most('maxPos'), maxSensor: most('maxSensor'), maxThroughputAbs: most('maxThroughputAbs'),
    maxThroughputRel: most('maxThroughputRel'), maxStopUV: most('maxStopUV'), rigs: results, asphereRim: rimCheck, oddAsphereRim: oddRimCheck, coating,
  };

  const energy = await energyCheck(device, rawRig);
  energyVerdict.textContent = energy.pass
    ? `PASS: ghost ${energy.ghost} energy at ghostScale 0.25 differs from 1.0 by ${(100 * energy.relError).toFixed(3)} percent < ${100 * ENERGY_TOLERANCE} percent`
    : `FAIL: ghost ${energy.ghost} energy at ghostScale 0.25 differs from 1.0 by ${(100 * energy.relError).toFixed(3)} percent`;
  energyVerdict.className = energy.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: pass1 && energy.pass, rayPass: pass1, energy };

  const sensor = await sensorStageCheck(device, rawRig);
  const worstSensor = Math.max(...sensor.layers.map((l) => l.relError));
  sensorVerdict.textContent = sensor.pass
    ? `PASS: plate, bloom, and halation readback energy within ${(100 * worstSensor).toFixed(3)} percent < ${100 * SENSOR_STAGE_TOLERANCE} percent`
    : `FAIL: plate, bloom, or halation readback energy off by up to ${(100 * worstSensor).toFixed(3)} percent`;
  sensorVerdict.className = sensor.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && sensor.pass, sensorStage: sensor };

  const radiance = await radianceCheck(device, rawRig);
  radianceVerdict.textContent = radiance.pass
    ? `PASS: singlet peak ${radiance.peak.toFixed(3)} <= ${RADIANCE_EMITTER.radiance}, energy changes within ${(100 * radiance.worstEnergy).toFixed(3)} percent < ${100 * RADIANCE_TOLERANCE} percent, disc radius within ${(100 * radiance.radiusError).toFixed(2)} percent < ${100 * DISC_RADIUS_TOLERANCE} percent`
    : `FAIL: singlet peak ${radiance.peak.toFixed(3)} against ${RADIANCE_EMITTER.radiance}, energy changes up to ${(100 * radiance.worstEnergy).toFixed(3)} percent, disc radius off by ${(100 * radiance.radiusError).toFixed(2)} percent`;
  radianceVerdict.className = radiance.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && radiance.pass, radiance };

  const layerStack = await layerStackCheck(device, rawRig);
  layersVerdict.textContent = layerStack.pass
    ? `PASS: plate unaffected by exposure (${layerStack.exposureError.toExponential(2)}) and off (${layerStack.offError.toExponential(2)}), ghost ${layerStack.ghost} solo matches isolate within ${(100 * layerStack.soloError).toFixed(3)} percent`
    : `FAIL: plate exposure error ${layerStack.exposureError.toExponential(2)}, plate off error ${layerStack.offError.toExponential(2)}, ghost ${layerStack.ghost} solo error ${(100 * layerStack.soloError).toFixed(3)} percent`;
  layersVerdict.className = layerStack.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && layerStack.pass, layerStack };

  const culled = await culledCheck(device, rawRig);
  culledVerdict.textContent = culled.pass
    ? `PASS: with culled pairs dropped the ghost layer holds ${(100 * culled.dropped).toFixed(1)} percent of the unculled energy, on the coarse grid ${(100 * culled.coarse).toFixed(1)} percent >= ${100 * CULLED_MIN_FRACTION} percent, and the kept pairs are unchanged within ${(100 * culled.keptError).toExponential(2)} percent`
    : `FAIL: dropped ${(100 * culled.dropped).toFixed(1)} percent, coarse ${(100 * culled.coarse).toFixed(1)} percent of the unculled energy (needs >= ${100 * CULLED_MIN_FRACTION} and above dropped), kept pairs changed by ${(100 * culled.keptError).toExponential(2)} percent`;
  culledVerdict.className = culled.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && culled.pass, culled };

  const diffraction = await diffractionCheck(device, rawRig);
  diffractionVerdict.textContent = diffraction.pass
    ? `PASS: ghost layer energy with edge diffraction differs from sharp by ${(100 * diffraction.energyError).toFixed(3)} percent < ${100 * DIFFRACTION_ENERGY_TOLERANCE} percent, ghost ${diffraction.ghost} edge energy ${(100 * diffraction.variation).toFixed(1)} percent of sharp < ${100 * DIFFRACTION_VARIATION_MAX} percent`
    : `FAIL: ghost layer energy with edge diffraction differs from sharp by ${(100 * diffraction.energyError).toFixed(3)} percent, ghost ${diffraction.ghost} edge energy ${(100 * diffraction.variation).toFixed(1)} percent of sharp`;
  diffractionVerdict.className = diffraction.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && diffraction.pass, diffraction };

  const lod = await lodCheck(device, rawRig);
  lodVerdict.textContent = lod.pass
    ? `PASS: ghost layer energy at cellPixels ${lod.cellPixels} differs from the full grid by ${(100 * lod.energyError).toFixed(3)} percent < ${100 * LOD_ENERGY_TOLERANCE} percent, largest pixel difference ${(100 * lod.peakError).toFixed(2)} percent of the peak < ${100 * LOD_PEAK_TOLERANCE} percent, grids ${lod.grids}`
    : `FAIL: ghost layer energy at cellPixels ${lod.cellPixels} differs from the full grid by ${(100 * lod.energyError).toFixed(3)} percent, largest pixel difference ${(100 * lod.peakError).toFixed(2)} percent of the peak, grids ${lod.grids}`;
  lodVerdict.className = lod.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && lod.pass, lod };

  const fs = await fieldStarburstCheck(device, rawRig);
  fieldStarburstVerdict.textContent = fs.pass
    ? `PASS: field dependent over on axis starburst energy ${fs.ratio.toFixed(4)} against the reference ${fs.refRatio.toFixed(4)} (share ${fs.share.toFixed(4)}), ${(100 * fs.energyError).toFixed(2)} percent < ${100 * FIELD_STARBURST_ENERGY_TOLERANCE} percent; orientation ${fs.angle.toFixed(2)} against ${fs.refAngle.toFixed(2)} degrees; anisotropy ${fs.anisotropy.toFixed(3)} against ${fs.refAnisotropy.toFixed(3)}, on axis pattern ${fs.axisAnisotropy.toFixed(3)}`
    : `FAIL: field dependent over on axis starburst energy ${fs.ratio} against the reference ${fs.refRatio}, orientation ${fs.angle} against ${fs.refAngle} degrees, anisotropy ${fs.anisotropy} against ${fs.refAnisotropy}, on axis ${fs.axisAnisotropy}`;
  fieldStarburstVerdict.className = fs.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && fs.pass, fieldStarburst: fs };

  const sodium = await sodiumLayerCheck(device, rawRig);
  const sc = sodium;
  sodiumVerdict.textContent = sc.pass
    ? `PASS: a sodium source's starburst, glare, and contamination layers have the chromaticity of its traced color ${fmt3(sc.reference)} within ${sc.worst.toExponential(2)} < ${SODIUM_CHROMA_TOLERANCE} (starburst ${fmt3(sc.layers.starburst)}, glare ${fmt3(sc.layers.glare)}, contamination ${fmt3(sc.layers.contamination)}), and a smooth white source's glare stays white`
    : `FAIL: sodium layer chromaticities starburst ${fmt3(sc.layers.starburst)}, glare ${fmt3(sc.layers.glare)}, contamination ${fmt3(sc.layers.contamination)} against ${fmt3(sc.reference)}, worst ${sc.worst}, smooth glare ${fmt3(sc.smoothGlare)}`;
  sodiumVerdict.className = sc.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && sc.pass, sodium: sc };

  const edge = await edgeFlaresCheck(device, rawRig);
  edgeFlaresVerdict.textContent = edge.pass
    ? `PASS: barrel and edge scatter layers split off within ${edge.split.worst.toExponential(2)} < ${LAYER_SPLIT_TOLERANCE}; over the direct path, iris face ghost ${edge.face} within ${(100 * edge.faceError).toFixed(3)} percent and wall path ${edge.wall} within ${(100 * edge.wallError).toFixed(3)} percent of the CPU trace (control ghost ${edge.control} ${(100 * edge.controlError).toFixed(3)} percent) < ${100 * EDGE_FLARE_TOLERANCE} percent; edge scatter within ${(100 * edge.scatterError).toFixed(3)} percent of the CPU splats < ${100 * EDGE_SCATTER_TOLERANCE} percent, its largest pixel ${Math.max(...edge.dots).toFixed(3)} times its window mean < ${EDGE_SCATTER_DOT_LIMIT}; wavy wall path within ${(100 * edge.roughError).toFixed(1)} percent < ${100 * ROUGH_WALL_TOLERANCE} percent, its largest pixel ${Math.max(...edge.roughDots).toFixed(3)} times its window mean < ${ROUGH_WALL_DOT_LIMIT}, its image correlates ${edge.roughCorrelation.toFixed(3)} >= ${ROUGH_WALL_CORRELATION} with the CPU trace of the same surface`
    : `FAIL: barrel and edge scatter layer split ${edge.split ? edge.split.worst.toExponential(2) : '-'}; over the direct path, iris face ghost ${edge.face} off the CPU trace by ${(100 * edge.faceError).toFixed(3)} percent, wall path ${edge.wall} by ${(100 * edge.wallError).toFixed(3)} percent, control ghost ${edge.control} by ${(100 * edge.controlError).toFixed(3)} percent, edge scatter by ${(100 * edge.scatterError).toFixed(3)} percent, edge scatter peak over window mean ${edge.dots ? Math.max(...edge.dots).toFixed(3) : '-'}, wavy wall path by ${edge.roughError !== undefined ? (100 * edge.roughError).toFixed(1) : '-'} percent, its peak over window mean ${edge.roughDots ? Math.max(...edge.roughDots).toFixed(3) : '-'}`;
  edgeFlaresVerdict.className = edge.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && edge.pass, edgeFlares: edge };

  const blur = await lensBlurCheck(device, rawRig);
  for (const line of blur.lines) print(line);
  lensBlurVerdict.textContent = blur.pass
    ? `PASS: the plate layer with the lens blur matches applyPsf within ${blur.worst.toExponential(2)} < ${PSF_TOLERANCE} of the brightest plate value, with a border and at both edge modes`
    : `FAIL: the plate layer with the lens blur differs from applyPsf: ${blur.cases.map((c) => `${c.name} ${c.relative.toExponential(2)}`).join(', ')}`;
  lensBlurVerdict.className = blur.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && blur.pass, lensBlur: blur };

  const up = await resampleCheck(device, rawRig);
  for (const line of up.lines) print(line);
  resampleVerdict.textContent = up.pass
    ? `PASS: the plate effects upsampled by the engine match resample of core/resample.js within ${up.worst.toExponential(2)} < ${RESAMPLE_TOLERANCE} of the value, for both filters at 1/2 and 1/4`
    : `FAIL: the upsampled plate differs from resample: ${up.cases.map((c) => `${c.filter} ${c.scale} ${c.relative.toExponential(2)}`).join(', ')}`;
  resampleVerdict.className = up.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && up.pass, resample: up };

  const response = await responseCheck(device);
  for (const line of response.lines) print(line);
  responseVerdict.textContent = response.pass
    ? `PASS: the response, noise, and grain layers match sensorResponse in ${response.configs.length} configurations within ${response.worst.toExponential(2)} < ${RESPONSE_TOLERANCE}, with at most ${response.fraction.toExponential(2)} of the values on another Poisson step or AHD direction (allowed ${RESPONSE_MISMATCH_FRACTION}, ${RESPONSE_AHD_MISMATCH_FRACTION} with AHD)`
    : `FAIL: the response layers differ from sensorResponse: ${response.configs.map((c) => `${c.name} ${c.fraction.toExponential(2)} beyond`).join(', ')}`;
  responseVerdict.className = response.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && response.pass, response };

  const contamination = await contaminationCheck(device);
  for (const line of contamination.lines) print(line);
  contaminationVerdict.textContent = contamination.pass
    ? `PASS: the contamination layer matches the CPU halos and scatter within ${contamination.relative.toExponential(2)} < ${CONTAMINATION_TOLERANCE} of its peak (${contamination.halos} halos, ${contamination.scatter} patterns)`
    : `FAIL: the contamination layer differs from the CPU halos and scatter by ${contamination.relative.toExponential(2)} of its peak`;
  contaminationVerdict.className = contamination.pass ? 'pass' : 'fail';
  window.parityResult = { ...window.parityResult, pass: window.parityResult.pass && contamination.pass, contamination, done: true };
}

const fmt3 = (v) => (v ? v.map((x) => x.toFixed(4)).join('/') : '-');

// Per wavelength sum of throughput times entrance area of a path for a parallel bundle along -dir, on the CPU: a G by G grid of rays over a window around the first surface, with the iris applied at the stop UV of each ray (core/iris.js irisEdgeRadius), as the GPU applies the iris mask.
// Only rays that land inside the frame count, since the readback holds only the frame.
// A wall path off a wavy wall is traced off the waviness field ray by ray (options.wallFacets), the surface the GPU's facet cells sample once per cell.
function cpuPathEnergy(rig, dir, path, lambdas, grid) {
  const lens = rig.lens;
  const para = paraxialTrace(lens, 550);
  const scale = Math.min(1, Math.abs(para.efl) / (2 * para.entrancePupilRadius) / rig.iris.fNumber);
  const sd0 = lens.surfaces[0].semiDiameter;
  const startZ = -2 * sd0;
  const w = [-dir[0], -dir[1], -dir[2]];
  // The window is centered where the ray through the first vertex starts, and wide enough for every ray that can clear the first surface.
  const cx = w[0] / w[2] * startZ;
  const cy = w[1] / w[2] * startZ;
  const half = 1.6 * sd0;
  const cell = (2 * half / grid) ** 2;
  const out = lambdas.map(() => 0);
  const opts = lambdas.map((l) => ({ media: mediumIndices(lens, l), sequence: encounterSequence(lens, path) }));
  const wall = path && path.wallAt !== undefined ? lens.walls[path.wallAt] : null;
  const facets = !!(wall && wall.wavinessRad > 0);
  for (let j = 0; j < grid; j++) {
    for (let i = 0; i < grid; i++) {
      const origin = [cx - half + (i + 0.5) * 2 * half / grid, cy - half + (j + 0.5) * 2 * half / grid, startZ];
      lambdas.forEach((l, k) => {
        const r = traceRay(lens, origin, w, l, path, facets ? { ...opts[k], wallFacets: true } : opts[k]);
        if (!r.alive || !r.stopUV) return;
        const uv = r.stopUV;
        if (Math.hypot(uv[0], uv[1]) > irisEdgeRadius(rig.iris, scale, Math.atan2(uv[1], uv[0]))) return;
        const land = propagateToZ(r.pos, r.dir, rig.sensor.z);
        if (!land || Math.abs(land[0]) > 0.5 * rig.sensor.width || Math.abs(land[1]) > 0.5 * rig.sensor.height) return;
        out[k] += r.throughput * cell;
      });
    }
  }
  return out;
}

// RGB of per wavelength energies for a white smooth emitter, with the rig's spectral weights.
function energyRGB(lambdas, energies) {
  const weights = spectralRGBWeights(lambdas);
  const spectrum = rgbToSpectrumWeights([1, 1, 1], lambdas);
  const rgb = [0, 0, 0];
  energies.forEach((e, k) => { for (let c = 0; c < 3; c++) rgb[c] += spectrum[k] * weights[k][c] * e; });
  return rgb;
}

// Edge flare paths: the brightest iris face ghost (iris.faceReflectance) of one source on the GPU against the CPU trace, as its energy over the direct path's, both with the iris applied at the stop UV.
// The GPU cuts the face per fragment from the interpolated relRadius ratios, and the CPU kills the rays outside it, so the two meet within EDGE_FLARE_TOLERANCE.
// Switches off every wall path of a rig through ghosts.overrides: the barrel layer draws them whatever render.ghosts says, and the walls still block the light past their radius.
function withoutWallPaths(rig) {
  const n = normalizeRig(rig);
  for (const g of enumerateGhosts(n.lens, n.ghosts.maxReflections)) if (isWallGhostId(g.id)) rig.ghosts.overrides[g.id] = { enabled: false };
  return rig;
}

async function edgeFlaresCheck(device, rawRig) {
  const base = structuredClone(normalizeRig(irisFaceRig(rawRig)));
  base.render.wavelengths = EDGE_FLARE_WAVELENGTHS;
  base.ghosts.minEnergy = 0;
  base.ghosts.edgeDiffraction = false;
  base.ghosts.cellPixels = 0;
  base.starburst.enabled = false;
  base.glare.enabled = false;
  base.sensor.bloom.enabled = false;
  base.sensor.halation.enabled = false;
  const emitter = emitterAt(EDGE_FLARE_EMITTER);
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const draw = async (rig, isolate) => {
    renderer.setRig(rig);
    renderer.setEmitters([emitter]);
    await renderer.settled();
    renderer.render(isolate ? { isolate } : {});
    return renderer.readback();
  };
  const primaryRig = structuredClone(base);
  primaryRig.render.ghosts = false;
  const primary = channelSums(await draw(primaryRig, null));
  const ghostRig = structuredClone(base);
  ghostRig.render.primary = false;
  await draw(ghostRig, null);
  const face = renderer.stats.ghosts.filter((g) => g.id.startsWith('f-') && g.energy > 0).sort((a, b) => b.energy - a.energy)[0];
  if (!face) {
    print('edge flares: no iris face ghost drawn');
    return { pass: false, face: 'none', faceError: Infinity };
  }
  const rig = normalizeRig(base);
  const lambdas = wavelengthSamples(rig.render.wavelengths);
  const cpuDirect = energyRGB(lambdas, cpuPathEnergy(rig, emitter.dir, null, lambdas, EDGE_FLARE_GRID));
  // The error of one ghost's energy over the direct path's, GPU against CPU.
  const ratioError = async (id, label) => {
    const ghost = channelSums(await draw(ghostRig, id));
    const cpuGhost = energyRGB(lambdas, cpuPathEnergy(rig, emitter.dir, ghostPath(id, rig.lens), lambdas, EDGE_FLARE_GRID));
    const gpuRatio = luminance(ghost) / luminance(primary);
    const cpuRatio = luminance(cpuGhost) / luminance(cpuDirect);
    const error = Math.abs(gpuRatio - cpuRatio) / cpuRatio;
    print(`edge flares: ${label} ${id} over the direct path, GPU ${gpuRatio.toExponential(5)}, CPU ${cpuRatio.toExponential(5)}, relative error ${error.toExponential(3)}`);
    return error;
  };
  // A two reflection ghost through the same machinery is the control.
  // It is the two reflection ghost with the most energy on a coarse CPU grid at 550 nm.
  const control = renderer.stats.ghosts.filter((g) => !g.id.startsWith('f-') && !g.id.startsWith('s-'))
    .map((g) => ({ id: g.id, e: cpuPathEnergy(rig, emitter.dir, ghostPath(g.id, rig.lens), [550], 48)[0] }))
    .sort((a, b) => b.e - a.e)[0];
  const controlError = await ratioError(control.id, 'control ghost');
  const faceError = await ratioError(face.id, 'iris face ghost');

  // The mount throat's wall path on the walls rig, from a source near the field edge, the same way; the throat also blocks the direct path's light past its radius, on both sides.
  const wb = structuredClone(normalizeRig(wallsRig(rawRig)));
  Object.assign(wb.render, { wavelengths: EDGE_FLARE_WAVELENGTHS });
  Object.assign(wb.ghosts, { minEnergy: 0, edgeDiffraction: false, cellPixels: 0 });
  wb.starburst.enabled = false;
  wb.glare.enabled = false;
  wb.sensor.bloom.enabled = false;
  wb.sensor.halation.enabled = false;
  const wallEmitter = emitterAt(WALL_EMITTER);
  const wallDraw = async (rig, isolate) => {
    renderer.setRig(rig);
    renderer.setEmitters([wallEmitter]);
    await renderer.settled();
    renderer.render(isolate ? { isolate } : {});
    return renderer.readback();
  };
  const wallRigN = normalizeRig(wb);
  const wPrimaryRig = withoutWallPaths(structuredClone(wb));
  wPrimaryRig.render.ghosts = false;
  const wPrimary = channelSums(await wallDraw(wPrimaryRig, null));
  const wGhostRig = structuredClone(wb);
  wGhostRig.render.primary = false;
  const throatId = `w-${PARITY_WALLS.length - 1}`;
  const wGhost = channelSums(await wallDraw(wGhostRig, throatId));
  const cpuWallDirect = energyRGB(lambdas, cpuPathEnergy(wallRigN, wallEmitter.dir, null, lambdas, EDGE_FLARE_GRID));
  const cpuWall = energyRGB(lambdas, cpuPathEnergy(wallRigN, wallEmitter.dir, ghostPath(throatId, wallRigN.lens), lambdas, EDGE_FLARE_GRID));
  const gpuWallRatio = luminance(wGhost) / luminance(wPrimary);
  const cpuWallRatio = luminance(cpuWall) / luminance(cpuWallDirect);
  const wallError = cpuWallRatio > 0 ? Math.abs(gpuWallRatio - cpuWallRatio) / cpuWallRatio : Infinity;
  print(`edge flares: wall path ${throatId} over the direct path, GPU ${gpuWallRatio.toExponential(5)}, CPU ${cpuWallRatio.toExponential(5)}, relative error ${wallError.toExponential(3)}`);
  // The same throat with a wavy bore.
  const rb = structuredClone(wb);
  rb.lens.walls[rb.lens.walls.length - 1].wavinessRad = ROUGH_WALL_WAVINESS;
  const roughRigN = normalizeRig(rb);
  const rGhostRig = structuredClone(rb);
  rGhostRig.render.primary = false;
  const roughImage = await wallDraw(rGhostRig, throatId);
  const rGhost = channelSums(roughImage);
  const cpuRough = energyRGB(lambdas, cpuPathEnergy(roughRigN, wallEmitter.dir, ghostPath(throatId, roughRigN.lens), lambdas, EDGE_FLARE_GRID));
  const gpuRoughRatio = luminance(rGhost) / luminance(wPrimary);
  const cpuRoughRatio = luminance(cpuRough) / luminance(cpuWallDirect);
  const roughError = cpuRoughRatio > 0 ? Math.abs(gpuRoughRatio - cpuRoughRatio) / cpuRoughRatio : Infinity;
  const roughDots = isolatedPeakRatio(roughImage, 1);
  const cpuRoughImage = cpuPathImage(roughRigN, wallEmitter.dir, ghostPath(throatId, roughRigN.lens), 550, roughImage.width, roughImage.height);
  const roughCorrelation = imageCorrelation(roughImage, cpuRoughImage, ROUGH_WALL_BLUR_PX);
  print(`edge flares: wavy wall path image against the CPU trace of the same surface (${cpuRoughImage.landed} rays landed), correlation after a ${ROUGH_WALL_BLUR_PX} px blur ${roughCorrelation.toFixed(3)} (limit ${ROUGH_WALL_CORRELATION})`);
  print(`edge flares: wavy wall path ${throatId} (wavinessRad ${ROUGH_WALL_WAVINESS}) over the direct path, GPU ${gpuRoughRatio.toExponential(5)}, CPU ${cpuRoughRatio.toExponential(5)}, relative error ${roughError.toExponential(3)} (limit ${ROUGH_WALL_TOLERANCE}); largest pixel over its window mean ${roughDots.map((d) => d.toFixed(3)).join(' / ')} (limit ${ROUGH_WALL_DOT_LIMIT})`);
  // The direct path with the throat against the CPU trace with the throat, over the direct path without walls: the light the throat blocks.
  const plainRig = structuredClone(wb);
  delete plainRig.lens.walls;
  const plainDirect = energyRGB(lambdas, cpuPathEnergy(normalizeRig(plainRig), wallEmitter.dir, null, lambdas, EDGE_FLARE_GRID));
  print(`edge flares: the walls keep ${(luminance(cpuWallDirect) / luminance(plainDirect)).toFixed(5)} of the direct light of that source (CPU)`);

  // Edge scatter (lens.edgeFinish): the scatter drawn on the GPU over the GPU direct path, against the in frame flux of the CPU splats over the CPU direct path in the same flux units (the entrance plane area times omega cos(theta) efl^2 / A per unit radiance, core/edgescatter.js).
  const sb = structuredClone(wb);
  sb.lens.edgeFinish = EDGE_SCATTER_FINISH;
  sb.lens.walls[sb.lens.walls.length - 1].finish = EDGE_SCATTER_WALL_FINISH;
  const sRig = withoutWallPaths(structuredClone(sb));
  sRig.render.primary = false;
  sRig.render.ghosts = false;
  const scatterImage = await wallDraw(sRig, null);
  const gpuScatter = channelSums(scatterImage);
  const dots = isolatedPeakRatio(scatterImage, Math.round(scatterImage.width / patternLayerSize(normalizeRig(sRig))[0]));
  const cpu = edgeScatterSplats(sb, [wallEmitter]);
  const acc = cpu.accounting;
  const para = paraxialTrace(wallRigN.lens, 550);
  const scale = irisScaleOf(para, wallRigN.iris.fNumber);
  const pupilArea = para.entrancePupilRadius * para.entrancePupilRadius * irisArea(wallRigN.iris, scale);
  const a = wallEmitter.angularRadius;
  const omega = 4 * Math.PI * Math.sin(a / 2) ** 2;
  const efl = Math.abs(para.efl);
  const fluxScale = (omega * efl * efl * -wallEmitter.dir[2] / Math.hypot(...wallEmitter.dir)) / pupilArea;
  const cpuDirectFlux = luminance(cpuWallDirect) * fluxScale * WALL_EMITTER.radiance;
  const gpuScatterRatio = luminance(gpuScatter) / luminance(wPrimary);
  const cpuScatterRatio = luminance(acc.inFrame) / cpuDirectFlux;
  const scatterError = cpuScatterRatio > 0 ? Math.abs(gpuScatterRatio - cpuScatterRatio) / cpuScatterRatio : Infinity;
  const share = (x, y) => (luminance(y) > 0 ? luminance(x) / luminance(y) : 0);
  print(`edge flares: edge scatter over the direct path, GPU ${gpuScatterRatio.toExponential(5)}, CPU ${cpuScatterRatio.toExponential(5)}, relative error ${scatterError.toExponential(3)} (${cpu.splats.length} splats)`);
  print(`edge flares: edge scatter layer, largest pixel over its window mean ${dots.map((d) => d.toFixed(3)).join(' / ')} (r / g / b, limit ${EDGE_SCATTER_DOT_LIMIT})`);
  print(`edge flares: edge scatter accounting (CPU): redistributed over ledger ${share(acc.redistributed, acc.ledger).toFixed(5)}, sampled toward the next aperture ${share(acc.sampled, acc.redistributed).toFixed(5)} of it, landed ${share(acc.landed, acc.sampled).toFixed(5)} of that, in the frame ${share(acc.inFrame, acc.landed).toFixed(5)} of that`);

  // The barrel and edge scatter layers of an export (renderLayers): the wall paths and the scatter each in a layer of their own, the ghosts layer the same whether or not the barrel layer is asked for, and the beauty frame the same as with neither asked for.
  const split = await layerSplitCheck(renderer, sb, wallEmitter);
  return {
    pass: faceError < EDGE_FLARE_TOLERANCE && controlError < EDGE_FLARE_TOLERANCE && wallError < EDGE_FLARE_TOLERANCE && scatterError < EDGE_SCATTER_TOLERANCE && Math.max(...dots) < EDGE_SCATTER_DOT_LIMIT
      && roughError < ROUGH_WALL_TOLERANCE && Math.max(...roughDots) < ROUGH_WALL_DOT_LIMIT && roughCorrelation >= ROUGH_WALL_CORRELATION && split.pass,
    face: face.id, faceError, control: control.id, controlError, wall: throatId, wallError, scatterError, dots, roughError, roughDots, roughCorrelation, split,
  };
}

// Sum of the values of a renderLayers layer (float32, not half), 0 for a layer that is missing or drew nothing.
function layerSum(set, key) {
  const l = set.layers.find((x) => x.key === key);
  if (!l || !l.data) return 0;
  const v = new Float32Array(l.data.buffer, l.data.byteOffset, l.data.byteLength / 4);
  let s = 0;
  for (const x of v) s += x;
  return s;
}

// Exports of the rig with the barrel and edge scatter layers asked for and without them; with gains of 2 on lens.barrel.gain and edgeScatter.gain the two layers double and the others stay.
async function layerSplitCheck(renderer, rig, emitter) {
  const draw = async (r, request) => {
    renderer.setRig(r);
    renderer.setEmitters([emitter]);
    await renderer.settled();
    return renderer.renderLayers({ beauty: true, ghosts: true, ...request });
  };
  const both = await draw(rig, { barrel: true, edgeScatter: true, glare: true });
  const alone = await draw(rig, {});
  const doubled = structuredClone(rig);
  doubled.lens.barrel = { enabled: true, gain: 2 };
  doubled.edgeScatter.gain = 2;
  const twice = await draw(doubled, { barrel: true, edgeScatter: true });
  const s = {
    ghosts: layerSum(both, 'ghosts'), barrel: layerSum(both, 'barrel'), edgeScatter: layerSum(both, 'edgeScatter'), beauty: layerSum(both, 'beauty'),
    ghostsAlone: layerSum(alone, 'ghosts'), beautyAlone: layerSum(alone, 'beauty'),
    ghostsTwice: layerSum(twice, 'ghosts'), barrelTwice: layerSum(twice, 'barrel'), edgeScatterTwice: layerSum(twice, 'edgeScatter'),
  };
  const rel = (a, b) => Math.abs(a - b) / Math.max(Math.abs(b), 1e-30);
  const errors = [rel(s.ghostsAlone, s.ghosts), rel(s.beautyAlone, s.beauty), rel(s.ghostsTwice, s.ghosts), rel(s.barrelTwice, 2 * s.barrel), rel(s.edgeScatterTwice, 2 * s.edgeScatter)];
  const worst = Math.max(...errors);
  print(`edge flares: layer split, ghosts ${s.ghosts.toExponential(5)} (alone ${s.ghostsAlone.toExponential(5)}), barrel ${s.barrel.toExponential(5)}, edge scatter ${s.edgeScatter.toExponential(5)}, beauty ${s.beauty.toExponential(5)} (alone ${s.beautyAlone.toExponential(5)}); at gain 2 barrel ${s.barrelTwice.toExponential(5)}, edge scatter ${s.edgeScatterTwice.toExponential(5)}; worst relative error ${worst.toExponential(3)}`);
  return { pass: s.barrel > 0 && s.edgeScatter > 0 && worst < LAYER_SPLIT_TOLERANCE, worst };
}

// The image of a path on the CPU: a parallel bundle along -dir traced ray by ray, a wavy wall path off its waviness field (options.wallFacets), binned into width by height RGB with each ray's throughput, over the pupil box a coarse pass finds live, at ROUGH_WALL_IMAGE_GRID rays per side.
// Rays the iris blocks at their stop UV are left out, as cpuPathEnergy leaves them out; returns {width, height, data, landed}.
function cpuPathImage(rig, dir, path, lambda, width, height) {
  const lens = rig.lens;
  const para = paraxialTrace(lens, 550);
  const scale = Math.min(1, Math.abs(para.efl) / (2 * para.entrancePupilRadius) / rig.iris.fNumber);
  const sd0 = lens.surfaces[0].semiDiameter;
  const startZ = -2 * sd0;
  const w = [-dir[0], -dir[1], -dir[2]];
  const cx = w[0] / w[2] * startZ;
  const cy = w[1] / w[2] * startZ;
  const half = 1.6 * sd0;
  const wall = path && path.wallAt !== undefined ? lens.walls[path.wallAt] : null;
  const opts = { media: mediumIndices(lens, lambda), sequence: encounterSequence(lens, path), wallFacets: !!(wall && wall.wavinessRad > 0) };
  const trace = (x, y) => traceRay(lens, [x, y, startZ], w, lambda, path, opts);
  const passes = (r) => r.alive && r.stopUV && Math.hypot(r.stopUV[0], r.stopUV[1]) <= irisEdgeRadius(rig.iris, scale, Math.atan2(r.stopUV[1], r.stopUV[0]));
  // The pupil box of the rays that pass, from a coarse pass, grown by one coarse spacing.
  const coarse = 200;
  let lo = [Infinity, Infinity];
  let hi = [-Infinity, -Infinity];
  for (let j = 0; j < coarse; j++) {
    for (let i = 0; i < coarse; i++) {
      const x = cx - half + (i + 0.5) * 2 * half / coarse;
      const y = cy - half + (j + 0.5) * 2 * half / coarse;
      if (!passes(trace(x, y))) continue;
      lo = [Math.min(lo[0], x), Math.min(lo[1], y)];
      hi = [Math.max(hi[0], x), Math.max(hi[1], y)];
    }
  }
  const data = new Float32Array(width * height * 3);
  if (!Number.isFinite(lo[0])) return { width, height, data, landed: 0 };
  const m = 2 * half / coarse;
  lo = [lo[0] - m, lo[1] - m];
  hi = [hi[0] + m, hi[1] + m];
  const n = ROUGH_WALL_IMAGE_GRID;
  let landed = 0;
  for (let j = 0; j < n; j++) {
    for (let i = 0; i < n; i++) {
      const r = trace(lo[0] + (i + 0.5) * (hi[0] - lo[0]) / n, lo[1] + (j + 0.5) * (hi[1] - lo[1]) / n);
      if (!passes(r)) continue;
      const land = propagateToZ(r.pos, r.dir, rig.sensor.z);
      if (!land) continue;
      const px = Math.floor((0.5 - land[0] / rig.sensor.width) * width);
      const py = Math.floor((land[1] / rig.sensor.height + 0.5) * height);
      if (px < 0 || py < 0 || px >= width || py >= height) continue;
      const k = (py * width + px) * 3;
      data[k] += r.throughput;
      data[k + 1] += r.throughput;
      data[k + 2] += r.throughput;
      landed++;
    }
  }
  return { width, height, data, landed };
}

// Pearson correlation of the luminance of two images of one size after a box blur of radius `blur` pixels, by summed area tables.
function imageCorrelation(a, b, blur) {
  const { width: cols, height: rows } = a;
  const blurred = (image) => {
    const lum = new Float64Array(cols * rows);
    for (let i = 0; i < cols * rows; i++) lum[i] = 0.2126 * image.data[i * 3] + 0.7152 * image.data[i * 3 + 1] + 0.0722 * image.data[i * 3 + 2];
    const sat = new Float64Array((cols + 1) * (rows + 1));
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) sat[(r + 1) * (cols + 1) + c + 1] = lum[r * cols + c] + sat[r * (cols + 1) + c + 1] + sat[(r + 1) * (cols + 1) + c] - sat[r * (cols + 1) + c];
    }
    const out = new Float64Array(cols * rows);
    for (let r = 0; r < rows; r++) {
      const r0 = Math.max(0, r - blur); const r1 = Math.min(rows, r + blur + 1);
      for (let c = 0; c < cols; c++) {
        const c0 = Math.max(0, c - blur); const c1 = Math.min(cols, c + blur + 1);
        out[r * cols + c] = (sat[r1 * (cols + 1) + c1] - sat[r0 * (cols + 1) + c1] - sat[r1 * (cols + 1) + c0] + sat[r0 * (cols + 1) + c0]) / ((r1 - r0) * (c1 - c0));
      }
    }
    return out;
  };
  const x = blurred(a);
  const y = blurred(b);
  let mx = 0; let my = 0;
  for (let i = 0; i < x.length; i++) { mx += x[i]; my += y[i]; }
  mx /= x.length; my /= y.length;
  let sxy = 0; let sxx = 0; let syy = 0;
  for (let i = 0; i < x.length; i++) { const dx = x[i] - mx; const dy = y[i] - my; sxy += dx * dy; sxx += dx * dx; syy += dy * dy; }
  return sxx > 0 && syy > 0 ? sxy / Math.sqrt(sxx * syy) : 0;
}

// Per channel, the largest ratio of a pixel of a readback to the mean of the square window of 2 EDGE_SCATTER_DOT_WINDOW + 1 pattern layer pixels around it (`up` readback pixels per pattern layer pixel), over the pixels at least EDGE_SCATTER_DOT_FLOOR of the channel's peak.
function isolatedPeakRatio(image, up) {
  const { width: cols, height: rows, data } = image;
  const win = EDGE_SCATTER_DOT_WINDOW * Math.max(1, up);
  const out = [];
  for (let k = 0; k < 3; k++) {
    let peak = 0;
    for (let i = 0; i < cols * rows; i++) peak = Math.max(peak, data[i * 3 + k]);
    // Summed area table of the channel.
    const sat = new Float64Array((cols + 1) * (rows + 1));
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) sat[(r + 1) * (cols + 1) + c + 1] = Math.max(0, data[(r * cols + c) * 3 + k]) + sat[r * (cols + 1) + c + 1] + sat[(r + 1) * (cols + 1) + c] - sat[r * (cols + 1) + c];
    }
    let ratio = 0;
    for (let r = 0; r < rows && peak > 0; r++) {
      for (let c = 0; c < cols; c++) {
        const v = data[(r * cols + c) * 3 + k];
        if (!(v >= EDGE_SCATTER_DOT_FLOOR * peak)) continue;
        const r0 = Math.max(0, r - win); const r1 = Math.min(rows, r + win + 1);
        const c0 = Math.max(0, c - win); const c1 = Math.min(cols, c + win + 1);
        const sum = sat[r1 * (cols + 1) + c1] - sat[r0 * (cols + 1) + c1] - sat[r1 * (cols + 1) + c0] + sat[r0 * (cols + 1) + c0];
        ratio = Math.max(ratio, v / (sum / ((r1 - r0) * (c1 - c0))));
      }
    }
    out.push(ratio);
  }
  return out;
}

// Channel sums of an image over their total.
function chromaticity(image) {
  const s = [0, 0, 0];
  for (let i = 0; i < image.data.length; i += 3) for (let c = 0; c < 3; c++) s[c] += image.data[i + c];
  const t = s[0] + s[1] + s[2];
  return t > 0 ? s.map((v) => v / t) : null;
}

// Line spectrum layers (core/spectra.js emitterLayerScale and emitterLayerColor): a sodium source on the double Gauss with only the starburst, only the glare, and the starburst and glare with front element dust and haze, each read back alone.
// Every layer must have the chromaticity of the color the sodium spectrum traces to at the rig's wavelength samples, the JavaScript reference, and a smooth white source's glare must stay white.
async function sodiumLayerCheck(device, rawRig) {
  const base = structuredClone(rawRig);
  base.render.primary = false;
  base.render.ghosts = false;
  base.sensor = { ...(base.sensor || {}), bloom: { ...((base.sensor && base.sensor.bloom) || {}), enabled: false }, halation: { ...((base.sensor && base.sensor.halation) || {}), enabled: false } };
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const rigWith = (starburst, glare, dirt) => {
    const rig = normalizeRig(structuredClone(base));
    rig.starburst.enabled = starburst;
    rig.starburst.fieldDependent = false;
    rig.glare.enabled = glare;
    for (const k of ['dust', 'haze']) rig.contamination.front[k].enabled = dirt;
    return rig;
  };
  const draw = async (rig, emitter) => {
    renderer.setRig(rig);
    renderer.setEmitters([emitter]);
    await renderer.settled();
    renderer.render();
    const image = await renderer.readback();
    sums.push(sumImage(image));
    return chromaticity(image);
  };
  const sums = [];
  const lamp = { ...emitterAt(SODIUM_EMITTER), spectrum: 'sodium' };
  const layers = {
    starburst: await draw(rigWith(true, false, false), lamp),
    glare: await draw(rigWith(false, true, false), lamp),
    contamination: await draw(rigWith(true, true, true), lamp),
  };
  // The contamination must draw: the layer with dust and haze differs from the starburst and glare without them.
  await draw(rigWith(true, true, false), lamp);
  const dirtChange = Math.abs(sums[2] - sums[3]) / Math.max(sums[3], 1e-30);
  const smoothGlare = await draw(rigWith(false, true, false), emitterAt(SODIUM_EMITTER));
  const rig = rigWith(true, true, true);
  const color = emitterLayerColor(lamp, wavelengthSamples(rig.render.wavelengths));
  const total = color[0] + color[1] + color[2];
  const reference = color.map((v) => v / total);
  let worst = 0;
  for (const [name, c] of Object.entries(layers)) {
    print(`sodium: ${name} layer chromaticity ${fmt3(c)}, reference ${fmt3(reference)}`);
    worst = Math.max(worst, c ? Math.max(...c.map((v, i) => Math.abs(v - reference[i]))) : Infinity);
  }
  print(`sodium: smooth white source glare chromaticity ${fmt3(smoothGlare)}; dust and haze change the starburst and glare layers by ${(100 * dirtChange).toFixed(2)} percent`);
  const white = smoothGlare && Math.max(...smoothGlare.map((v) => Math.abs(v - 1 / 3))) < SODIUM_CHROMA_TOLERANCE;
  return { pass: worst < SODIUM_CHROMA_TOLERANCE && white && dirtChange > 0, layers, reference, worst, smoothGlare, dirtChange };
}

// Second moments of a pattern around (cx, cy) weighted by the core fade 1 - exp(-(r / r0)^2): {sum, xx, xy, yy}.
// at(i) gives a sample's position x, y and value.
function fadedMoments(n, at, cx, cy, r0) {
  let sum = 0;
  let xx = 0;
  let xy = 0;
  let yy = 0;
  for (let i = 0; i < n; i++) {
    const [x, y, v] = at(i);
    if (!v) continue;
    const dx = x - cx;
    const dy = y - cy;
    const q = Math.hypot(dx, dy) / r0;
    const w = v * (1 - Math.exp(-q * q));
    sum += w;
    xx += w * dx * dx;
    xy += w * dx * dy;
    yy += w * dy * dy;
  }
  return { sum, xx, xy, yy };
}

// Orientation in degrees in [0, 180) of the major axis of a moment tensor, and its anisotropy, the larger eigenvalue over the smaller.
function axisOf(m) {
  const a = m.xx / m.sum;
  const b = m.xy / m.sum;
  const d = m.yy / m.sum;
  const angle = ((0.5 * Math.atan2(2 * b, a - d) * 180) / Math.PI + 180) % 180;
  const mean = 0.5 * (a + d);
  const dev = Math.hypot(0.5 * (a - d), b);
  return { angle, anisotropy: (mean + dev) / (mean - dev) };
}

// Field dependent starburst (starburst.fieldDependent): one source off axis on the double Gauss wide open, the starburst layer alone with the field dependence off (the on axis pattern) and on.
// The drawn energy ratio must match the JavaScript reference, the cut pupil's share times the faded energy of the cut pattern over that of the iris pattern.
// The orientation and anisotropy of the drawn pattern (second moments with the core fade) must match those of the cut pattern of core/starburst.js sampled through the bucket's transform, and the drawn pattern must be more anisotropic than the on axis one.
async function fieldStarburstCheck(device, rawRig) {
  const base = structuredClone(rawRig);
  base.render.primary = false;
  base.render.ghosts = false;
  base.starburst = { ...(base.starburst || {}), enabled: true };
  base.starburst.size = FIELD_STARBURST_SIZE;
  // The lens file may leave these sections to the defaults, which draw the glare and the bloom (and with it the primary layer).
  base.glare = { ...(base.glare || {}), enabled: false };
  base.sensor = { ...(base.sensor || {}), bloom: { ...((base.sensor && base.sensor.bloom) || {}), enabled: false }, halation: { ...((base.sensor && base.sensor.halation) || {}), enabled: false } };
  const emitter = emitterAt(FIELD_STARBURST_EMITTER);
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const images = {};
  for (const on of [false, true]) {
    const rig = structuredClone(base);
    rig.starburst.fieldDependent = on;
    renderer.setRig(rig);
    renderer.setEmitters([emitter]);
    await renderer.settled();
    renderer.render();
    images[on] = await renderer.readback();
  }
  // The JavaScript reference: the iris pattern, and the blend of the emitter's buckets, each pattern weighted by its blend weight times its share.
  const rig = normalizeRig({ ...structuredClone(base), starburst: { ...base.starburst, fieldDependent: true } });
  const lambdas = wavelengthSamples(rig.render.wavelengths);
  const place = starburstFieldPlace(rig.iris, emitter.dir);
  const irisTex = starburstTexture(rig, lambdas);
  const n = irisTex.size;
  const blend = { size: n, center: irisTex.center, data: new Float64Array(n * n * 3) };
  let share = 0;
  let cutBuckets = 0;
  for (const q of place.buckets) {
    const m = starburstCutMask(rig, starburstCutGrid(rig, q.k), starburstBucketAzimuth(rig.iris, q.k, q.b));
    share += q.weight * m.share;
    if (m.cut) cutBuckets++;
    const tex = m.cut ? starburstTexture(rig, lambdas, undefined, m.mask) : irisTex;
    for (let i = 0; i < blend.data.length; i++) blend.data[i] += q.weight * m.share * tex.data[i];
  }
  const own = { cut: cutBuckets === place.buckets.length };
  const pitch = starburstTexelMm(rig, irisTex.lambdaRefNm) * rig.starburst.size;
  const efl = Math.abs(paraxialTrace(rig.lens, 550).efl);
  const pixelArea = (rig.sensor.width / rig.sensor.cols) * (rig.sensor.height / rig.sensor.rows);
  const imageRadius = efl * Math.tan(emitter.angularRadius);
  const r0 = Math.sqrt(Math.max(pixelArea / Math.PI, imageRadius * imageRadius)) / pitch;
  const h = irisTex.center;
  // The emitter's pattern at local frequency l is the bucket's at f = T l, and texel (x, y) of the bucket holds f = (x - h, h - y), so the texel sits at l = T^T f.
  const texAt = (tex, T) => (i) => {
    const x = i % n;
    const y = (i - x) / n;
    const fx = x - h;
    const fy = h - y;
    const v = tex.data[i * 3] + tex.data[i * 3 + 1] + tex.data[i * 3 + 2];
    return [T[0] * fx + T[2] * fy, T[1] * fx + T[3] * fy, v];
  };
  // The billboards draw the faded pattern and, inside the core, the energy the fade takes as exp(-(r / r0)^2) (the core fill), so each draws its texture's whole energy.
  // The fill weighted by the fade adds half its energy to a sum and r0^2 3 / 8 of it to each second moment, isotropic in the pattern's frame.
  const withFill = (m, total) => {
    const fill = total - m.sum;
    return { sum: m.sum + 0.5 * fill, xx: m.xx + (3 / 8) * r0 * r0 * fill, xy: m.xy, yy: m.yy + (3 / 8) * r0 * r0 * fill };
  };
  const total = (tex) => tex.data.reduce((t, v) => t + v, 0);
  const refIris = withFill(fadedMoments(n * n, texAt(irisTex, [1, 0, 0, 1]), 0, 0, r0), total(irisTex));
  const refCut = withFill(fadedMoments(n * n, texAt(blend, place.transform), 0, 0, r0), total(blend));
  // Both draws carry the share of the light the direct path delivers, the field patterns weighted by the blend weight times the bucket share over their sum.
  const refRatio = total(blend) / share / total(irisTex);
  // The drawn patterns in sensor millimeters around the chief ray hit, x and y as the billboard's local frame.
  const hit = chiefRayImage(rig, emitter, 550);
  const { width, height } = images[true];
  const imageAt = (img) => (i) => {
    const col = i % width;
    const row = (i - col) / width;
    const x = (0.5 - (col + 0.5) / width) * rig.sensor.width;
    const y = ((row + 0.5) / height - 0.5) * rig.sensor.height;
    const o = i * 3;
    return [x, y, img.data[o] + img.data[o + 1] + img.data[o + 2]];
  };
  const r0Mm = r0 * pitch;
  const drawnOff = fadedMoments(width * height, imageAt(images[false]), hit.x, hit.y, r0Mm);
  const drawnOn = fadedMoments(width * height, imageAt(images[true]), hit.x, hit.y, r0Mm);
  const ratio = sumImage(images[true]) / sumImage(images[false]);
  const energyError = Math.abs(ratio - refRatio) / refRatio;
  const got = axisOf(drawnOn);
  const want = axisOf(refCut);
  const axis = axisOf(drawnOff);
  const angleError = Math.min(Math.abs(got.angle - want.angle), 180 - Math.abs(got.angle - want.angle));
  const anisotropyError = Math.abs(got.anisotropy - want.anisotropy) / want.anisotropy;
  print(`field starburst: buckets ${place.buckets.map((q) => `${q.k}:${q.b} at ${q.weight.toFixed(3)}`).join(', ')}, share ${share.toFixed(4)}, cut ${own.cut}, drawn energy off ${sumImage(images[false]).toExponential(5)} on ${sumImage(images[true]).toExponential(5)}`);
  print(`field starburst: orientation ${got.angle.toFixed(2)} (reference ${want.angle.toFixed(2)}), anisotropy ${got.anisotropy.toFixed(4)} (reference ${want.anisotropy.toFixed(4)}), on axis pattern ${axis.anisotropy.toFixed(4)} at ${axis.angle.toFixed(2)}`);
  const pass = own.cut && ratio > 0 && energyError < FIELD_STARBURST_ENERGY_TOLERANCE && angleError < FIELD_STARBURST_ANGLE_TOLERANCE_DEG
    && anisotropyError < FIELD_STARBURST_ANISOTROPY_TOLERANCE && got.anisotropy > axis.anisotropy;
  return { pass, ratio, refRatio, share, energyError, angle: got.angle, refAngle: want.angle, anisotropy: got.anisotropy, refAnisotropy: want.anisotropy, axisAnisotropy: axis.anisotropy };
}

// Grid level of detail (ghosts.cellPixels): on the double Gauss with one bright source and no culling, the ghost layer at the default cell allowance against the layer with cellPixels 0: energy kept, no pixel off by more than LOD_PEAK_TOLERANCE of the peak, and more than one grid size in use.
async function lodCheck(device, rawRig) {
  const base = structuredClone(rawRig);
  base.render.primary = false;
  base.render.ghosts = true;
  base.ghosts.minEnergy = 0;
  if (base.starburst) base.starburst.enabled = false;
  if (base.glare) base.glare.enabled = false;
  if (base.sensor && base.sensor.bloom) base.sensor.bloom.enabled = false;
  const cellPixels = normalizeRig(rawRig).ghosts.cellPixels;
  const emitters = [emitterAt(LOD_EMITTER)];
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const out = {};
  for (const cp of [0, cellPixels]) {
    const rig = structuredClone(base);
    rig.ghosts.cellPixels = cp;
    renderer.setRig(rig);
    renderer.setEmitters(emitters);
    await renderer.settled();
    renderer.render();
    const image = await renderer.readback();
    const grids = Object.entries(renderer.stats.gridSizes).sort((a, b) => b[0] - a[0]).map(([g, n]) => `${g}:${n}`).join(' ');
    out[cp] = { image, sum: sumImage(image), grids };
    print(`lod: cellPixels ${cp}, ghost layer sum ${out[cp].sum.toExponential(6)}, kept meshes by grid size ${grids}`);
  }
  const full = out[0];
  const coarse = out[cellPixels];
  const energyError = Math.abs(coarse.sum - full.sum) / Math.max(full.sum, 1e-30);
  let maxDiff = 0;
  for (let i = 0; i < full.image.data.length; i++) maxDiff = Math.max(maxDiff, Math.abs(coarse.image.data[i] - full.image.data[i]));
  const peakError = maxDiff / Math.max(peakOf(full.image), 1e-30);
  const sizes = Object.keys(renderer.stats.gridSizes).length;
  const pass = full.sum > 0 && energyError < LOD_ENERGY_TOLERANCE && peakError < LOD_PEAK_TOLERANCE && (cellPixels === 0 || sizes > 1);
  return { pass, energyError, peakError, cellPixels, grids: coarse.grids };
}

// Edge diffraction (ghosts.edgeDiffraction): on the double Gauss with one source and no culling, the ghost layer with it on must hold the same energy as with it off (the mip levels are box averages) and read softer, as a lower edge energy.
async function diffractionCheck(device, rawRig) {
  const base = structuredClone(rawRig);
  base.render.primary = false;
  base.render.ghosts = true;
  base.ghosts.minEnergy = 0;
  if (base.starburst) base.starburst.enabled = false;
  if (base.glare) base.glare.enabled = false;
  if (base.sensor && base.sensor.bloom) base.sensor.bloom.enabled = false;
  const emitters = [emitterAt(DIFFRACTION_EMITTER)];
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const out = {};
  let softest = null;
  for (const on of [false, true]) {
    const rig = structuredClone(base);
    rig.ghosts.edgeDiffraction = on;
    renderer.setRig(rig);
    renderer.setEmitters(emitters);
    await renderer.settled();
    renderer.render();
    const image = await renderer.readback();
    // The drawn ghost whose iris edge blurs the most, found on the first pass.
    if (!softest) {
      const lens = normalizeRig(rig).lens;
      const blurs = new Map(enumerateGhosts(lens, rig.ghosts.maxReflections).map((g) => [g.id, ghostIrisBlur(lens, g, 550)]));
      softest = renderer.stats.ghosts.filter((g) => g.enabled && g.energy > 0).sort((a, b) => (blurs.get(b.id) || 0) - (blurs.get(a.id) || 0))[0];
      print(`diffraction: softest drawn ghost ${softest ? softest.id : 'none'}, iris blur ${softest ? blurs.get(softest.id).toFixed(4) : '-'} in stop UV`);
    }
    renderer.render({ isolate: softest.id });
    const isolated = await renderer.readback();
    out[on] = { sum: sumImage(image), variation: edgeEnergy(isolated), isolatedSum: sumImage(isolated) };
    print(`diffraction: edgeDiffraction ${on}, ghost layer sum ${out[on].sum.toExponential(6)}, ghost ${softest.id} sum ${out[on].isolatedSum.toExponential(6)}, edge energy ${out[on].variation.toExponential(6)}`);
  }
  const energyError = Math.abs(out[true].sum - out[false].sum) / Math.max(out[false].sum, 1e-30);
  const variation = out[true].variation / Math.max(out[false].variation, 1e-30);
  const pass = out[false].sum > 0 && energyError < DIFFRACTION_ENERGY_TOLERANCE && variation < DIFFRACTION_VARIATION_MAX;
  return { pass, energyError, variation, ghost: softest ? softest.id : 'none' };
}

// The summed squared difference between horizontally and vertically neighboring pixels over every channel.
function edgeEnergy(image) {
  const { width, height, data } = image;
  let sum = 0;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 3;
      for (let c = 0; c < 3; c++) {
        if (x + 1 < width) sum += (data[o + 3 + c] - data[o + c]) ** 2;
        if (y + 1 < height) sum += (data[o + width * 3 + c] - data[o + c]) ** 2;
      }
    }
  }
  return sum;
}

// Culled ghosts (ghosts.culledGridSize): on the double Gauss with one dim source, the ghost layer energy with culled pairs drawn on the coarse grid must be at least CULLED_MIN_FRACTION of the unculled energy and above the energy with them dropped, and the kept pairs must draw the same light as before (the coarse range adds to them): the layer with the coarse range minus the layer without it, isolated on the brightest kept ghost, is unchanged.
async function culledCheck(device, rawRig) {
  const base = structuredClone(rawRig);
  base.render.primary = false;
  base.render.ghosts = true;
  if (base.starburst) base.starburst.enabled = false;
  if (base.glare) base.glare.enabled = false;
  if (base.sensor && base.sensor.bloom) base.sensor.bloom.enabled = false;
  const emitters = [emitterAt(CULLED_EMITTER)];
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const sums = {};
  const layers = {};
  for (const [label, minEnergy, culledGridSize] of [['unculled', 0, 0], ['dropped', CULLED_MIN_ENERGY, 0], ['coarse', CULLED_MIN_ENERGY, CULLED_GRID_SIZE]]) {
    const rig = structuredClone(base);
    rig.ghosts.minEnergy = minEnergy;
    rig.ghosts.culledGridSize = culledGridSize;
    renderer.setRig(rig);
    renderer.setEmitters(emitters);
    await renderer.settled();
    renderer.render();
    const image = await renderer.readback();
    sums[label] = sumImage(image);
    layers[label] = image;
    print(`culled: minEnergy ${minEnergy}, culledGridSize ${culledGridSize}, ghost layer sum ${sums[label].toExponential(6)}, coarse meshes ${renderer.stats.coarseMeshes[1] - renderer.stats.coarseMeshes[0]} of ${renderer.stats.ghostMeshes}`);
  }
  // The kept pairs of the dropped and coarse rigs are the same meshes; isolating the brightest kept ghost on both must give the same image.
  const kept = renderer.stats.ghosts.filter((g) => g.range && g.range[1] > g.range[0]).sort((a, b) => b.energy - a.energy)[0];
  let keptError = 0;
  if (kept) {
    const isolated = [];
    for (const culledGridSize of [0, CULLED_GRID_SIZE]) {
      const rig = structuredClone(base);
      rig.ghosts.minEnergy = CULLED_MIN_ENERGY;
      rig.ghosts.culledGridSize = culledGridSize;
      renderer.setRig(rig);
      renderer.setEmitters(emitters);
      await renderer.settled();
      renderer.render({ isolate: kept.id });
      isolated.push(sumImage(await renderer.readback()));
    }
    // Isolating a ghost draws its kept and its coarse meshes, so the coarse rig's isolate holds the ghost's culled meshes too; those are empty for a kept ghost.
    keptError = Math.abs(isolated[1] - isolated[0]) / Math.max(isolated[0], 1e-30);
    print(`culled: ghost ${kept.id} isolated with culledGridSize 0 and ${CULLED_GRID_SIZE}: ${isolated[0].toExponential(6)} and ${isolated[1].toExponential(6)}`);
  }
  const dropped = sums.dropped / sums.unculled;
  const coarse = sums.coarse / sums.unculled;
  const pass = sums.unculled > 0 && dropped < coarse && coarse >= CULLED_MIN_FRACTION && coarse <= 1.02 && keptError < 1e-6;
  return { pass, dropped, coarse, keptError, ghost: kept ? kept.id : 'none' };
}

// Gray emitter at field angles in degrees with an angular radius in degrees.
function emitterAt({ xDeg, yDeg, radiance, radiusDeg }) {
  const deg = Math.PI / 180;
  const tx = Math.tan(xDeg * deg);
  const ty = Math.tan(yDeg * deg);
  const l = Math.hypot(tx, ty, 1);
  return { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [radiance, radiance, radiance], angularRadius: radiusDeg * deg };
}

// Largest value of a readback over all channels.
function peakOf(image) {
  let peak = 0;
  for (let i = 0; i < image.data.length; i++) peak = Math.max(peak, image.data[i]);
  return peak;
}

// Brightness theorem and energy checks for the radiance cap and for the extended source footprint (kernels/ghost_quads.wgsl).
async function radianceCheck(device, rawRig) {
  const renderer = createRenderer(device, null);
  await renderer.ready;
  // Optical layers only: the starburst, glare, bloom, and halation model scatter and the sensor, not the image of the source.
  const optical = (raw, layers) => {
    const n = normalizeRig(raw);
    n.render.primary = layers === 'primary';
    n.render.ghosts = layers === 'ghosts';
    n.render.primarySource = 'emitters';
    n.ghosts.minEnergy = 0;
    n.starburst.enabled = false;
    n.glare.enabled = false;
    n.sensor.bloom.enabled = false;
    n.sensor.halation.enabled = false;
    return n;
  };
  const draw = async (n, emitter, options = {}) => {
    renderer.setRig(n);
    renderer.setEmitters([emitter]);
    renderer.render(options);
    const image = await renderer.readback();
    return { peak: peakOf(image), sum: sumImage(image), image };
  };

  // Singlet peak: the primary may not exceed L, and each ghost may not exceed L times its throughput, which is far below L.
  const singlet = defaultRig();
  const off = emitterAt(RADIANCE_EMITTER);
  const singletPrimary = await draw(optical(singlet, 'primary'), off);
  const singletUncapped = await draw(optical(singlet, 'primary'), off, { radianceCap: false });
  const singletGhosts = await draw(optical(singlet, 'ghosts'), off);
  const full = await draw(normalizeRig(singlet), off);
  const peak = Math.max(singletPrimary.peak, singletGhosts.peak);
  print(`radiance: singlet, emitter ${RADIANCE_EMITTER.radiance} at ${RADIANCE_EMITTER.xDeg}, ${RADIANCE_EMITTER.yDeg} deg, radius ${RADIANCE_EMITTER.radiusDeg} deg: primary peak ${singletPrimary.peak.toFixed(4)} (cap off ${singletUncapped.peak.toFixed(4)}), ghost peak ${singletGhosts.peak.toExponential(3)}, full default composite peak ${full.peak.toFixed(4)}`);

  // Energy: cap on against off, and the footprint against a point emitter of the same flux, on the in focus double Gauss, and cap on against off on the singlet.
  const axis = emitterAt(AXIS_EMITTER);
  // A point emitter: angular radius 0.01 degrees, under a pixel at any focal length the rigs use, with the radiance scaled to the same flux.
  const pointRadiusDeg = 0.01;
  const axisPoint = emitterAt({ ...AXIS_EMITTER, radiusDeg: pointRadiusDeg, radiance: AXIS_EMITTER.radiance * (AXIS_EMITTER.radiusDeg / pointRadiusDeg) ** 2 });
  const energies = [];
  const compare = (name, a, b) => {
    const rel = Math.abs(a.sum - b.sum) / b.sum;
    energies.push({ name, rel });
    print(`radiance: ${name}, sum ${a.sum.toExponential(6)} against ${b.sum.toExponential(6)}, relative difference ${rel.toExponential(3)}, peaks ${a.peak.toFixed(4)} and ${b.peak.toFixed(4)}`);
  };
  const dgCapped = await draw(optical(rawRig, 'primary'), axis);
  const dgUncapped = await draw(optical(rawRig, 'primary'), axis, { radianceCap: false });
  const dgPoint = await draw(optical(rawRig, 'primary'), axisPoint);
  compare('double Gauss on axis, cap on against off', dgCapped, dgUncapped);
  compare('double Gauss on axis, footprint against a point emitter of the same flux', dgCapped, dgPoint);
  compare('singlet off axis, cap on against off', singletPrimary, singletUncapped);
  const worstEnergy = Math.max(...energies.map((e) => e.rel));

  // Disc radius: pixels of the green channel above half the peak, as the area of a disc, against efl tan a in pixels.
  const dg = normalizeRig(rawRig);
  const pitch = dg.sensor.width / dg.sensor.cols;
  const expected = (Math.abs(paraxialTrace(dg.lens, 550).efl) * Math.tan((AXIS_EMITTER.radiusDeg * Math.PI) / 180)) / pitch;
  let greenPeak = 0;
  for (let i = 1; i < dgCapped.image.data.length; i += 3) greenPeak = Math.max(greenPeak, dgCapped.image.data[i]);
  let above = 0;
  for (let i = 1; i < dgCapped.image.data.length; i += 3) if (dgCapped.image.data[i] > 0.5 * greenPeak) above++;
  const radius = Math.sqrt(above / Math.PI);
  const radiusError = Math.abs(radius / expected - 1);
  print(`radiance: double Gauss on axis disc radius ${radius.toFixed(3)} px from its half peak area, against efl tan a ${expected.toFixed(3)} px, relative difference ${radiusError.toExponential(3)}`);
  const pass = peak <= RADIANCE_EMITTER.radiance * (1 + RADIANCE_TOLERANCE) && worstEnergy < RADIANCE_TOLERANCE && radiusError < DISC_RADIUS_TOLERANCE;
  return { pass, peak, primaryPeak: singletPrimary.peak, ghostPeak: singletGhosts.peak, fullPeak: full.peak, energies, worstEnergy, radius, expectedRadius: expected, radiusError };
}

// Per channel sum of a readback times an area.
function channelSums(image, area = 1) {
  const got = [0, 0, 0];
  for (let i = 0; i < image.data.length; i += 3) for (let c = 0; c < 3; c++) got[c] += image.data[i + c] * area;
  return got;
}

// Per channel sum of the excess of a readback over a threshold, times gain.
function excessSums(image, threshold, gain) {
  const got = [0, 0, 0];
  for (let i = 0; i < image.data.length; i += 3) for (let c = 0; c < 3; c++) got[c] += gain * Math.max(0, image.data[i + c] - threshold);
  return got;
}

function relativeError(got, want) {
  return Math.max(...want.map((w, c) => (w > 0 ? Math.abs(got[c] - w) / w : Math.abs(got[c]))));
}

// Builds the synthetic plate of BLOOM_PLATE for a rig: the light values are threshold * 2^stops.
function bloomPlate(n) {
  const width = Math.round(n.sensor.cols * BLOOM_PLATE.scale);
  const height = Math.round(n.sensor.rows * BLOOM_PLATE.scale);
  const data = new Float32Array(width * height * 3).fill(BLOOM_PLATE.background);
  for (const l of BLOOM_PLATE.lights) {
    const v = n.sensor.bloom.threshold * 2 ** l.stops;
    for (let y = l.row; y < l.row + l.size; y++) for (let x = l.col; x < l.col + l.size; x++) data.fill(v, (y * width + x) * 3, (y * width + x) * 3 + 3);
  }
  return { width, height, data };
}

// Reads the luminance of a readback along the row through a plate light's center, at PROFILE_PX to its right, relative to the center.
function profile(image, light, scale) {
  const cx = Math.round((light.col + 0.5 * light.size) / scale);
  const cy = Math.round((light.row + 0.5 * light.size) / scale);
  const lum = (x) => {
    const o = (cy * image.width + x) * 3;
    return REC709_LUMA[0] * image.data[o] + REC709_LUMA[1] * image.data[o + 1] + REC709_LUMA[2] * image.data[o + 2];
  };
  const values = PROFILE_PX.map((d) => lum(cx + d));
  return { values, ratios: values.map((v) => v / values[0]) };
}

// Checks the plate pass, bloom in emitter and plate mode, and halation of one emitter, each rendered on its own and read back.
// Halation energy per channel is gain * tint * k * L, with k from emitterFactor; bloom energy is gain times the excess of the primary layer over the threshold.
async function sensorStageCheck(device, rawRig) {
  const deg = Math.PI / 180;
  const tx = Math.tan(SENSOR_STAGE_EMITTER.xDeg * deg);
  const ty = Math.tan(SENSOR_STAGE_EMITTER.yDeg * deg);
  const l = Math.hypot(tx, ty, 1);
  const radiance = SENSOR_STAGE_EMITTER.radiance;
  const emitter = { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance, angularRadius: SENSOR_STAGE_EMITTER.radiusDeg * deg };
  const renderer = createRenderer(device, null);
  await renderer.ready;
  const layers = [];
  // The switches are set on the normalized rig, since a rig file may leave sections out and take their defaults.
  const variant = (on, source) => {
    const n = normalizeRig(rawRig);
    n.render.primary = !!on.primary;
    n.render.ghosts = false;
    n.render.primarySource = source;
    n.starburst.enabled = false;
    n.glare.enabled = false;
    n.sensor.bloom.enabled = !!on.bloom;
    n.sensor.halation.enabled = !!on.halation;
    return n;
  };
  // plateOn selects whether the readback includes the plate layer; it defaults off, since most of these checks want one layer alone.
  const render = async (n, emitters, plateOn = false) => {
    renderer.setRig(n);
    renderer.setEmitters(emitters);
    renderer.setViewGains({ plate: { on: plateOn, gain: 1 } });
    renderer.render({});
    return renderer.readback();
  };

  // Plate pass: the plate layer, read back on its own (render.primarySource "none" draws nothing else), keeps its integral in plate texels.
  const base = normalizeRig(rawRig);
  const plate = bloomPlate(base);
  renderer.setPlate(plate);
  const platePrimary = await render(variant({ primary: true }, 'none'), [], true);
  const texelsPerPixel = (plate.width * plate.height) / (platePrimary.width * platePrimary.height);
  const plateWant = channelSums({ data: plate.data });
  const plateGot = channelSums(platePrimary, texelsPerPixel);
  const plateError = relativeError(plateGot, plateWant);
  print(`plate pass: ${plate.width} x ${plate.height} plate on ${platePrimary.width} x ${platePrimary.height}, integral ${plateGot.map((v) => v.toExponential(5)).join(', ')}, plate ${plateWant.map((v) => v.toExponential(5)).join(', ')}, relative error ${plateError.toExponential(3)}`);
  layers.push({ name: 'plate', got: plateGot, want: plateWant, relError: plateError });

  // Bloom with the plate loaded and no primary of its own: it thresholds the sum of the plate and the primary layer, so with primary empty the plate is the whole input.
  // The readback excludes the plate layer itself, so plateBloom is the bloom layer alone, built from the plate's excess over the threshold.
  const b = base.sensor.bloom;
  const plateBloom = await render(variant({ bloom: true }, 'none'), [], false);
  const plateBloomWant = excessSums(platePrimary, b.threshold, b.gain);
  const plateBloomGot = channelSums(plateBloom);
  const plateBloomError = relativeError(plateBloomGot, plateBloomWant);
  print(`sensor stage: bloom (plate), readback ${plateBloomGot.map((v) => v.toExponential(5)).join(', ')}, gain times excess ${plateBloomWant.map((v) => v.toExponential(5)).join(', ')}, relative error ${plateBloomError.toExponential(3)}`);
  layers.push({ name: 'bloom (plate)', got: plateBloomGot, want: plateBloomWant, relError: plateBloomError });
  const profiles = BLOOM_PLATE.lights.map((light) => {
    const p = profile(plateBloom, light, BLOOM_PLATE.scale);
    print(`bloom profile: light ${light.stops} stops over, ${light.size} plate texels, at ${PROFILE_PX.join(', ')} px: ${p.values.map((v) => v.toExponential(3)).join(', ')}, relative to the center ${p.ratios.map((v) => v.toExponential(3)).join(', ')}`);
    return { stops: light.stops, ...p };
  });

  // Relensed plate: the warp moves the image but keeps it bright and finite.
  // The readback excludes the plate layer, so this is the relensed primary layer alone.
  const relensed = await render(variant({ primary: true }, 'relensed'), [], false);
  const relensedSum = channelSums(relensed, texelsPerPixel);
  print(`relensed plate: integral ${relensedSum.map((v) => v.toExponential(5)).join(', ')}, ${(100 * relensedSum[1] / plateWant[1]).toFixed(2)} percent of the plate's`);

  // Bloom in emitter mode, then halation, with no plate.
  renderer.setPlate(null);
  const primary = await render(variant({ primary: true }, 'emitters'), [emitter]);
  const bloom = await render(variant({ bloom: true }, 'emitters'), [emitter]);
  const bloomWant = excessSums(primary, b.threshold, b.gain);
  const bloomGot = channelSums(bloom);
  const bloomError = relativeError(bloomGot, bloomWant);
  print(`sensor stage: bloom (emitter), readback ${bloomGot.map((v) => v.toExponential(5)).join(', ')}, gain times excess ${bloomWant.map((v) => v.toExponential(5)).join(', ')}, relative error ${bloomError.toExponential(3)}`);
  layers.push({ name: 'bloom (emitter)', got: bloomGot, want: bloomWant, relError: bloomError });

  const n = variant({ halation: true }, 'emitters');
  const image = await render(n, [emitter]);
  const pixelArea = (n.sensor.width / n.sensor.cols) * (n.sensor.height / n.sensor.rows);
  const got = channelSums(image, pixelArea);
  const k = emitterFactor(n, emitter, sensorStageGeometry(n).efl);
  const h = n.sensor.halation;
  // The splat carries the share of the source's light its direct path delivers (deliveredShare).
  const share = deliveredShare(n, emitter, new Map());
  const want = radiance.map((L, c) => h.gain * h.tint[c] * share * k * L);
  const relError = relativeError(got, want);
  print(`sensor stage: halation, readback energy ${got.map((v) => v.toExponential(5)).join(', ')}, expected ${want.map((v) => v.toExponential(5)).join(', ')}, relative error ${relError.toExponential(3)}`);
  layers.push({ name: 'halation', got, want, relError });
  return { pass: layers.every((x) => x.relError < SENSOR_STAGE_TOLERANCE), layers, profiles };
}

// Sum of all RGB values of a readback.
function sumImage(image) {
  let sum = 0;
  for (let i = 0; i < image.data.length; i++) sum += image.data[i];
  return sum;
}

// Renders the brightest ghost of one emitter at each scale in ENERGY_SCALES and compares the summed readbacks.
async function energyCheck(device, rawRig) {
  const rig = structuredClone(rawRig);
  rig.render.primary = false;
  rig.render.ghosts = true;
  rig.ghosts.minEnergy = 0;
  if (rig.starburst) rig.starburst.enabled = false;
  const deg = Math.PI / 180;
  const tx = Math.tan(ENERGY_EMITTER.xDeg * deg);
  const ty = Math.tan(ENERGY_EMITTER.yDeg * deg);
  const l = Math.hypot(tx, ty, 1);
  const r = ENERGY_EMITTER.radiance;
  const emitters = [{ dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [r, r, r], angularRadius: ENERGY_EMITTER.radiusDeg * deg }];

  const renderer = createRenderer(device, null);
  await renderer.ready;
  renderer.setRig({ ...rig, render: { ...rig.render, ghostScale: ENERGY_SCALES[0] } });
  renderer.setEmitters(emitters);
  // The check uses the brightest lens ghost, as before sensor reflection ghosts existed; the compact sensor ghost s-9 of the double Gauss differs by 2.5 percent between the two scales, as compact lens ghosts such as 2-6 do.
  // The Rust engine packs a scene change in a Worker, and its stats are those of the scene it holds.
  await renderer.settled();
  const ghost = renderer.stats.ghosts.filter((g) => g.enabled && !g.id.startsWith('s-')).sort((a, b) => b.energy - a.energy)[0];
  if (!ghost) return { pass: false, ghost: 'none', relError: Infinity };
  const sums = [];
  for (const scale of ENERGY_SCALES) {
    renderer.setRig({ ...rig, render: { ...rig.render, ghostScale: scale } });
    renderer.render({ isolate: ghost.id });
    const image = await renderer.readback();
    sums.push(sumImage(image));
    const st = renderer.stats;
    print(`energy: ghost ${ghost.id}, ghostScale ${scale}, ghost layer ${st.ghostLayerSize.join(' x ')} ${st.layerFormat} (pre-scale ${st.ghostPreScale}), readback sum ${sums[sums.length - 1].toExponential(6)}`);
  }
  const relError = Math.abs(sums[1] - sums[0]) / sums[0];
  print(`energy: relative difference ${relError.toExponential(3)}, tolerance ${ENERGY_TOLERANCE}`);
  return { pass: sums[0] > 0 && relError < ENERGY_TOLERANCE, ghost: ghost.id, sums, relError, layerFormat: renderer.stats.layerFormat };
}

main().catch((err) => {
  verdict.textContent = `ERROR: ${err.message}`;
  verdict.className = 'fail';
  print(err.stack || String(err));
  window.parityResult = { pass: false, error: String(err && err.message ? err.message : err) };
});
