// Wave image render: the image of a point source as the diffraction pattern of a pupil built from rays traced through the prescription, on the GPU (engine/lensed-gpu/src/wave.rs).
// It is the render of lensed_core::wave::render_plan, the CPU reference, and engine/lensed-gpu/tests/wave_render.rs compares the two.
// Per wavelength (one Pass):
// - vsPupil and fsPupil draw the pupil field onto an n by n grid: each triangle of traced rays carries its phase, its stop point, its amplitude, and its distance to the nearest other aperture; the iris edge is smoothed over rampStop at the stop and the other apertures' edges over ramp in the pupil plane.
// - loadGrid copies the drawn grid into a storage buffer, and fftStep runs the Stockham radix 2 transform, rows then columns (Bainville, OpenCL FFT, 2010), each step one dispatch.
// - transfer multiplies the angular spectrum by exp(i kk f^2) for the transfer function method, and the inverse transform follows.
// - readout adds the pass's intensity, times its channel weights, to each pixel of the image: read between the field's samples at points no farther apart than the samples, or summed over the samples that land in the pixel when they are far finer than it.
// spreadImage spreads the image over the disc of an extended source's geometric image.

struct Pass {
  n: u32,
  out: u32,
  // 0 for the transfer function method, 1 for the one transform method.
  method: u32,
  // Points per side a pixel reads the field at, or 0 to sum the samples that land in it.
  points: u32,
  // Pupil sample spacing in mm, n / 2, the defocus phase factor of the one transform method in rad / mm^2, and the iris edge's smoothing width at the stop in mm.
  dx: f32,
  halfN: f32,
  chirp: f32,
  rampStop: f32,
  // A field sample at position s (its bin for the one transform method, i + 0.5 - n / 2 for the transfer function method) lands at pixel floor(s scale + bx) across and floor(t scale + by) down.
  scale: f32,
  bx: f32,
  by: f32,
  // The intensity scale of a sample, with the pixel share of a summed sample and 1 / n^4 of the inverse transform.
  gain: f32,
  // The transfer function's phase per squared frequency bin, the iris's stop semi diameter in mm, the count of triangles, and the spread radius in pixels.
  kk: f32,
  stopSd: f32,
  triangles: u32,
  spread: f32,
  weight: vec4f,
  // Blade count, rotation, roundness, and scale of the iris (lensed_core::iris::polygon_edge_radius).
  iris: vec4f,
  // The smoothing width of the edges of the hood, the rims, and the walls in the pupil plane in mm.
  ramp: f32,
  pad0: f32,
  pad1: f32,
  pad2: f32,
};

struct Step {
  // Half size of the sub transforms the step joins, 1 for the transform along rows or columns, 1 for the inverse.
  p: u32,
  cols: u32,
  inverse: u32,
  pad: u32,
};

@group(0) @binding(0) var<uniform> wp: Pass;

// Raster group: group 0 binding 1 holds seven floats per vertex, three vertices per triangle: grid x and y in samples from the center, phase, stop x and y in mm, the triangle's amplitude, and the distance in the pupil plane to the nearest aperture other than the iris in mm.
@group(0) @binding(1) var<storage, read> verts: array<f32>;

struct RasterOut {
  @builtin(position) pos: vec4f,
  @location(0) phase: f32,
  @location(1) stop: vec2f,
  @location(2) @interpolate(flat) amp: f32,
  @location(3) other: f32,
};

// Radius of the iris edge at polar angle phi at the stop, in stop semi diameters times the iris scale.
fn irisEdge(phi: f32) -> f32 {
  let blades = wp.iris.x;
  let s = wp.iris.w;
  if (blades < 3.0) {
    return s;
  }
  let sector = 6.283185307 / blades;
  let a = phi - wp.iris.y;
  let rel = a - sector * floor(a / sector) - 0.5 * sector;
  let polygon = (s * cos(3.141592654 / blades)) / cos(rel);
  return mix(polygon, s, clamp(wp.iris.z, 0.0, 1.0));
}

@vertex
fn vsPupil(@builtin(vertex_index) vi: u32) -> RasterOut {
  let b = vi * 7u;
  var out: RasterOut;
  // Grid row 0 is the pupil's +y, the top of the target.
  out.pos = vec4f(verts[b] / wp.halfN, verts[b + 1u] / wp.halfN, 0.0, 1.0);
  out.phase = verts[b + 2u];
  out.stop = vec2f(verts[b + 3u], verts[b + 4u]);
  out.amp = verts[b + 5u];
  out.other = verts[b + 6u];
  return out;
}

@fragment
fn fsPupil(in: RasterOut) -> @location(0) vec4f {
  let x = (in.pos.x - wp.halfN) * wp.dx;
  let y = (wp.halfN - in.pos.y) * wp.dx;
  let inside = irisEdge(atan2(in.stop.y, in.stop.x)) * wp.stopSd - length(in.stop);
  // The nearer of the iris edge and the edge of the hood, a rim, or a wall sets the smoothed opening.
  let t = clamp(0.5 + min(inside / wp.rampStop, in.other / wp.ramp), 0.0, 1.0);
  let mask = t * t * (3.0 - 2.0 * t);
  if (mask <= 0.0) {
    discard;
  }
  let ph = in.phase + wp.chirp * (x * x + y * y);
  let a = mask * in.amp;
  return vec4f(a * cos(ph), a * sin(ph), 0.0, 0.0);
}

// Compute group: the field's source and destination buffers, the twiddles exp(-2 pi i t / n), the image, the drawn grid, the step, and the spread image.
@group(0) @binding(2) var<storage, read> src: array<vec2f>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec2f>;
@group(0) @binding(4) var<storage, read> tw: array<vec2f>;
@group(0) @binding(5) var<storage, read_write> image: array<f32>;
@group(0) @binding(6) var grid: texture_2d<f32>;
@group(0) @binding(7) var<uniform> st: Step;
@group(0) @binding(8) var<storage, read_write> spreadOut: array<f32>;

@compute @workgroup_size(8, 8)
fn loadGrid(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= wp.n || id.y >= wp.n) {
    return;
  }
  dst[id.y * wp.n + id.x] = textureLoad(grid, vec2i(id.xy), 0).xy;
}

fn lineAddress(line: u32, e: u32) -> u32 {
  if (st.cols == 1u) {
    return e * wp.n + line;
  }
  return line * wp.n + e;
}

@compute @workgroup_size(64)
fn fftStep(@builtin(global_invocation_id) id: vec3u) {
  let n = wp.n;
  let h = n / 2u;
  var i = id.x;
  var line = id.y;
  if (st.cols == 1u) {
    line = id.x;
    i = id.y;
  }
  if (i >= h || line >= n) {
    return;
  }
  let k = i & (st.p - 1u);
  let a = src[lineAddress(line, i)];
  let b = src[lineAddress(line, i + h)];
  var w = tw[k * (h / st.p)];
  if (st.inverse == 1u) {
    w.y = -w.y;
  }
  let bw = vec2f(b.x * w.x - b.y * w.y, b.x * w.y + b.y * w.x);
  let j = ((i - k) << 1u) + k;
  dst[lineAddress(line, j)] = a + bw;
  dst[lineAddress(line, j + st.p)] = a - bw;
}

fn bin(i: u32) -> f32 {
  if (i < wp.n / 2u) {
    return f32(i);
  }
  return f32(i) - f32(wp.n);
}

@compute @workgroup_size(8, 8)
fn transfer(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= wp.n || id.y >= wp.n) {
    return;
  }
  let fx = bin(id.x);
  let fy = bin(id.y);
  let ph = wp.kk * (fx * fx + fy * fy);
  let q = id.y * wp.n + id.x;
  let v = src[q];
  let c = cos(ph);
  let s = sin(ph);
  dst[q] = vec2f(v.x * c - v.y * s, v.x * s + v.y * c);
}

fn intensity(q: u32) -> f32 {
  let v = src[q];
  return v.x * v.x + v.y * v.y;
}

// The field's intensity at grid coordinates (gx, gy) between its samples: sample indices for the transfer function method, bins for the one transform method.
fn between(gx: f32, gy: f32) -> f32 {
  let n = wp.n;
  let i0 = floor(gx);
  let j0 = floor(gy);
  let tx = gx - i0;
  let ty = gy - j0;
  if (wp.method == 0u) {
    if (i0 < 0.0 || j0 < 0.0 || i0 >= f32(n) - 1.0 || j0 >= f32(n) - 1.0) {
      return 0.0;
    }
    let q = u32(j0) * n + u32(i0);
    return (intensity(q) * (1.0 - tx) + intensity(q + 1u) * tx) * (1.0 - ty) + (intensity(q + n) * (1.0 - tx) + intensity(q + n + 1u) * tx) * ty;
  }
  if (abs(i0) >= wp.halfN - 1.0 || abs(j0) >= wp.halfN - 1.0) {
    return 0.0;
  }
  let ni = i32(n);
  let a = (i32(i0) + ni) % ni;
  let b = (i32(j0) + ni) % ni;
  let a1 = (a + 1) % ni;
  let b1 = (b + 1) % ni;
  let v00 = intensity(u32(b * ni + a));
  let v10 = intensity(u32(b * ni + a1));
  let v01 = intensity(u32(b1 * ni + a));
  let v11 = intensity(u32(b1 * ni + a1));
  return (v00 * (1.0 - tx) + v10 * tx) * (1.0 - ty) + (v01 * (1.0 - tx) + v11 * tx) * ty;
}

// The sample index of position s along one axis, or -1 when no sample is there.
fn indexOf(s: f32) -> i32 {
  let n = i32(wp.n);
  if (wp.method == 0u) {
    let i = i32(round(s - 0.5 + wp.halfN));
    if (i < 0 || i >= n) {
      return -1;
    }
    return i;
  }
  let b = i32(round(s));
  if (b < -n / 2 || b >= n / 2) {
    return -1;
  }
  return (b + n) % n;
}

// The first and last positions along one axis whose samples land in pixel p, with the pixel edge at floor(s scale + offset) == p.
fn positions(p: f32, offset: f32) -> vec2f {
  let lo = (p - offset) / wp.scale;
  let hi = (p + 1.0 - offset) / wp.scale;
  var first = min(lo, hi);
  var last = max(lo, hi);
  // Positions are i + 0.5 - n / 2 for the transfer function method and whole bins for the one transform method.
  let shift = select(0.0, 0.5, wp.method == 0u);
  first = ceil(first - shift) + shift - 1.0;
  last = floor(last - shift) + shift + 1.0;
  return vec2f(first, last);
}

@compute @workgroup_size(8, 8)
fn readout(@builtin(global_invocation_id) id: vec3u) {
  let o = wp.out;
  if (id.x >= o || id.y >= o) {
    return;
  }
  let pi = f32(id.x);
  let pj = f32(id.y);
  var v = 0.0;
  if (wp.points > 0u) {
    let p = wp.points;
    let shift = select(0.0, wp.halfN - 0.5, wp.method == 0u);
    for (var b = 0u; b < p; b++) {
      for (var a = 0u; a < p; a++) {
        let u = pi + (f32(a) + 0.5) / f32(p);
        let w = pj + (f32(b) + 0.5) / f32(p);
        v += between((u - wp.bx) / wp.scale + shift, (w - wp.by) / wp.scale + shift);
      }
    }
    v /= f32(p * p);
  } else {
    let xs = positions(pi, wp.bx);
    let ys = positions(pj, wp.by);
    for (var t = ys.x; t <= ys.y; t += 1.0) {
      if (floor(t * wp.scale + wp.by) != pj) {
        continue;
      }
      let j = indexOf(t);
      if (j < 0) {
        continue;
      }
      for (var s = xs.x; s <= xs.y; s += 1.0) {
        if (floor(s * wp.scale + wp.bx) != pi) {
          continue;
        }
        let i = indexOf(s);
        if (i < 0) {
          continue;
        }
        v += intensity(u32(j) * wp.n + u32(i));
      }
    }
  }
  let q = (id.y * o + id.x) * 3u;
  image[q] += wp.weight.x * wp.gain * v;
  image[q + 1u] += wp.weight.y * wp.gain * v;
  image[q + 2u] += wp.weight.z * wp.gain * v;
}

@compute @workgroup_size(8, 8)
fn spreadImage(@builtin(global_invocation_id) id: vec3u) {
  let o = i32(wp.out);
  if (i32(id.x) >= o || i32(id.y) >= o) {
    return;
  }
  let radius = wp.spread;
  let r = i32(ceil(radius));
  var sum = vec3f(0.0);
  var taps = 0.0;
  for (var y = -r; y <= r; y++) {
    for (var x = -r; x <= r; x++) {
      if (sqrt(f32(x * x + y * y)) > radius) {
        continue;
      }
      taps += 1.0;
      let a = i32(id.x) + x;
      let b = i32(id.y) + y;
      if (a < 0 || b < 0 || a >= o || b >= o) {
        continue;
      }
      let q = u32(b * o + a) * 3u;
      sum += vec3f(image[q], image[q + 1u], image[q + 2u]);
    }
  }
  let q = (id.y * u32(o) + id.x) * 3u;
  spreadOut[q] = sum.x / taps;
  spreadOut[q + 1u] = sum.y / taps;
  spreadOut[q + 2u] = sum.z / taps;
}
