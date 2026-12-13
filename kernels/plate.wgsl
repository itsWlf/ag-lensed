// Draws the plate into the primary layer: as it is, scaled to the sensor, or relensed through the chromatic distort STMaps of kernels/stmap.wgsl.
// The plate is a linear Rec. 709 radiance texture at its own resolution, stretched over the sensor as core/sources.js maps plate pixels to sensor points.
// Plate values are radiance, and a uniform source of radiance L renders as L in focus (host/web/gpu/renderer.js), so plate values are written unchanged.
// A sensor pixel takes the mean of taps by taps bilinear samples spread over its footprint on the plate, so a plate larger than the sensor is averaged rather than point sampled.
// Relensed: for each channel the distort map of its wavelength (red 650 nm, green 550 nm, blue 450 nm, CHROMATIC_LAMBDAS_NM in core/stmap.js) gives the ideal pixel the lensed pixel's chief ray came from, and the plate is sampled there.
// The maps are sampled bilinearly; a pixel with an invalid map value among its four taps is black, and so is a sample outside the plate.
// Vignetting is not applied by the warp.

struct PlateParams {
  // Sensor columns and rows of the target.
  sensorSize: vec2f,
  // Plate width and height in texels.
  plateSize: vec2f,
  // Columns and rows of the distort maps.
  mapSize: vec2f,
  // 0 draws the plate as it is, 1 relensed.
  mode: u32,
  // Footprint samples per axis.
  taps: u32,
  // Map values below this are invalid (INVALID_UV in core/stmap.js plus one half).
  invalidBelow: f32,
  pad0: f32,
  // Plate texels per sensor pixel on each axis, plate size over sensor size, divided on the CPU so a plate of the sensor's size gives exactly 1.
  footprint: vec2f,
};

@group(0) @binding(0) var<uniform> plateParams: PlateParams;
@group(0) @binding(1) var plateTexture: texture_2d<f32>;
// Red and green distort maps as (u red, v red, u green, v green), Nuke convention with v up.
@group(0) @binding(2) var mapRG: texture_2d<f32>;
// Blue distort map as (u blue, v blue, 0, 0).
@group(0) @binding(3) var mapB: texture_2d<f32>;

struct PlateOut {
  @builtin(position) position: vec4f,
};

// Full screen triangle over the target.
@vertex
fn vsPlate(@builtin(vertex_index) index: u32) -> PlateOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: PlateOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}

// Bilinear sample of the plate at texel position q (texel centers at i + 0.5), clamp to edge inside the plate and 0 outside it.
fn plateBilinear(q: vec2f) -> vec3f {
  let size = plateParams.plateSize;
  if (any(q < vec2f(0.0)) || any(q > size)) {
    return vec3f(0.0);
  }
  let t = q - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = vec2i(size) - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(plateTexture, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(plateTexture, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(plateTexture, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(plateTexture, vec2i(i1.x, i1.y), 0).rgb;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Mean of the plate over the footprint of one sensor pixel centered at plate texel position center (texel centers at i + 0.5).
fn plateFootprint(center: vec2f) -> vec3f {
  let footprint = plateParams.footprint;
  let n = plateParams.taps;
  var sum = vec3f(0.0);
  for (var j = 0u; j < n; j++) {
    for (var i = 0u; i < n; i++) {
      let offset = (vec2f(f32(i), f32(j)) + 0.5) / f32(n) - 0.5;
      sum += plateBilinear(center + offset * footprint);
    }
  }
  return sum / f32(n * n);
}

// Bilinear sample of a map at sensor uv; w is 0 when any tap is invalid.
fn mapBilinear(map: texture_2d<f32>, uv: vec2f) -> vec4f {
  let size = vec2i(textureDimensions(map));
  let t = uv * plateParams.mapSize - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(map, vec2i(i0.x, i0.y), 0);
  let b = textureLoad(map, vec2i(i1.x, i0.y), 0);
  let c = textureLoad(map, vec2i(i0.x, i1.y), 0);
  let d = textureLoad(map, vec2i(i1.x, i1.y), 0);
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Smallest u of a map texel: both u values for the red and green map, u for the blue map, whose third component is 0.
fn mapLowest(v: vec4f, both: bool) -> f32 {
  return select(v.x, min(v.x, v.z), both);
}

// True when a map tap holds INVALID_UV.
fn mapInvalid(map: texture_2d<f32>, uv: vec2f, both: bool) -> bool {
  let size = vec2i(textureDimensions(map));
  let t = uv * plateParams.mapSize - 0.5;
  let base = floor(t);
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let lowest = min(
    min(mapLowest(textureLoad(map, vec2i(i0.x, i0.y), 0), both), mapLowest(textureLoad(map, vec2i(i1.x, i0.y), 0), both)),
    min(mapLowest(textureLoad(map, vec2i(i0.x, i1.y), 0), both), mapLowest(textureLoad(map, vec2i(i1.x, i1.y), 0), both)),
  );
  return lowest < plateParams.invalidBelow;
}

@fragment
fn fsPlate(in: PlateOut) -> @location(0) vec4f {
  if (plateParams.mode == 0u) {
    // The pixel center times texels per pixel: exact when the plate is the sensor's size or a whole multiple of it, so such a pixel reads its own texels and nothing of their neighbors.
    return vec4f(plateFootprint(in.position.xy * plateParams.footprint), 0.0);
  }
  let uv = in.position.xy / plateParams.sensorSize;
  if (mapInvalid(mapRG, uv, true) || mapInvalid(mapB, uv, false)) {
    return vec4f(0.0);
  }
  let rg = mapBilinear(mapRG, uv);
  let b = mapBilinear(mapB, uv);
  // Map v is 0 at the bottom; plate uv has row 0 at the top.
  let size = plateParams.plateSize;
  let red = plateFootprint(vec2f(rg.x, 1.0 - rg.y) * size).r;
  let green = plateFootprint(vec2f(rg.z, 1.0 - rg.w) * size).g;
  let blue = plateFootprint(vec2f(b.x, 1.0 - b.y) * size).b;
  return vec4f(red, green, blue, 0.0);
}
