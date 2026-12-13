// Upsamples a layer drawn at a reduced size (render.flareOutput, render.plateEffectsOutput) to its output size, as resample in core/resample.js and engine/lensed-core/src/resample.rs.
// Each output pixel sums 4 by 4 source pixels times the filter's weights in x and y; a source pixel outside the layer is read from the nearest edge pixel.
// The filter is the cubic of Mitchell and Netravali, "Reconstruction Filters in Computer Graphics", SIGGRAPH 1988, with the parameters B and C of render.outputFilter.
// The pass writes every channel of the target; alpha is 0.

struct ResampleParams {
  // Size of the source layer in pixels.
  srcSize: vec2u,
  // Size of the target in pixels.
  dstSize: vec2u,
  // B and C of the filter.
  b: f32,
  c: f32,
  pad: vec2f,
};

@group(0) @binding(0) var<uniform> params: ResampleParams;
@group(0) @binding(1) var source: texture_2d<f32>;

struct VsOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle.
@vertex
fn vsResample(@builtin(vertex_index) index: u32) -> VsOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VsOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// The cubic of Mitchell and Netravali at the offset m / d source pixels, mitchellNetravali in core/resample.js: each piece in the distance to its outer knot, u = 1 - |x| inside 1 and t = 2 - |x| inside 2.
// The distance is formed from the integers, (d - |m|) / d or (2 d - |m|) / d, so a short distance keeps its relative precision and the cube of t near the outer knot does not grow the rounding of x.
fn cubicWeight(m: i32, d: i32) -> f32 {
  let a = abs(m);
  let b = params.b;
  let c = params.c;
  if (a < d) {
    let u = f32(d - a) / f32(d);
    return (b + u * ((3.0 * b + 6.0 * c) + u * ((18.0 - 15.0 * b - 12.0 * c) + u * (-12.0 + 9.0 * b + 6.0 * c)))) / 6.0;
  }
  if (a < 2 * d) {
    let t = f32(2 * d - a) / f32(d);
    return t * t * ((b + 6.0 * c) * t - 6.0 * c) / 6.0;
  }
  return 0.0;
}

// The first source pixel of the taps along one axis and the numerator of the source coordinate in units of 1 / (2 dst): (2 i + 1) src - dst.
fn firstTap(n: i32, d: i32) -> i32 {
  // Floor division of n by d for a negative n as well.
  let q = select((n - d + 1) / d, n / d, n >= 0);
  return q - 1;
}

@fragment
fn fsResample(in: VsOut) -> @location(0) vec4f {
  // The source coordinate of this pixel's center, with source pixel j centered at j (sourceCoordinate), is n / d with integers n and d.
  let i = vec2i(floor(in.position.xy));
  let src = vec2i(params.srcSize);
  let d = 2 * vec2i(params.dstSize);
  let n = (2 * i + vec2i(1)) * src - vec2i(params.dstSize);
  let first = vec2i(firstTap(n.x, d.x), firstTap(n.y, d.y));
  let last = src - vec2i(1);
  var wx: array<f32, 4>;
  var wy: array<f32, 4>;
  for (var k = 0; k < 4; k++) {
    wx[k] = cubicWeight(n.x - d.x * (first.x + k), d.x);
    wy[k] = cubicWeight(n.y - d.y * (first.y + k), d.y);
  }
  var sum = vec3f(0.0);
  for (var ky = 0; ky < 4; ky++) {
    let row = clamp(first.y + ky, 0, last.y);
    var line = vec3f(0.0);
    for (var kx = 0; kx < 4; kx++) {
      let col = clamp(first.x + kx, 0, last.x);
      line += wx[kx] * textureLoad(source, vec2i(col, row), 0).rgb;
    }
    sum += wy[ky] * line;
  }
  return vec4f(sum, 0.0);
}
