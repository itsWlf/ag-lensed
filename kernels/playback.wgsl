// Copy pass of the per frame playback cache (host/web/play/frameCache.js, host/web/gpu/renderer.js capture and present).
// fsCopy writes one layer texture into a target of the same size, as RGB clamped to plus or minus `params.limit`.
// The target format may differ from the source, so a float32 layer can be stored as float16 and read back.
// `params.limit` is the largest finite float16 value over the copy's gain when the target is rgba16float, since larger values would become infinite.
// The engine's pipelines blend the output additively, with a constant blend factor where a gain is applied, so the same pass both copies and adds scaled layers.

struct CopyParams {
  limit: f32,
  pad0: f32,
  pad1: f32,
  pad2: f32,
};

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: CopyParams;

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
fn fsCopy(in: VsOut) -> @location(0) vec4f {
  let v = textureLoad(source, vec2i(in.position.xy), 0).rgb;
  return vec4f(clamp(v, vec3f(-params.limit), vec3f(params.limit)), 0.0);
}
