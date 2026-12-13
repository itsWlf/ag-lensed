// @ts-check
// Iris opening rule and iris geometry in stop UV units.
// The stop surface has a semi diameter of 1 in stop UV units; the iris mask of kernels/iris.wgsl opens a polygon or a circle of radius `scale` inside it.
// irisScale is the single definition of how iris.fNumber sets that radius; the renderer imports it, and the trace applies the radius where a ray first crosses the stop.
// The functions call the Rust core (engine/lensed-core/src/iris.rs) through the WebAssembly module of core/wasm.js.
// Pure module.

import { wasm } from './wasm.js';

// Iris radius in stop UV units for f-number fNumber, from the paraxial entrance pupil of core/sensor.js paraxialTrace.
// The wide open f-number is |efl| / (2 entrance pupil radius), and the scale is that over fNumber, at most 1.
export function irisScale(paraxial, fNumber) {
  return wasm().iris_scale(paraxial.efl, paraxial.entrancePupilRadius, fNumber);
}

// Radius of the iris edge at polar angle phi in stop UV units; mirrors irisEdgeRadius in kernels/iris.wgsl.
// An iris of fewer than three blades is a circle, and roundness blends the polygon toward the circle.
export function irisEdgeRadius(iris, scale, phi) {
  if (iris.blades < 3) return scale;
  return wasm().iris_edge_radius(iris.blades, iris.rotation, iris.roundness, scale, phi);
}

// Area of the iris opening in stop UV units, integrated over 4096 polar angles.
export function irisArea(iris, scale) {
  return wasm().iris_area(iris.blades, iris.rotation, iris.roundness, scale);
}
