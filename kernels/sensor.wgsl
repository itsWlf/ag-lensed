// Sensor stage: bloom from the excess of the primary layer over the threshold, halation splats per emitter, and a pass that adds a sensor stage layer to the primary layer.
// The kernels mirror core/sensorstage.js: bloomTiles, bloomPartLayer, and bloomUpsample for bloom, and splatDensity for halation.
// Every resource variable has its own binding number, so each pipeline's layout lists only the bindings its entry points use.

const SENSOR_PI: f32 = 3.14159265358979;

// Simpson intervals of the disk integral, DISK_STEPS in core/sensorstage.js.
const DISK_STEPS: u32 = 32u;

// A disk with radius below this fraction of the kernel scale is drawn as a point, POINT_DISK in core/sensorstage.js.
const POINT_DISK: f32 = 0.02;

// Rec. 709 luminance weights (ITU-R BT.709), REC709_LUMA in core/color.js.
const SENSOR_LUMA: vec3f = vec3f(0.2126, 0.7152, 0.0722);

// ---- Halation ----

struct Params {
  // Sensor width and height in mm.
  sensorSize: vec2f,
  pad: vec2f,
};

// center is the chief ray image in mm, rho the image disk radius in mm, scale the kernel scale h in mm, color the splat energy per channel in layer units, support the radius in mm beyond which the kernel is 0, and norm the renormalization of the point kernel to its support.
struct Splat {
  center: vec2f,
  rho: f32,
  scale: f32,
  color: vec3f,
  support: f32,
  kind: u32,
  norm: f32,
  pad0: f32,
  pad1: f32,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> splats: array<Splat>;

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) offset: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsSplat(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> VsOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let sp = splats[instance];
  let offset = corners[vertexIndex] * sp.support;
  let p = sp.center + offset;
  var out: VsOut;
  // The sensor to pixel mapping col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows gives clip coordinates -2 x / width and -2 y / height.
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.offset = offset;
  out.instance = instance;
  return out;
}

// Halation point kernel per mm^2 at distance r, as pointDensity in core/sensorstage.js.
fn pointDensity(r: f32, scale: f32) -> f32 {
  let s2 = scale * scale;
  let d = s2 + r * r;
  return s2 / (SENSOR_PI * d * d);
}

// Halation point kernel integrated over the circle of radius t about a point at distance r, as ringDensity in core/sensorstage.js.
fn ringDensity(r: f32, t: f32, scale: f32) -> f32 {
  let s2 = scale * scale;
  let a = s2 + r * r + t * t;
  let m = s2 + (r - t) * (r - t);
  let p = s2 + (r + t) * (r + t);
  return 2.0 * s2 * a / pow(m * p, 1.5);
}

// Kernel of a halation splat at distance r, as splatDensity in core/sensorstage.js: the point kernel convolved with the image disk, by Simpson's rule in v with t = r + scale sinh(v).
fn splatDensity(sp: Splat, r: f32) -> f32 {
  if (r >= sp.support) {
    return 0.0;
  }
  if (sp.rho <= POINT_DISK * sp.scale) {
    return sp.norm * pointDensity(r, sp.scale);
  }
  let v0 = asinh(-r / sp.scale);
  let v1 = asinh((sp.rho - r) / sp.scale);
  let dv = (v1 - v0) / f32(DISK_STEPS);
  var sum = 0.0;
  for (var i = 0u; i <= DISK_STEPS; i++) {
    let v = v0 + f32(i) * dv;
    let t = max(0.0, r + sp.scale * sinh(v));
    var w = 2.0;
    if (i == 0u || i == DISK_STEPS) {
      w = 1.0;
    } else if ((i & 1u) == 1u) {
      w = 4.0;
    }
    sum += w * t * ringDensity(r, t, sp.scale) * sp.scale * cosh(v);
  }
  return sp.norm * sum * dv / (3.0 * SENSOR_PI * sp.rho * sp.rho);
}

@fragment
fn fsSplat(in: VsOut) -> @location(0) vec4f {
  let sp = splats[in.instance];
  let value = splatDensity(sp, length(in.offset));
  return vec4f(sp.color * value, 0.0);
}

// ---- Merge ----

@group(0) @binding(2) var stageLayer: texture_2d<f32>;

struct MergeOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle over the target.
@vertex
fn vsMerge(@builtin(vertex_index) index: u32) -> MergeOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: MergeOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// Adds a sensor stage layer to the target, which has the layer's size.
@fragment
fn fsMerge(in: MergeOut) -> @location(0) vec4f {
  return vec4f(textureLoad(stageLayer, vec2i(in.position.xy), 0).rgb, 0.0);
}

// ---- Lens light ----

// The ghost and pattern layers for the bloom source: their unscale factor (1 over the ghost pre-scale), the flare tint, and the size of the target.
struct LensLightParams {
  tintR: f32,
  tintG: f32,
  tintB: f32,
  unscale: f32,
  cols: f32,
  rows: f32,
  pad0: f32,
  pad1: f32,
};

@group(0) @binding(9) var<uniform> lensLight: LensLightParams;
@group(0) @binding(10) var lensGhostLayer: texture_2d<f32>;
@group(0) @binding(11) var lensPatternLayer: texture_2d<f32>;

// Bilinear sample of a layer at uv in [0, 1], texel centers at (i + 0.5) / size, clamp to edge, as layerBilinear in kernels/response.wgsl.
fn lensLayerBilinear(layer: texture_2d<f32>, uv: vec2f) -> vec3f {
  let size = vec2i(textureDimensions(layer));
  let t = uv * vec2f(size) - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(layer, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(layer, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(layer, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(layer, vec2i(i1.x, i1.y), 0).rgb;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Adds the ghost and pattern layers to the target in the primary layer's units, as csSum in kernels/response.wgsl reads them at unit gains.
// A pattern layer of the target's size is read per pixel, any other size bilinearly.
@fragment
fn fsLensLight(in: MergeOut) -> @location(0) vec4f {
  let p = vec2i(in.position.xy);
  let uv = in.position.xy / vec2f(lensLight.cols, lensLight.rows);
  var sum = lensLayerBilinear(lensGhostLayer, uv);
  let patternSize = vec2f(textureDimensions(lensPatternLayer));
  if (patternSize.x == lensLight.cols && patternSize.y == lensLight.rows) {
    sum += textureLoad(lensPatternLayer, p, 0).rgb;
  } else {
    sum += lensLayerBilinear(lensPatternLayer, uv);
  }
  let tint = vec3f(lensLight.tintR, lensLight.tintG, lensLight.tintB);
  return vec4f(sum * tint * lensLight.unscale, 0.0);
}

// ---- Bloom ----

// All lengths are in sensor pixels.
struct BloomParams {
  // Sensor pixels covered by the layer drawn into, on each axis: the layer size times pixel.
  cover: vec2f,
  // sensor.bloom.threshold and sensor.bloom.gain, in the units of the source layer.
  threshold: f32,
  gain: f32,
  // sensor.bloom.radiusPx and sensor.bloom.tailExponent.
  radiusPx: f32,
  tailExponent: f32,
  // Weight of the part drawn: 1 - tailFraction for the core, tailFraction for the tail.
  fraction: f32,
  // Size of a layer pixel in sensor pixels.
  pixel: f32,
  // 0 draws the core, 1 the tail.
  part: u32,
  // BLOOM_TILE, BLOOM_MAX_SUBSAMPLES, BLOOM_CORE_SCALES, BLOOM_CORE_REACH, BLOOM_TAIL_REACH, and BLOOM_TILE_LEVELS of core/sensorstage.js.
  tileSize: u32,
  maxSubsamples: u32,
  coreScales: f32,
  coreReach: f32,
  tailReach: f32,
  tileLevels: u32,
  pad: f32,
};

// A bloom tile: the excess luminance weighted centroid in sensor pixels, the extent factor X, and gain times the summed excess per channel.
struct BloomTile {
  center: vec2f,
  extent: f32,
  pad0: f32,
  energy: vec3f,
  pad1: f32,
};

// Indirect draw arguments; bloomTiles counts the tiles into instanceCount.
struct BloomDrawArgs {
  vertexCount: u32,
  instanceCount: atomic<u32>,
  firstVertex: u32,
  firstInstance: u32,
};

@group(0) @binding(3) var<uniform> bloom: BloomParams;
@group(0) @binding(4) var bloomSource: texture_2d<f32>;
@group(0) @binding(5) var<storage, read_write> bloomTilesOut: array<BloomTile>;
@group(0) @binding(6) var<storage, read_write> bloomArgs: BloomDrawArgs;
@group(0) @binding(7) var<storage, read> bloomTilesIn: array<BloomTile>;
@group(0) @binding(8) var tailLayer: texture_2d<f32>;

// Extent factor X = 1 + log2(1 + E / T), as bloomExtent in core/sensorstage.js.
fn bloomExtent(excessLuminance: f32, threshold: f32) -> f32 {
  var t = threshold;
  if (t <= 0.0) {
    t = 1.0;
  }
  return 1.0 + log2(1.0 + max(0.0, excessLuminance) / t);
}

// Tile level of a pixel with core scale a, as bloomTileLevel in core/sensorstage.js.
fn bloomTileLevel(a: f32) -> u32 {
  return u32(clamp(floor(log2(a / f32(bloom.tileSize))), 0.0, f32(bloom.tileLevels - 1u)));
}

// One invocation per tile of level gid.z: sums the excess of its pixels of that level and appends the tile when it has any, as bloomTiles in core/sensorstage.js.
// The dispatch covers the smallest tiles on x and y; at coarser levels the invocations past the last tile return.
@compute @workgroup_size(8, 8)
fn bloomTiles(@builtin(global_invocation_id) gid: vec3u) {
  let size = vec2u(textureDimensions(bloomSource));
  let level = gid.z;
  let side = bloom.tileSize << level;
  let origin = gid.xy * side;
  if (origin.x >= size.x || origin.y >= size.y) {
    return;
  }
  var energy = vec3f(0.0);
  var weight = 0.0;
  var centroid = vec2f(0.0);
  var extent = 0.0;
  for (var y = origin.y; y < min(size.y, origin.y + side); y++) {
    for (var x = origin.x; x < min(size.x, origin.x + side); x++) {
      let v = textureLoad(bloomSource, vec2i(i32(x), i32(y)), 0).rgb;
      let e = max(v - vec3f(bloom.threshold), vec3f(0.0));
      let lum = dot(SENSOR_LUMA, e);
      if (!(lum > 0.0)) {
        continue;
      }
      let X = bloomExtent(lum, bloom.threshold);
      if (bloomTileLevel(bloom.radiusPx * X / bloom.coreScales) != level) {
        continue;
      }
      energy += e;
      weight += lum;
      centroid += lum * (vec2f(f32(x), f32(y)) + 0.5);
      extent += lum * X;
    }
  }
  if (!(weight > 0.0)) {
    return;
  }
  let index = atomicAdd(&bloomArgs.instanceCount, 1u);
  var tile: BloomTile;
  tile.center = centroid / weight;
  tile.extent = extent / weight;
  tile.energy = bloom.gain * energy;
  bloomTilesOut[index] = tile;
}

// Exponential core per pixel^2, renormalized to its support, as bloomCoreDensity in core/sensorstage.js.
fn bloomCoreDensity(r: f32, a: f32) -> f32 {
  if (r >= bloom.coreReach * a) {
    return 0.0;
  }
  let inside = 1.0 - (1.0 + bloom.coreReach) * exp(-bloom.coreReach);
  return exp(-r / a) / (2.0 * SENSOR_PI * a * a * inside);
}

// Power law tail per pixel^2, renormalized to its support, as bloomTailDensity in core/sensorstage.js.
fn bloomTailDensity(r: f32, a: f32) -> f32 {
  if (r >= bloom.tailReach * a) {
    return 0.0;
  }
  let n = bloom.tailExponent;
  let u = bloom.tailReach;
  let beyond = (n - 1.0) * pow(1.0 + u, 2.0 - n) - (n - 2.0) * pow(1.0 + u, 1.0 - n);
  return (n - 1.0) * (n - 2.0) * pow(1.0 + r / a, -n) / (2.0 * SENSOR_PI * a * a * (1.0 - beyond));
}

struct BloomOut {
  @builtin(position) position: vec4f,
  @location(0) @interpolate(flat) instance: u32,
};

// One quad per tile, spanning the support of the part drawn plus one layer pixel.
@vertex
fn vsBloom(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> BloomOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let tile = bloomTilesIn[instance];
  let a = bloom.radiusPx * tile.extent / bloom.coreScales;
  var reach = bloom.coreReach * a;
  if (bloom.part == 1u) {
    reach = bloom.tailReach * a;
  }
  let p = tile.center + corners[vertexIndex] * (reach + bloom.pixel);
  var out: BloomOut;
  // Sensor pixel coordinates have row 0 at the top.
  out.position = vec4f(2.0 * p.x / bloom.cover.x - 1.0, 1.0 - 2.0 * p.y / bloom.cover.y, 0.0, 1.0);
  out.instance = instance;
  return out;
}

// Mean of the part over the layer pixel from n by n midpoint samples, times the tile energy, as bloomPartLayer in core/sensorstage.js.
@fragment
fn fsBloom(in: BloomOut) -> @location(0) vec4f {
  let tile = bloomTilesIn[in.instance];
  let a = bloom.radiusPx * tile.extent / bloom.coreScales;
  let n = min(bloom.maxSubsamples, max(1u, u32(ceil(4.0 * bloom.pixel / a))));
  let cell = floor(in.position.xy);
  var sum = 0.0;
  for (var j = 0u; j < n; j++) {
    for (var i = 0u; i < n; i++) {
      let p = (cell + (vec2f(f32(i), f32(j)) + 0.5) / f32(n)) * bloom.pixel;
      let r = length(p - tile.center);
      if (bloom.part == 0u) {
        sum += bloomCoreDensity(r, a);
      } else {
        sum += bloomTailDensity(r, a);
      }
    }
  }
  return vec4f(tile.energy * (bloom.fraction * sum / f32(n * n)), 0.0);
}

// Adds the tail layer to the bloom layer, bilinear with clamp to edge, as bloomUpsample in core/sensorstage.js.
// bloom.pixel is the tail layer's pixel size in sensor pixels.
@fragment
fn fsUpsample(in: MergeOut) -> @location(0) vec4f {
  let size = vec2i(textureDimensions(tailLayer));
  let t = in.position.xy / bloom.pixel - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(tailLayer, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(tailLayer, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(tailLayer, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(tailLayer, vec2i(i1.x, i1.y), 0).rgb;
  return vec4f(mix(mix(a, b, f.x), mix(c, d, f.x), f.y), 0.0);
}
