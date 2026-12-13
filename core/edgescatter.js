// @ts-check
// Diffuse edge and wall scatter: the light that dies at a rim (a surface's semi diameter) or meets a wall of lens.walls, redistributed by the finish there and traced on to the sensor.
// Peterson 1999 ("Stray light calculation methods with optical ray trace software", Proc. SPIE 3780, read as the Breault Research Organization preprint): find the surfaces the source lights, then scatter from them with importance sampling toward the detector.
// Here every scattering point sends its samples toward the clear aperture of the next surface the scattered light meets (the sensor itself behind the last surface), and the samples that reach the sensor are drawn as Gaussian splats into the glare layer (kernels/edgescatter.wgsl).
// docs/schema/edgefinish.md gives the model, the finishes, and the energy accounting.
// The functions call the Rust core (engine/lensed-core/src/edgescatter.rs) through the WebAssembly module of core/wasm.js; rimFinish, edgeScatterActive, patternLayerSize, and splatSigmaMm read their arguments in JavaScript, and splatDensity is the CPU reference of the splat kernel.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { EDGE_FINISHES } from './rig.js';
import { patternDrawnSize } from './resample.js';
import { wasm } from './wasm.js';

// Finishes of an element rim or a wall (lens.edgeFinish, surface.edgeFinish, wall.finish), defined in core/rig.js.
export { EDGE_FINISHES };

// Lambertian finishes, each with its hemispherical reflectance; "ground" takes the diffuse internal reflectance of the medium the light travels in (groundReflectance), the others a number.
// inked: 0.10, the normal incidence reflection at a ground glass and ink interface given in US 4,989,960 (Thomas, ITT, 1990), "will rise from 4% to approximately 10%".
// anodized: 0.05, one less the solar absorptance 0.95 reported for a black anodic film (SAE technical paper 932123, 1993, search only, not read).
// Both are assumptions for a lens: neither source measured a lens rim or barrel, and the patent's figure is a specular normal incidence reflection taken here as a diffuse reflectance.
export const EDGE_FINISH_PRESETS = {
  ground: { reflectance: 'internal', source: 'diffuse internal reflectance of the medium, from the Fresnel equations' },
  inked: { reflectance: 0.1, source: 'US 4,989,960' },
  anodized: { reflectance: 0.05, source: 'SAE 932123 (search only)' },
};

// Primes that order the shared direction set (edgeScatterSplats): SAMPLE_STRIDE, or SAMPLE_STRIDE_ALT when the set size is a multiple of it.
export const SAMPLE_STRIDE = 7919;
export const SAMPLE_STRIDE_ALT = 7907;

// Fraction of a wall's radius the scattered samples of a wall point start inside it.
export const WALL_INSET = 1e-9;

// The step on the unit disk of the sample directions (lambertDirection) for the derivative of a sample's landing point (sampleSigmas, the ray differential footprint).
export const DIFFERENTIAL_STEP = 1e-4;

// The diffuse internal reflectance of a smooth interface between a medium of index n and air, for Lambertian light inside the medium: 1 - (1 - re) / n^2, re the cosine weighted hemispherical average of the unpolarized Fresnel reflectance from the air side, 2 * integral of R(theta) cos(theta) sin(theta) dtheta.
// Light that reaches the interface from inside within the critical angle passes with the same transmittance as from outside (reciprocity), and the rest is reflected; the solid angle inside that cone is 1 / n^2 of the hemisphere (cosine weighted), which gives the formula.
// A ground glass edge is taken as a Lambertian reflector with this reflectance; in air (n = 1) it is 0, so a ground finish scatters only where the light travels in glass.
export function groundReflectance(n) {
  return wasm().edgescatter_ground_reflectance(n);
}

// Hemispherical reflectance of a finish for light traveling in a medium of index n.
export function finishReflectance(finish, n) {
  return wasm().edgescatter_finish_reflectance(String(finish), n);
}

// The finish of the rim of surface k: its own edgeFinish, else lens.edgeFinish.
export function rimFinish(lens, k) {
  const s = lens.surfaces[k];
  return (s && s.edgeFinish) || lens.edgeFinish || 'none';
}

// True when a normalized rig scatters at any rim or wall.
// edgeScatter.enabled false switches it off whatever the finishes say (the Edge scatter section's switch), and leaves the finishes as they are.
export function edgeScatterActive(rig) {
  if (rig.edgeScatter && rig.edgeScatter.enabled === false) return false;
  const lens = rig.lens;
  if (lens.surfaces.some((s, k) => s.type !== 'stop' && rimFinish(lens, k) !== 'none')) return true;
  return (lens.walls || []).some((w) => w.finish && w.finish !== 'none');
}

// The k-th of m cosine weighted directions about the unit `normal`, rotated by `turn` radians: the Vogel point (u, v) of the unit disk lifted to the hemisphere, u t1 + v t2 + sqrt(1 - u^2 - v^2) normal (Malley's method, Pharr, Jakob, Humphreys, Physically Based Rendering, 3rd ed., section 13.6.3).
// t1 is the z axis made perpendicular to the normal (the x axis for a normal within about 25 degrees of z) and t2 = normal x t1.
// Each direction carries 1 / m of the flux of a Lambertian emitter, so the samples that meet a target carry its configuration factor.
export function lambertDirection(normal, k, m, turn) {
  return Array.from(wasm().edgescatter_lambert_direction(normal[0], normal[1], normal[2], k, m, turn));
}

// Builds the edge scatter splats of a rig for a list of emitters (the engine's emitter list, after flicker).
// Returns {splats, accounting}: splats [{x, y, sigma, rgb}] on the sensor in millimeters, sigma the standard deviation of the footprint in mm (sampleSigmas), and rgb in the flux units of the ghost meshes (the summed value of a splat over the sensor, times the pixel area, is rgb; the part inside the frame, frameFraction, is drawn), and accounting per emitter and finish:
// {ledger: rgb flux that dies at rims and walls with a finish, redistributed: the ledger times the finish reflectance, sampled: the part the samples carry toward the next aperture, landed: the part that reaches the sensor plane, inFrame: the part of the footprints inside the frame}, each summed over emitters as luminance free rgb triples.
// `pixelArea` is the sensor pixel area in mm^2 (the point source solid angle of the engine, which uses it for an emitter of zero size).
// `layer` is [cols, rows] of the layer the splats are drawn into, which sets the smallest footprint (edgeScatter.splatPixels of its pixels); absent, the rig's pattern layer (render.patternScale).
export function edgeScatterSplats(rigIn, emitters, { pixelArea = null, layer = null } = {}) {
  return JSON.parse(wasm().edgescatter_splats(JSON.stringify(rigIn), JSON.stringify(emitters), pixelArea || 0, layer ? layer[0] : 0, layer ? layer[1] : 0));
}

// Size [cols, rows] the rig's pattern layer is drawn at, as the engine sizes it: render.patternScale of the sensor size at render.flareOutput, each step rounded and at least 1 (patternDrawnSize in core/resample.js).
export function patternLayerSize(rig) {
  return patternDrawnSize(rig);
}

// Standard deviation in millimeters of the smallest footprint on a layer of `cols` by `rows` pixels over the sensor: edgeScatter.splatPixels pixels of that layer, at its geometric mean pitch.
export function splatSigmaMm(rig, cols, rows) {
  return rig.edgeScatter.splatPixels * Math.sqrt((rig.sensor.width / cols) * (rig.sensor.height / rows));
}

// The standard deviation in mm of the footprint of every landed sample of one emitter, a variable kernel estimate of the scattered irradiance (Breiman, Meisel, Purcell, "Variable kernel estimates of multivariate densities", Technometrics 19(2), 1977; Silverman, Density Estimation for Statistics and Data Analysis, 1986, section 5.3; the k nearest photons of Jensen, "Global illumination using photon maps", Eurographics Rendering Workshop 1996).
// `samples` is [{x, y, wi}], every wavelength of the emitter together; d is the distance from a sample to its k-th nearest other sample, k = min(neighbors, n - 1).
// The k nearest samples of every wavelength cover pi d^2, so the k nearest of the sample's own wavelength cover about pi d^2 W, W the number of wavelengths that land a sample (the wavelengths land alike up to the dispersion).
// The footprint is the Gaussian with the peak of a uniform disk of that area, of variance d^2 W / 2: each sample spreads its flux over the area of its own wavelength's k nearest samples, so the drawn irradiance of one wavelength has a relative noise of about 1 / sqrt(k) at any sample count, and the footprints shrink as the samples grow.
// A sample's `variance`, when given, is the variance of its ray differential footprint, the patch its share of the directions covers on the sensor; the footprint is never narrower than that, so a sample with few landed neighbors (a lone sample among many that miss the sensor) spreads its flux over its own patch instead of a dot.
// `floor` (the variance of edgeScatter.splatPixels layer pixels) is added, so no footprint is smaller than the layer resolves.
export function sampleSigmas(samples, neighbors, floor) {
  const flat = new Float64Array(samples.length * 5);
  samples.forEach((p, i) => flat.set([p.x, p.y, p.wi, p.variance > 0 ? p.variance : 0, 0], i * 5));
  return Array.from(wasm().edgescatter_sample_sigmas(flat, Math.max(0, neighbors), floor));
}

// For every point of [{x, y}], the distance to its k-th nearest other point (1 <= k < n), found on a uniform grid of about one point per cell.
// The cells are searched in square rings around the point's cell until k candidates are held and every point outside the searched rings lies farther than the k-th of them.
// The result is the k-th smallest distance, which does not depend on the order the points are visited.
export function kthNeighborDistances(points, k) {
  const flat = new Float64Array(points.length * 2);
  points.forEach((p, i) => flat.set([p.x, p.y], i * 2));
  return Array.from(wasm().edgescatter_kth_neighbor_distances(flat, Math.max(0, k)));
}

// The error function, Abramowitz and Stegun, Handbook of Mathematical Functions, formula 7.1.26 (absolute error below 1.5e-7).
export function erf(x) {
  return wasm().edgescatter_erf(x);
}

// The part of a footprint (center x, y, standard deviation sigma, cut to the square of SPLAT_CUT_SIGMA standard deviations) inside the frame |x| <= hw, |y| <= hh, the product of its parts along the two axes.
export function frameFraction(x, y, sigma, hw, hh) {
  return wasm().edgescatter_frame_fraction(x, y, sigma, hw, hh);
}

// The value a splat adds at a layer point dx, dy millimeters from its center, per unit of its rgb: the normalized Gaussian exp(-r^2 / (2 sigma^2)) / (2 pi sigma^2), cut to the square |dx|, |dy| <= SPLAT_CUT_SIGMA sigma and divided by its mass there, erf(SPLAT_CUT_SIGMA / sqrt(2))^2, so a splat keeps its energy; kernels/edgescatter.wgsl mirrors it.
export const SPLAT_CUT_SIGMA = 3;
export function splatDensity(dx, dy, sigma) {
  const cut = SPLAT_CUT_SIGMA * sigma;
  if (Math.abs(dx) > cut || Math.abs(dy) > cut) return 0;
  return Math.exp(-(dx * dx + dy * dy) / (2 * sigma * sigma)) / (2 * Math.PI * sigma * sigma * splatMass());
}

// The mass of the normalized Gaussian inside the square of SPLAT_CUT_SIGMA standard deviations, erf(SPLAT_CUT_SIGMA / sqrt(2))^2, which the splat kernel divides by.
export function splatMass() {
  return wasm().edgescatter_splat_mass();
}
