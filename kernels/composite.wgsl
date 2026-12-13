// Sums the plate, primary, ghost, and pattern layers, applies the view gains, and writes the display transform.
// The plate layer is the loaded plate as is, independent of render.primarySource.
// The primary layer holds the primary image of render.primarySource (nothing, the relensed plate, or the emitter disks) plus bloom and halation.
// The ghost layer holds the ghosts.
// The pattern layer holds the starburst, the glare, and the lens contamination patterns, at render.patternScale times the primary layer's size; it carries the ghost layer's pre-scale and takes the ghost gain.
// The ghost and pattern layers also take the flare tint (render.flareTint, FlareTint::factor in engine/lensed-core/src/rig.rs), 1 on every channel while it is off.
// primaryGain and ghostGain are 2 to the power of render.exposure times the viewport's view only gain for that row, in stops.
// plateGain is the viewport's view only gain for the plate row in stops, as 2 to that power, or 0 when the row is off; it never carries render.exposure.
// Layers hold linear Rec. 709 values multiplied by a per layer pre-scale, which is divided out here.
// The ghost and pattern layers may be smaller than the primary layer (render.ghostScale, render.patternScale); they are upsampled bilinearly with clamp to edge.
// Layers are read with textureLoad and filtered here, so rgba32float layers need no float32-filterable feature.
// The display output encodes linear Rec. 709 with the sRGB transfer function (IEC 61966-2-1); the primaries are shared, so no matrix is applied.
// It is dithered before the 8 bit target rounds it (dither8), which the readback (fsLinear) is not.
// Before encoding, CompositeParams.display picks the view transform: a clip of each channel to [0, 1], or the highlight rolloff (rolloff).
// fsDisplayLut draws through a host's display transform instead (hostView): a 3D LUT baked by the host, such as the Nuke Viewer's OCIO view, whose output is already display encoded.
// The image is fit inside the target with its aspect ratio kept, and the border is black.

struct CompositeParams {
  // Multiplier applied to the primary layer before encoding.
  primaryGain: f32,
  // Multiplier applied to the plate layer before encoding.
  plateGain: f32,
  // Fraction of the target covered by the image on each axis, at most 1.
  fit: vec2f,
  // Reciprocal of the pre-scale the primary layer was accumulated with.
  primaryUnscale: f32,
  // Reciprocal of the pre-scale the ghost and pattern layers were accumulated with.
  ghostUnscale: f32,
  // Multiplier applied to the ghost and pattern layers before encoding.
  ghostGain: f32,
  // View transform of fsDisplay: 0 clips each channel to [0, 1], 1 rolls highlights off to white (rolloff).
  display: f32,
  // Flare tint of the ghost and pattern layers, per channel.
  tintR: f32,
  tintG: f32,
  tintB: f32,
  pad0: f32,
};

@group(0) @binding(0) var<uniform> params: CompositeParams;
@group(0) @binding(1) var primaryLayer: texture_2d<f32>;
@group(0) @binding(2) var ghostLayer: texture_2d<f32>;
@group(0) @binding(3) var plateLayer: texture_2d<f32>;
@group(0) @binding(4) var patternLayer: texture_2d<f32>;

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

// Full screen triangle with uv over [0, 1], v down.
@vertex
fn vsComposite(@builtin(vertex_index) index: u32) -> VsOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let p = corners[index];
  var out: VsOut;
  out.position = vec4f(p, 0.0, 1.0);
  out.uv = vec2f(0.5 * p.x + 0.5, 0.5 - 0.5 * p.y);
  return out;
}

fn srgbEncode(linear: vec3f) -> vec3f {
  let c = clamp(linear, vec3f(0.0), vec3f(1.0));
  let low = c * 12.92;
  let high = 1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055;
  return select(high, low, c <= vec3f(0.0031308));
}

// Largest channel up to which the highlight rolloff leaves a color unchanged.
const ROLLOFF_SHOULDER: f32 = 0.8;

// Highlight rolloff of the display (display mode 1), on linear Rec. 709.
// A color with a negative channel is first moved toward its luminance (Rec. 709 weights, ITU-R BT.709) until no channel is negative; a color whose luminance is not positive is black.
// A color whose largest channel m is at most ROLLOFF_SHOULDER is otherwise unchanged.
// Above it, m is compressed to s + (1 - s) (1 - exp(-(m - s) / (1 - s))) with s = ROLLOFF_SHOULDER, which approaches 1 with a continuous slope at s, the channel ratios are kept, and the color is mixed toward white of that level by 1 - s / m, so light far over the top goes white as a saturated sensor records it.
fn rolloff(linear: vec3f) -> vec3f {
  var c = linear;
  let lo = min(c.r, min(c.g, c.b));
  if (lo < 0.0) {
    let y = dot(c, vec3f(0.2126, 0.7152, 0.0722));
    if (y <= 0.0) {
      return vec3f(0.0);
    }
    c = mix(c, vec3f(y), -lo / (y - lo));
  }
  let m = max(c.r, max(c.g, c.b));
  if (m <= ROLLOFF_SHOULDER) {
    return c;
  }
  let s = ROLLOFF_SHOULDER;
  let t = s + (1.0 - s) * (1.0 - exp(-(m - s) / (1.0 - s)));
  return mix(c * (t / m), vec3f(t), 1.0 - s / m);
}

// Integer hash of one 32 bit value (lowbias32, Chris Wellons), the source of the display dither.
fn ditherHash(x: u32) -> u32 {
  var h = x;
  h = h ^ (h >> 16u);
  h = h * 0x7feb352du;
  h = h ^ (h >> 15u);
  h = h * 0x846ca68bu;
  h = h ^ (h >> 16u);
  return h;
}

// Adds triangular dither of one 8 bit code value peak to an sRGB encoded color before the target rounds it to 8 bits, so smooth falloffs do not band.
// The noise is fixed per display pixel, the same on the three channels, and has zero mean, so the average level is unchanged.
// It fades out within one code value of 0 and 1, so black and white stay exact.
fn dither8(encoded: vec3f, pixel: vec2f) -> vec3f {
  let p = vec2u(pixel);
  let seed = ditherHash(p.x ^ ditherHash(p.y));
  let a = f32(ditherHash(seed) >> 8u) / 16777216.0;
  let b = f32(ditherHash(seed ^ 0x9e3779b9u) >> 8u) / 16777216.0;
  let amplitude = clamp(min(encoded, vec3f(1.0) - encoded) * 255.0, vec3f(0.0), vec3f(1.0));
  return encoded + (a - b) * amplitude / 255.0;
}

// Bilinear sample of a layer at uv in [0, 1], with texel centers at (i + 0.5) / size and clamp to edge.
fn bilinear(layer: texture_2d<f32>, uv: vec2f) -> vec3f {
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

fn layerSum(uv: vec2f) -> vec3f {
  return bilinear(plateLayer, uv) * params.plateGain
    + bilinear(primaryLayer, uv) * params.primaryUnscale * params.primaryGain
    + (bilinear(ghostLayer, uv) + bilinear(patternLayer, uv)) * vec3f(params.tintR, params.tintG, params.tintB) * params.ghostUnscale * params.ghostGain;
}

// Display output for the canvas.
@fragment
fn fsDisplay(in: VsOut) -> @location(0) vec4f {
  let image = (in.uv - 0.5) / params.fit + 0.5;
  if (any(image < vec2f(0.0)) || any(image > vec2f(1.0))) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }
  var linear = layerSum(image);
  if (params.display > 0.5) {
    linear = rolloff(linear);
  }
  return vec4f(dither8(srgbEncode(linear), in.position.xy), 1.0);
}

// Linear sum for readback, rendered at primary layer resolution.
// The plate and pattern layers have the primary layer's size, so they are read per pixel.
@fragment
fn fsLinear(in: VsOut) -> @location(0) vec4f {
  let p = vec2i(in.position.xy);
  let plate = textureLoad(plateLayer, p, 0).rgb;
  let a = textureLoad(primaryLayer, p, 0).rgb;
  let uv = in.position.xy / vec2f(textureDimensions(primaryLayer));
  // The pattern layer may be smaller than the primary layer too (render.patternScale); at the same size the bilinear read returns the texel itself.
  let b = (bilinear(ghostLayer, uv) + bilinear(patternLayer, uv)) * vec3f(params.tintR, params.tintG, params.tintB);
  return vec4f(plate * params.plateGain + a * params.primaryUnscale * params.primaryGain + b * params.ghostUnscale * params.ghostGain, 1.0);
}

// The host's display transform (plugins/nuke/lensed_link.py bake_view_lut): rows of the matrix from the working space to the space the LUT takes, and its log2 shaper.
struct HostView {
  toLut0: vec4f,
  toLut1: vec4f,
  toLut2: vec4f,
  // Lowest stop of the shaper, its range in stops, and the LUT's points per axis.
  shaper: vec4f,
};

// Group 1 is bound only by the fsDisplayLut pipeline, so the pipelines of the other entry points do not declare it.
@group(1) @binding(0) var<uniform> hostViewParams: HostView;
@group(1) @binding(1) var hostViewLut: texture_3d<f32>;
@group(1) @binding(2) var hostViewSampler: sampler;

// A linear working space color through the host's display transform: into the LUT's space, through the shaper (log2(v) - min) / range clamped to [0, 1], then the LUT sampled trilinearly at its texel centers.
fn hostView(linear: vec3f) -> vec3f {
  let p = hostViewParams;
  let c = vec3f(dot(p.toLut0.xyz, linear), dot(p.toLut1.xyz, linear), dot(p.toLut2.xyz, linear));
  let code = clamp((log2(max(c, vec3f(1e-30))) - p.shaper.x) / p.shaper.y, vec3f(0.0), vec3f(1.0));
  let n = p.shaper.z;
  let uvw = (code * (n - 1.0) + 0.5) / n;
  return textureSampleLevel(hostViewLut, hostViewSampler, uvw, 0.0).rgb;
}

// Display output for the canvas through the host's display transform.
@fragment
fn fsDisplayLut(in: VsOut) -> @location(0) vec4f {
  let image = (in.uv - 0.5) / params.fit + 0.5;
  if (any(image < vec2f(0.0)) || any(image > vec2f(1.0))) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }
  let encoded = clamp(hostView(layerSum(image)), vec3f(0.0), vec3f(1.0));
  return vec4f(dither8(encoded, in.position.xy), 1.0);
}

// Full screen triangle for copying the plate layer into the primary layer, so bloom and halation threshold the sum of the plate and the primary layer.
// Used twice around the sensor stage, once with additive blending and once with reverse-subtract blending, to add the plate in and then remove it again.
@group(0) @binding(0) var mergeSource: texture_2d<f32>;

struct MergeOut {
  @builtin(position) position: vec4f,
};

@vertex
fn vsMerge(@builtin(vertex_index) index: u32) -> MergeOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: MergeOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

@fragment
fn fsMerge(in: MergeOut) -> @location(0) vec4f {
  return textureLoad(mergeSource, vec2i(in.position.xy), 0);
}
