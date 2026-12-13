// Lens contamination passes: the pupil screen multiplied into the iris mask, the dust diffraction halos, and the scatter patterns of smudges, haze, and scratches.
// Model, units, and sources: core/contamination.js, which computes the same values on the CPU (transmissionAt, dustHaloAt, scatterDensity).
// Sensor to clip mapping, as in kernels/starburst.wgsl: col = (0.5 - x / width) * cols and row = (0.5 + y / height) * rows give clip coordinates -2 x / width and -2 y / height.

const PI: f32 = 3.14159265358979;

// ---- iris screen ----

// One smudge patch: center (cx, cy) and radius in stop UV, and the rms phase per unit profile at 550 nm, 2 pi (n - 1) rms / lambda.
struct Smudge {
  cx: f32,
  cy: f32,
  radius: f32,
  phase: f32,
};

struct ScreenParams {
  // Iris texture size in texels per side.
  size: f32,
  // Evaluation texel in stop UV units, 2 / size.
  texel: f32,
  grid: u32,
  discCount: u32,
  segCount: u32,
  smudgeCount: u32,
  hasTexture: u32,
  // Offsets into the cells buffer: disc index list, segment start table, segment index list.
  discIndexOffset: u32,
  segStartOffset: u32,
  segIndexOffset: u32,
  // Product of the procedural haze transmissions exp(-p^2).
  hazeTrans: f32,
  // Uniform gain that takes the light the dust, scratches, ridges, and textures scatter out of the mask (Shares::mask_gain in engine/lensed-pack).
  maskGain: f32,
  smudges: array<Smudge, 2>,
};

@group(0) @binding(0) var<uniform> screen: ScreenParams;
// Discs: (u, v, radius, element).
@group(0) @binding(1) var<storage, read> discs: array<vec4f>;
// Scratches, two entries each: (u0, v0, u1, v1) and (halfWidth, strength, element, length).
@group(0) @binding(2) var<storage, read> segs: array<vec4f>;
// Disc start table (grid^2 + 1 entries), disc indices, segment start table, segment indices.
@group(0) @binding(3) var<storage, read> cells: array<u32>;
// Composed intensity transmission of the user textures over stop UV [-1, 1], row 0 at v = 1.
@group(0) @binding(4) var composed: texture_2d<f32>;

struct FullOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle.
@vertex
fn vsFull(@builtin(vertex_index) index: u32) -> FullOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: FullOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// Mirrors discCoverage in core/contamination.js.
fn discCoverage(d: f32, r: f32, texel: f32) -> f32 {
  let re = max(r, 0.5 * texel);
  let k = (r / re) * (r / re);
  return k * clamp((re - d) / texel + 0.5, 0.0, 1.0);
}

// Mirrors lineCoverage in core/contamination.js.
fn lineCoverage(d: f32, hw: f32, texel: f32) -> f32 {
  let he = max(hw, 0.5 * texel);
  return (hw / he) * clamp((he - d) / texel + 0.5, 0.0, 1.0);
}

// Mirrors segmentDistance in core/contamination.js.
fn segmentDistance(p: vec2f, a: vec2f, b: vec2f) -> f32 {
  let d = b - a;
  let l2 = dot(d, d);
  var t = 0.0;
  if (l2 > 0.0) {
    t = clamp(dot(p - a, d) / l2, 0.0, 1.0);
  }
  return length(p - a - t * d);
}

// Bilinear sample of the composed texture at stop UV, texel centers at (i + 0.5) / size, clamp to edge; mirrors sampleImage in core/contamination.js.
fn composedAt(uv: vec2f) -> f32 {
  let size = vec2i(textureDimensions(composed));
  let t = vec2f((uv.x + 1.0) * 0.5, (1.0 - uv.y) * 0.5) * vec2f(size) - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(composed, vec2i(i0.x, i0.y), 0).r;
  let b = textureLoad(composed, vec2i(i1.x, i0.y), 0).r;
  let c = textureLoad(composed, vec2i(i0.x, i1.y), 0).r;
  let d = textureLoad(composed, vec2i(i1.x, i1.y), 0).r;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Intensity transmission of the screen at stop UV; mirrors transmissionAt in core/contamination.js.
fn transmission(uv: vec2f) -> f32 {
  var trans = 1.0;
  let texel = screen.texel;
  if (all(abs(uv) <= vec2f(1.0))) {
    let g = screen.grid;
    let cx = min(g - 1u, u32(floor((uv.x + 1.0) * 0.5 * f32(g))));
    let cy = min(g - 1u, u32(floor((uv.y + 1.0) * 0.5 * f32(g))));
    let cell = cy * g + cx;
    for (var k = cells[cell]; k < cells[cell + 1u]; k++) {
      let d = discs[cells[screen.discIndexOffset + k]];
      trans *= 1.0 - discCoverage(length(uv - d.xy), d.z, texel);
    }
    let ss = screen.segStartOffset;
    for (var k = cells[ss + cell]; k < cells[ss + cell + 1u]; k++) {
      let i = cells[screen.segIndexOffset + k];
      let a = segs[2u * i];
      let b = segs[2u * i + 1u];
      let cov = lineCoverage(segmentDistance(uv, a.xy, a.zw), b.x, texel);
      trans *= 1.0 - cov * b.y * (2.0 - b.y);
    }
  }
  for (var s = 0u; s < screen.smudgeCount; s++) {
    let m = screen.smudges[s];
    let q = dot(uv - vec2f(m.cx, m.cy), uv - vec2f(m.cx, m.cy)) / (m.radius * m.radius);
    if (q < 1.0) {
      let p = m.phase * (1.0 - q) * (1.0 - q);
      trans *= exp(-p * p);
    }
  }
  trans *= screen.hazeTrans;
  if (screen.hasTexture != 0u) {
    trans *= composedAt(uv);
  }
  return trans;
}

// The iris mask factor: the intensity transmission times the uniform mask gain, so the mask carries the specular light only.
fn specular(uv: vec2f) -> f32 {
  return transmission(uv) * screen.maskGain;
}

// Iris screen: the specular factor multiplied into the iris mask with blend dst * src.
// The texel layout follows kernels/iris.wgsl: x grows with u and y with -v.
@fragment
fn fsIrisScreen(in: FullOut) -> @location(0) vec4f {
  let uv = vec2f(in.position.x / screen.size * 2.0 - 1.0, 1.0 - in.position.y / screen.size * 2.0);
  return vec4f(specular(uv));
}

// ---- dust diffraction halos ----

struct HaloParams {
  sensorSize: vec2f,
  // Texel i sits at scaleMm * (exp(i * uMax / (texels - 1)) - 1).
  scaleMm: f32,
  uMax: f32,
  extentMm: f32,
  texels: f32,
  pad: vec2f,
};

// center is the pattern center on the sensor in mm, element the kernel row, color the source's energy times its weight (contamination.gain, the other components' specular share, the glare's share) and the layer pre-scale.
struct Halo {
  center: vec2f,
  element: u32,
  pad: u32,
  color: vec4f,
};

@group(0) @binding(5) var<uniform> halo: HaloParams;
@group(0) @binding(6) var<storage, read> halos: array<Halo>;
// RGB kernel, one row per element.
@group(0) @binding(7) var haloKernel: texture_2d<f32>;

// Columns and rows of the target in xy, one buffer per target size, from which a fragment takes the sensor point of its pixel center (sensorPoint).
@group(1) @binding(0) var<uniform> targetSize: vec4f;

// Sensor point in mm of the pixel center at framebuffer position p, the inverse of the clip mapping of the header: x = (0.5 - col / cols) width, y = (row / rows - 0.5) height, as the CPU reference evaluates each pixel.
fn sensorPoint(p: vec2f, sensorSize: vec2f) -> vec2f {
  return vec2f(0.5 - p.x / targetSize.x, p.y / targetSize.y - 0.5) * sensorSize;
}

// A halo quad spans the kernel's extent, larger than the sensor, and the rasterizer snaps its corners to a fraction of a pixel, so an interpolated offset would depend on the quad's size; the fragment takes its offset from its own pixel center instead.
struct HaloOut {
  @builtin(position) position: vec4f,
  @location(0) @interpolate(flat) instance: u32,
};

@vertex
fn vsHalo(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> HaloOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let h = halos[instance];
  let offset = corners[vertexIndex] * halo.extentMm;
  var out: HaloOut;
  out.position = vec4f(-2.0 * (h.center + offset) / halo.sensorSize, 0.0, 1.0);
  out.instance = instance;
  return out;
}

// Kernel value of row e at radius r mm, linearly interpolated between texels; mirrors dustHaloAt in core/contamination.js.
fn haloAt(e: u32, r: f32) -> vec3f {
  if (r >= halo.extentMm) {
    return vec3f(0.0);
  }
  let t = log(1.0 + r / halo.scaleMm) / halo.uMax * (halo.texels - 1.0);
  let i = min(i32(halo.texels) - 2, i32(floor(t)));
  let f = t - f32(i);
  let a = textureLoad(haloKernel, vec2i(i, i32(e)), 0).rgb;
  let b = textureLoad(haloKernel, vec2i(i + 1, i32(e)), 0).rgb;
  return mix(a, b, f);
}

@fragment
fn fsHalo(in: HaloOut) -> @location(0) vec4f {
  let h = halos[in.instance];
  let d = sensorPoint(in.position.xy, halo.sensorSize) - h.center;
  return vec4f(h.color.rgb * haloAt(h.element, sqrt(fma(d.x, d.x, d.y * d.y))), 0.0);
}

// ---- scatter patterns ----

struct ScatterParams {
  sensorSize: vec2f,
  // Pixel filter in mm, added in quadrature to every Gaussian width.
  sigmaPx: f32,
  waveCount: u32,
  pad: vec4f,
};

// One pattern: widths in mm per nm of wavelength, half extents in mm along the axis and across it.
struct Scatter {
  center: vec2f,
  axis: vec2f,
  widthA: f32,
  widthB: f32,
  extentA: f32,
  extentB: f32,
  kind: u32,
  component: u32,
  // Angular spread in radians, as a standard deviation, of the pattern's directions (scatterDensity in core/contamination.js).
  wedge: f32,
  // Exponent C of a K-correlation pattern.
  exponent: f32,
  // Standard deviation in mm of the source's image, added in quadrature to the pixel filter.
  sigma: f32,
  // A scratch streak: the spread of widths along it (shapeA).
  // A K-correlation pattern: the normalizations of its factors along and across its axis (kcorrShape).
  shapeA: f32,
  shapeB: f32,
  pad: f32,
  color: vec4f,
};

@group(0) @binding(8) var<uniform> scatter: ScatterParams;
@group(0) @binding(9) var<storage, read> patterns: array<Scatter>;
// Per wavelength: (lambda in nm, CIE weight r, g, b).
@group(0) @binding(10) var<storage, read> waves: array<vec4f>;
// Fraction of the energy each component scatters, per wavelength: component * waveCount + w.
@group(0) @binding(11) var<storage, read> fractions: array<f32>;

const SCATTER_GAUSSIAN: u32 = 0u;
const SCATTER_SCRATCH: u32 = 1u;
const SCATTER_KCORR: u32 = 2u;
const SCRATCH_ZEROS: f32 = 16.0;
// WIDTH_NODES in core/contamination.js.
const WIDTH_NODES = array<f32, 4>(-1.1503493803760079, -0.31863936396437514, 0.31863936396437514, 1.1503493803760079);

struct ScatterOut {
  @builtin(position) position: vec4f,
  @location(0) local: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsScatter(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> ScatterOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let s = patterns[instance];
  let local = corners[vertexIndex] * vec2f(s.extentA, s.extentB);
  let perp = vec2f(-s.axis.y, s.axis.x);
  let p = s.center + local.x * s.axis + local.y * perp;
  var out: ScatterOut;
  out.position = vec4f(-2.0 * p / scatter.sensorSize, 0.0, 1.0);
  out.local = local;
  out.instance = instance;
  return out;
}

fn sinc(x: f32) -> f32 {
  if (abs(x) < 1e-8) {
    return 1.0;
  }
  let p = PI * x;
  return sin(p) / p;
}

// Mirrors streakProfile in core/contamination.js.
fn streakProfile(x: f32, r: f32) -> f32 {
  let q = sinc(x);
  let keep = exp(-2.0 * PI * PI * r * r);
  let mean = min(1.0, 1.0 / max(2.0 * PI * PI * x * x, 1e-30)) * (PI / (2.0 * sqrt(2.0)));
  return keep * q * q + (1.0 - keep) * mean;
}

// Mirrors scatterDensity in core/contamination.js.
fn density(s: Scatter, a: f32, b: f32, lambda: f32) -> f32 {
  let sp = length(vec2f(scatter.sigmaPx, s.sigma));
  if (s.kind == SCATTER_SCRATCH) {
    let k = s.widthA * lambda;
    let sb = length(vec3f(s.widthB * lambda, sp, s.wedge * a));
    var along = 0.0;
    if (s.shapeA > 0.0) {
      var nodes = WIDTH_NODES;
      for (var j = 0; j < 4; j++) {
        let kz = k * exp(-s.shapeA * nodes[j]);
        if (abs(a) <= SCRATCH_ZEROS * kz) {
          along += streakProfile(a / kz, sp / kz) / kz;
        }
      }
      along *= 0.25;
    } else if (abs(a) <= SCRATCH_ZEROS * k) {
      along = streakProfile(a / k, sp / k) / k;
    }
    return along * (exp(-0.5 * b * b / (sb * sb)) / (sqrt(2.0 * PI) * sb));
  }
  let sa = length(vec2f(s.widthA * lambda, sp));
  let sb = length(vec2f(s.widthB * lambda, sp));
  if (s.kind == SCATTER_KCORR) {
    let c = s.exponent;
    let ua2 = a * a / (sa * sa);
    let sc = length(vec2f(sb * sqrt(1.0 + ua2), s.wedge * a));
    let ub2 = b * b / (sc * sc);
    return (s.shapeA / sa) * pow(1.0 + ua2, -0.5 * c) * (s.shapeB / sc) * pow(1.0 + ub2, -0.5 * (c + 1.0));
  }
  let sw = length(vec2f(sb, s.wedge * a));
  return (exp(-0.5 * a * a / (sa * sa)) / (sqrt(2.0 * PI) * sa)) * (exp(-0.5 * b * b / (sw * sw)) / (sqrt(2.0 * PI) * sw));
}

@fragment
fn fsScatter(in: ScatterOut) -> @location(0) vec4f {
  let s = patterns[in.instance];
  var sum = vec3f(0.0);
  for (var w = 0u; w < scatter.waveCount; w++) {
    let wave = waves[w];
    sum += wave.yzw * (fractions[s.component * scatter.waveCount + w] * density(s, in.local.x, in.local.y, wave.x));
  }
  return vec4f(sum * s.color.rgb, 0.0);
}

// ---- defocused disks of the drops and dust of the front element and the pane ----

// Model and units: engine/lensed-pack/src/stages/disks.rs and core/contamination.js (dropsLightAt, diskGlowAt).
struct DiskParams {
  sensorSize: vec2f,
  efl: f32,
  // Field tangent of the last field node of the pass table.
  tauMax: f32,
  // Field nodes (layers of the pass table).
  layers: f32,
  // Half width in mm of the table's grid over its plane.
  sd: f32,
  particleCount: u32,
  coneTexels: u32,
  // Cone classes (layers of the drop light texture).
  coneClasses: u32,
  blades: f32,
  rotation: f32,
  roundness: f32,
  irisScale: f32,
  // Pattern pixel size in mm.
  pixelMm: f32,
  // The stop's semi diameter and the B element of the ray matrix from the stop to the sensor, in mm.
  stopSd: f32,
  stopB: f32,
  // Irradiance on the front element of every source and plate cell, summed, times the weights of the layer and the layer pre-scale, and in w the number of sources, first in the list, whose light carries speckle.
  dust: vec4f,
  // The wavelengths in nm of the red, green, and blue channels of the pass table.
  lambdas: vec3f,
  sourceCount: u32,
};

// center on the sensor in mm, width in mm of the blur of the cone's edge, half extent of the quad in mm, and irradiance times the weights of the layer and the layer pre-scale.
struct DiskSource {
  center: vec2f,
  edge: f32,
  reach: f32,
  color: vec4f,
};

@group(0) @binding(12) var<uniform> disk: DiskParams;
// A particle: (x mm, y mm, drop weight, dust weight), (radius mm, height h in mm in front of the table's plane, cone class, table), and (number of particles gathered, 0, 0, 0).
struct DiskParticle {
  at: vec4f,
  size: vec4f,
  more: vec4f,
};

@group(0) @binding(13) var<storage, read> diskParticles: array<DiskParticle>;
@group(0) @binding(14) var<storage, read> diskSources: array<DiskSource>;
// Per cone class: its largest deviation in radians, then the cone per steradian in coneTexels uniform bins out to it.
@group(0) @binding(15) var<storage, read> diskCone: array<f32>;
// Per color channel and field node (layer channel * layers + node) and point of the grid over the front element: stop UV and margin of the ray at the channel's wavelength (lensed-pack disks::disk_table).
@group(0) @binding(16) var diskTable: texture_2d_array<f32>;
@group(0) @binding(17) var diskSampler: sampler;
// The light of the sources' cones at each pixel, a layer per cone class, drawn by fsDropSource.
@group(0) @binding(18) var dropLight: texture_2d_array<f32>;
// Per pass table (the front element's, then the inner surface's): (a, b, half width of the grid sd, largest field tangent tauMax) and (first layer, 0, 0, 0); a ray from table plane point P with direction tangent tau lands at about a P + b tau.
@group(0) @binding(19) var<storage, read> diskTables: array<vec4f>;

// Mirrors cone_at of lensed-pack disks.rs, for the cone of class c.
fn coneAt(c: u32, delta: f32) -> f32 {
  let o = c * (disk.coneTexels + 1u);
  let top = diskCone[o];
  if (top <= 0.0 || delta >= top || delta < 0.0) {
    return 0.0;
  }
  let k = f32(disk.coneTexels);
  let t = delta / top * k - 0.5;
  if (t <= 0.0) {
    return diskCone[o + 1u];
  }
  let i = min(u32(floor(t)), disk.coneTexels - 1u);
  let j = min(i + 1u, disk.coneTexels - 1u);
  let f = t - f32(i);
  return mix(diskCone[o + 1u + i], diskCone[o + 1u + j], f);
}

// Mirrors cone_edge_at of lensed-pack disks.rs, for the cone of class c.
fn coneEdgeAt(c: u32, delta: f32, w: f32) -> f32 {
  let top = diskCone[c * (disk.coneTexels + 1u)];
  if (top <= 0.0) {
    return 0.0;
  }
  var k = select(0.0, 1.0, delta < top);
  if (w > 0.0) {
    k = clamp((top - delta) / w + 0.5, 0.0, 1.0);
  }
  if (k <= 0.0) {
    return 0.0;
  }
  let last = top * (1.0 - 0.5 / f32(disk.coneTexels));
  return coneAt(c, min(delta, last)) * k;
}

struct DropSourceOut {
  @builtin(position) position: vec4f,
  @location(0) @interpolate(flat) instance: u32,
};

@vertex
fn vsDropSource(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> DropSourceOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let s = diskSources[instance % max(disk.sourceCount, 1u)];
  var out: DropSourceOut;
  out.position = vec4f(-2.0 * (s.center + corners[vertexIndex] * s.reach) / disk.sensorSize, 0.0, 1.0);
  out.instance = instance;
  return out;
}

// The light of one source's drop cone at the pixel, from its pixel center as fsHalo takes it; instance class * sources + source draws the cone of that class.
@fragment
fn fsDropSource(in: DropSourceOut) -> @location(0) vec4f {
  let n = max(disk.sourceCount, 1u);
  let s = diskSources[in.instance % n];
  let r = length(sensorPoint(in.position.xy, disk.sensorSize) - s.center);
  return vec4f(s.color.rgb * coneEdgeAt(in.instance / n, atan(r / disk.efl), s.edge / disk.efl), 0.0);
}

// Mirrors iris_rim of lensed-pack disks.rs: the iris edge radius, at most the stop rim.
fn diskIrisRim(phi: f32) -> f32 {
  let scale = disk.irisScale;
  if (disk.blades < 3.0) {
    return min(scale, 1.0);
  }
  let sector = 2.0 * PI / disk.blades;
  let a = phi - disk.rotation;
  let rel = a - sector * floor(a / sector) - 0.5 * sector;
  let polygon = scale * cos(PI / disk.blades) / cos(rel);
  let k = clamp(disk.roundness, 0.0, 1.0);
  return min(polygon + (scale - polygon) * k, 1.0);
}

// The table at layer `layer` and plane point p of a table of grid half width sd, in the frame where the direction points along +x.
fn diskTableAt(p: vec2f, layer: u32, sd: f32) -> vec4f {
  return textureSampleLevel(diskTable, diskSampler, (p / sd + 1.0) * 0.5, layer, 0.0);
}

// Mirrors iris_edge_normal of lensed-pack disks.rs: the gradient over stop UV of edge - rho at stop point uv, and the curvature 1 / r taken for the edge.
fn diskIrisEdgeNormal(uv: vec2f) -> vec3f {
  let rho = length(uv);
  let phi = atan2(uv.y, uv.x);
  let kappa = 1.0 / diskIrisRim(phi);
  if (rho <= 1e-9) {
    return vec3f(0.0, 0.0, kappa);
  }
  let radial = -uv / rho;
  let scale = disk.irisScale;
  if (disk.blades < 3.0) {
    return vec3f(radial, kappa);
  }
  let sector = 2.0 * PI / disk.blades;
  let a = phi - disk.rotation;
  let rel = a - sector * floor(a / sector) - 0.5 * sector;
  let polygon = scale * cos(PI / disk.blades) / cos(rel);
  let round = clamp(disk.roundness, 0.0, 1.0);
  if (polygon + (scale - polygon) * round >= 1.0) {
    return vec3f(radial, kappa);
  }
  let mid = phi - rel;
  let blade = -vec2f(cos(mid), sin(mid)) / cos(rel);
  return vec3f((1.0 - round) * blade + round * radial, kappa);
}

// Mirrors iris_diffraction of lensed-pack disks.rs: the width across the iris edge, in stop UV, of the diffraction at the edge.
fn irisDiffraction(lambdaNm: f32, ws: f32) -> f32 {
  if (!(disk.stopSd > 0.0 && disk.stopB > 0.0 && ws > 0.0 && disk.pixelMm > 0.0)) {
    return 0.0;
  }
  return sqrt(lambdaNm * 1e-6 * disk.stopB * ws / (disk.pixelMm * disk.stopSd));
}

// Mirrors disc_share of lensed-pack disks.rs: the share of a unit disc inside a line at signed distance x from its center.
fn discShare(x: f32) -> f32 {
  if (x >= 1.0) {
    return 1.0;
  }
  if (x <= -1.0) {
    return 0.0;
  }
  return 0.5 + (asin(x) + x * sqrt(1.0 - x * x)) / PI;
}

// Mirrors STRAIGHT_EDGE of lensed-pack disks.rs.
const STRAIGHT_EDGE: f32 = 50.0;

// Mirrors circle_share of lensed-pack disks.rs: the share of a disc of radius b inside a circle of radius bigR at distance d.
fn circleShare(bigR: f32, b: f32, d: f32) -> f32 {
  if (d >= bigR + b) {
    return 0.0;
  }
  if (d <= abs(bigR - b)) {
    return select(bigR * bigR / (b * b), 1.0, bigR >= b);
  }
  let ca = clamp((d * d + bigR * bigR - b * b) / (2.0 * d * bigR), -1.0, 1.0);
  let cb = clamp((d * d + b * b - bigR * bigR) / (2.0 * d * b), -1.0, 1.0);
  let k = max(0.0, (-d + bigR + b) * (d + bigR - b) * (d - bigR + b) * (d + bigR + b));
  return clamp((bigR * bigR * acos(ca) + b * b * acos(cb) - 0.5 * sqrt(k)) / (PI * b * b), 0.0, 1.0);
}

// Mirrors edge_pass of lensed-pack disks.rs: the pass of an edge at signed distance value, changing by grad per mm over the element, of curvature kappa, for a particle of radius radius and a pixel spanning w.
fn edgePass(value: f32, grad: f32, kappa: f32, radius: f32, w: f32) -> f32 {
  if (!(grad > 0.0)) {
    let r = w / sqrt(3.0);
    if (r > 0.0) {
      return discShare(value / r);
    }
    return select(0.0, 1.0, value >= 0.0);
  }
  let d = value / grad;
  let wp = w / grad;
  let b = sqrt(radius * radius + wp * wp / 3.0);
  if (!(b > 0.0)) {
    return select(0.0, 1.0, d >= 0.0);
  }
  if (kappa <= 0.0 || b * STRAIGHT_EDGE * kappa * grad < 1.0) {
    return discShare(d / b);
  }
  let bigR = 1.0 / (kappa * grad);
  return circleShare(bigR, b, bigR - d);
}

// Mirrors SPECKLE_BAND_SAMPLES of lensed-pack disks.rs.
const SPECKLE_BAND_SAMPLES: u32 = 4u;

// Mirrors pcg_hash of lensed-pack disks.rs.
fn pcgHash(v: u32) -> u32 {
  let s = v * 747796405u + 2891336453u;
  let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
  return (w >> 22u) ^ w;
}

// Mirrors speckle_node of lensed-pack disks.rs: the complex amplitude of a lattice node of the speckle field of a seed.
fn speckleNode(ix: i32, iy: i32, seed: u32) -> vec2f {
  let h1 = pcgHash(bitcast<u32>(ix) + pcgHash(bitcast<u32>(iy) + pcgHash(seed)));
  let h2 = pcgHash(h1);
  let mag = sqrt(-log((f32(h1 >> 8u) + 0.5) / 16777216.0));
  let phase = 2.0 * PI * f32(h2 >> 8u) / 16777216.0;
  return mag * vec2f(cos(phase), sin(phase));
}

// Mirrors speckle_at of lensed-pack disks.rs: the intensity of the speckle field at k, in grains, with mean 1.
fn speckleAt(k: vec2f, seed: u32) -> f32 {
  let i = floor(k);
  let f = k - i;
  let ix = i32(i.x);
  let iy = i32(i.y);
  let w00 = (1.0 - f.x) * (1.0 - f.y);
  let w10 = f.x * (1.0 - f.y);
  let w01 = (1.0 - f.x) * f.y;
  let w11 = f.x * f.y;
  let a = w00 * speckleNode(ix, iy, seed) + w10 * speckleNode(ix + 1, iy, seed) + w01 * speckleNode(ix, iy + 1, seed) + w11 * speckleNode(ix + 1, iy + 1, seed);
  return dot(a, a) / (w00 * w00 + w10 * w10 + w01 * w01 + w11 * w11);
}

// Mirrors speckle_term of lensed-pack disks.rs: the speckle of a speck's diffuse light in channel ch, less its mean, at direction tangent q from the source's image, blurred over the angular width w.
fn speckleTerm(radius: f32, seed: u32, q: vec2f, w: f32, ch: u32) -> f32 {
  if (!(radius > 0.0)) {
    return 0.0;
  }
  let band = abs(disk.lambdas[0] - disk.lambdas[2]) / 2.0;
  let n = f32(SPECKLE_BAND_SAMPLES);
  var sum = 0.0;
  for (var j = 0u; j < SPECKLE_BAND_SAMPLES; j++) {
    let lambda = disk.lambdas[ch] + band * ((f32(j) + 0.5) / n - 0.5);
    let cell = length(vec2f(lambda * 1e-6 / (2.0 * radius), w));
    sum += speckleAt(q / cell, seed);
  }
  let grain = disk.lambdas[ch] * 1e-6 / (2.0 * radius);
  return grain / length(vec2f(grain, w)) * (sum / n - 1.0);
}

// The defocused disks at a pixel; mirrors disk_glow_at and the pixel value of lensed-pack disks.rs.// The drop weights take the light of the sources' cones at the pixel, the dust weights the summed irradiance in the Lambertian lobe cos(theta) / pi with the point sources' speckle added, and both the solid angle per mm^2 of the pixel's direction.
@fragment
fn fsDisks(in: FullOut) -> @location(0) vec4f {
  let x = sensorPoint(in.position.xy, disk.sensorSize);
  let t0 = length(x) / disk.efl;
  let nf = disk.layers;
  let nodes = u32(nf);
  let channels = 3u;
  let cells = f32(textureDimensions(diskTable).x);
  var gd0 = vec3f(0.0);
  var gd1 = vec3f(0.0);
  var gs = vec3f(0.0);
  var gi = vec3f(0.0);
  var gsSpeckle = vec3f(0.0);
  var giSpeckle = vec3f(0.0);
  let points = min(u32(disk.dust.w), disk.sourceCount);
  // For the skip below: the iris's largest edge radius and the largest length of its pass value's gradient over stop UV (1 / cos(pi / blades) on a blade).
  let edgeMax = min(1.0, disk.irisScale);
  let gradMax = select(1.0, 1.0 / cos(PI / disk.blades), disk.blades >= 3.0);
  for (var k = 0u; k < disk.particleCount; k++) {
    let q = diskParticles[k].at;
    let radius = diskParticles[k].size.x;
    let cls = min(u32(diskParticles[k].size.z), 1u);
    let tbl = u32(diskParticles[k].size.w);
    let tm = diskTables[2u * tbl];
    let base = u32(diskTables[2u * tbl + 1u].x);
    // The direction tangent from the particle toward the pixel, (x - a P) / b, and the frame where it points along +x.
    let tv = (x - tm.x * q.xy) / tm.y;
    let t = length(tv);
    var cs = vec2f(1.0, 0.0);
    if (t > 0.0) {
      cs = tv / t;
    }
    let c = cs.x;
    let s = cs.y;
    let ft = clamp(t / tm.w * (nf - 1.0), 0.0, nf - 1.0);
    let i0 = min(u32(floor(ft)), nodes - 2u);
    let w = ft - f32(i0);
    let perPixel = disk.pixelMm / (abs(tm.y) * (tm.w / (nf - 1.0)));
    let sd = tm.z;
    let h = 2.0 * sd / cells;
    let green = base + (channels / 2u) * nodes + i0;
    // The particle's point turned into that frame, moved to where its ray crosses the table's plane.
    let p = vec2f(c * q.x + s * q.y + diskParticles[k].size.y * t, -s * q.x + c * q.y);
    // The change of (u, v, margin) per mm over the element, one table cell toward the center, on the green channel.
    let hx = select(h, -h, p.x > 0.0);
    let hy = select(h, -h, p.y > 0.0);
    // The green channel's table, linear between the two field nodes about the pixel, so the change is continuous across the field.
    let g0 = mix(diskTableAt(p, green, sd), diskTableAt(p, green + 1u, sd), w);
    let dx = (mix(diskTableAt(p + vec2f(hx, 0.0), green, sd), diskTableAt(p + vec2f(hx, 0.0), green + 1u, sd), w) - g0) / hx;
    let dy = (mix(diskTableAt(p + vec2f(0.0, hy), green, sd), diskTableAt(p + vec2f(0.0, hy), green + 1u, sd), w) - g0) / hy;
    let gm = length(vec2f(dx.z, dy.z));
    let jn = length(vec4f(dx.x, dx.y, dy.x, dy.y));
    var pass3 = vec3f(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
      let layer = base + min(ch, channels - 1u) * nodes + i0;
      let a = diskTableAt(p, layer, sd);
      let b = diskTableAt(p, layer + 1u, sd);
      let sr = mix(a.xy, b.xy, w);
      let uv = vec2f(c * sr.x - s * sr.y, s * sr.x + c * sr.y);
      let rho = length(uv);
      // The pixel's extent across the iris edge and the edge's diffraction, joined as independent widths.
      let ws = length(b.xy - a.xy) * perPixel;
      let wd = irisDiffraction(disk.lambdas[ch], ws);
      let width = length(vec2f(ws, wd));
      // edgePass is 0 at a pass value of -(radius grad + width / sqrt(3)) or less, so a stop point beyond that bound from the largest edge passes nothing and is skipped.
      if (rho - edgeMax > radius * gradMax * jn + width / sqrt(3.0) + 1e-6) {
        continue;
      }
      let m = mix(a.z, b.z, w);
      let wm = abs(b.z - a.z) * perPixel;
      // The rim is the circle of margin 0 about margin 1, of radius 1 in margin units.
      let pm = edgePass(m, gm, 1.0, radius, wm);
      if (pm <= 0.0) {
        continue;
      }
      let edge = diskIrisRim(atan2(uv.y, uv.x));
      let shape = diskIrisEdgeNormal(uv);
      let g = shape.xy;
      let gx = dot(g, vec2f(c * dx.x - s * dx.y, s * dx.x + c * dx.y));
      let gy = dot(g, vec2f(c * dy.x - s * dy.y, s * dy.x + c * dy.y));
      pass3[ch] = pm * edgePass(edge - rho, length(vec2f(gx, gy)), shape.z, radius, width);
    }
    // The speckle of the dust's light: every point source's color times its speckle at the direction tangent from its image to the pixel, (x - center) / b; a cell of gathered specks carries none.
    var speckle = vec3f(0.0);
    if (q.w > 0.0 && (pass3.x + pass3.y + pass3.z) > 0.0 && !(diskParticles[k].more.x > 1.0)) {
      for (var si = 0u; si < points; si++) {
        let src = diskSources[si];
        let dq = (x - src.center) / tm.y;
        let bw = src.edge / abs(tm.y);
        speckle += src.color.rgb * vec3f(speckleTerm(radius, k, dq, bw, 0u), speckleTerm(radius, k, dq, bw, 1u), speckleTerm(radius, k, dq, bw, 2u));
      }
    }
    if (tbl > 0u) {
      // The inner surface's dust: its Lambertian lobe and the solid angle per mm^2 of its own direction, (1 + t^2)^-2 / (pi b^2).
      let lobe = 1.0 / (PI * tm.y * tm.y * (1.0 + t * t) * (1.0 + t * t));
      gi += pass3 * q.w * lobe;
      giSpeckle += pass3 * q.w * lobe * speckle;
    } else {
      if (cls == 0u) {
        gd0 += pass3 * q.z;
      } else {
        gd1 += pass3 * q.z;
      }
      gs += pass3 * q.w;
      gsSpeckle += pass3 * q.w * speckle;
    }
  }
  let cosT = cos(atan(t0));
  let omega = cosT * cosT * cosT / (disk.efl * disk.efl);
  var drops = gd0 * textureLoad(dropLight, vec2i(in.position.xy), 0, 0).rgb;
  if (disk.coneClasses > 1u) {
    drops += gd1 * textureLoad(dropLight, vec2i(in.position.xy), 1, 0).rgb;
  }
  return vec4f(omega * (drops + (gs * disk.dust.rgb + gsSpeckle) * cosT / PI) + gi * disk.dust.rgb + giSpeckle, 0.0);
}
