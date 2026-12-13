// Sensor dust gain map: one multiplied quad per particle shadow, a pass for the texture shadow, and passes that apply the map to a layer or draw it.
// Model, units, and sources: engine/lensed-pack/src/stages/sensor_dust.rs, which computes the same values on the CPU (particle_gain, texture_gain, Model::gain_at).
// Sensor to clip mapping, as in kernels/starburst.wgsl: clip coordinates are -2 x / width and -2 y / height.

const PI: f32 = 3.14159265358979;
const GOLDEN_ANGLE: f32 = 2.39996322972865;

struct Params {
  sensorSize: vec2f,
  // Cone radius rho at the dust plane in mm.
  rho: f32,
  // P / (P - t) and its reciprocal.
  magnification: f32,
  invMagnification: f32,
  gain: f32,
  taps: u32,
  // Margin in mm added to each quad, one sensor pixel.
  margin: f32,
  // Gain map size in pixels.
  mapSize: vec2f,
  pad: vec2f,
};

@group(0) @binding(0) var<uniform> params: Params;
// Particles at the dust plane: (x, y, radius, 0) in mm.
@group(0) @binding(1) var<storage, read> particles: array<vec4f>;
// Intensity transmission at the dust plane over the sensor, column 0 at x = width / 2, row 0 at y = -height / 2.
@group(0) @binding(2) var dustImage: texture_2d<f32>;
// The gain map, read by the apply and map passes.
@group(0) @binding(3) var gainMap: texture_2d<f32>;

// Mirrors circle_overlap in engine/lensed-pack/src/stages/sensor_dust.rs.
fn circleOverlap(a: f32, b: f32, d: f32) -> f32 {
  if (d >= a + b) {
    return 0.0;
  }
  let lo = min(a, b);
  if (d <= abs(a - b)) {
    return PI * lo * lo;
  }
  let a2 = a * a;
  let b2 = b * b;
  let ca = clamp((d * d + a2 - b2) / (2.0 * d * a), -1.0, 1.0);
  let cb = clamp((d * d + b2 - a2) / (2.0 * d * b), -1.0, 1.0);
  let k = max(0.0, (-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b));
  return a2 * acos(ca) + b2 * acos(cb) - 0.5 * sqrt(k);
}

struct BlobOut {
  @builtin(position) position: vec4f,
  @location(0) sensor: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsBlob(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> BlobOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let q = particles[instance];
  let half = (q.z + params.rho) * abs(params.magnification) + params.margin;
  let p = q.xy * params.magnification + corners[vertexIndex] * half;
  var out: BlobOut;
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.sensor = p;
  out.instance = instance;
  return out;
}

// Gain of one particle's shadow, multiplied into the map with blend dst * src; mirrors particle_gain in engine/lensed-pack/src/stages/sensor_dust.rs.
@fragment
fn fsBlob(in: BlobOut) -> @location(0) vec4f {
  let q = particles[in.instance];
  let d = length(in.sensor * params.invMagnification - q.xy);
  let rho = params.rho;
  var blocked = 0.0;
  if (rho > 0.0) {
    blocked = circleOverlap(q.z, rho, d) / (PI * rho * rho);
  } else if (d <= q.z) {
    blocked = 1.0;
  }
  let g = max(0.0, 1.0 - params.gain * blocked);
  return vec4f(g, g, g, 1.0);
}

struct FullOut {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

// Full screen triangle with uv over [0, 1], v down.
@vertex
fn vsFull(@builtin(vertex_index) index: u32) -> FullOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let p = corners[index];
  var out: FullOut;
  out.position = vec4f(p, 0.0, 1.0);
  out.uv = vec2f(0.5 * p.x + 0.5, 0.5 - 0.5 * p.y);
  return out;
}

// Bilinear sample of a texture at uv in [0, 1], texel centers at (i + 0.5) / size, clamp to edge.
fn bilinear(t: texture_2d<f32>, uv: vec2f) -> vec3f {
  let size = vec2i(textureDimensions(t));
  let s = uv * vec2f(size) - 0.5;
  let base = floor(s);
  let f = s - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(t, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(t, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(t, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(t, vec2i(i1.x, i1.y), 0).rgb;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Texture shadow over the cone, multiplied into the map; mirrors texture_gain in engine/lensed-pack/src/stages/sensor_dust.rs.
@fragment
fn fsTexture(in: FullOut) -> @location(0) vec4f {
  let x = (0.5 - in.uv.x) * params.sensorSize.x;
  let y = (in.uv.y - 0.5) * params.sensorSize.y;
  let center = vec2f(x, y) * params.invMagnification;
  var blocked = 0.0;
  for (var j = 0u; j < params.taps; j++) {
    let r = params.rho * sqrt((f32(j) + 0.5) / f32(params.taps));
    let ang = f32(j) * GOLDEN_ANGLE;
    let p = center + r * vec2f(cos(ang), sin(ang));
    let uv = vec2f(0.5 - p.x / params.sensorSize.x, 0.5 + p.y / params.sensorSize.y);
    blocked += 1.0 - clamp(bilinear(dustImage, uv).r, 0.0, 1.0);
  }
  let g = max(0.0, 1.0 - params.gain * blocked / f32(params.taps));
  return vec4f(g, g, g, 1.0);
}

// The gain map at the target's uv, multiplied into a layer of any size with blend dst * src.
@fragment
fn fsApply(in: FullOut) -> @location(0) vec4f {
  let g = bilinear(gainMap, in.uv).r;
  return vec4f(g, g, g, 1.0);
}

// The gain map itself, written into a layer for display.
@fragment
fn fsMap(in: FullOut) -> @location(0) vec4f {
  return vec4f(bilinear(gainMap, in.uv), 0.0);
}
