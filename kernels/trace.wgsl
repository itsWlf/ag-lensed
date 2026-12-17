// Ray tracing through a lens along an encounter sequence.
// Mirrors core/trace.js: surface types (sphere, flat, stop, asphere, cylinder, biconic), hemisphere root rule, asphere and biconic Newton iteration, refraction, reflection, unpolarized Fresnel, the single layer quarter wave coating model, the characteristic matrix of multilayer stacks, stop UV capture, semi diameter vignetting, and reflection at the sensor plane.
// The parity test (tests/parity.html) compares the two.
// Shaders that trace include this file first; it owns bind group 0.
// Lengths are millimeters and wavelengths nanometers, in the lens frame of docs/ARCHITECTURE.md.

// Every product that is added to or subtracted from another value on the way to a traced position, direction, stop UV, or relRadius is written as an fma call, and dot products, lengths, and normalization are written out with it in place of the builtins dot, length, and normalize.
// A shader compiler may fuse a multiply into the add that follows it or leave the two apart, and it chooses per expression: on one NVIDIA adapter Vulkan and DirectX 12 chose differently in the sum of dot(p, p), in dot(p, d) - r d.z, and in eta d + f n, which moved traced vertices by a few float32 steps between the backends (engine/lensed-gpu/tests/backends.rs).
// On the same adapter the browser (Chrome on DirectX 12) fuses nothing that is not written as fma and keeps the order of every sum, while the native backends fuse plain multiply-adds and may reorder a sum that holds two uniform values.
// An fma call leaves no multiply beside an add for the compiler to choose about, and every backend computes it as one fused operation.
// A sum of a ray value and two surface values is written with the surface values summed first (the center of curvature, vertexZ + radius, in a sphere normal), the order the native compilers choose, so the browser computes the same.
// A value the native compilers would rewrite together with its later uses (the grid coordinates of ghost_grid.wgsl) is passed through opaque, which leaves it unchanged and hides its expression from them.
// With these, the traced positions, directions, stop UV, and relRadius agree bit for bit between Vulkan, DirectX 12, and the browser.
// The reflectances and the throughput keep plain products and sums.
fn dot3(a: vec3f, b: vec3f) -> f32 {
  return fma(a.x, b.x, fma(a.y, b.y, a.z * b.z));
}

fn dot2(a: vec2f, b: vec2f) -> f32 {
  return fma(a.x, b.x, a.y * b.y);
}

// The point p + t d.
fn along3(p: vec3f, t: f32, d: vec3f) -> vec3f {
  return fma(vec3f(t), d, p);
}

fn along2(p: vec2f, t: f32, d: vec2f) -> vec2f {
  return fma(vec2f(t), d, p);
}

// x unchanged: XORed with a zero the compiler cannot prove (surface counts are far below 2^31), so no sum or product after it is rewritten together with the expression of x.
fn opaque(x: f32) -> f32 {
  return bitcast<f32>(bitcast<u32>(x) ^ (lensInfo.surfaceCount >> 31u));
}

fn length2(a: vec2f) -> f32 {
  return sqrt(dot2(a, a));
}

fn normalize3(a: vec3f) -> vec3f {
  return a * inverseSqrt(dot3(a, a));
}

const SURFACE_SPHERE: u32 = 0u;
const SURFACE_FLAT: u32 = 1u;
const SURFACE_STOP: u32 = 2u;
const SURFACE_ASPHERE: u32 = 3u;
const SURFACE_CYLINDER: u32 = 4u;
const SURFACE_BICONIC: u32 = 5u;
// A coaxial wall of lens.walls, at encounter indices past the sensor plane (encounterSurface in core/trace.js).
const SURFACE_WALL: u32 = 6u;

const COATING_NONE: u32 = 0u;
const COATING_QUARTERWAVE: u32 = 1u;
const COATING_STACK: u32 = 2u;
// A measured reflectance table (core/coatings.js), traced as one equivalent quarter wave layer per spectral sample.
const COATING_TABLE: u32 = 3u;

// Largest layer count of a stack coating, MAX_COATING_LAYERS in core/coatings.js.
const COATING_MAX_LAYERS: u32 = 16u;

const TRACE_PI: f32 = 3.14159265358979;

// Tolerance in millimeters for accepting an intersection slightly behind the ray origin.
// It plays the role of T_EPS in core/trace.js, sized for float32 rounding.
const TRACE_T_EPS: f32 = 1e-5;

// Newton iteration for asphere intersections stops when a step in the ray parameter is at most this many millimeters.
// It plays the role of ASPHERE_TOLERANCE_MM in core/trace.js, sized for float32 rounding.
const ASPHERE_TOLERANCE_MM: f32 = 1e-5;

// Newton iteration for asphere intersections gives up after this many steps, as ASPHERE_MAX_ITERATIONS in core/trace.js.
const ASPHERE_MAX_ITERATIONS: u32 = 20u;

// Encounter flag bit: the ray reflects at this encounter.
const ENCOUNTER_REFLECT: u32 = 0x80000000u;
// Bits 0 to 19 of an encounter code are the surface index; bits 20 to 30 hold the groove order of a grooved wall's encounter as an 11 bit two's complement integer, 0 elsewhere (encodeEncounters in host/web/gpu/lensBuffers.js).
const ENCOUNTER_SURFACE_MASK: u32 = 0x000fffffu;
const ENCOUNTER_ORDER_SHIFT: u32 = 20u;
const ENCOUNTER_ORDER_MASK: u32 = 0x7ffu;

// Constants of the wall surface, core/wallsurface.js: the rms of the u derivative of the unit value noise, sqrt(26 / 175), and the sample count of besselJ.
const NOISE_SLOPE_RMS: f32 = 0.385449644663773;
const BESSEL_SAMPLES: u32 = 48u;

// One surface of rig.lens with vertexZ laid out on the CPU, packed by packSurfaces in host/web/gpu/lensBuffers.js.
// conic, rhoScale, and terms are used by asphere surfaces, axisCos and axisSin (the power direction) by cylinder surfaces.
// rhoScale is asphereRhoScale in core/trace.js, 1 / semiDiameter^2.
// terms0, terms1, and terms2 hold asphereTerms in core/trace.js, the normalized coefficients B4 to B22 in millimeters: terms0 is (B4, B6, B8, B10), terms1 is (B12, B14, B16, B18), and terms2 is (B20, B22).
// odd0, odd1, and odd2 hold asphereOddTerms in core/trace.js, the normalized odd coefficients C3 to C21 in millimeters: odd0 is (C3, C5, C7, C9), odd1 is (C11, C13, C15, C17), and odd2 is (C19, C21).
// a2 holds asphereA2Term in core/trace.js, the normalized A2 term B2 in millimeters.
// A biconic surface holds radiusX in radius, conicX in conic, its frame rotation in axisCos and axisSin, and radiusY and conicY in terms0.x and terms0.y.
// coatingIndex is the entry of a stack or table coating (coatingKind COATING_STACK or COATING_TABLE) in the coatings table.
struct Surface {
  kind: u32,
  radius: f32,
  vertexZ: f32,
  thickness: f32,
  semiDiameter: f32,
  coatingKind: u32,
  coatingN: f32,
  coatingLambda: f32,
  conic: f32,
  axisCos: f32,
  axisSin: f32,
  rhoScale: f32,
  terms0: vec4f,
  terms1: vec4f,
  terms2: vec2f,
  coatingIndex: u32,
  pad0: u32,
  odd0: vec4f,
  odd1: vec4f,
  odd2: vec2f,
  a2: f32,
  // The figure error (surface.figure): its seed, and its ripple amplitude in mm, ripple wavenumber in 1 / mm, irregularity amplitude in mm, and inverse cell length in 1 / mm, zero for a perfect surface.
  figureSeed: u32,
  figure: vec4f,
};

struct LensInfo {
  surfaceCount: u32,
  stopIndex: u32,
  waveCount: u32,
  // Blade count of the iris, for the iris front face (lens.irisFace in core/rig.js).
  irisBlades: u32,
  sensorZ: f32,
  stopSemiDiameter: f32,
  // Reflectance of the sensor itself, lens.sensorPlane.reflectance in core/trace.js.
  sensorReflectance: f32,
  // Reflectance of the iris front face, 0 when the lens has none.
  faceReflectance: f32,
  // IR cut filter of the sensor plane: x its maximum reflectance (0 when off), y the edge in nm, z the edge width in nm; w is the number of walls of lens.walls, a whole number.
  irCut: vec4f,
  // Active area of the sensor plane (sensor.activeArea): x and y its half width and half height, z and w its center, in mm; x is 0 for the plane without an edge.
  activeArea: vec4f,
  // Iris front face: x the barrel radius over the stop semi diameter, y the iris rotation, z its roundness, w its scale in stop UV units.
  irisFace: vec4f,
  // Lens hood (lens.hoodAperture in core/rig.js): x the z of its front opening and y its radius, in mm; y is 0 for no hood.
  hood: vec4f,
};

@group(0) @binding(0) var<storage, read> surfaces: array<Surface>;
// Medium indices per wavelength from core/trace.js mediumIndices: media[w * (surfaceCount + 1) + k] is the medium in front of surface k, and k + 1 the medium after it.
// The coatings table follows them, from media[waveCount * (surfaceCount + 1)] on (coatingWord).
@group(0) @binding(1) var<storage, read> media: array<f32>;
// Encounter sequences from core/trace.js encounterSequence: the surface index in the low bits and ENCOUNTER_REFLECT when the ray reflects.
// The index surfaceCount is the sensor plane, as encounterSurface in core/trace.js.
@group(0) @binding(2) var<storage, read> encounters: array<u32>;
// Wavelength of each spectral sample in nanometers.
@group(0) @binding(3) var<storage, read> waves: array<f32>;
@group(0) @binding(4) var<uniform> lensInfo: LensInfo;

struct TraceResult {
  // Ray at its last surface hit, as in core/trace.js; callers propagate it to the sensor.
  pos: vec3f,
  dir: vec3f,
  throughput: f32,
  // Hit on the stop plane divided by the stop semi diameter at the first stop crossing, or 0 when the ray died before the stop.
  stopUV: vec2f,
  alive: bool,
  // Largest hit radius over semi diameter at every encounter except the first stop crossing, which the iris mask covers.
  relRadius: f32,
  // The hit on the wall of a wall path and the wall's Surface entry, for the facet of a cell (ghost_grid.wgsl facetTilt); wallSurface is 0 when the ray reached no wall.
  wallHit: vec3f,
  wallSurface: u32,
};

// Root of a ray with a sphere or circle of radius r on the hemisphere that contains the vertex, as hemisphereRoot in core/trace.js.
// p is the ray origin after it was moved by t0 along the ray to the vertex plane, relative to the vertex.
// A cylinder passes its power direction coordinate in p.x and dir.x, with p.y = dir.y = 0.
// The quadratic is written relative to the vertex, so its constant term has no radius squared and large radii keep float32 precision.
fn hemisphereRoot(p: vec3f, dir: vec3f, r: f32, t0: f32) -> f32 {
  let a = dot3(dir, dir);
  // With o = p - (0, 0, r) relative to the center: b = o . d and c = |o|^2 - r^2 = |p|^2 - 2 r p.z.
  let b = fma(-r, dir.z, dot3(p, dir));
  let c = fma(-2.0 * r, p.z, dot3(p, p));
  let disc = fma(b, b, -(a * c));
  if (disc < 0.0 || a == 0.0) {
    return -1.0;
  }
  let sq = sqrt(disc);
  let q = select(-(b - sq), -(b + sq), b >= 0.0);
  var s1 = q / a;
  var s2 = s1;
  if (q != 0.0) {
    s2 = c / q;
  }
  if (s1 > s2) {
    let tmp = s1;
    s1 = s2;
    s2 = tmp;
  }
  let roots = array<f32, 2>(s1, s2);
  for (var k = 0u; k < 2u; k++) {
    let sk = roots[k];
    let t = t0 + sk;
    if (t < -TRACE_T_EPS) {
      continue;
    }
    // Hit z relative to the center of curvature.
    let zRel = fma(sk, dir.z, p.z - r);
    if (zRel * r < 0.0) {
      return max(t, 0.0);
    }
  }
  return -1.0;
}

// Asphere sag relative to the vertex and its derivative with respect to rho = x^2 + y^2, as asphereSag in core/trace.js.
// sag(rho) = c rho / (1 + sqrt(1 - (1 + k) c^2 rho)) + A2 rho + A4 rho^2 + A6 rho^3 + ... + A22 rho^11 + h (A3 rho + A5 rho^2 + ... + A21 rho^10), with h = sqrt(rho) (ISO 10110-12 even asphere with the A2 and odd terms of the Zemax OpticStudio Odd Asphere).
// The polynomials are evaluated by Horner's rule in t = rho rhoScale with the normalized terms, so t is at most about 1 inside the semi diameter.
// The odd polynomial is sqrt(t) t times the sum over j of C(2j + 3) t^j, and the A2 term is B2 t.
// Returns vec3f(sag, slope, 1), or vec3f(0) where 1 - (1 + k) c^2 rho <= 0.
fn asphereSag(s: Surface, rho: f32) -> vec3f {
  var c = 0.0;
  if (s.radius != 0.0) {
    c = 1.0 / s.radius;
  }
  let u = fma(-((1.0 + s.conic) * c * c), rho, 1.0);
  if (u <= 0.0) {
    return vec3f(0.0);
  }
  let root = sqrt(u);
  let t = rho * s.rhoScale;
  let b0 = s.terms0;
  let b1 = s.terms1;
  let b2 = s.terms2;
  var p = b2.y;
  p = fma(t, p, b2.x);
  p = fma(t, p, b1.w);
  p = fma(t, p, b1.z);
  p = fma(t, p, b1.y);
  p = fma(t, p, b1.x);
  p = fma(t, p, b0.w);
  p = fma(t, p, b0.z);
  p = fma(t, p, b0.y);
  p = fma(t, p, b0.x);
  var dp = 11.0 * b2.y;
  dp = fma(t, dp, 10.0 * b2.x);
  dp = fma(t, dp, 9.0 * b1.w);
  dp = fma(t, dp, 8.0 * b1.z);
  dp = fma(t, dp, 7.0 * b1.y);
  dp = fma(t, dp, 6.0 * b1.x);
  dp = fma(t, dp, 5.0 * b0.w);
  dp = fma(t, dp, 4.0 * b0.z);
  dp = fma(t, dp, 3.0 * b0.y);
  dp = fma(t, dp, 2.0 * b0.x);
  let o0 = s.odd0;
  let o1 = s.odd1;
  let o2 = s.odd2;
  var q = o2.y;
  q = fma(t, q, o2.x);
  q = fma(t, q, o1.w);
  q = fma(t, q, o1.z);
  q = fma(t, q, o1.y);
  q = fma(t, q, o1.x);
  q = fma(t, q, o0.w);
  q = fma(t, q, o0.z);
  q = fma(t, q, o0.y);
  q = fma(t, q, o0.x);
  var dq = 10.5 * o2.y;
  dq = fma(t, dq, 9.5 * o2.x);
  dq = fma(t, dq, 8.5 * o1.w);
  dq = fma(t, dq, 7.5 * o1.z);
  dq = fma(t, dq, 6.5 * o1.y);
  dq = fma(t, dq, 5.5 * o1.x);
  dq = fma(t, dq, 4.5 * o0.w);
  dq = fma(t, dq, 3.5 * o0.z);
  dq = fma(t, dq, 2.5 * o0.y);
  dq = fma(t, dq, 1.5 * o0.x);
  let h = sqrt(t);
  let poly = fma(t * t, p, fma(h * t, q, s.a2 * t));
  let dpoly = fma(s.rhoScale * t, dp, s.rhoScale * fma(h, dq, s.a2));
  return vec3f((c * rho) / (1.0 + root) + poly, c / (2.0 * root) + dpoly, 1.0);
}

// Intersection with an even asphere by Newton iteration from the vertex sphere or vertex plane hit, as intersectAsphere in core/trace.js.
fn intersectAsphere(s: Surface, origin: vec3f, dir: vec3f) -> f32 {
  let vz = s.vertexZ;
  let dz = dir.z;
  let r = s.radius;
  var t0 = 0.0;
  if (dz != 0.0) {
    t0 = (vz - origin.z) / dz;
  }
  // Origin moved to the vertex plane, relative to the vertex.
  let q = vec3f(fma(t0, dir.x, origin.x), fma(t0, dir.y, origin.y), fma(t0, dz, origin.z) - vz);
  var sp = 0.0;
  if (r != 0.0) {
    let t = hemisphereRoot(q, dir, r, t0);
    if (t >= 0.0) {
      sp = t - t0;
    }
  }
  var converged = false;
  for (var it = 0u; it < ASPHERE_MAX_ITERATIONS; it++) {
    let x = fma(sp, dir.x, q.x);
    let y = fma(sp, dir.y, q.y);
    let g = asphereSag(s, fma(x, x, y * y));
    if (g.z == 0.0) {
      return -1.0;
    }
    let f = g.x - fma(sp, dz, q.z);
    let df = fma(2.0 * g.y, fma(x, dir.x, y * dir.y), -dz);
    if (df == 0.0) {
      return -1.0;
    }
    let delta = f / df;
    sp = sp - delta;
    if (abs(delta) <= ASPHERE_TOLERANCE_MM) {
      converged = true;
      break;
    }
  }
  if (!converged) {
    return -1.0;
  }
  let t = t0 + sp;
  return select(-1.0, max(t, 0.0), t >= -TRACE_T_EPS);
}

// Biconic sag relative to the vertex and its lens frame gradient at (x, y) relative to the vertex, as biconicSag in core/trace.js.
// In the surface frame u = x cos(axis) + y sin(axis), v = -x sin(axis) + y cos(axis): z = (cx u^2 + cy v^2) / (1 + sqrt(1 - (1 + kx) cx^2 u^2 - (1 + ky) cy^2 v^2)) (Zemax OpticStudio Biconic).
// Returns vec4f(sag, dz/dx, dz/dy, 1), or vec4f(0) where the square root argument is <= 0.
fn biconicSag(s: Surface, xy: vec2f) -> vec4f {
  var cx = 0.0;
  if (s.radius != 0.0) {
    cx = 1.0 / s.radius;
  }
  var cy = 0.0;
  if (s.terms0.x != 0.0) {
    cy = 1.0 / s.terms0.x;
  }
  let kx = s.conic;
  let ky = s.terms0.y;
  let u = fma(xy.x, s.axisCos, xy.y * s.axisSin);
  let v = fma(xy.y, s.axisCos, -(xy.x * s.axisSin));
  let arg = fma(-((1.0 + ky) * cy * cy * v), v, fma(-((1.0 + kx) * cx * cx * u), u, 1.0));
  if (arg <= 0.0) {
    return vec4f(0.0);
  }
  let root = sqrt(arg);
  let d = 1.0 + root;
  let a = fma(cx * u, u, cy * v * v);
  let du = fma(2.0 * cx * u, d, a * (1.0 + kx) * cx * cx * u / root) / (d * d);
  let dv = fma(2.0 * cy * v, d, a * (1.0 + ky) * cy * cy * v / root) / (d * d);
  return vec4f(a / d, fma(s.axisCos, du, -(s.axisSin * dv)), fma(s.axisSin, du, s.axisCos * dv), 1.0);
}

// Intersection with a biconic by Newton iteration from the hit on the vertex sphere of the larger section curvature, or the vertex plane, as intersectBiconic in core/trace.js.
fn intersectBiconic(s: Surface, origin: vec3f, dir: vec3f) -> f32 {
  let vz = s.vertexZ;
  let dz = dir.z;
  var t0 = 0.0;
  if (dz != 0.0) {
    t0 = (vz - origin.z) / dz;
  }
  // Origin moved to the vertex plane, relative to the vertex.
  let q = vec3f(fma(t0, dir.x, origin.x), fma(t0, dir.y, origin.y), fma(t0, dz, origin.z) - vz);
  let rx = s.radius;
  let ry = s.terms0.x;
  var rStart = rx;
  if (rx == 0.0 || (ry != 0.0 && abs(ry) < abs(rx))) {
    rStart = ry;
  }
  var sp = 0.0;
  if (rStart != 0.0) {
    let t = hemisphereRoot(q, dir, rStart, t0);
    if (t >= 0.0 && biconicSag(s, along2(q.xy, t - t0, dir.xy)).w != 0.0) {
      sp = t - t0;
    }
  }
  var converged = false;
  for (var it = 0u; it < ASPHERE_MAX_ITERATIONS; it++) {
    let p = along2(q.xy, sp, dir.xy);
    let g = biconicSag(s, p);
    if (g.w == 0.0) {
      return -1.0;
    }
    let f = g.x - fma(sp, dz, q.z);
    let df = fma(g.y, dir.x, fma(g.z, dir.y, -dz));
    if (df == 0.0) {
      return -1.0;
    }
    let delta = f / df;
    sp = sp - delta;
    if (abs(delta) <= ASPHERE_TOLERANCE_MM) {
      converged = true;
      break;
    }
  }
  if (!converged) {
    return -1.0;
  }
  let t = t0 + sp;
  return select(-1.0, max(t, 0.0), t >= -TRACE_T_EPS);
}

// Returns t of the intersection of the ray with a surface, or -1.
// Same rules as intersectSurface in core/trace.js: shift to the vertex plane, stable roots, then the first nonnegative root on the vertex hemisphere.
// A cylinder uses the circle in the plane of its power direction and z; an asphere and a biconic use Newton iteration.
fn intersectSurface(s: Surface, origin: vec3f, dir: vec3f) -> f32 {
  if (s.kind == SURFACE_ASPHERE) {
    return intersectAsphere(s, origin, dir);
  }
  if (s.kind == SURFACE_BICONIC) {
    return intersectBiconic(s, origin, dir);
  }
  let vz = s.vertexZ;
  let dz = dir.z;
  if ((s.kind != SURFACE_SPHERE && s.kind != SURFACE_CYLINDER) || s.radius == 0.0) {
    if (dz == 0.0) {
      return -1.0;
    }
    let t = (vz - origin.z) / dz;
    return select(-1.0, max(t, 0.0), t >= -TRACE_T_EPS);
  }
  let r = s.radius;
  var t0 = 0.0;
  if (dz != 0.0) {
    t0 = (vz - origin.z) / dz;
  }
  // Shifted origin relative to the vertex.
  let p = vec3f(fma(t0, dir.x, origin.x), fma(t0, dir.y, origin.y), fma(t0, dz, origin.z) - vz);
  if (s.kind == SURFACE_CYLINDER) {
    let axis = vec2f(s.axisCos, s.axisSin);
    return hemisphereRoot(vec3f(dot2(p.xy, axis), 0.0, p.z), vec3f(dot2(dir.xy, axis), 0.0, dz), r, t0);
  }
  return hemisphereRoot(p, dir, r, t0);
}

// Unit normal pointing toward -z near the vertex, as surfaceNormal in core/trace.js, tilted by the gradient of the surface's figure error (figure_gradient in engine/lensed-core/src/trace.rs).
fn surfaceNormal(s: Surface, point: vec3f) -> vec3f {
  let n = nominalNormal(s, point);
  if ((s.figure.x == 0.0 && s.figure.z == 0.0) || n.z == 0.0) {
    return n;
  }
  var g = vec2f(0.0);
  let r = length(point.xy);
  if (s.figure.x != 0.0 && r > 0.0) {
    g += s.figure.x * s.figure.y * cos(s.figure.y * r) * point.xy / r;
  }
  if (s.figure.z != 0.0) {
    g += s.figure.z * s.figure.w * wallNoiseGradient(point.x * s.figure.w, point.y * s.figure.w, 1073741824u, s.figureSeed);
  }
  return normalize3(vec3f(n.xy / -n.z + g, -1.0));
}

// Unit normal of a surface without its figure error, pointing toward -z near the vertex.
fn nominalNormal(s: Surface, point: vec3f) -> vec3f {
  if (s.kind == SURFACE_ASPHERE) {
    let g = asphereSag(s, dot2(point.xy, point.xy));
    if (g.z == 0.0) {
      return vec3f(0.0, 0.0, -1.0);
    }
    return normalize3(vec3f(2.0 * g.y * point.xy, -1.0));
  }
  if (s.kind == SURFACE_BICONIC) {
    let g = biconicSag(s, point.xy);
    if (g.w == 0.0) {
      return vec3f(0.0, 0.0, -1.0);
    }
    return normalize3(vec3f(g.y, g.z, -1.0));
  }
  if ((s.kind != SURFACE_SPHERE && s.kind != SURFACE_CYLINDER) || s.radius == 0.0) {
    return vec3f(0.0, 0.0, -1.0);
  }
  let r = s.radius;
  if (s.kind == SURFACE_CYLINDER) {
    let axis = vec2f(s.axisCos, s.axisSin);
    let u = dot2(point.xy, axis) / r;
    return vec3f(u * axis, (point.z - (s.vertexZ + r)) / r);
  }
  return vec3f(point.x / r, point.y / r, (point.z - (s.vertexZ + r)) / r);
}

// Refraction from n1 into n2 with a normal facing either way.
// Returns vec4f(direction, 1), or vec4f(0) past the critical angle.
fn refractDir(dir: vec3f, normal: vec3f, n1: f32, n2: f32) -> vec4f {
  var nrm = normal;
  var cosI = -dot3(dir, nrm);
  if (cosI < 0.0) {
    nrm = -nrm;
    cosI = -cosI;
  }
  let eta = n1 / n2;
  let k = fma(-(eta * eta), fma(-cosI, cosI, 1.0), 1.0);
  if (k < 0.0) {
    return vec4f(0.0);
  }
  let f = fma(eta, cosI, -sqrt(k));
  return vec4f(fma(vec3f(eta), dir, f * nrm), 1.0);
}

fn reflectDir(dir: vec3f, normal: vec3f) -> vec3f {
  return along3(dir, -2.0 * dot3(dir, normal), normal);
}

// Amplitude reflection coefficients (rs, rp) with the sign convention of core/trace.js.
fn amplitudes(na: f32, ca: f32, nb: f32, cb: f32) -> vec2f {
  let rs = (na * ca - nb * cb) / (na * ca + nb * cb);
  let rp = (nb * ca - na * cb) / (nb * ca + na * cb);
  return vec2f(rs, rp);
}

// Word i of the coatings table, packed by packCoatings in host/web/gpu/lensBuffers.js and stored in the media buffer after the medium indices.
// Word c is the offset o of entry c; entry c holds the layer count L at o, 1 at o + 1 when the substrate is the medium after the surface (else 0), the layer thicknesses in nanometers at o + 2 + l, and the layer index at spectral sample w at o + 2 + L + w * L + l.
// Counts, offsets, and flags are whole numbers stored as f32, exact below 2^24.
// Layers are listed from the outer medium to the substrate, as in core/coatings.js.
// A table coating's entry holds at o + w the offset of a one layer stack entry for spectral sample w, the equivalent layer of the table at that wavelength.
fn coatingWord(i: u32) -> f32 {
  return media[lensInfo.waveCount * (lensInfo.surfaceCount + 1u) + i];
}

// Returns the product of characteristic matrices m, kept as (a, b, c, d) for [[a, i b], [i c, d]], times the layer matrix [[cd, i bl], [i cl, cd]].
fn stackStep(m: vec4f, cd: f32, bl: f32, cl: f32) -> vec4f {
  return vec4f(m.x * cd - m.y * cl, m.x * bl + m.y * cd, m.z * cd + m.w * cl, m.w * cd - m.z * bl);
}

// |r|^2 for the matrix product m between incident admittance eIn and exit admittance eOut, r = (eIn B - C) / (eIn B + C) with [B, C] = m [1, eOut].
fn stackR(m: vec4f, eIn: f32, eOut: f32) -> f32 {
  let nr = eIn * m.x - m.w * eOut;
  let ni = eIn * m.y * eOut - m.z;
  let dr = eIn * m.x + m.w * eOut;
  let di = eIn * m.y * eOut + m.z;
  return (nr * nr + ni * ni) / (dr * dr + di * di);
}

// The s and p reflectances of the stack coating of surface s by the characteristic matrix method, as stackReflectanceSP in core/trace.js.
// forward is the direction of travel; the ray arrives from the outer medium when it equals the substrate flag of the entry.
// A table coating reads the one layer stack entry of spectral sample `wave`.
fn stackReflectanceSP(n1: f32, n2: f32, ci: f32, ct: f32, sin2I: f32, s: Surface, lambdaNm: f32, wave: u32, forward: bool) -> vec2f {
  var o = u32(coatingWord(s.coatingIndex));
  if (s.coatingKind == COATING_TABLE) {
    o = u32(coatingWord(o + wave));
  }
  let count = min(u32(coatingWord(o)), COATING_MAX_LAYERS);
  let fromOuter = forward == (coatingWord(o + 1u) != 0.0);
  let s2 = n1 * n1 * sin2I;
  var ms = vec4f(1.0, 0.0, 0.0, 1.0);
  var mp = vec4f(1.0, 0.0, 0.0, 1.0);
  for (var j = 0u; j < count; j++) {
    let l = select(count - 1u - j, j, fromOuter);
    let d = coatingWord(o + 2u + l);
    let n = coatingWord(o + 2u + count + wave * count + l);
    let n2l = n * n;
    let q = 1.0 - s2 / n2l;
    let kd = 2.0 * TRACE_PI * d / lambdaNm;
    var cd: f32;
    var g: f32;
    if (q >= 0.0) {
      let delta = kd * n * sqrt(q);
      cd = cos(delta);
      g = select(kd * sin(delta) / delta, kd, delta == 0.0);
    } else {
      let x = kd * n * sqrt(-q);
      cd = cosh(x);
      g = select(kd * sinh(x) / x, kd, x == 0.0);
    }
    ms = stackStep(ms, cd, g, n2l * q * g);
    mp = stackStep(mp, cd, n2l * g, q * g);
  }
  let rs = stackR(ms, n1 * ci, n2 * ct);
  let rp = stackR(mp, ci / n1, ct / n2);
  return clamp(vec2f(rs, rp), vec2f(0.0), vec2f(1.0));
}

// The s and p reflectances (x, y) from n1 into n2, as fresnelSP in core/trace.js; the transmittances are 1 - x and 1 - y.
// Uncoated: the exact Fresnel equations.
// Quarter wave coating: the two beam model of Hullin et al. 2011 section 4.2.
// Stack coating: the characteristic matrix method of stackReflectanceSP, with the layer indices of spectral sample `wave`.
// Table coating: the same, with the equivalent layer of spectral sample `wave`.
fn fresnelSP(n1: f32, n2: f32, cosIn: f32, s: Surface, lambdaNm: f32, wave: u32, forward: bool) -> vec2f {
  let ci = min(1.0, abs(cosIn));
  let sin2I = max(0.0, 1.0 - ci * ci);
  let sin2T = (n1 / n2) * (n1 / n2) * sin2I;
  if (sin2T >= 1.0) {
    return vec2f(1.0);
  }
  let ct = sqrt(1.0 - sin2T);
  if (s.coatingKind == COATING_STACK || s.coatingKind == COATING_TABLE) {
    return stackReflectanceSP(n1, n2, ci, ct, sin2I, s, lambdaNm, wave, forward);
  }
  if (s.coatingKind == COATING_QUARTERWAVE && n1 != n2) {
    let nc = s.coatingN;
    let sin2C = (n1 / nc) * (n1 / nc) * sin2I;
    if (sin2C < 1.0) {
      let cc = sqrt(1.0 - sin2C);
      let delta = TRACE_PI * (s.coatingLambda / lambdaNm) * cc;
      let cosDelta = cos(delta);
      let r01 = amplitudes(n1, ci, nc, cc);
      let r12 = amplitudes(nc, cc, n2, ct);
      let inner = (vec2f(1.0) - r01 * r01) * r12;
      let rsp = r01 * r01 + inner * inner + 2.0 * r01 * inner * cosDelta;
      return clamp(rsp, vec2f(0.0), vec2f(1.0));
    }
  }
  let r = amplitudes(n1, ci, n2, ct);
  return min(vec2f(1.0), r * r);
}

// Unpolarized reflectance of one encounter, the mean of fresnelSP, as fresnel in core/trace.js.
fn fresnelR(n1: f32, n2: f32, cosIn: f32, s: Surface, lambdaNm: f32, wave: u32, forward: bool) -> f32 {
  let sp = fresnelSP(n1, n2, cosIn, s, lambdaNm, wave, forward);
  return 0.5 * (sp.x + sp.y);
}

// Radius of the iris edge at polar angle phi in stop UV units, irisEdgeRadius of core/iris.js and kernels/iris.wgsl, from the iris of the front face in lensInfo.
fn faceEdgeRadius(phi: f32) -> f32 {
  let s = lensInfo.irisFace.w;
  if (lensInfo.irisBlades < 3u) {
    return s;
  }
  let n = f32(lensInfo.irisBlades);
  let sector = 2.0 * TRACE_PI / n;
  let a = phi - lensInfo.irisFace.y;
  let rel = fma(-0.5, sector, fma(-sector, floor(a / sector), a));
  let polygon = s * cos(TRACE_PI / n) / cos(rel);
  return fma(clamp(lensInfo.irisFace.z, 0.0, 1.0), s - polygon, polygon);
}

// The s and p reflectances of a wall, wallReflectanceSP in core/trace.js: the Fresnel reflectances of a dielectric of index coatingN times the rough surface attenuation exp(-(4 pi sigma cosI / lambda)^2), sigma = coatingLambda in nanometers.
fn wallReflectanceSP(s: Surface, cosI: f32, lambdaNm: f32) -> vec2f {
  let ci = min(1.0, cosI);
  let n = s.coatingN;
  let sin2T = (1.0 - ci * ci) / (n * n);
  let ct = sqrt(max(0.0, 1.0 - sin2T));
  let r = amplitudes(1.0, ci, n, ct);
  let g = 4.0 * TRACE_PI * s.coatingLambda * ci / lambdaNm;
  return min(vec2f(1.0), r * r) * exp(-g * g);
}

// A lattice value in [-0.5, 0.5) of the integer point (i, j) and a seed, latticeValue in core/wallsurface.js: u32 mixing, the top 24 bits as the fraction.
fn latticeValue(i: i32, j: i32, seed: u32) -> f32 {
  var h = (bitcast<u32>(i) * 0x8da6b343u) ^ (bitcast<u32>(j) * 0xd8163841u) ^ (seed * 0xcb1ab31fu);
  h = h ^ (h >> 16u);
  h = h * 0x7feb352du;
  h = h ^ (h >> 15u);
  h = h * 0x846ca68bu;
  h = h ^ (h >> 16u);
  return f32(h >> 8u) / 16777216.0 - 0.5;
}

// The derivatives (dh/du, dh/dv) of the unit value noise at (u, v), periodic in v over `cells`, wallNoise in core/wallsurface.js.
fn wallNoiseGradient(u: f32, v: f32, cells: u32, seed: u32) -> vec2f {
  let fiu = floor(u);
  let fiv = floor(v);
  let fu = u - fiu;
  let fv = v - fiv;
  let iu = i32(fiu);
  let n = i32(cells);
  let j0 = ((i32(fiv) % n) + n) % n;
  let j1 = (j0 + 1) % n;
  let a = latticeValue(iu, j0, seed);
  let b = latticeValue(iu + 1, j0, seed);
  let c = latticeValue(iu, j1, seed);
  let dd = latticeValue(iu + 1, j1, seed);
  let su = fu * fu * fma(-2.0, fu, 3.0);
  let sv = fv * fv * fma(-2.0, fv, 3.0);
  let du = 6.0 * fu * (1.0 - fu);
  let dv = 6.0 * fv * (1.0 - fv);
  return vec2f(du * fma(b - a, 1.0 - sv, (dd - c) * sv), dv * fma(c - a, 1.0 - su, (dd - b) * su));
}

// The slopes of a wavy wall at a hit point, (H_z, H_s) in radians, wallSlopes in core/wallsurface.js: wavinessRad in terms0.x, wavinessMm in terms0.y, the seed in coatingIndex, the lattice cells around in pad0; (0, 0) on a smooth wall.
fn wallSlopes(s: Surface, hit: vec3f) -> vec2f {
  if (!(s.terms0.x > 0.0)) {
    return vec2f(0.0);
  }
  let r = sqrt(dot2(hit.xy, hit.xy));
  let cells = s.pad0;
  let len = s.terms0.y;
  let theta = atan2(hit.y, hit.x);
  let v = (theta / (2.0 * TRACE_PI) + 0.5) * f32(cells);
  let g = wallNoiseGradient(hit.z / len, v, cells, s.coatingIndex);
  let k = s.terms0.x / NOISE_SLOPE_RMS;
  return vec2f(k * g.x, (k * len * g.y * f32(cells)) / (2.0 * TRACE_PI * r));
}

// The inward normal of a wall at a hit point from the smooth inward normal n0, tilted by the slope pair (along the axis, around the circumference) in radians, wallTiltedNormal in core/wallsurface.js.
fn wallTiltedNormal(hit: vec3f, n0: vec3f, tilt: vec2f) -> vec3f {
  if (all(tilt == vec2f(0.0))) {
    return n0;
  }
  let r = sqrt(dot2(hit.xy, hit.xy));
  let et = vec2f(-hit.y, hit.x) / r;
  return normalize3(vec3f(along2(n0.xy, -tilt.y, et), n0.z - tilt.x));
}

// Bessel function of the first kind J_m(x) for an integer m by the midpoint rule with BESSEL_SAMPLES points, besselJ in core/wallsurface.js.
fn besselJ(m: i32, x: f32) -> f32 {
  var acc = 0.0;
  for (var i = 0u; i < BESSEL_SAMPLES; i++) {
    let t = (f32(i) + 0.5) * TRACE_PI / f32(BESSEL_SAMPLES);
    acc = acc + cos(fma(-x, sin(t), f32(m) * t));
  }
  return acc / f32(BESSEL_SAMPLES);
}

// Groove order m of a wall as a thin sinusoidal phase grating, grooveOrder in core/wallsurface.js: grooveMm in terms0.z, grooveDepthUm in terms0.w.
// Returns the direction in xyz and the order's share J_m(phi)^2 in w, or w = -1 when the order is evanescent.
fn grooveOrder(s: Surface, spec: vec3f, cosI: f32, hit: vec3f, lambdaNm: f32, m: i32) -> vec4f {
  let lam = lambdaNm * 1e-6;
  let phi = 4.0 * TRACE_PI * s.terms0.w * 1e-3 * cosI / lam;
  let j = besselJ(m, phi);
  let dz = spec.z + f32(m) * lam / s.terms0.z;
  let r = sqrt(dot2(hit.xy, hit.xy));
  let er = hit.xy / r;
  let et = vec2f(-hit.y, hit.x) / r;
  let dt = dot2(spec.xy, et);
  let rest = fma(-dt, dt, fma(-dz, dz, 1.0));
  if (!(rest > 0.0)) {
    return vec4f(0.0, 0.0, 0.0, -1.0);
  }
  let dr = -sqrt(rest);
  return vec4f(fma(vec2f(dr), er, dt * et), dz, j * j);
}

// Largest radius over the wall radius on the leg from a to b inside the z range of the wall at surface entry `entry`, wallLegRatio in core/trace.js; 0 when the leg misses the range.
fn wallLegRatio(entry: u32, a: vec3f, b: vec3f, skipA: bool, skipB: bool) -> f32 {
  let w = surfaces[entry];
  let dz = b.z - a.z;
  let lo = max(min(a.z, b.z), w.vertexZ);
  let hi = min(max(a.z, b.z), w.vertexZ + w.thickness);
  if (lo > hi) {
    return 0.0;
  }
  let za = select(hi, lo, dz >= 0.0);
  let zb = select(lo, hi, dz >= 0.0);
  var r = 0.0;
  if (!skipA) {
    let t = select((za - a.z) / dz, 0.0, dz == 0.0);
    r = max(r, length2(along2(a.xy, t, b.xy - a.xy)));
  }
  if (!skipB) {
    let t = select((zb - a.z) / dz, 0.0, dz == 0.0);
    r = max(r, length2(along2(a.xy, t, b.xy - a.xy)));
  }
  return r / w.radius;
}

// Largest wallLegRatio over every wall for the leg from a to b; onWall is the wall a lies on and atWall the wall b lies on, or -1.
fn legRatio(a: vec3f, b: vec3f, onWall: i32, atWall: i32) -> f32 {
  let count = u32(lensInfo.irCut.w);
  var r = 0.0;
  for (var w = 0u; w < count; w++) {
    r = max(r, wallLegRatio(lensInfo.surfaceCount + 1u + w, a, b, i32(w) == onWall, i32(w) == atWall));
  }
  return r;
}

fn deadRay(res: TraceResult, p: vec3f, d: vec3f) -> TraceResult {
  var out = res;
  out.pos = p;
  out.dir = d;
  out.throughput = 0.0;
  out.alive = false;
  return out;
}

// Reflectance of the sensor plane at a wavelength, as sensorReflectance in core/trace.js: the IR cut filter's logistic edge, plus the sensor behind it seen through the filter twice.
fn sensorReflectanceAt(lambdaNm: f32) -> f32 {
  let ir = lensInfo.irCut;
  let rir = ir.x / (1.0 + exp(-(lambdaNm - ir.y) / ir.z));
  return rir + (1.0 - rir) * (1.0 - rir) * lensInfo.sensorReflectance;
}

// Traces one ray along encounters[encStart .. encStart + encCount) at spectral sample `wave`.
// With clip true every encounter kills the ray outside its semi diameter, as traceRay in core/trace.js does.
// With clip false no encounter kills by semi diameter: relRadius records the worst ratio so the caller can cut per fragment, and the iris mask covers the first stop crossing.
// Missing a surface or total internal reflection kills the ray in both modes.
// wallTilt tilts the normal of a wall the path reflects at by a slope pair in radians, along the axis and around the circumference: (0, 0) is the smooth cylinder (options.wallTilt of traceRay in core/trace.js).
fn traceRay(origin: vec3f, dirIn: vec3f, wave: u32, encStart: u32, encCount: u32, clip: bool, wallTilt: vec2f) -> TraceResult {
  let stride = lensInfo.surfaceCount + 1u;
  let mediaBase = wave * stride;
  let lambdaNm = waves[wave];
  var res: TraceResult;
  res.stopUV = vec2f(0.0);
  res.relRadius = 0.0;
  res.wallHit = vec3f(0.0);
  res.wallSurface = 0u;
  var p = origin;
  var d = normalize3(dirIn);
  // Throughput of the s and p polarizations, averaged at the end as traceRay in core/trace.js does.
  var throughputS = 1.0;
  var throughputP = 1.0;
  var forward = true;
  var stopSeen = false;
  // Walls block every leg that reaches past them within their z range, as traceRay in core/trace.js; onWall is the wall the ray last reflected at, -1 when none.
  let walls = lensInfo.irCut.w > 0.0;
  var onWall = -1;
  // The lens hood, as traceRay in core/trace.js: a ray outside its front opening never reaches the lens; with clip false the ratio goes into relRadius.
  if (lensInfo.hood.y > 0.0 && d.z > 0.0) {
    let th = (lensInfo.hood.x - p.z) / d.z;
    let ph = along2(p.xy, th, d.xy);
    let hr = sqrt(dot2(ph, ph)) / lensInfo.hood.y;
    if (clip && hr > 1.0) {
      return deadRay(res, p, d);
    }
    res.relRadius = max(res.relRadius, hr);
  }
  for (var e = 0u; e < encCount; e++) {
    let code = encounters[encStart + e];
    let k = code & ENCOUNTER_SURFACE_MASK;
    let reflects = (code & ENCOUNTER_REFLECT) != 0u;
    if (k == lensInfo.surfaceCount) {
      // The sensor plane: flat at sensorZ, reflectance sensorReflectanceAt(lambdaNm) at every angle, cut at the active area when it has one.
      if (d.z == 0.0) {
        return deadRay(res, p, d);
      }
      let ts = (lensInfo.sensorZ - p.z) / d.z;
      if (ts < -TRACE_T_EPS) {
        return deadRay(res, p, d);
      }
      let hitS = along3(p, max(ts, 0.0), d);
      if (walls) {
        let lr = legRatio(p, hitS, onWall, -1);
        if (clip && lr > 1.0) {
          return deadRay(res, hitS, d);
        }
        res.relRadius = max(res.relRadius, lr);
        onWall = -1;
      }
      p = hitS;
      // Outside the active area the light falls on the sensor package and is lost, as at a rim.
      let area = lensInfo.activeArea;
      if (area.x > 0.0) {
        let rel = max(abs(p.x - area.z) / area.x, abs(p.y - area.w) / area.y);
        if (clip) {
          if (rel > 1.0) {
            return deadRay(res, p, d);
          }
        } else {
          res.relRadius = max(res.relRadius, rel);
        }
      }
      let rSensor = sensorReflectanceAt(lambdaNm);
      throughputS = throughputS * rSensor;
      throughputP = throughputP * rSensor;
      d = normalize3(reflectDir(d, vec3f(0.0, 0.0, -1.0)));
      forward = !forward;
      continue;
    }
    let s = surfaces[k];
    if (s.kind == SURFACE_WALL) {
      // A coaxial wall met from inside, as traceRay in core/trace.js: radius in radius, z range [vertexZ, vertexZ + thickness].
      // With clip false a hit outside the z range goes into relRadius as its distance from the middle of the range over half its length.
      let a = dot2(d.xy, d.xy);
      let b = dot2(p.xy, d.xy);
      let c = fma(-s.radius, s.radius, dot2(p.xy, p.xy));
      let disc = fma(b, b, -(a * c));
      if (a == 0.0 || disc < 0.0) {
        return deadRay(res, p, d);
      }
      let tw = (-b + sqrt(disc)) / a;
      if (tw < -TRACE_T_EPS) {
        return deadRay(res, p, d);
      }
      let hitW = along3(p, max(tw, 0.0), d);
      let lw = legRatio(p, hitW, onWall, i32(k - lensInfo.surfaceCount - 1u));
      if (clip && lw > 1.0) {
        return deadRay(res, hitW, d);
      }
      res.relRadius = max(res.relRadius, lw);
      onWall = i32(k - lensInfo.surfaceCount - 1u);
      p = hitW;
      let along = abs(2.0 * (p.z - s.vertexZ) / s.thickness - 1.0);
      if (clip) {
        if (p.z < s.vertexZ || p.z > s.vertexZ + s.thickness) {
          return deadRay(res, p, d);
        }
      } else {
        res.relRadius = max(res.relRadius, along);
      }
      // The wall's surface, as traceRay in core/trace.js: the normal is the smooth cylinder's, or tilted by wallTilt, and on a grooved wall the ray leaves in the groove order its code carries, with that order's share of the light.
      res.wallHit = p;
      res.wallSurface = k;
      let normal = wallTiltedNormal(p, vec3f(-p.xy / s.radius, 0.0), wallTilt);
      let cosI = abs(dot3(d, normal));
      let rw = wallReflectanceSP(s, cosI, lambdaNm);
      throughputS = throughputS * rw.x;
      throughputP = throughputP * rw.y;
      let spec = normalize3(reflectDir(d, normal));
      if (s.terms0.w > 0.0) {
        // Sign extend the 11 bit order.
        let order = bitcast<i32>(((code >> ENCOUNTER_ORDER_SHIFT) & ENCOUNTER_ORDER_MASK) << 21u) >> 21u;
        let g = grooveOrder(s, spec, cosI, p, lambdaNm, order);
        if (g.w < 0.0) {
          return deadRay(res, p, d);
        }
        throughputS = throughputS * g.w;
        throughputP = throughputP * g.w;
        d = g.xyz;
      } else {
        d = spec;
      }
      continue;
    }
    let t = intersectSurface(s, p, d);
    if (t < 0.0) {
      return deadRay(res, p, d);
    }
    let hit = along3(p, t, d);
    if (walls) {
      let lr = legRatio(p, hit, onWall, -1);
      if (clip && lr > 1.0) {
        return deadRay(res, hit, d);
      }
      res.relRadius = max(res.relRadius, lr);
      onWall = -1;
    }
    p = hit;
    let sd = s.semiDiameter;
    if (reflects && s.kind == SURFACE_STOP) {
      // The iris front face, as traceRay in core/trace.js: a flat mirror over the closed blade area, outside the iris edge and within the barrel radius.
      // With clip false the two bounds go into relRadius as ratios that exceed 1 outside the face, so the caller cuts them per fragment.
      let rUV = length2(p.xy) / sd;
      let edge = faceEdgeRadius(atan2(p.y, p.x));
      let barrel = lensInfo.irisFace.x;
      if (clip) {
        if (rUV > barrel || rUV <= edge) {
          return deadRay(res, p, d);
        }
      } else {
        res.relRadius = max(res.relRadius, max(rUV / barrel, edge / max(rUV, 1e-12)));
      }
      throughputS = throughputS * lensInfo.faceReflectance;
      throughputP = throughputP * lensInfo.faceReflectance;
      d = normalize3(reflectDir(d, vec3f(0.0, 0.0, -1.0)));
      forward = !forward;
      continue;
    }
    let r2 = dot2(p.xy, p.xy);
    let firstStop = s.kind == SURFACE_STOP && !stopSeen;
    if (clip) {
      if (r2 > sd * sd) {
        return deadRay(res, p, d);
      }
    } else if (!firstStop) {
      res.relRadius = max(res.relRadius, sqrt(r2) / sd);
    }
    let nBefore = select(media[mediaBase + k + 1u], media[mediaBase + k], forward);
    let nAfter = select(media[mediaBase + k], media[mediaBase + k + 1u], forward);
    if (s.kind == SURFACE_STOP) {
      if (!stopSeen) {
        res.stopUV = p.xy / sd;
        stopSeen = true;
      }
      if (nBefore == nAfter) {
        continue;
      }
    }
    let normal = surfaceNormal(s, p);
    let cosI = abs(dot3(d, normal));
    let rr = fresnelSP(nBefore, nAfter, cosI, s, lambdaNm, wave, forward);
    if (reflects) {
      throughputS = throughputS * rr.x;
      throughputP = throughputP * rr.y;
      d = normalize3(reflectDir(d, normal));
      forward = !forward;
    } else {
      let refracted = refractDir(d, normal, nBefore, nAfter);
      if (refracted.w == 0.0) {
        return deadRay(res, p, d);
      }
      throughputS = throughputS * (1.0 - rr.x);
      throughputP = throughputP * (1.0 - rr.y);
      d = normalize3(refracted.xyz);
    }
  }
  // The leg from the last hit to the sensor plane passes the walls behind the last surface.
  if (walls && d.z != 0.0) {
    let tEnd = (lensInfo.sensorZ - p.z) / d.z;
    if (tEnd >= 0.0) {
      let lr = legRatio(p, along3(p, tEnd, d), onWall, -1);
      if (clip && lr > 1.0) {
        return deadRay(res, p, d);
      }
      res.relRadius = max(res.relRadius, lr);
    }
  }
  res.pos = p;
  res.dir = d;
  res.throughput = 0.5 * (throughputS + throughputP);
  res.alive = true;
  return res;
}

// Point where a ray crosses the plane z = zPlane, as propagateToZ in core/trace.js.
// Returns vec4f(point, 1), or vec4f(pos, 0) when the ray never reaches the plane.
fn propagateToZ(pos: vec3f, dir: vec3f, zPlane: f32) -> vec4f {
  if (dir.z == 0.0) {
    return vec4f(pos, 0.0);
  }
  let t = (zPlane - pos.z) / dir.z;
  if (t < 0.0) {
    return vec4f(pos, 0.0);
  }
  return vec4f(along3(pos, t, dir), 1.0);
}
