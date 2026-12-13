// @ts-check
// The surface of a wall of lens.walls (docs/schema/walls.md, Wall surface): a seeded waviness height field, and circumferential grooves.
// The waviness is one surface: a value noise of rms slope wavinessRad and correlation length wavinessMm, periodic around the wall, from a seed.
// The trace reflects off the smooth cylinder, or off the normal tilted by a slope pair (wallTiltedNormal), which a caller takes from the field (wallSlopes); the drawing takes one slope pair per grid cell, a facet (kernels/ghost_grid.wgsl, facet cells).
// The grooves diffract: a wall path with groove order m reflects into order m of a thin sinusoidal phase grating.
// kernels/trace.wgsl and engine/lensed-core/src/wallsurface.rs implement the same functions; every integer step is done in u32 so the three agree.
// The functions call the Rust core (engine/lensed-core/src/wallsurface.rs) through the WebAssembly module of core/wasm.js; hasWallSurface, hasGrooves, and hasWaviness read the wall here.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.

import { wasm, scratch } from './wasm.js';

// Defaults of the surface fields of a wall and of lens.barrel: no waviness and no grooves, the smooth cylinder.
// wavinessMm, grooveMm, grooveOrders, and seed take effect only once wavinessRad or grooveDepthUm is above 0.
// grooveMm 0.1 is a finish turning feed in millimeters per revolution, the pitch of the marks a turned bore keeps; an assumption, not a measurement of a lens barrel.
// wavinessMm 2 is an assumption.
export const WALL_SURFACE_DEFAULTS = { wavinessRad: 0, wavinessMm: 2, grooveMm: 0.1, grooveDepthUm: 0, grooveOrders: 6, seed: 1 };

// Largest |m| of grooveOrders.
export const MAX_GROOVE_ORDERS = 64;

// Sample count of the midpoint rule of besselJ, the same in every engine.
export const BESSEL_SAMPLES = 48;

// The rms of the u derivative of the unit value noise of wallNoise: lattice values uniform in [-0.5, 0.5) interpolated with the smoothstep s(t) = t^2 (3 - 2 t).
// var(b - a) = 1 / 6, the mean of s'(t)^2 over [0, 1] is 6 / 5, and the mean of (1 - s)^2 + s^2 over [0, 1] is 26 / 35, so the rms is sqrt((1 / 6) (6 / 5) (26 / 35)) = sqrt(26 / 175).
export const NOISE_SLOPE_RMS = Math.sqrt(26 / 175);

// True when a wall has a surface that changes the trace: waviness or grooves.
export function hasWallSurface(wall) {
  return wall.wavinessRad > 0 || wall.grooveDepthUm > 0;
}

// The number of noise lattice cells around the circumference of a wall, so the waviness is periodic in the angle: round(2 pi r / wavinessMm), at least 1.
// It is computed in float64 on the CPU by every engine and packed for the GPU, which rounds ties differently.
export function wallCells(wall) {
  return wasm().wallsurface_cells(wall.radiusMm, wall.wavinessMm);
}

// A lattice value in [-0.5, 0.5) of the integer lattice point (i, j) and a seed, from u32 integer mixing (the finalizer of MurmurHash3 with other multipliers), the top 24 bits as the fraction so float32 holds it exactly.
export function latticeValue(i, j, seed) {
  return wasm().wallsurface_lattice_value(i, j, seed);
}

// Unit value noise at (u, v) with v periodic over `cells`, and its partial derivatives: returns [h, dh/du, dh/dv].
export function wallNoise(u, v, cells, seed) {
  wasm().wallsurface_noise(u, v, cells, seed);
  const s = scratch();
  return [s[0], s[1], s[2]];
}

// True when a wall's grooves diffract, so its wall paths are enumerated per groove order.
export function hasGrooves(wall) {
  return wall.grooveDepthUm > 0;
}

// True when a wall's waviness is above 0, so its wall paths are drawn as facet cells (PATH_WAVY in kernels/ghost_quads.wgsl).
export function hasWaviness(wall) {
  return wall.wavinessRad > 0;
}

// The slopes of the wavy wall at a hit point, [H_z, H_s] in radians: along the axis and around the circumference.
// The wall is r = R - H(z, s) with s the arc length and H = A wallNoise(z / L, theta cells / (2 pi)), A = wavinessRad L / NOISE_SLOPE_RMS, so the rms slope along z is wavinessRad; [0, 0] on a smooth wall.
export function wallSlopes(wall, hit) {
  if (!(wall.wavinessRad > 0)) return [0, 0];
  wasm().wallsurface_slopes(wall.radiusMm, wall.wavinessRad, wall.wavinessMm, wall.seed, hit[0], hit[1], hit[2]);
  const s = scratch();
  return [s[0], s[1]];
}

// The inward normal of a wall at a hit point from the smooth inward normal n0, tilted by the slopes tz along the axis and ts around the circumference, in radians: n0 - tz e_z - ts e_theta, normalized.
export function wallTiltedNormal(hit, n0, tz, ts) {
  if (tz === 0 && ts === 0) return n0;
  wasm().wallsurface_tilted_normal(hit[0], hit[1], hit[2], n0[0], n0[1], n0[2], tz, ts);
  const s = scratch();
  return [s[0], s[1], s[2]];
}

// Bessel function of the first kind J_m(x) for an integer m, (1 / pi) int_0^pi cos(m t - x sin t) dt by the midpoint rule with BESSEL_SAMPLES points (the integrand extends to a smooth 2 pi periodic function, so the rule converges spectrally; Watson, A Treatise on the Theory of Bessel Functions, section 2.2).
export function besselJ(m, x) {
  return wasm().wallsurface_bessel_j(m, x);
}

// Groove order m of a wall as a thin sinusoidal phase grating of pitch grooveMm and height amplitude grooveDepthUm along z (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.4.4): order m carries J_m(phi)^2 of the reflected light, phi = 4 pi a cos(theta) / lambda, and the reflected direction's z component moves by m lambda / pitch, the grating equation.
// `spec` is the specular direction off the wall's normal, `cosI` the incidence cosine there, and `hit` the hit point; the direction keeps its angular component and its radial component turns inward to unit length.
// Returns {dir, weight}, or null when the order is evanescent.
export function grooveOrder(wall, spec, cosI, hit, lambdaNm, m) {
  if (!wasm().wallsurface_groove_order(wall.grooveMm, wall.grooveDepthUm, spec[0], spec[1], spec[2], cosI, hit[0], hit[1], hit[2], lambdaNm, m)) return null;
  const s = scratch();
  return { dir: [s[0], s[1], s[2]], weight: s[3] };
}
