// Export passes of the renderer (host/web/gpu/renderer.js renderLayers).
// fsAccumulate adds one layer texture to a target of the same size through additive blending.
// packHalf and packFloat write a layer texture as tightly packed RGB, row 0 at the top, into a storage buffer that is copied to a staging buffer for readback.
// Packed RGB is the pixel layout of an EXR layer, so the browser sends the bytes to the sidecar unchanged.

@group(0) @binding(0) var source: texture_2d<f32>;

struct VsOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle.
@vertex
fn vsFull(@builtin(vertex_index) index: u32) -> VsOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VsOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

@fragment
fn fsAccumulate(in: VsOut) -> @location(0) vec4f {
  return vec4f(textureLoad(source, vec2i(in.position.xy), 0).rgb, 0.0);
}

struct PackParams {
  width: u32,
  height: u32,
  // Offset of this layer in the output buffer, in 4 byte words.
  wordOffset: u32,
  pad0: u32,
  // Multiplier applied to every value: the reciprocal of the pre-scale the layer was accumulated with.
  scale: f32,
  pad1: f32,
  pad2: vec2f,
};

// Largest finite float16 value; packHalf clamps to it, since pack2x16float leaves values outside the float16 range indeterminate.
const HALF_MAX = 65504.0;

const WORKGROUP = 64u;

@group(0) @binding(1) var<uniform> pack: PackParams;
@group(0) @binding(2) var<storage, read_write> packed: array<u32>;

// RGB of pixel p in row major order, scaled; pixels past the end read as zero.
fn pixel(p: u32) -> vec3f {
  if (p >= pack.width * pack.height) {
    return vec3f(0.0);
  }
  let xy = vec2i(i32(p % pack.width), i32(p / pack.width));
  return textureLoad(source, xy, 0).rgb * pack.scale;
}

// Linear invocation index over a two dimensional dispatch, so large layers fit within maxComputeWorkgroupsPerDimension.
fn invocation(wg: vec3u, groups: vec3u, local: u32) -> u32 {
  return (wg.y * groups.x + wg.x) * WORKGROUP + local;
}

// Two pixels per invocation: six float16 values in three words.
@compute @workgroup_size(64)
fn packHalf(@builtin(workgroup_id) wg: vec3u, @builtin(num_workgroups) groups: vec3u, @builtin(local_invocation_index) local: u32) {
  let k = invocation(wg, groups, local);
  if (k * 2u >= pack.width * pack.height) {
    return;
  }
  let a = clamp(pixel(k * 2u), vec3f(-HALF_MAX), vec3f(HALF_MAX));
  let b = clamp(pixel(k * 2u + 1u), vec3f(-HALF_MAX), vec3f(HALF_MAX));
  let o = pack.wordOffset + k * 3u;
  packed[o] = pack2x16float(a.xy);
  packed[o + 1u] = pack2x16float(vec2f(a.z, b.x));
  packed[o + 2u] = pack2x16float(b.yz);
}

// One pixel per invocation: three float32 values.
@compute @workgroup_size(64)
fn packFloat(@builtin(workgroup_id) wg: vec3u, @builtin(num_workgroups) groups: vec3u, @builtin(local_invocation_index) local: u32) {
  let k = invocation(wg, groups, local);
  if (k >= pack.width * pack.height) {
    return;
  }
  let v = pixel(k);
  let o = pack.wordOffset + k * 3u;
  packed[o] = bitcast<u32>(v.x);
  packed[o + 1u] = bitcast<u32>(v.y);
  packed[o + 2u] = bitcast<u32>(v.z);
}
