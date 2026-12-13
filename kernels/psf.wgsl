// Field varying lens blur (rig.lensBlur): applies the PSF atlas of core/psf.js to an image.
// Same mechanism as applyPsf in core/psf.js.
// Each source pixel q spreads its light with the kernel of its own field position, written as a gather: the output pixel p sums, over the taps t of the atlas, the source pixel q = p - tap[t] times the weight of tap t at q.
// The weight at q is the bilinear interpolation of the four field nodes around q, done by the sampler on an rgba16float 3D texture of fieldCols by fieldRows by tapCount texels.
// Texel (i, j, t) holds the RGB weight of tap t at node (i, j), so a sample at z = (t + 0.5) / tapCount reads tap t exactly and interpolates only across the field.
// A source pixel outside the image contributes nothing with lensBlur.edge "black", and is the nearest edge pixel, with its value and its kernel, with "repeat".
// Light that leaves the frame is lost with either edge.
// The result is (1 - mix) times the source plus mix times the blurred image, with alpha 0, so it can be drawn with additive blending into a layer.

struct PsfParams {
  // Image columns and rows, equal to the atlas cols and rows.
  size: vec2u,
  // Field nodes per axis, lensBlur.fieldSamples.
  field: vec2u,
  // Number of taps in the atlas.
  tapCount: u32,
  // lensBlur.mix.
  mixAmount: f32,
  // lensBlur.edge: 0 black, 1 repeat.
  edge: u32,
  pad: u32,
};

@group(0) @binding(0) var<uniform> psfParams: PsfParams;
@group(0) @binding(1) var psfSource: texture_2d<f32>;
@group(0) @binding(2) var psfAtlas: texture_3d<f32>;
@group(0) @binding(3) var psfSampler: sampler;
// Tap offsets (dcol, drow) from a source pixel to the pixel it lights.
@group(0) @binding(4) var<storage, read> psfTaps: array<vec2i>;

struct PsfOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle over the target.
@vertex
fn vsPsf(@builtin(vertex_index) index: u32) -> PsfOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: PsfOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// Texture coordinates across the field of source pixel q: the pixel center at f = (q + 0.5) / size * (field - 1) node units, node i at texel center (i + 0.5) / field.
fn psfFieldCoord(q: vec2i) -> vec2f {
  let fieldF = vec2f(psfParams.field);
  let f = (vec2f(q) + 0.5) / vec2f(psfParams.size) * (fieldF - 1.0);
  return (f + 0.5) / fieldF;
}

@fragment
fn fsPsf(in: PsfOut) -> @location(0) vec4f {
  let p = vec2i(floor(in.position.xy));
  let size = vec2i(psfParams.size);
  let depth = f32(psfParams.tapCount);
  var sum = vec3f(0.0);
  for (var t = 0u; t < psfParams.tapCount; t++) {
    var q = p - psfTaps[t];
    if (any(q < vec2i(0)) || any(q >= size)) {
      if (psfParams.edge == 0u) {
        continue;
      }
      q = clamp(q, vec2i(0), size - 1);
    }
    let src = textureLoad(psfSource, q, 0).rgb;
    if (all(src == vec3f(0.0))) {
      continue;
    }
    let w = textureSampleLevel(psfAtlas, psfSampler, vec3f(psfFieldCoord(q), (f32(t) + 0.5) / depth), 0.0).rgb;
    sum += w * src;
  }
  let center = textureLoad(psfSource, p, 0).rgb;
  return vec4f(mix(center, sum, psfParams.mixAmount), 0.0);
}
