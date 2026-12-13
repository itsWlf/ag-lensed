// Diffuse edge and wall scatter (lens.edgeFinish, core/edgescatter.js): one Gaussian splat per scattered sample, over the sample's footprint, additively blended into the glare layer.
// A splat's value at a fragment is its color times the normalized Gaussian of the splat's standard deviation at the fragment's offset from its center, cut to the square of cutSigma standard deviations and divided by its mass there (splatDensity in core/edgescatter.js).

struct Params {
  // Sensor width and height in mm.
  sensorSize: vec2f,
  // Mass of the Gaussian inside the cut square, erf(cutSigma / sqrt(2))^2, and the cut in standard deviations.
  mass: f32,
  cutSigma: f32,
};

// center is the landing point on the sensor in mm, sigma the standard deviation of the footprint in mm (sampleSigmas in core/edgescatter.js), and color the sample's flux times the layer pre-scale.
struct Splat {
  center: vec2f,
  sigma: f32,
  pad: f32,
  color: vec4f,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> splats: array<Splat>;

const SCATTER_PI: f32 = 3.14159265358979;

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) offset: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsSplat(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> VsOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let s = splats[instance];
  let offset = corners[vertexIndex] * (params.cutSigma * s.sigma);
  let p = s.center + offset;
  var out: VsOut;
  // The sensor to pixel mapping col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows gives clip coordinates -2 x / width and -2 y / height, as kernels/glare.wgsl.
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.offset = offset;
  out.instance = instance;
  return out;
}

@fragment
fn fsSplat(in: VsOut) -> @location(0) vec4f {
  let s = splats[in.instance];
  let sigma = s.sigma;
  let cut = params.cutSigma * sigma;
  if (abs(in.offset.x) > cut || abs(in.offset.y) > cut) {
    return vec4f(0.0);
  }
  let r2 = in.offset.x * in.offset.x + in.offset.y * in.offset.y;
  let value = exp(-r2 / (2.0 * sigma * sigma)) / (2.0 * SCATTER_PI * sigma * sigma * params.mass);
  return vec4f(s.color.rgb * value, 0.0);
}
