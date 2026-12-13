// Wave images: one textured quad per emitter, additively blended into the primary layer.
// Each texture is the emitter's image as the diffraction pattern of a pupil built from rays traced through the prescription (lensed_core::wave), in sensor irradiance over the irradiance entering the lens.
// A quad covers its image's frame on the sensor, and color holds the emitter's radiance and solid angle in pixel value units over the scale the texels were stored at.

struct Params {
  // Sensor width and height in mm.
  sensorSize: vec2f,
  pad0: f32,
  pad1: f32,
};

// center is the middle of the image's frame on the sensor in mm, halfExtent is half the frame's side in mm, and size the image's side in pixels.
struct Quad {
  center: vec2f,
  halfExtent: f32,
  size: f32,
  color: vec4f,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> quads: array<Quad>;
// The quad's image: size * size * 3 values, row 0 at +y and column 0 at -x (kernels/wave_render.wgsl).
@group(0) @binding(2) var<storage, read> image: array<f32>;

fn texel(i: i32, j: i32, n: i32) -> vec3f {
  let q = u32(clamp(j, 0, n - 1) * n + clamp(i, 0, n - 1)) * 3u;
  return vec3f(image[q], image[q + 1u], image[q + 2u]);
}

struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) local: vec2f,
  @location(1) @interpolate(flat) instance: u32,
};

@vertex
fn vsWave(@builtin(vertex_index) vertexIndex: u32, @builtin(instance_index) instance: u32) -> VsOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let q = quads[instance];
  let c = corners[vertexIndex];
  let p = q.center + c * q.halfExtent;
  var out: VsOut;
  // The sensor to pixel mapping col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows gives clip coordinates -2 x / width and -2 y / height.
  out.position = vec4f(-2.0 * p / params.sensorSize, 0.0, 1.0);
  out.local = c;
  out.instance = instance;
  return out;
}

@fragment
fn fsWave(in: VsOut) -> @location(0) vec4f {
  let q = quads[in.instance];
  // Texel x grows with sensor +x and texel y grows with sensor -y; the image is read between its pixel centers, held at its edge pixels beyond them.
  let n = i32(q.size);
  let p = vec2f(0.5 + 0.5 * in.local.x, 0.5 - 0.5 * in.local.y) * q.size - 0.5;
  let p0 = floor(p);
  let t = p - p0;
  let i = i32(p0.x);
  let j = i32(p0.y);
  let value = mix(mix(texel(i, j, n), texel(i + 1, j, n), t.x), mix(texel(i, j + 1, n), texel(i + 1, j + 1, n), t.x), t.y);
  return vec4f(value * q.color.rgb, 0.0);
}
