// Starburst billboards: one textured quad per emitter, additively blended into the ghost layer.
// The texture is the RGB Fraunhofer diffraction pattern of the iris built by core/starburst.js, after Hullin et al. 2011, section 6.
// Fraunhofer model: the far field intensity is the squared magnitude of the aperture's Fourier transform (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.3).
// Each quad is centered on the sensor hit of the emitter's chief ray and spans the texture at its sensor pitch times starburst.size down, and that times `anamorphic` across.
// The far field of the pupil lands at eflX times the angle across and efl times the angle down, so on an anamorphic lens the pattern is squeezed as the image is (starburstAnamorphicRatio in core/starburst.js).
// Texture values are energy per texel, so color holds the emitter's energy over the texel area on the sensor, in pixel value units.
// The pattern fades out inside the emitter's geometric image, and the energy the fade takes is drawn there as the fade's complement, the core fill, so the billboard carries its whole share of the emitter's energy.
// A billboard with a negative coreRadius belongs to an emitter drawn as a wave image (engine/lensed-pack/src/stages/wave.rs): the wave image holds the core and the near diffraction, and the billboard draws the far field of the edges of the emitter's traced pupil (farField), times 1 - K(u)^2, the light the image's smoothed edge leaves out, spread over the traced image's footprint.
// Its words: center the traced image's centroid, coreRadius the negated fade, color the light over the pupil's area, color.w the distance from the pupil plane to the sensor in mm, transform the first edge and the edge count, the traced image's radius, and the pixel pitch, fill zero.
// A field dependent pattern (starburst.fieldDependent) is the pattern of the emitter's field bucket sampled through the billboard's transform, P(f) = P_b(T f) (starburstPlaceTransform in core/starburst.js); the iris pattern has the identity.

struct Params {
  // Sensor width and height in mm.
  sensorSize: vec2f,
  // Texture coordinate of the zero frequency on both axes.
  centerUV: f32,
  // Mip level that matches one target pixel.
  lod: f32,
  // Sensor pitch of a texel across over its pitch down, |eflX / efl|.
  anamorphic: f32,
  pad0: f32,
  pad1: f32,
  pad2: f32,
};

// center is the chief ray hit on the sensor in mm, and halfExtent is half the quad side in mm.
// coreRadius is the radius in mm of the emitter's geometric image, which the primary layer already draws.
// transform is the row major 2 by 2 matrix T (t00, t01, t10, t11) from the pattern's frequency to the texture's.
// fill.rgb is the core fill's value at the center per channel; it falls as exp(-q^2) with q the distance over coreRadius.
// fill.w is the quad's half side over halfExtent, at least 1, so the quad holds the core fill where the core is larger than the texture.
struct Billboard {
  center: vec2f,
  halfExtent: f32,
  coreRadius: f32,
  color: vec4f,
  transform: vec4f,
  fill: vec4f,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> billboards: array<Billboard>;
@group(0) @binding(2) var pattern: texture_2d<f32>;
@group(0) @binding(3) var patternSampler: sampler;
// The edges of the far fields of emitters drawn as wave images (engine/lensed-pack/src/stages/wave.rs far_edges): per edge its outward normal at its middle, its length in mm, and the angle its normal turns along it.
@group(0) @binding(4) var<storage, read> outlines: array<vec4f>;

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) local: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

// 1 - K(u)^2, the share of the far field the wave image's smoothstep edge leaves out, K(u) = 3 (sin u - u cos u) / u^3 its frequency response.
fn farShare(u: f32) -> f32 {
  var k = 1.0 - u * u / 10.0;
  if (u > 0.05) {
    k = 3.0 * (sin(u) - u * cos(u)) / (u * u * u);
  }
  return 1.0 - k * k;
}

// The far field of an emitter drawn as a wave image at the offset p in mm from the traced image's centroid, in the billboard's color (the light over the pupil's area A).
// Far from the core the light that different parts of the pupil's outline diffract interferes in fringes far finer than a pixel, so over a pixel the far field is the sum of each edge's own: an edge of length L sends along its normal +-n a line of strength L lambda d / ((2 pi r)^2 A) across it at the distance r, d the distance from the pupil plane to the sensor (color.w), at 610, 550, and 465 nm.
// An edge whose normal turns by the angle w along it (a piece of a curved edge, stages::wave::far_edges) spreads that line evenly over the directions of its normals, which for a curve of radius rho gives rho lambda d / ((2 pi)^2 r^3 A), the stationary phase limit of a curved edge (Keller, Geometrical Theory of Diffraction, J. Opt. Soc. Am. 52, 1962).
// Across, the line spreads over the traced image's footprint, a disc of radius R (transform.z, at least half the pixel pitch transform.w), with the disc's chord profile 2 sqrt(R^2 - t^2) / (pi R^2) at the offset t, and a fan wider than the disc is even across with edges as wide as the disc; the two mix while the fan is one to two disc diameters wide.
// The footprint also spreads the pattern along r: an edge diffracts from where its rays land, so within a few footprint radii of the centroid the pattern is the 1 / r^2 of a line or the 1 / r^3 of a fan convolved with the disc, which at leading order takes r^2 to r^2 + R^2.
// Each edge takes farShare of the fade (-coreRadius) times r.
fn farField(p: vec2f, b: Billboard) -> vec3f {
  let lambdas = vec3f(6.1e-4, 5.5e-4, 4.65e-4);
  let d = b.color.w;
  let spread = max(b.transform.z, 0.5 * b.transform.w);
  let r = max(length(p), 0.5 * b.transform.w);
  let dir = p / max(length(p), 1e-12);
  let share = farShare(-b.coreRadius * r);
  if (share <= 0.0) {
    return vec3f(0.0);
  }
  let first = u32(b.transform.x);
  let count = u32(b.transform.y);
  var sum = 0.0;
  for (var k = 0u; k < count; k++) {
    let e = outlines[first + k];
    let n = e.xy;
    // The angle from the line's direction, folded to (-pi / 2, pi / 2] since the line runs both ways along the normal.
    var alpha = atan2(n.x * dir.y - n.y * dir.x, dot(n, dir));
    if (alpha > 1.570796327) {
      alpha -= 3.141592654;
    } else if (alpha < -1.570796327) {
      alpha += 3.141592654;
    }
    let across = r * alpha;
    let fan = r * e.w;
    var profile = 0.0;
    let mixing = clamp((fan - 2.0 * spread) / (2.0 * spread), 0.0, 1.0);
    if (mixing < 1.0) {
      let t = r * sin(alpha);
      if (abs(t) < spread) {
        profile += (1.0 - mixing) * 2.0 * sqrt(spread * spread - t * t) / (3.141592654 * spread * spread);
      }
    }
    if (mixing > 0.0) {
      profile += mixing * clamp((0.5 * fan - abs(across)) / spread + 0.5, 0.0, 1.0) / fan;
    }
    sum += e.z * profile;
  }
  // r^2 + R^2 in place of r^2, the fan widths and the profiles taken at r.
  return share * sum * d * lambdas / (39.4784176 * (r * r + b.transform.z * b.transform.z)) * b.color.rgb;
}

@vertex
fn vsStarburst(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> VsOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let b = billboards[instance];
  let c = corners[vertexIndex] * b.fill.w;
  let p = b.center + c * b.halfExtent * vec2f(params.anamorphic, 1.0);
  var out: VsOut;
  // The sensor to pixel mapping col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows gives clip coordinates -2 x / width and -2 y / height.
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.local = c;
  out.instance = instance;
  return out;
}

@fragment
fn fsStarburst(in: VsOut) -> @location(0) vec4f {
  let b = billboards[in.instance];
  // Texel x grows with sensor +x and texel y grows with sensor -y, the layout of core/starburst.js.
  let t = b.transform;
  let f = vec2f(t.x * in.local.x + t.y * in.local.y, t.z * in.local.x + t.w * in.local.y);
  let uv = vec2f(params.centerUV) + 0.5 * vec2f(f.x, -f.y);
  // Past the texture's edge the pattern is 0; the quad reaches there only to hold the core fill.
  var value = textureSampleLevel(pattern, patternSampler, uv, params.lod).rgb;
  if (max(abs(f.x), abs(f.y)) > 1.0) {
    value = vec3f(0.0);
  }
  if (b.coreRadius < 0.0) {
    return vec4f(farField(in.local * b.halfExtent, b), 0.0);
  }
  // Inside the emitter's geometric image the pattern fades out, and the core fill draws the energy the fade takes as the image's blur.
  // The image is an ellipse of the same anamorphic ratio as the quad, so the local coordinate measures it as a circle.
  let q = length(in.local) * b.halfExtent / b.coreRadius;
  let core = exp(-q * q);
  return vec4f(value * b.color.rgb * (1.0 - core) + b.fill.rgb * core, 0.0);
}
