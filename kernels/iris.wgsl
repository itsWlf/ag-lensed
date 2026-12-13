// Iris mask texture rendered from rig.iris.
// The texture covers stop UV [-1, 1] on both axes: texel x grows with u, texel y grows with -v.
// The mask is 1 inside the iris opening and 0 outside, with a one texel antialiased edge.
// The opening is a regular polygon with `blades` sides whose vertices sit at radius `scale`, one vertex at angle `rotation` from +u.
// `roundness` blends the polygon radius toward the circle of radius `scale`.
// `scale` is the iris radius relative to the stop semi diameter, set from iris.fNumber on the CPU.
// The stop rim at radius 1 also bounds the mask, because ghost rays are not clipped at the stop.

struct IrisParams {
  blades: u32,
  rotation: f32,
  roundness: f32,
  scale: f32,
  size: f32,
  pad0: f32,
  pad1: f32,
  pad2: f32,
};

@group(0) @binding(0) var<uniform> iris: IrisParams;
// The level above the one fsIrisMip writes.
@group(0) @binding(1) var irisSrc: texture_2d<f32>;

const PI: f32 = 3.14159265358979;

struct VsOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle.
@vertex
fn vsIris(@builtin(vertex_index) index: u32) -> VsOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VsOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// Radius of the iris edge at polar angle phi, in stop UV units.
fn irisEdgeRadius(phi: f32) -> f32 {
  let s = iris.scale;
  if (iris.blades < 3u) {
    return s;
  }
  let n = f32(iris.blades);
  let sector = 2.0 * PI / n;
  var rel = (phi - iris.rotation) - sector * floor((phi - iris.rotation) / sector);
  rel = rel - 0.5 * sector;
  let polygon = s * cos(PI / n) / cos(rel);
  return mix(polygon, s, clamp(iris.roundness, 0.0, 1.0));
}

@fragment
fn fsIris(in: VsOut) -> @location(0) vec4f {
  let uv = vec2f(in.position.x / iris.size * 2.0 - 1.0, 1.0 - in.position.y / iris.size * 2.0);
  let r = length(uv);
  let phi = atan2(uv.y, uv.x);
  let aa = 2.0 / iris.size;
  let opening = clamp((irisEdgeRadius(phi) - r) / aa + 0.5, 0.0, 1.0);
  let rim = clamp((1.0 - r) / aa + 0.5, 0.0, 1.0);
  return vec4f(min(opening, rim), 0.0, 0.0, 1.0);
}

// One mip level of the iris mask: the 2 by 2 box average of the level above, so the mask at level k is box filtered over 2^k texels.
// A ghost samples the level its iris edge blur asks for (ghost_quads.wgsl irisLodOf); the average keeps the mask's integral, so the ghost keeps its energy.
@fragment
fn fsIrisMip(in: VsOut) -> @location(0) vec4f {
  let p = vec2i(in.position.xy) * 2;
  let s = textureLoad(irisSrc, p, 0).r + textureLoad(irisSrc, p + vec2i(1, 0), 0).r + textureLoad(irisSrc, p + vec2i(0, 1), 0).r + textureLoad(irisSrc, p + vec2i(1, 1), 0).r;
  return vec4f(0.25 * s, 0.0, 0.0, 1.0);
}
