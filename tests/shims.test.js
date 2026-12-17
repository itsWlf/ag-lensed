// The modules of core/ that call the Rust core through the WebAssembly module write their exported constants out in JavaScript, since exports are read before the module is loaded.
// Each constant is compared here with the value the Rust core holds.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { wasm } from '../core/wasm.js';
import * as coatings from '../core/coatings.js';
import * as barrels from '../core/barrels.js';
import * as contaminationpresets from '../core/contaminationpresets.js';
import * as usdcamera from '../core/usdcamera.js';
import * as color from '../core/color.js';
import * as ghosts from '../core/ghosts.js';
import * as glass from '../core/glass.js';
import * as prescription from '../core/prescription.js';
import * as rig from '../core/rig.js';
import * as scene from '../core/scene.js';
import * as sensor from '../core/sensor.js';
import * as spectra from '../core/spectra.js';
import * as trace from '../core/trace.js';
import * as wallsurface from '../core/wallsurface.js';
import * as edgescatter from '../core/edgescatter.js';
import * as cutoff from '../core/cutoff.js';
import * as track from '../core/track.js';

// Asserts that every key of the module's constants is exported by the JavaScript module with the same value.
function assertConstants(js, json, name) {
  const rust = JSON.parse(json);
  assert.ok(Object.keys(rust).length > 0, name);
  for (const [key, value] of Object.entries(rust)) {
    assert.deepEqual(JSON.parse(JSON.stringify(js[key])), value, `${name} ${key}`);
  }
  const constants = Object.keys(js).filter((k) => typeof js[k] !== 'function');
  assert.deepEqual(constants.filter((k) => !(k in rust)), [], `${name}: constants the Rust core does not report`);
}

test('the constants of core/color.js are those of the Rust core', () => {
  assertConstants(color, wasm().color_constants(), 'color');
});

test('the constants of core/glass.js are those of the Rust core', () => {
  assertConstants(glass, wasm().glass_constants(), 'glass');
});

test('the constants of core/spectra.js are those of the Rust core', () => {
  assertConstants(spectra, wasm().spectra_constants(), 'spectra');
});

test('the constants of core/coatings.js are those of the Rust core', () => {
  const rust = JSON.parse(wasm().coatings_constants());
  assert.equal(coatings.MAX_COATING_LAYERS, rust.MAX_COATING_LAYERS);
  assert.equal(coatings.MAX_TABLE_REFLECTANCE, rust.MAX_TABLE_REFLECTANCE);
  // The order of the materials is the number each crosses to the module as.
  assert.deepEqual(Object.keys(coatings.MATERIALS), rust.MATERIALS.map((m) => m.name));
  for (const { name, ...formula } of rust.MATERIALS) {
    // The citation and the residual of a fit are text of the JavaScript table only.
    const { fit, source, ...ours } = coatings.MATERIALS[name];
    assert.deepEqual(ours, formula, name);
  }
  assert.deepEqual(coatings.COATING_PRESET_NAMES, rust.COATING_PRESETS.map((p) => p.name));
  for (const { name, layers } of rust.COATING_PRESETS) assert.deepEqual(coatings.COATING_PRESETS[name].layers, layers, name);
});

test('the constants of core/rig.js are those of the Rust core', () => {
  assertConstants(rig, wasm().rig_constants(), 'rig');
});

test('the constants of core/scene.js are those of the Rust core', () => {
  assertConstants(scene, wasm().scene_constants(), 'scene');
});

test('the constants of core/sensor.js are those of the Rust core', () => {
  assertConstants(sensor, wasm().sensor_constants(), 'sensor');
});

test('the constants of core/prescription.js that the Rust core holds are the same', () => {
  // PATENT_DEFAULT_ABBE, GLASS_ND_TOLERANCE, and GLASS_VD_TOLERANCE belong to surfacesFromAnamorphicTable, which has no Rust counterpart.
  const { PATENT_DEFAULT_ABBE, GLASS_ND_TOLERANCE, GLASS_VD_TOLERANCE, ...shared } = prescription;
  assertConstants(shared, wasm().prescription_constants(), 'prescription');
});

test('the constants of core/barrels.js are those of the Rust core', () => {
  assertConstants(barrels, wasm().barrels_constants(), 'barrels');
});

test('the constants of core/contaminationpresets.js are those of the Rust core', () => {
  assertConstants(contaminationpresets, wasm().contaminationpresets_constants(), 'contaminationpresets');
});

test('the constants of core/usdcamera.js are those of the Rust core', () => {
  assertConstants(usdcamera, wasm().usdcamera_constants(), 'usdcamera');
});

test('the constants of core/trace.js are those of the Rust core', () => {
  assertConstants(trace, wasm().trace_constants(), 'trace');
});

test('the constants of core/ghosts.js are those of the Rust core', () => {
  assertConstants(ghosts, wasm().ghosts_constants(), 'ghosts');
});

test('cullFade and lodGridSize of core/ghosts.js, computed in JavaScript, give the values of the Rust core', () => {
  const w = wasm();
  for (const fadeStops of [0, 0.5, 1, 3]) {
    for (let k = -40; k <= 40; k++) {
      const rendered = 1e-5 * 2 ** (k / 8);
      const want = w.ghosts_cull_fade(rendered, 1e-5, fadeStops);
      assert.ok(Math.abs(ghosts.cullFade(rendered, 1e-5, fadeStops) - want) <= 1e-12, `cullFade ${rendered} ${fadeStops}`);
    }
  }
  for (const gridSize of [2, 3, 9, 17, 33, 64, 65, 128, 129, 512]) {
    for (const cellPixels of [0, 0.5, 1, 2, 3.7]) {
      for (let extent = -1; extent < 1200; extent += 7.3) {
        assert.equal(ghosts.lodGridSize(gridSize, extent, cellPixels), w.ghosts_lod_grid_size(gridSize, extent, cellPixels), `lodGridSize ${gridSize} ${extent} ${cellPixels}`);
      }
    }
  }
});

test('the constants of core/wallsurface.js are those of the Rust core', () => {
  assertConstants(wallsurface, wasm().wallsurface_constants(), 'wallsurface');
});

test('the constants of core/cutoff.js and core/track.js are those of the Rust core', () => {
  const rust = JSON.parse(wasm().cutoff_constants());
  for (const key of ['FIELD_STEP_DEG', 'COARSE_LINE', 'COARSE_RADIAL', 'COARSE_TANGENTIAL', 'FINE_RADIAL', 'FINE_TANGENTIAL', 'LEDGER_RADIAL', 'LEDGER_TANGENTIAL']) assert.equal(cutoff[key], rust[key], key);
  const t = JSON.parse(wasm().track_constants());
  assert.equal(track.SHARED_MOTION_MIN, t.SHARED_MOTION_MIN);
  assert.equal(track.BACKWARD_TRACK_OFFSET, t.BACKWARD_TRACK_OFFSET);
});

test('the constants of core/edgescatter.js are those of the Rust core', () => {
  const rust = JSON.parse(wasm().edgescatter_constants());
  for (const key of ['SAMPLE_STRIDE', 'SAMPLE_STRIDE_ALT', 'WALL_INSET', 'DIFFERENTIAL_STEP', 'SPLAT_CUT_SIGMA']) assert.equal(edgescatter[key], rust[key], key);
  assert.equal(edgescatter.EDGE_FINISH_PRESETS.inked.reflectance, rust.INKED_REFLECTANCE);
  assert.equal(edgescatter.EDGE_FINISH_PRESETS.anodized.reflectance, rust.ANODIZED_REFLECTANCE);
  assert.deepEqual(edgescatter.EDGE_FINISHES, rig.EDGE_FINISHES);
});
