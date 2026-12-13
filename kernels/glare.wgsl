// Veiling glare: one radial halo per emitter, additively blended into the glare layer, and a pass that adds the glare layer and the uniform veil to the ghost layer.
// The halo is the power law kernel of core/glare.js, after Moffat 1969 and Racine 1996, read from a radial texture with logarithmic spacing.
// Each quad is centered on the emitter's halo center on the sensor and spans the kernel's extent in mm.
// Kernel texels are fractions of the emitter's energy per mm^2, so a fragment's value is the halo color times the kernel at its distance from the center.

struct Params {
  // Sensor width and height in mm.
  sensorSize: vec2f,
  // Radius scale of the texel spacing in mm: texel i sits at scaleMm * (exp(i * uMax / (texels - 1)) - 1).
  scaleMm: f32,
  uMax: f32,
  // Radius in mm beyond which the kernel is zero.
  extentMm: f32,
  // Number of kernel texels.
  texels: f32,
  pad: vec2f,
  // Uniform veil in layer units, added once per pixel by the merge pass.
  veil: vec4f,
};

// center is the halo center on the sensor in mm, and color is the emitter energy times glare.gain and the layer pre-scale.
struct Halo {
  center: vec2f,
  pad: vec2f,
  color: vec4f,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> halos: array<Halo>;
@group(0) @binding(2) var kernel: texture_1d<f32>;

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) offset: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsHalo(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> VsOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let h = halos[instance];
  let offset = corners[vertexIndex] * params.extentMm;
  let p = h.center + offset;
  var out: VsOut;
  // The sensor to pixel mapping col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows gives clip coordinates -2 x / width and -2 y / height.
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.offset = offset;
  out.instance = instance;
  return out;
}

// Kernel value at radius r mm, linearly interpolated between texels; mirrors glareKernelAt in core/glare.js.
fn kernelAt(r: f32) -> f32 {
  if (r >= params.extentMm) {
    return 0.0;
  }
  let t = log(1.0 + r / params.scaleMm) / params.uMax * (params.texels - 1.0);
  let i = min(i32(params.texels) - 2, i32(floor(t)));
  let f = t - f32(i);
  let a = textureLoad(kernel, i, 0).r;
  let b = textureLoad(kernel, i + 1, 0).r;
  return mix(a, b, f);
}

@fragment
fn fsHalo(in: VsOut) -> @location(0) vec4f {
  let h = halos[in.instance];
  let value = kernelAt(length(in.offset));
  return vec4f(h.color.rgb * value, 0.0);
}

@group(0) @binding(3) var glareLayer: texture_2d<f32>;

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

// Adds the glare layer and the veil to the target, which has the glare layer's size.
@fragment
fn fsMerge(in: MergeOut) -> @location(0) vec4f {
  let value = textureLoad(glareLayer, vec2i(in.position.xy), 0).rgb;
  return vec4f(value + params.veil.rgb, 0.0);
}
