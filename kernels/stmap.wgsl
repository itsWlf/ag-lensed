// STMaps: the direct path chief ray of every pixel, mapped between the lensed sensor image and an ideal pinhole image.
// Mirrors core/stmap.js: the same solver, aims, difference steps, and conventions, read from the parameter buffer.
// tests/stmap.test.js compares the two.
// Include kernels/trace.wgsl first; it owns bind group 0 (surfaces, media, encounters, waves, lensInfo).
// One invocation per pixel of a block of rows; each writes vec4f(u, v, 0, valid).

const STMAP_DISTORT: u32 = 0u;
const STMAP_UNDISTORT: u32 = 1u;

struct StmapParams {
  // STMAP_DISTORT or STMAP_UNDISTORT.
  kind: u32,
  // Spectral sample index into media.
  wave: u32,
  cols: u32,
  rows: u32,
  // First row of this dispatch and the number of rows in it.
  rowOffset: u32,
  rowCount: u32,
  stop: u32,
  iterations: u32,
  sensorWidth: f32,
  sensorHeight: f32,
  sensorZ: f32,
  efl: f32,
  exitPupilZ: f32,
  entrancePupilZ: f32,
  startZ: f32,
  slopeStep: f32,
  offsetStep: f32,
  convergedMm: f32,
  acceptMm: f32,
  invalidUV: f32,
};

@group(1) @binding(0) var<uniform> params: StmapParams;
@group(1) @binding(1) var<storage, read_write> stmapOut: array<vec4f>;

struct StmapRay {
  p: vec3f,
  d: vec3f,
  ok: bool,
};

fn stmapMedium(k: u32) -> f32 {
  return media[params.wave * (lensInfo.surfaceCount + 1u) + k];
}

// Crosses surface k from medium nBefore into nAfter, as cross in core/stmap.js.
// Semi diameters do not clip; a stop between equal media passes the ray unchanged.
fn stmapCross(k: u32, nBefore: f32, nAfter: f32, ray: StmapRay) -> StmapRay {
  var out = ray;
  let s = surfaces[k];
  let t = intersectSurface(s, ray.p, ray.d);
  if (t < 0.0) {
    out.ok = false;
    return out;
  }
  out.p = ray.p + t * ray.d;
  if (s.kind == SURFACE_STOP && nBefore == nAfter) {
    return out;
  }
  let refracted = refractDir(ray.d, surfaceNormal(s, out.p), nBefore, nAfter);
  if (refracted.w == 0.0) {
    out.ok = false;
    return out;
  }
  out.d = normalize(refracted.xyz);
  return out;
}

// Traces toward the scene through surfaces hi down to lo, both inclusive.
fn stmapBackward(rayIn: StmapRay, hi: i32, lo: i32) -> StmapRay {
  var ray = rayIn;
  for (var k = hi; k >= lo; k--) {
    let ku = u32(k);
    ray = stmapCross(ku, stmapMedium(ku + 1u), stmapMedium(ku), ray);
    if (!ray.ok) {
      return ray;
    }
  }
  return ray;
}

// Traces toward the sensor through surfaces first..end-1.
fn stmapForward(rayIn: StmapRay, first: u32, end: u32) -> StmapRay {
  var ray = rayIn;
  for (var k = first; k < end; k++) {
    ray = stmapCross(k, stmapMedium(k), stmapMedium(k + 1u), ray);
    if (!ray.ok) {
      return ray;
    }
  }
  return ray;
}

// Stop hit of a ray as vec3f(x, y, 1), or vec3f(0) when the ray misses the stop plane.
fn stmapStopHit(ray: StmapRay) -> vec3f {
  if (!ray.ok) {
    return vec3f(0.0);
  }
  let t = intersectSurface(surfaces[params.stop], ray.p, ray.d);
  if (t < 0.0) {
    return vec3f(0.0);
  }
  return vec3f((ray.p + t * ray.d).xy, 1.0);
}

// Ray of aim q for the solver: a slope from a sensor point when tracing backward, an offset on z = startZ when tracing forward.
// The backward ray is traced to just after the stop; the forward ray to just before it.
fn stmapLaunch(q: vec2f, origin: vec3f, w: vec3f) -> StmapRay {
  var ray: StmapRay;
  ray.ok = true;
  if (params.kind == STMAP_DISTORT) {
    ray.p = origin;
    ray.d = normalize(vec3f(q, -1.0));
    return stmapBackward(ray, i32(lensInfo.surfaceCount) - 1, i32(params.stop) + 1);
  }
  ray.p = vec3f(q, params.startZ);
  ray.d = w;
  return stmapForward(ray, 0u, params.stop);
}

fn stmapResidual(q: vec2f, origin: vec3f, w: vec3f) -> vec3f {
  return stmapStopHit(stmapLaunch(q, origin, w));
}

// Newton's method on the aim, as solveAim in core/stmap.js.
// Returns vec4f(q, |residual|, 1), or vec4f(0) when a trace fails or the Jacobian is singular.
fn stmapSolve(q0: vec2f, step: f32, origin: vec3f, w: vec3f) -> vec4f {
  var q = q0;
  var r = stmapResidual(q, origin, w);
  if (r.z == 0.0) {
    return vec4f(0.0);
  }
  for (var it = 0u; it < params.iterations; it++) {
    if (length(r.xy) < params.convergedMm) {
      break;
    }
    let rx = stmapResidual(q + vec2f(step, 0.0), origin, w);
    let ry = stmapResidual(q + vec2f(0.0, step), origin, w);
    if (rx.z == 0.0 || ry.z == 0.0) {
      return vec4f(0.0);
    }
    let a = (rx.x - r.x) / step;
    let b = (ry.x - r.x) / step;
    let c = (rx.y - r.y) / step;
    let e = (ry.y - r.y) / step;
    let det = a * e - b * c;
    if (det == 0.0) {
      return vec4f(0.0);
    }
    q = vec2f(q.x - (e * r.x - b * r.y) / det, q.y - (a * r.y - c * r.x) / det);
    r = stmapResidual(q, origin, w);
    if (r.z == 0.0) {
      return vec4f(0.0);
    }
  }
  return vec4f(q, length(r.xy), 1.0);
}

fn stmapSensorToUV(p: vec2f) -> vec2f {
  return vec2f(0.5 - p.x / params.sensorWidth, 0.5 - p.y / params.sensorHeight);
}

// Distort map value of the lensed sensor point s, as distortUV in core/stmap.js.
fn stmapDistort(s: vec2f) -> vec3f {
  let origin = vec3f(s, params.sensorZ);
  let toPupil = params.sensorZ - params.exitPupilZ;
  var q0 = vec2f(0.0);
  if (toPupil > 1e-6) {
    q0 = -s / toPupil;
  }
  let solved = stmapSolve(q0, params.slopeStep, origin, vec3f(0.0));
  if (solved.w == 0.0 || solved.z > params.acceptMm) {
    return vec3f(0.0);
  }
  var ray = stmapLaunch(solved.xy, origin, vec3f(0.0));
  if (!ray.ok) {
    return vec3f(0.0);
  }
  ray = stmapBackward(ray, i32(params.stop), 0);
  if (!ray.ok || !(ray.d.z < 0.0)) {
    return vec3f(0.0);
  }
  let ideal = params.efl * ray.d.xy / ray.d.z;
  return vec3f(stmapSensorToUV(ideal), 1.0);
}

// Undistort map value of the ideal sensor point s, as undistortUV in core/stmap.js.
fn stmapUndistort(s: vec2f) -> vec3f {
  // Propagation direction toward the sensor: the negative of the ideal direction toward the scene.
  let w = normalize(vec3f(s, params.efl));
  let t = (params.entrancePupilZ - params.startZ) / w.z;
  let q0 = -t * w.xy;
  let solved = stmapSolve(q0, params.offsetStep, vec3f(0.0), w);
  if (solved.w == 0.0 || solved.z > params.acceptMm) {
    return vec3f(0.0);
  }
  var ray: StmapRay;
  ray.ok = true;
  ray.p = vec3f(solved.xy, params.startZ);
  ray.d = w;
  ray = stmapForward(ray, 0u, lensInfo.surfaceCount);
  if (!ray.ok || !(ray.d.z > 0.0)) {
    return vec3f(0.0);
  }
  let sp = (params.sensorZ - ray.p.z) / ray.d.z;
  if (sp < 0.0) {
    return vec3f(0.0);
  }
  return vec3f(stmapSensorToUV(ray.p.xy + sp * ray.d.xy), 1.0);
}

@compute @workgroup_size(8, 8)
fn stmapMain(@builtin(global_invocation_id) gid: vec3u) {
  let col = gid.x;
  let localRow = gid.y;
  if (col >= params.cols || localRow >= params.rowCount) {
    return;
  }
  let row = params.rowOffset + localRow;
  // Pixel center on the sensor, as pixelCenterToSensor in core/stmap.js.
  let s = vec2f(
    (0.5 - (f32(col) + 0.5) / f32(params.cols)) * params.sensorWidth,
    ((f32(row) + 0.5) / f32(params.rows) - 0.5) * params.sensorHeight,
  );
  var res: vec3f;
  if (params.kind == STMAP_DISTORT) {
    res = stmapDistort(s);
  } else {
    res = stmapUndistort(s);
  }
  var out = vec4f(params.invalidUV, params.invalidUV, 0.0, 0.0);
  if (res.z != 0.0) {
    out = vec4f(res.xy, 0.0, 1.0);
  }
  stmapOut[localRow * params.cols + col] = out;
}
