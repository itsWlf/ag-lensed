// @ts-check
// Compares a USD camera's authored lens values with the rig's lens, per time sample.
// USD stores focalLength and the apertures in millimeters as authored, and focusDistance in scene units (docs/INPUTS.md).
// The functions call the Rust core (engine/lensed-core/src/usdcamera.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.

import { wasm } from './wasm.js';

// Relative difference between the camera's focal length and the lens efl above which a sample is reported as a mismatch.
export const FOCAL_MISMATCH_TOLERANCE = 0.02;

// Relative spread of a value over the samples below which it counts as constant.
export const CONSTANT_TOLERANCE = 1e-4;

// Returns {focalMm, focusMm, fNumber, mismatches, verdict} for a camera's samples ({time, focalLengthMm, focusDistance, fNumber}).
// focalMm and fNumber are {min, max, animated} or null; focusMm is the same in millimeters (focusDistance times sceneUnitToMm), null when no sample authors a focus distance above 0.
// mismatches lists the samples whose focal length differs from lensEflMm by more than FOCAL_MISMATCH_TOLERANCE, as {time, focalLengthMm, ratio}.
// verdict is "match" (constant focal length within tolerance of the lens), "mismatch" (constant but different), or "animated" (the focal length changes over the samples).
export function cameraLensReport(samples, lensEflMm, sceneUnitToMm) {
  return JSON.parse(wasm().usdcamera_lens_report(JSON.stringify(Array.isArray(samples) ? samples : []), lensEflMm, sceneUnitToMm));
}
