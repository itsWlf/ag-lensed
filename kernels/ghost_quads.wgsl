// Ghost quad meshes, after Hullin et al. 2011 section 5.
// vertexDensity computes, per grid vertex, the inverse of the mean sensor area of its live neighbor cells.
// cullCells compacts the live cells of a chunk into a list and counts them into the instance count of the draw indirect arguments.
// The vertex stage draws each listed cell as one instance of a four vertex triangle strip, built from the grid written by ghost_grid.wgsl.
// Intensity at a vertex is the mesh color times that vertex density, interpolated across the cell as in Hullin 2011, where the mesh color already holds radiance, solid angle, and pupil cell area.
// Densities are capped at one over the mesh footprint.
// The fragment stage cuts semi diameter vignetting with the interpolated relative radius and applies the iris mask at the interpolated stop UV.
//
// Source footprint.
// To first order the image of an extended source through a path is the point source image convolved with the source's radiance distribution mapped through the path's local Jacobian of sensor position with respect to source direction.
// A source whose primary image radius efl tan a is at most one sensor pixel (SourceKernel.kind KIND_POINT) keeps the point footprint: the mesh footprint is the larger of one layer pixel and that image, and a cell narrower than the footprint side is drawn as a tent splat along its long axis, which keeps its energy and bounds its peak.
// Any other source has a kernel in kernel coordinates: the unit disc for a uniform disc of angular radius a (KIND_DISC), or the source's own plate texels for an emitter extracted from the loaded plate (KIND_PLATE).
// ghost_grid.wgsl writes, per vertex, the map C from kernel coordinates to sensor offsets, from two tilted traces; a cell uses the mean of its corners' maps.
// A cell wider than twice the kernel image's reach across every edge is drawn as is (MODE_CELL), grown by that reach, with each edge weighted by the fraction of the kernel image on its inner side, so neighboring cells still sum to the cell values and the outer edges of the mesh are blurred by the kernel.
// Any other cell is drawn as its rectangle convolved with the kernel image (MODE_SPLAT): the fragment maps its offset from the cell through the inverse of C into kernel coordinates and box filters the kernel over the cell's rectangle there.
// For the disc that box filter is the exact overlap of the disc and the rectangle; for the plate it is a grid of taps, each a bilinear read of the source's own texels (inside its bounding box and at or above the extraction threshold).
// Either way each cell keeps its energy, so the source's energy is unchanged, and the image shows the source where the path is near focus and the pupil where it is far from it.
// C is floored at half a layer pixel, which keeps the kernel image about a pixel wide or more.
//
// Facet cells.
// A wall path off a wall with waviness (PATH_WAVY) lays its grid out as (gridSize / 2)^2 cells of four unshared corners, 4 entries per cell (ghost_grid.wgsl, facet cells): cellCorners gives a cell's entries for either layout, and the corners of a facet cell take the density of their own cell.
// A facet cell is one sample of the waviness field, so it is drawn as a tent splat over twice its own parallelogram (facetSplat): where neighboring facets agree the tents sum to one, the bilinear reconstruction a shared mesh would give, and where they differ the tents overlap and part softly, so the image is a spray of soft streaks rather than hard edged rectangles.
//
// Radiance cap.
// A passive optical system cannot raise radiance (conservation of radiance, the brightness theorem: Born and Wolf, Principles of Optics, 7th ed., section 4.8).
// In pixel value units a uniform source of radiance L renders as L times the path throughput, so no pixel of a path may exceed L times the throughput of the rays that reach it.
// The pupil mesh of an emitter treated as a point folds over itself at caustics, and the folds add, so the drawn sum can exceed that bound where the true image would be smoothed by the source's extent.
// Each vertex carries its cap: mesh.color.w for the direct path, and mesh.color.w times the vertex throughput for a ghost, where mesh.color.w is the largest channel of the emitter radiance times gain, tint, and the specular share of the lens contamination screen (and the layer pre-scale).
// The iris mask carries the screen's specular light only, which is the clean image times that share (Goodman, Statistical Optics, section 8.2), so the cap takes the same share.
// Fragments write their contribution to rgb, which is blended additively, and their cap to alpha, which is blended with max.
// Each path is drawn into a scratch target this way, and resolveCap adds min(rgb, alpha) to the layer.
// Within one path the cap is the largest over the emitters reaching a pixel, which is the bound for overlapping sources too, since every ray carries the radiance of the one direction it came from.
// Different ghost paths are resolved separately, so they add.
// The cost is one clear and one full target resolve pass per drawn path, at the size of the target layer.
// Layers are rgba32float, or rgba16float with a pre-scale (see renderer.js).

// Cell areas, the source maps (floorSingular, inverse2, kernelSupport), and the cell geometry of the extended draw write every product that is added to another value as an fma call, and dot products and lengths with dot2 and length2, as trace.wgsl does (its header), so the native backends and the browser compute the same densities and quads.

// GridParams, ChunkParams, Mesh, and GridVertex must match ghost_grid.wgsl.
// SourceKernel is written per emitter by buildMeshes in host/web/gpu/renderer.js.
// Derivatives of the stop UV (irisLod) are taken after per fragment discards, which every fragment of a 2 by 2 quad still computes.
diagnostic(off, derivative_uniformity);

struct GridParams {
  gridSize: u32,
  cellsPerMesh: u32,
  irisSize: u32,
  markedJacobian: u32,
  entranceZ: f32,
  startZ: f32,
  uvCullRadius: f32,
  irisMaxLod: f32,
  sensorSize: vec2f,
  pixelSize: vec2f,
};

struct ChunkParams {
  meshBase: u32,
  meshCount: u32,
  gridSize: u32,
  cellsPerMesh: u32,
};

struct Mesh {
  emitter: u32,
  path: u32,
  wave: u32,
  footprint: f32,
  color: vec4f,
  grid: vec4f,
};

struct GridVertex {
  pos: vec2f,
  stopUV: u32,
  throughput: f32,
  relRadius: f32,
  alive: u32,
};

// Footprint kernel of one emitter.
// kind: KIND_POINT, KIND_DISC, or KIND_PLATE.
// Plate fields: threshold is the extraction luminance threshold with luma its Rec. 709 weights (core/color.js), invPeak one over the largest channel of the source texels, scale the pinhole mm per kernel unit, center the emitter's pinhole point on the sensor in mm, texel the plate texel size in mm, norm per channel scale^2 over the integral of the source's radiance in mm^2, and box its bounding box in texels, end exclusive.
// kappaLo and kappaHi bound the kernel in kernel coordinates: the unit square for a disc, the bounding box for a plate.
struct SourceKernel {
  kind: u32,
  threshold: f32,
  invPeak: f32,
  scale: f32,
  center: vec2f,
  kappaLo: vec2f,
  kappaHi: vec2f,
  texel: vec2f,
  norm: vec4f,
  box: vec4f,
  luma: vec4f,
};

@group(0) @binding(0) var<uniform> params: GridParams;
@group(0) @binding(1) var<uniform> chunk: ChunkParams;
@group(0) @binding(2) var<storage, read> gridIn: array<GridVertex>;
@group(0) @binding(3) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(4) var<storage, read_write> cellsOut: array<u32>;
@group(0) @binding(5) var<storage, read_write> drawArgs: array<atomic<u32>, 4>;
@group(0) @binding(6) var<storage, read> cellsIn: array<u32>;
@group(0) @binding(7) var irisTex: texture_2d<f32>;
@group(0) @binding(8) var irisSampler: sampler;
@group(0) @binding(9) var<storage, read_write> densityOut: array<f32>;
@group(0) @binding(10) var<storage, read> densityIn: array<f32>;
@group(0) @binding(11) var scratchIn: texture_2d<f32>;
@group(0) @binding(12) var<storage, read> jacIn: array<vec4f>;
@group(0) @binding(13) var<storage, read> kernels: array<SourceKernel>;
@group(0) @binding(14) var plateTex: texture_2d<f32>;
// Per path encounter range, iris edge blur, and flags, as PathInfo in ghost_grid.wgsl.
struct PathInfo {
  encStart: u32,
  encCount: u32,
  irisBlur: f32,
  flags: u32,
};

// PathInfo.flags: the path reflects off a wall with waviness (lens.walls[n].wavinessRad above 0), laid out as facet cells (ghost_grid.wgsl).
const PATH_WAVY = 1u;

// Mesh.wave bit of a mesh the grid passes and cullCells leave out (MESH_SKIP in ghost_grid.wgsl).
const MESH_SKIP = 0x80000000u;

// Whether a mesh, indexed relative to the chunk, is left out (MESH_SKIP).
fn isSkipped(meshLocal: u32) -> bool {
  return (meshes[chunk.meshBase + meshLocal].wave & MESH_SKIP) != 0u;
}
@group(0) @binding(15) var<storage, read> paths: array<PathInfo>;
// Bound only for markJacobian, at the Jacobian buffer.
@group(0) @binding(16) var<storage, read_write> jacMark: array<vec4f>;

// Mip level of the iris mask a path samples: its edge blur in stop UV over the width of a level 0 texel (2 over the mask's size), as a base 2 logarithm, so the box filter of that level is about the blur wide; 0 for a sharp edge.
// The blur is the Fresnel scale of the stop's image edge on the sensor (ghostIrisBlur in core/ghosts.js), so a ghost far from the plane where the stop images gets a soft edge and one near it stays sharp.
fn irisLodOf(path: u32) -> f32 {
  let blur = paths[path].irisBlur;
  if (blur <= 0.0) {
    return 0.0;
  }
  return clamp(log2(blur * f32(params.irisSize) * 0.5), 0.0, params.irisMaxLod);
}

// The mip level of the iris mask a fragment samples: the larger of the path's edge blur level and the level whose box filter spans this pixel's footprint in the mask (the standard texture level from the stop UV derivatives), so the iris edge is averaged over the pixel's area as a sensor integrates irradiance over a photosite.
// The derivatives are the fine ones: dpdx and dpdy leave fine or coarse to the implementation, and the Vulkan and DirectX 12 backends chose differently, which sampled different mip levels wherever the lens contamination gives the mask detail.
fn irisLod(tc: vec2f, pathLod: f32) -> f32 {
  let footprint = max(length(dpdxFine(tc)), length(dpdyFine(tc))) * f32(params.irisSize);
  return clamp(max(log2(max(footprint, 1e-6)), pathLod), 0.0, params.irisMaxLod);
}

// Whether a mesh's path is laid out as facet cells (PATH_WAVY).
fn isFacet(meshLocal: u32) -> bool {
  return (paths[meshes[chunk.meshBase + meshLocal].path].flags & PATH_WAVY) != 0u;
}

// Cells per side of a mesh's layout: gridSize - 1 of shared vertices, gridSize / 2 of facet cells.
fn cellsPerSide(facet: bool) -> u32 {
  let g = chunk.gridSize;
  return select(g - 1u, g / 2u, facet);
}

// The grid entries of a cell's corners 0 to 3, for a mesh indexed relative to the chunk: (i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1).
fn cellCorners(meshLocal: u32, cell: u32) -> vec4u {
  let g = chunk.gridSize;
  if (isFacet(meshLocal)) {
    let b = meshLocal * g * g + 4u * cell;
    return vec4u(b, b + 1u, b + 2u, b + 3u);
  }
  let cg = g - 1u;
  let b = meshLocal * g * g + (cell / cg) * g + (cell % cg);
  return vec4u(b, b + 1u, b + g, b + g + 1u);
}

fn cross2(a: vec2f, b: vec2f) -> f32 {
  return fma(a.x, b.y, -(a.y * b.x));
}

fn dot2(a: vec2f, b: vec2f) -> f32 {
  return fma(a.x, b.x, a.y * b.y);
}

fn length2(a: vec2f) -> f32 {
  return sqrt(dot2(a, a));
}

// The product of a 2 by 2 matrix and a vector, m[0] v.x + m[1] v.y.
fn mulMat2(m: mat2x2f, v: vec2f) -> vec2f {
  return fma(m[0], vec2f(v.x), m[1] * v.y);
}

// The float16 value in the low 16 bits of h, decoded with integer operations, which is exact for every float16 value.
// unpack2x16float is not used: on the NVIDIA Vulkan driver it returns wrong high halves in vsQuadExtended, so in focus disc cells sample the iris mask at a wrong stop UV.
fn halfToFloat(h: u32) -> f32 {
  let sign = (h & 0x8000u) << 16u;
  let e = (h >> 10u) & 0x1fu;
  let m = h & 0x3ffu;
  if (e == 0u) {
    // Zero and subnormals: m times 2^-24, exact in float32.
    return bitcast<f32>(sign | bitcast<u32>(f32(m) * 5.9604644775390625e-8));
  }
  if (e == 31u) {
    return bitcast<f32>(sign | 0x7f800000u | (m << 13u));
  }
  return bitcast<f32>(sign | ((e + 112u) << 23u) | (m << 13u));
}

// A grid vertex's stop UV, written by halfBits of ghost_grid.wgsl, u in the low 16 bits.
fn unpackStopUV(w: u32) -> vec2f {
  return vec2f(halfToFloat(w & 0xffffu), halfToFloat(w >> 16u));
}

// Sensor area of the cell with corner entries c, or -1 when a corner is dead.
fn cellArea(c: vec4u) -> f32 {
  let v00 = gridIn[c.x];
  let v10 = gridIn[c.y];
  let v01 = gridIn[c.z];
  let v11 = gridIn[c.w];
  if (v00.alive == 0u || v10.alive == 0u || v01.alive == 0u || v11.alive == 0u) {
    return -1.0;
  }
  return 0.5 * abs(cross2(v11.pos - v00.pos, v01.pos - v10.pos));
}

@compute @workgroup_size(64)
fn vertexDensity(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) wid: vec3u) {
  let g = chunk.gridSize;
  let vertexIndex = gid.x;
  let meshLocal = wid.y;
  if (vertexIndex >= g * g || meshLocal >= chunk.meshCount || isSkipped(meshLocal)) {
    return;
  }
  let meshBase = meshLocal * g * g;
  var sum = 0.0;
  var count = 0.0;
  if (isFacet(meshLocal)) {
    // A facet cell's corner takes its own cell's area.
    let cell = vertexIndex / 4u;
    let cg = g / 2u;
    if (cell < cg * cg) {
      let a = cellArea(cellCorners(meshLocal, cell));
      if (a >= 0.0) {
        sum += a;
        count += 1.0;
      }
    }
  } else {
    let i = vertexIndex % g;
    let j = vertexIndex / g;
    for (var dj = 0u; dj < 2u; dj++) {
      for (var di = 0u; di < 2u; di++) {
        // Neighbor cell with first corner (i - di, j - dj).
        if (i < di || j < dj || i - di >= g - 1u || j - dj >= g - 1u) {
          continue;
        }
        let a = cellArea(cellCorners(meshLocal, (j - dj) * (g - 1u) + (i - di)));
        if (a >= 0.0) {
          sum += a;
          count += 1.0;
        }
      }
    }
  }
  let footprint = meshes[chunk.meshBase + meshLocal].footprint;
  var density = 0.0;
  if (count > 0.0) {
    density = 1.0 / max(sum / count, footprint);
  }
  densityOut[meshBase + vertexIndex] = density;
}

// Whether a facet cell is drawn: all four corners alive (a cell with a dead corner has no shape, and drawn at the floor's size such cells were dots along the edge of the live region), one of them inside its semi diameters with throughput and its stop UV within the iris cull radius, and the cell near the sensor.
fn facetLive(meshLocal: u32, c: vec4u) -> bool {
  let halfSensor = 0.5 * params.sensorSize;
  let footprint = meshes[chunk.meshBase + meshLocal].footprint;
  var passes = false;
  var near = false;
  for (var k = 0u; k < 4u; k++) {
    let v = gridIn[c[k]];
    if (v.alive == 0u) {
      return false;
    }
    if (v.relRadius <= 1.0 && v.throughput > 0.0 && length(unpackStopUV(v.stopUV)) <= params.uvCullRadius) {
      passes = true;
    }
    if (all(abs(v.pos) <= halfSensor * 2.0 + vec2f(sqrt(footprint)))) {
      near = true;
    }
  }
  return passes && near;
}

// Whether a cell of shared vertices with corner entries c passes the tests of cellLive that come before the source Jacobian: four live corners, not wholly outside the semi diameters, some throughput, and a stop UV box that reaches the iris.
fn cellReachesIris(c: vec4u) -> bool {
  let v00 = gridIn[c.x];
  let v10 = gridIn[c.y];
  let v01 = gridIn[c.z];
  let v11 = gridIn[c.w];
  if (v00.alive == 0u || v10.alive == 0u || v01.alive == 0u || v11.alive == 0u) {
    return false;
  }
  // Linear interpolation of values all above 1 stays above 1, so the whole cell is vignetted.
  if (min(min(v00.relRadius, v10.relRadius), min(v01.relRadius, v11.relRadius)) > 1.0) {
    return false;
  }
  if (max(max(v00.throughput, v10.throughput), max(v01.throughput, v11.throughput)) <= 0.0) {
    return false;
  }
  // The cell's stop UV box must reach the iris.
  let u00 = unpackStopUV(v00.stopUV);
  let u10 = unpackStopUV(v10.stopUV);
  let u01 = unpackStopUV(v01.stopUV);
  let u11 = unpackStopUV(v11.stopUV);
  let uvLo = min(min(u00, u10), min(u01, u11));
  let uvHi = max(max(u00, u10), max(u01, u11));
  let nearest = clamp(vec2f(0.0), uvLo, uvHi);
  return length(nearest) <= params.uvCullRadius;
}

fn cellLive(meshLocal: u32, cell: u32) -> bool {
  let c = cellCorners(meshLocal, cell);
  if (isFacet(meshLocal)) {
    return facetLive(meshLocal, c);
  }
  if (!cellReachesIris(c)) {
    return false;
  }
  let v00 = gridIn[c.x];
  let v10 = gridIn[c.y];
  let v01 = gridIn[c.z];
  let v11 = gridIn[c.w];
  // The cell's sensor box, grown by the footprint or by the reach of an extended source's kernel image, must reach the sensor.
  let mesh = meshes[chunk.meshBase + meshLocal];
  var grow = sqrt(mesh.footprint);
  let kernel = kernels[mesh.emitter];
  if (kernel.kind != KIND_POINT) {
    let jac = cellJacobian(c);
    let k = max(abs(kernel.kappaLo), abs(kernel.kappaHi));
    grow = max(grow, length(jac[0]) * k.x + length(jac[1]) * k.y);
  }
  let pLo = min(min(v00.pos, v10.pos), min(v01.pos, v11.pos)) - vec2f(grow);
  let pHi = max(max(v00.pos, v10.pos), max(v01.pos, v11.pos)) + vec2f(grow);
  let halfSensor = 0.5 * params.sensorSize;
  if (any(pHi < -halfSensor) || any(pLo > halfSensor)) {
    return false;
  }
  return true;
}

// Marks the grid vertices whose source Jacobian cullCells or a draw may read, for buildJacobian when GridParams.markedJacobian is 1: x is 1 at a corner of a cell that reaches the iris (cellReachesIris) and 0 elsewhere.
// cullCells reads the Jacobian only at the corners of such a cell, and a draw only at the corners of a cell cullCells kept.
// Every vertex of a facet cell layout is marked.
@compute @workgroup_size(64)
fn markJacobian(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) wid: vec3u) {
  let g = chunk.gridSize;
  let vertexIndex = gid.x;
  let meshLocal = wid.y;
  if (vertexIndex >= g * g || meshLocal >= chunk.meshCount) {
    return;
  }
  var marked = isFacet(meshLocal) && !isSkipped(meshLocal);
  if (!marked && !isSkipped(meshLocal)) {
    let i = vertexIndex % g;
    let j = vertexIndex / g;
    for (var dj = 0u; dj < 2u; dj++) {
      for (var di = 0u; di < 2u; di++) {
        // Neighbor cell with first corner (i - di, j - dj).
        if (i < di || j < dj || i - di >= g - 1u || j - dj >= g - 1u) {
          continue;
        }
        if (cellReachesIris(cellCorners(meshLocal, (j - dj) * (g - 1u) + (i - di)))) {
          marked = true;
        }
      }
    }
  }
  jacMark[meshLocal * g * g + vertexIndex] = vec4f(select(0.0, 1.0, marked), 0.0, 0.0, 0.0);
}

var<workgroup> groupCount: atomic<u32>;
var<workgroup> groupBase: u32;

@compute @workgroup_size(64)
fn cullCells(@builtin(local_invocation_index) lid: u32,
             @builtin(global_invocation_id) gid: vec3u,
             @builtin(workgroup_id) wid: vec3u) {
  let cell = gid.x;
  let meshLocal = wid.y;
  var live = false;
  if (meshLocal < chunk.meshCount) {
    let cg = cellsPerSide(isFacet(meshLocal));
    if (cell < cg * cg && !isSkipped(meshLocal)) {
      live = cellLive(meshLocal, cell);
    }
  }
  var slot = 0u;
  if (live) {
    slot = atomicAdd(&groupCount, 1u);
  }
  workgroupBarrier();
  if (lid == 0u) {
    let n = atomicLoad(&groupCount);
    if (n > 0u) {
      groupBase = atomicAdd(&drawArgs[1], n);
    }
  }
  let base = workgroupUniformLoad(&groupBase);
  if (live) {
    cellsOut[base + slot] = meshLocal * chunk.cellsPerMesh + cell;
  }
}

// Bound only for listLiveMeshes: the chunk's indirect arguments, and one word per mesh of the GPU mesh table.
@group(0) @binding(19) var<storage, read> liveArgs: array<u32, 4>;
@group(0) @binding(20) var<storage, read_write> liveOut: array<u32>;

// Writes 1 into liveOut at every mesh of the chunk that cullCells listed a cell of, for the native engine's record of meshes that list none (trace.rs DeadMeshes).
// A fixed number of invocations per chunk steps through the chunk's cell list.
@compute @workgroup_size(64)
fn listLiveMeshes(@builtin(global_invocation_id) gid: vec3u, @builtin(num_workgroups) groups: vec3u) {
  let n = liveArgs[1];
  let stride = groups.x * 64u;
  for (var i = gid.x; i < n; i += stride) {
    liveOut[chunk.meshBase + cellsIn[i] / chunk.cellsPerMesh] = 1u;
  }
}

// The tent splat of a facet cell (the header): corner `corner` of the parallelogram twice the cell's, centered on the cell, with the cell's mean attributes.
// A tent over the parallelogram of half extents mi and mj integrates to |cross(mi, mj)|, the cell's area, so the splat carries the cell's energy.
// A cell is drawn only with all four corners alive (facetLive); the live count is kept for the mean so a dead corner never enters it.
// The splat's axes are the live corners' long axis and its perpendicular, with half extents the corners' spread along each, so a cell folded within one facet, a caustic of the facet, keeps its length along the caustic and the cells of one caustic line chain into a continuous strand (as squares they beaded into dots).
// Each half extent is at least the footprint side (one layer pixel) and, for an extended emitter, the radius of the source's image through the path at this cell (the square root of the largest determinant of the live corners' source maps, the kernel image of a unit disc): no reflection of an extended source is sharper than the source, and a splat thinner than a pixel is rasterized only where a pixel center falls inside it, so a sliver along a caustic drew as a row of dots.
// The intensity is set after the floors, so a widened cell keeps its energy.
fn facetSplat(v: array<GridVertex, 4>, mesh: Mesh, corner: u32, c: vec4u, extended: bool) -> VsOut {
  var live = 0.0;
  var center = vec2f(0.0);
  var stopUV = vec2f(0.0);
  var throughput = 0.0;
  var relRadius = 0.0;
  // The least half extent along either axis: the footprint side (one layer pixel), or the radius of the source's image through the path at a corner.
  // A splat thinner than a pixel is rasterized only where a pixel center falls inside it, which draws a sliver along a strand as a row of dots.
  var minHalf = sqrt(mesh.footprint);
  for (var k = 0u; k < 4u; k++) {
    if (v[k].alive == 0u) {
      continue;
    }
    live += 1.0;
    center += v[k].pos;
    stopUV += unpackStopUV(v[k].stopUV);
    throughput += v[k].throughput;
    relRadius += v[k].relRadius;
    if (extended) {
      minHalf = max(minHalf, sqrt(abs(determinant(vertexJacobian(c[k])))));
    }
  }
  center = center / live;
  // The long axis of the live corners: the longer midline when all four live, else the longest offset from the center.
  var m = vec2f(0.0);
  if (live == 4.0) {
    let mi = 0.5 * ((v[1].pos + v[3].pos) - (v[0].pos + v[2].pos));
    let mj = 0.5 * ((v[2].pos + v[3].pos) - (v[0].pos + v[1].pos));
    m = select(mj, mi, dot(mi, mi) >= dot(mj, mj));
  } else {
    for (var k = 0u; k < 4u; k++) {
      if (v[k].alive != 0u && dot(v[k].pos - center, v[k].pos - center) > dot(m, m)) {
        m = v[k].pos - center;
      }
    }
  }
  let ml = length(m);
  let u = select(vec2f(1.0, 0.0), m / ml, ml > 0.0);
  let w = vec2f(-u.y, u.x);
  var halfU = 0.0;
  var halfW = 0.0;
  for (var k = 0u; k < 4u; k++) {
    if (v[k].alive != 0u) {
      let d = v[k].pos - center;
      halfU = max(halfU, abs(dot(d, u)));
      halfW = max(halfW, abs(dot(d, w)));
    }
  }
  // The tent over half extents mi and mj integrates to |cross(mi, mj)|, halfU times halfW.
  halfU = max(halfU, minHalf);
  halfW = max(halfW, minHalf);
  let mi = u * halfU;
  let mj = w * halfW;
  let area = halfU * halfW;
  var square = array<vec2f, 4>(vec2f(1.0, -1.0), vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0));
  let sq = square[corner];
  let pos = center + sq.x * mi + sq.y * mj;
  var out: VsOut;
  out.tent = sq;
  // A facet cell spans 2 by 2 cells of the shared layout, whose energy mesh.color holds, so four live corners carry four cells' energy.
  out.intensity = mesh.color.rgb * (live / area);
  out.stopUV = stopUV / live;
  out.throughput = throughput / live;
  out.relRadius = relRadius / live;
  out.cap = mesh.color.w * select(out.throughput, 1.0, mesh.path == 0u);
  out.irisLod = irisLodOf(mesh.path);
  out.position = vec4f(-2.0 * pos.x / params.sensorSize.x, -2.0 * pos.y / params.sensorSize.y, 0.0, 1.0);
  return out;
}

// The point footprint of one strip vertex.
fn pointVertex(corner: u32, instance: u32) -> VsOut {
  let g = chunk.gridSize;
  let cellRef = cellsIn[instance];
  let meshLocal = cellRef / chunk.cellsPerMesh;
  let cell = cellRef % chunk.cellsPerMesh;
  let c = cellCorners(meshLocal, cell);
  var v = array<GridVertex, 4>(gridIn[c.x], gridIn[c.y], gridIn[c.z], gridIn[c.w]);
  let mesh = meshes[chunk.meshBase + meshLocal];
  if (isFacet(meshLocal)) {
    return facetSplat(v, mesh, corner, c, kernels[mesh.emitter].kind != KIND_POINT);
  }

  // Corner order 0 = (i, j), 1 = (i + 1, j), 2 = (i, j + 1), 3 = (i + 1, j + 1).
  // The strip visits corners 1, 0, 3, 2, which gives triangles (1, 0, 3) and (0, 3, 2), split along the 0 to 3 diagonal.
  var order = array<u32, 4>(1u, 0u, 3u, 2u);
  let area = 0.5 * abs(cross2(v[3].pos - v[0].pos, v[2].pos - v[1].pos));

  // Long axis of the cell: the longer of its two midline vectors.
  let mi = 0.5 * ((v[1].pos + v[3].pos) - (v[0].pos + v[2].pos));
  let mj = 0.5 * ((v[2].pos + v[3].pos) - (v[0].pos + v[1].pos));
  let alongI = dot(mi, mi) >= dot(mj, mj);
  let m = select(mj, mi, alongI);
  let ml = length(m);
  let u = select(vec2f(1.0, 0.0), m / ml, ml > 0.0);
  let w = vec2f(-u.y, u.x);
  let center = 0.25 * (v[0].pos + v[1].pos + v[2].pos + v[3].pos);
  var uLo = 0.0;
  var uHi = 0.0;
  var wLo = 0.0;
  var wHi = 0.0;
  for (var k = 0u; k < 4u; k++) {
    let d = v[k].pos - center;
    uLo = min(uLo, dot(d, u));
    uHi = max(uHi, dot(d, u));
    wLo = min(wLo, dot(d, w));
    wHi = max(wHi, dot(d, w));
  }
  let side = sqrt(mesh.footprint);
  let width = area / max(uHi - uLo, 1e-30);

  var out: VsOut;
  out.tent = vec2f(0.0);
  var pos: vec2f;
  if (area >= mesh.footprint && width >= side) {
    let cv = v[order[corner]];
    pos = cv.pos;
    out.stopUV = unpackStopUV(cv.stopUV);
    out.throughput = cv.throughput;
    out.relRadius = cv.relRadius;
    out.intensity = mesh.color.rgb * densityIn[c[order[corner]]];
  } else {
    // A cell narrower than the footprint side is drawn as a rectangle along its long axis.
    // Along an axis where the cell spans at least the footprint side the profile is a box over the cell's extent.
    // Along an axis where it spans less, the profile is a tent of half width equal to the footprint side, so neighboring splats sum smoothly.
    // Both profiles integrate to max(extent, side), so dividing by their product keeps the cell's energy.
    var square = array<vec2f, 4>(vec2f(1.0, -1.0), vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0));
    let sq = square[corner];
    let tentU = uHi - uLo < side;
    let tentW = wHi - wLo < side;
    let lenU = max(uHi - uLo, side);
    let lenW = max(wHi - wLo, side);
    let drawU = select(lenU, 2.0 * side, tentU);
    let drawW = select(lenW, 2.0 * side, tentW);
    pos = center + u * (0.5 * (uLo + uHi) + 0.5 * sq.x * drawU) + w * (0.5 * (wLo + wHi) + 0.5 * sq.y * drawW);
    out.tent = vec2f(select(0.0, sq.x, tentU), select(0.0, sq.y, tentW));
    // Attributes run along the long axis from the cell's low edge to its high edge.
    let lo0 = v[0];
    let lo1 = v[select(1u, 2u, alongI)];
    let hi0 = v[select(2u, 1u, alongI)];
    let hi1 = v[3];
    let t = 0.5 * (sq.x + 1.0);
    let uvLo = 0.5 * (unpackStopUV(lo0.stopUV) + unpackStopUV(lo1.stopUV));
    let uvHi = 0.5 * (unpackStopUV(hi0.stopUV) + unpackStopUV(hi1.stopUV));
    out.stopUV = mix(uvLo, uvHi, t);
    out.throughput = mix(0.5 * (lo0.throughput + lo1.throughput), 0.5 * (hi0.throughput + hi1.throughput), t);
    out.relRadius = mix(0.5 * (lo0.relRadius + lo1.relRadius), 0.5 * (hi0.relRadius + hi1.relRadius), t);
    out.intensity = mesh.color.rgb / (lenU * lenW);
  }
  // The direct path's cap is the emitter radiance; a ghost's is that times the path throughput at this vertex.
  out.cap = mesh.color.w * select(out.throughput, 1.0, mesh.path == 0u);
  out.irisLod = irisLodOf(mesh.path);
  // Sensor to clip space: the image is inverted on the sensor, so both axes flip (see "Sensor to pixel" in the architecture doc).
  out.position = vec4f(-2.0 * pos.x / params.sensorSize.x, -2.0 * pos.y / params.sensorSize.y, 0.0, 1.0);
  return out;
}

// Point sources only: the pipeline drawn for chunks without an extended emitter, so their cost is that of the point footprint alone.
@vertex
fn vsQuad(@builtin(vertex_index) corner: u32, @builtin(instance_index) instance: u32) -> VsOut {
  return pointVertex(corner, instance);
}

@fragment
fn fsQuad(in: VsOut) -> @location(0) vec4f {
  if (in.relRadius > 1.0) {
    discard;
  }
  let tc = vec2f(0.5 + 0.5 * in.stopUV.x, 0.5 - 0.5 * in.stopUV.y);
  let mask = textureSampleLevel(irisTex, irisSampler, tc, irisLod(tc, in.irisLod)).r;
  let tent = (1.0 - abs(in.tent.x)) * (1.0 - abs(in.tent.y));
  let weight = in.throughput * mask * tent;
  // A fragment that adds exactly zero is discarded, which skips its blend.
  if (weight <= 0.0) {
    discard;
  }
  return vec4f(in.intensity * weight, in.cap);
}

// Footprint modes of a drawn cell.
// MODE_POINT is the footprint of a source smaller than a pixel: the cell as is, or a tent splat when it is narrower than the mesh footprint.
// MODE_CELL is a cell of an extended source that is wider than its kernel image: drawn as is, grown by the kernel's reach across each edge, with each edge softened by the fraction of the kernel image inside it.
// MODE_SPLAT is a cell of an extended source narrower than its kernel image: the cell's rectangle convolved with the kernel image.
const MODE_POINT = 0u;
const MODE_CELL = 1u;
const MODE_SPLAT = 2u;

// SourceKernel.kind values.
const KIND_POINT = 0u;
const KIND_DISC = 1u;
const KIND_PLATE = 2u;

const PI = 3.14159265358979;

// Largest number of plate taps per axis when a splat box filters the plate kernel over its cell.
// Above it the taps are spaced more than a plate texel apart and the box filter is approximated by that many taps.
const MAX_TAPS = 6u;

// Point footprint outputs.
struct VsOut {
  @builtin(position) position: vec4f,
  @location(0) intensity: vec3f,
  @location(1) stopUV: vec2f,
  @location(2) throughput: f32,
  @location(3) relRadius: f32,
  // Tent coordinates in [-1, 1] along the splat axes that use a tent profile, 0 elsewhere.
  @location(4) tent: vec2f,
  // Largest value the path may reach here, in layer units.
  @location(5) cap: f32,
  // Mip level of the iris mask the path samples (irisLodOf).
  @location(6) @interpolate(flat) irisLod: f32,
};

// Outputs of the extended pipeline, which draws chunks holding an extended emitter and also draws their point cells.
struct ExtOut {
  @builtin(position) position: vec4f,
  @location(0) intensity: vec3f,
  @location(1) stopUV: vec2f,
  @location(2) throughput: f32,
  @location(3) relRadius: f32,
  // Tent coordinates in [-1, 1] along the splat axes that use a tent profile, 0 elsewhere.
  @location(4) tent: vec2f,
  // Largest value the path may reach here, in layer units.
  @location(5) cap: f32,
  // Footprint mode, emitter index, and 1 for a ghost path.
  @location(6) @interpolate(flat) mode: vec4u,
  // MODE_CELL: signed distance to each of the four cell edges, positive inside, over the kernel image's reach across that edge.
  // MODE_SPLAT: kernel coordinates relative to the cell center in xy, and the fragment's grid coordinates in the cell in zw, 0 to 1 from corner 0 to corner 3.
  @location(7) geo: vec4f,
  // MODE_SPLAT: the cell's parallelogram in kernel coordinates, edges e1 in xy and e2 in zw.
  @location(8) @interpolate(flat) cellBox: vec4f,
  // MODE_SPLAT: stop UV at corners 0 and 1 (uvLow) and 2 and 3 (uvHigh), throughput and relative radius at corners 0 to 3.
  @location(9) @interpolate(flat) uvLow: vec4f,
  @location(10) @interpolate(flat) uvHigh: vec4f,
  @location(12) @interpolate(flat) cornerThroughput: vec4f,
  @location(13) @interpolate(flat) cornerRelRadius: vec4f,
  // MODE_SPLAT: energy normalization in x (one over pi times the parallelogram's area for a disc, 1 / |det C| for a plate kernel), and the plate tap counts per axis in yz.
  @location(11) @interpolate(flat) norm: vec4f,
  // Mip level of the iris mask the path samples (irisLodOf).
  @location(14) @interpolate(flat) irisLod: f32,
};

// Kernel to sensor map at grid vertex i, as columns of a 2 by 2 matrix.
fn vertexJacobian(i: u32) -> mat2x2f {
  let j = jacIn[i];
  return mat2x2f(j.xy, j.zw);
}

// Kernel to sensor map of a cell with corner entries c: the mean of its corners' Jacobian columns, as columns of a 2 by 2 matrix.
fn cellJacobian(c: vec4u) -> mat2x2f {
  let j = 0.25 * (jacIn[c.x] + jacIn[c.y] + jacIn[c.z] + jacIn[c.w]);
  return mat2x2f(j.xy, j.zw);
}

// Lifts the singular values of m to at least r, keeping its singular vectors, so the kernel image is never narrower than r and the map stays invertible.
fn floorSingular(m: mat2x2f, r: f32) -> mat2x2f {
  let a0 = dot2(m[0], m[0]);
  let b0 = dot2(m[0], m[1]);
  let d0 = dot2(m[1], m[1]);
  let s1Raw = sqrt(max(0.0, 0.5 * (a0 + d0) + sqrt(max(0.0, fma(0.25 * (a0 - d0), a0 - d0, b0 * b0)))));
  if (s1Raw <= 0.0) {
    return mat2x2f(vec2f(r, 0.0), vec2f(0.0, r));
  }
  // A map whose larger singular value is below the floor is scaled up to it first.
  let k = max(1.0, r / s1Raw);
  let mm = m * k;
  let a = a0 * k * k;
  let b = b0 * k * k;
  let d = d0 * k * k;
  let mean = 0.5 * (a + d);
  let spread = sqrt(max(0.0, fma(0.25 * (a - d), a - d, b * b)));
  let s1 = sqrt(max(0.0, mean + spread));
  let s2 = sqrt(max(0.0, mean - spread));
  if (s2 >= r) {
    return mm;
  }
  // v2 is the right singular vector of the smaller singular value, an eigenvector of mm^T mm.
  var v2 = vec2f(b, mean - spread - a);
  if (dot2(v2, v2) <= 1e-12 * (a + d) * (a + d)) {
    v2 = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), a <= d);
  }
  v2 = v2 / length2(v2);
  let v1 = vec2f(-v2.y, v2.x);
  let u1 = mulMat2(mm, v1) / s1;
  // With s2 above 0 the left vector follows from mm, which keeps its handedness; near 0 it is the perpendicular of u1.
  var u2 = vec2f(-u1.y, u1.x);
  if (s2 > 1e-4 * s1) {
    u2 = mulMat2(mm, v2) / s2;
  }
  let lift = vec2f(r - s2);
  return mat2x2f(fma(lift, u2 * v2.x, mm[0]), fma(lift, u2 * v2.y, mm[1]));
}

fn inverse2(m: mat2x2f) -> mat2x2f {
  let det = cross2(m[0], m[1]);
  return mat2x2f(vec2f(m[1].y, -m[0].y), vec2f(-m[1].x, m[0].x)) * (1.0 / det);
}

// Lowest and highest projection on unit vector n of the kernel image: an ellipse for a disc kernel, the image of the kernel's box for a plate kernel.
fn kernelSupport(m: mat2x2f, n: vec2f, k: SourceKernel) -> vec2f {
  let g = vec2f(dot2(m[0], n), dot2(m[1], n));
  if (k.kind == KIND_DISC) {
    let l = length2(g);
    return vec2f(-l, l);
  }
  let lo = min(g * k.kappaLo, g * k.kappaHi);
  let hi = max(g * k.kappaLo, g * k.kappaHi);
  return vec2f(lo.x + lo.y, hi.x + hi.y);
}

// Signed area of the intersection of the unit disc with the triangle (0, a, b): the part of segment ab inside the disc adds its triangle, the parts outside add their sectors.
fn discWedge(a: vec2f, b: vec2f) -> f32 {
  let d = b - a;
  let qa = dot(d, d);
  if (qa <= 0.0) {
    return 0.0;
  }
  let qb = dot(a, d);
  let qc = dot(a, a) - 1.0;
  let disc = qb * qb - qa * qc;
  var t1 = 1.0;
  var t2 = 1.0;
  if (disc > 0.0) {
    let r = sqrt(disc);
    t1 = clamp((-qb - r) / qa, 0.0, 1.0);
    t2 = clamp((-qb + r) / qa, 0.0, 1.0);
  }
  let p1 = a + d * t1;
  let p2 = a + d * t2;
  return 0.5 * (atan2(cross2(a, p1), dot(a, p1)) + cross2(p1, p2) + atan2(cross2(p2, b), dot(p2, b)));
}

// Area of the intersection of the unit disc with the parallelogram centered at c with edges e1 and e2.
fn discParallelogram(c: vec2f, e1: vec2f, e2: vec2f) -> f32 {
  let h1 = 0.5 * e1;
  let h2 = 0.5 * e2;
  let p0 = c - h1 - h2;
  let p1 = c + h1 - h2;
  let p2 = c + h1 + h2;
  let p3 = c - h1 + h2;
  let far = max(max(dot(p0, p0), dot(p1, p1)), max(dot(p2, p2), dot(p3, p3)));
  if (far <= 1.0) {
    return abs(cross2(e1, e2));
  }
  // Outside the disc when the parallelogram's bounding box misses it.
  let lo = min(min(p0, p1), min(p2, p3));
  let hi = max(max(p0, p1), max(p2, p3));
  let near = clamp(vec2f(0.0), lo, hi);
  if (dot(near, near) >= 1.0) {
    return 0.0;
  }
  return abs(discWedge(p0, p1) + discWedge(p1, p2) + discWedge(p2, p3) + discWedge(p3, p0));
}

// Fraction of the unit disc on the inner side of a line at signed distance t from its center, positive when the center is inside.
fn halfPlaneFraction(t: f32) -> f32 {
  let c = clamp(t, -1.0, 1.0);
  return 0.5 + fma(c, sqrt(max(0.0, fma(-c, c, 1.0))), asin(c)) / PI;
}




// Plate texel (ix, iy) when it belongs to the source: inside its bounding box and at or above its luminance threshold, otherwise 0.
fn sourceTexel(k: SourceKernel, ix: i32, iy: i32) -> vec3f {
  let p = vec2f(f32(ix), f32(iy));
  if (any(p < k.box.xy) || any(p >= k.box.zw)) {
    return vec3f(0.0);
  }
  let v = textureLoad(plateTex, vec2i(ix, iy), 0).rgb;
  return select(vec3f(0.0), v, dot(v, k.luma.xyz) >= k.threshold);
}

// Source radiance at pinhole sensor point s, bilinear over the source's own texels, so it integrates to the sum of those texels times the texel area.
// The texel position inverts the sensor to pixel convention of core/sources.js: x = (0.5 - col / width) sensor width, y = (row / height - 0.5) sensor height.
fn plateSource(k: SourceKernel, s: vec2f) -> vec3f {
  let dims = vec2f(textureDimensions(plateTex));
  let texel = vec2f((0.5 - s.x / params.sensorSize.x) * dims.x, (s.y / params.sensorSize.y + 0.5) * dims.y) - vec2f(0.5);
  let i0 = floor(texel);
  // When both texel columns or both texel rows of the bilinear read lie outside the source's box, as sourceTexel tests them, the value is 0 and no texel is read.
  if (any(i0 + vec2f(1.0) < k.box.xy) || any(i0 >= k.box.zw)) {
    return vec3f(0.0);
  }
  let f = texel - i0;
  let ix = i32(i0.x);
  let iy = i32(i0.y);
  let top = mix(sourceTexel(k, ix, iy), sourceTexel(k, ix + 1, iy), f.x);
  let bottom = mix(sourceTexel(k, ix, iy + 1), sourceTexel(k, ix + 1, iy + 1), f.x);
  return mix(top, bottom, f.y);
}

// Solves o . n0 = r0 and o . n1 = r1: the corner offset that moves both edges of a corner outward by their reach.
fn cornerOffset(n0: vec2f, n1: vec2f, r0: f32, r1: f32) -> vec2f {
  let det = cross2(n0, n1);
  return vec2f(fma(r0, n1.y, -(r1 * n0.y)), fma(n0.x, r1, -(n1.x * r0))) / det;
}

@vertex
fn vsQuadExtended(@builtin(vertex_index) corner: u32, @builtin(instance_index) instance: u32) -> ExtOut {
  let g = chunk.gridSize;
  let cellRef = cellsIn[instance];
  let meshLocal = cellRef / chunk.cellsPerMesh;
  let cell = cellRef % chunk.cellsPerMesh;
  let c = cellCorners(meshLocal, cell);
  var v = array<GridVertex, 4>(gridIn[c.x], gridIn[c.y], gridIn[c.z], gridIn[c.w]);
  let mesh = meshes[chunk.meshBase + meshLocal];
  let kernel = kernels[mesh.emitter];

  // Corner order 0 = (i, j), 1 = (i + 1, j), 2 = (i, j + 1), 3 = (i + 1, j + 1).
  // The strip visits corners 1, 0, 3, 2, which gives triangles (1, 0, 3) and (0, 3, 2), split along the 0 to 3 diagonal.
  var order = array<u32, 4>(1u, 0u, 3u, 2u);
  let area = 0.5 * abs(cross2(v[3].pos - v[0].pos, v[2].pos - v[1].pos));

  // Long axis of the cell: the longer of its two midline vectors.
  let mi = 0.5 * ((v[1].pos + v[3].pos) - (v[0].pos + v[2].pos));
  let mj = 0.5 * ((v[2].pos + v[3].pos) - (v[0].pos + v[1].pos));
  let alongI = dot2(mi, mi) >= dot2(mj, mj);
  let m = select(mj, mi, alongI);
  let ml = length2(m);
  let u = select(vec2f(1.0, 0.0), m / ml, ml > 0.0);
  let w = vec2f(-u.y, u.x);
  let center = 0.25 * (v[0].pos + v[1].pos + v[2].pos + v[3].pos);
  var uLo = 0.0;
  var uHi = 0.0;
  var wLo = 0.0;
  var wHi = 0.0;
  for (var k = 0u; k < 4u; k++) {
    let d = v[k].pos - center;
    uLo = min(uLo, dot2(d, u));
    uHi = max(uHi, dot2(d, u));
    wLo = min(wLo, dot2(d, w));
    wHi = max(wHi, dot2(d, w));
  }
  let side = sqrt(mesh.footprint);
  let width = area / max(uHi - uLo, 1e-30);
  // Attributes at the low and high edges along the long axis.
  let lo0 = v[0];
  let lo1 = v[select(1u, 2u, alongI)];
  let hi0 = v[select(2u, 1u, alongI)];
  let hi1 = v[3];
  var square = array<vec2f, 4>(vec2f(1.0, -1.0), vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0));
  let sq = square[corner];

  // A facet cell is its tent splat whatever the emitter's kernel: the splat is wider than a source's image through the path.
  let facet = isFacet(meshLocal);

  var out: ExtOut;
  out.irisLod = irisLodOf(mesh.path);
  out.tent = vec2f(0.0);
  out.mode = vec4u(MODE_POINT, mesh.emitter, select(1u, 0u, mesh.path == 0u), 0u);
  out.geo = vec4f(0.0);
  out.cellBox = vec4f(0.0);
  out.uvLow = vec4f(0.0);
  out.uvHigh = vec4f(0.0);
  out.cornerThroughput = vec4f(0.0);
  out.cornerRelRadius = vec4f(0.0);
  out.norm = vec4f(0.0);
  var pos: vec2f;
  // The direct path's cap is the emitter radiance; a ghost's is that times the path throughput.
  out.cap = mesh.color.w;

  if (kernel.kind == KIND_POINT || facet) {
    let p = pointVertex(corner, instance);
    out.position = p.position;
    out.intensity = p.intensity;
    out.stopUV = p.stopUV;
    out.throughput = p.throughput;
    out.relRadius = p.relRadius;
    out.tent = p.tent;
    out.cap = p.cap;
    return out;
  } else {
    // Extended source: the cell convolved with the source kernel mapped through the cell's Jacobian C (kernel coordinates to sensor mm).
    // C is floored at half a layer pixel, so the kernel image is at least about a pixel across and stays invertible.
    let jac = floorSingular(cellJacobian(c), 0.5 * side);

    // The cell as a polygon in order around it, its outward edge normals, and the kernel image's reach across each edge.
    // The reach of an edge comes from the maps at its two end vertices, so the two cells sharing it soften it alike and their weights sum to 1 across it.
    var poly = array<vec2f, 4>(v[0].pos, v[1].pos, v[3].pos, v[2].pos);
    var polyGrid = array<u32, 4>(0u, 1u, 3u, 2u);
    let orient = select(-1.0, 1.0, cross2(v[3].pos - v[0].pos, v[2].pos - v[1].pos) >= 0.0);
    var normal: array<vec2f, 4>;
    var reach: array<f32, 4>;
    var reachMax = 0.0;
    var convex = true;
    for (var k = 0u; k < 4u; k++) {
      let t = poly[(k + 1u) % 4u] - poly[k];
      let tl = length2(t);
      convex = convex && tl > 0.0;
      normal[k] = orient * vec2f(t.y, -t.x) / max(tl, 1e-30);
      let ej = floorSingular(0.5 * (vertexJacobian(c[polyGrid[k]]) + vertexJacobian(c[polyGrid[(k + 1u) % 4u]])), 0.5 * side);
      reach[k] = length2(vec2f(dot2(ej[0], normal[k]), dot2(ej[1], normal[k])));
      reachMax = max(reachMax, reach[k]);
    }
    // Each corner turns the same way by a well conditioned angle, so its offset is bounded.
    for (var k = 0u; k < 4u; k++) {
      convex = convex && orient * cross2(normal[(k + 3u) % 4u], normal[k]) >= 0.4;
    }
    let isCell = convex && area >= mesh.footprint && width >= 2.0 * reachMax && uHi - uLo >= 2.0 * reachMax;

    if (isCell) {
      out.mode.x = MODE_CELL;
      // Polygon index of each grid corner, and this vertex's corner moved so both its edges move outward by their reach.
      var polyIndex = array<u32, 4>(0u, 1u, 3u, 2u);
      let gc = order[corner];
      let pk = polyIndex[gc];
      let prev = (pk + 3u) % 4u;
      let shift = cornerOffset(normal[prev], normal[pk], reach[prev], reach[pk]);
      pos = poly[pk] + shift;
      for (var k = 0u; k < 4u; k++) {
        out.geo[k] = dot2(poly[k] - pos, normal[k]) / reach[k];
      }
      // Attributes are extrapolated to the moved corner with the cell's affine gradient, so the interior keeps its values.
      var f: array<vec4f, 4>;
      var fuv: array<vec2f, 4>;
      for (var k = 0u; k < 4u; k++) {
        f[k] = vec4f(densityIn[c[k]], v[k].throughput, v[k].relRadius, 0.0);
        fuv[k] = unpackStopUV(v[k].stopUV);
      }
      let det = cross2(mi, mj);
      let fi = 0.5 * ((f[1] + f[3]) - (f[0] + f[2]));
      let fj = 0.5 * ((f[2] + f[3]) - (f[0] + f[1]));
      let uvi = 0.5 * ((fuv[1] + fuv[3]) - (fuv[0] + fuv[2]));
      let uvj = 0.5 * ((fuv[2] + fuv[3]) - (fuv[0] + fuv[1]));
      // The gradient terms written with fma: g = fi mj - fj mi along each axis, and the step g . shift over det.
      let gx = fma(fi, vec4f(mj.y), -(fj * mi.y));
      let gy = fma(fj, vec4f(mi.x), -(fi * mj.x));
      let fv = fma(gx, vec4f(shift.x), gy * shift.y) / det + f[gc];
      let uvgx = fma(uvi, vec2f(mj.y), -(uvj * mi.y));
      let uvgy = fma(uvj, vec2f(mi.x), -(uvi * mj.x));
      let uvv = fma(uvgx, vec2f(shift.x), uvgy * shift.y) / det + fuv[gc];
      // The densities are scaled so the cell carries exactly its energy, as a splat does: one over the integral of the two triangles' linear densities.
      let a103 = 0.5 * abs(cross2(v[0].pos - v[1].pos, v[3].pos - v[1].pos));
      let a032 = 0.5 * abs(cross2(v[3].pos - v[0].pos, v[2].pos - v[0].pos));
      let integral = fma(a103, f[1].x + f[0].x + f[3].x, a032 * (f[0].x + f[3].x + f[2].x)) / 3.0;
      out.intensity = mesh.color.rgb * (fv.x / max(integral, 1e-30));
      out.throughput = fv.y;
      out.relRadius = fv.z;
      out.stopUV = uvv;
      // The cap of a ghost cell is taken at its brightest corner, since extrapolated throughput may fall below the cell's own.
      let thrMax = max(max(v[0].throughput, v[1].throughput), max(v[2].throughput, v[3].throughput));
      out.cap = mesh.color.w * select(thrMax, 1.0, mesh.path == 0u);
    } else {
      out.mode.x = MODE_SPLAT;
      // The cell as the parallelogram of its midlines, which has the cell's area and tiles with its neighbors where the mesh is locally affine.
      // Its long side is at least a layer pixel and its height across it at least a layer pixel, so a collapsed cell still covers a pixel.
      var p1 = select(mj, mi, alongI);
      var p2 = select(mi, mj, alongI);
      // A folded cell, whose corners do not all turn the same way, is taken as its box along u and w instead, since its midlines miss its extent.
      let t0 = v[1].pos - v[0].pos;
      let t1 = v[3].pos - v[1].pos;
      let t2 = v[2].pos - v[3].pos;
      let t3 = v[0].pos - v[2].pos;
      let turns = vec4f(cross2(t3, t0), cross2(t0, t1), cross2(t1, t2), cross2(t2, t3));
      if (!(all(turns > vec4f(0.0)) || all(turns < vec4f(0.0)))) {
        p1 = u * (uHi - uLo);
        p2 = w * (wHi - wLo);
      }
      if (length(p1) < side) {
        p1 = u * side;
      }
      let h = dot(p2, w);
      if (abs(h) < side) {
        p2 = p2 + w * (select(-side, side, h >= 0.0) - h);
      }
      let jinv = inverse2(jac);
      // The quad covers the parallelogram's box along u and w, grown by the kernel image's extent along each.
      let extentU = 0.5 * (abs(dot(p1, u)) + abs(dot(p2, u)));
      let extentW = 0.5 * abs(dot(p2, w));
      let su = kernelSupport(jac, u, kernel);
      let sw = kernelSupport(jac, w, kernel);
      let du = select(-extentU + su.x, extentU + su.y, sq.x > 0.0);
      let dw = select(-extentW + sw.x, extentW + sw.y, sq.y > 0.0);
      pos = center + u * du + w * dw;
      let e1 = jinv * p1;
      let e2 = jinv * p2;
      out.cellBox = vec4f(e1, e2);
      // Grid coordinates of this corner: the inverse of the cell's affine map from its midlines, or for a folded cell the position along its long axis.
      let det = cross2(mi, mj);
      var grid2 = vec2f(0.5);
      if (abs(det) > 1e-3 * length(mi) * length(mj)) {
        let d = pos - center;
        grid2 = vec2f(0.5) + vec2f(d.x * mj.y - d.y * mj.x, mi.x * d.y - mi.y * d.x) / det;
      } else {
        let t = select(0.5, (dot(pos - center, u) - uLo) / (uHi - uLo), uHi - uLo > 0.0);
        grid2 = select(vec2f(0.5, t), vec2f(t, 0.5), alongI);
      }
      out.geo = vec4f(jinv * (pos - center), grid2);
      out.uvLow = vec4f(unpackStopUV(v[0].stopUV), unpackStopUV(v[1].stopUV));
      out.uvHigh = vec4f(unpackStopUV(v[2].stopUV), unpackStopUV(v[3].stopUV));
      out.cornerThroughput = vec4f(v[0].throughput, v[1].throughput, v[2].throughput, v[3].throughput);
      out.cornerRelRadius = vec4f(v[0].relRadius, v[1].relRadius, v[2].relRadius, v[3].relRadius);
      out.intensity = mesh.color.rgb;
      out.stopUV = vec2f(0.0);
      out.throughput = 1.0;
      out.relRadius = 0.0;
      if (kernel.kind == KIND_PLATE) {
        // Taps per axis: about one per plate texel across the cell's parallelogram in source space.
        let texel = min(kernel.texel.x, kernel.texel.y);
        let n1 = clamp(ceil(length(e1) * kernel.scale / texel), 1.0, f32(MAX_TAPS));
        let n2 = clamp(ceil(length(e2) * kernel.scale / texel), 1.0, f32(MAX_TAPS));
        out.norm = vec4f(1.0 / abs(determinant(jac)), n1, n2, 0.0);
      } else {
        out.norm = vec4f(1.0 / (PI * abs(cross2(p1, p2))), 1.0, 1.0, 0.0);
      }
    }
  }
  // Sensor to clip space: the image is inverted on the sensor, so both axes flip (see "Sensor to pixel" in the architecture doc).
  out.position = vec4f(-2.0 * pos.x / params.sensorSize.x, -2.0 * pos.y / params.sensorSize.y, 0.0, 1.0);
  return out;
}

@fragment
fn fsQuadExtended(in: ExtOut) -> @location(0) vec4f {
  var stopUV = in.stopUV;
  var throughput = in.throughput;
  var relRadius = in.relRadius;
  if (in.mode.x == MODE_SPLAT) {
    // Attributes are bilinear over the cell's corners at the fragment's grid coordinates, held at the cell's border beyond it.
    let t = clamp(in.geo.zw, vec2f(0.0), vec2f(1.0));
    stopUV = mix(mix(in.uvLow.xy, in.uvLow.zw, t.x), mix(in.uvHigh.xy, in.uvHigh.zw, t.x), t.y);
    throughput = mix(mix(in.cornerThroughput.x, in.cornerThroughput.y, t.x), mix(in.cornerThroughput.z, in.cornerThroughput.w, t.x), t.y);
    relRadius = mix(mix(in.cornerRelRadius.x, in.cornerRelRadius.y, t.x), mix(in.cornerRelRadius.z, in.cornerRelRadius.w, t.x), t.y);
  }
  if (relRadius > 1.0) {
    discard;
  }
  let tc = vec2f(0.5 + 0.5 * stopUV.x, 0.5 - 0.5 * stopUV.y);
  let mask = textureSampleLevel(irisTex, irisSampler, tc, irisLod(tc, in.irisLod)).r;
  var intensity = in.intensity;
  var cap = in.cap;
  var shape = 1.0;
  if (in.mode.x == MODE_POINT) {
    shape = (1.0 - abs(in.tent.x)) * (1.0 - abs(in.tent.y));
  } else if (in.mode.x == MODE_CELL) {
    shape = halfPlaneFraction(in.geo.x) * halfPlaneFraction(in.geo.y) * halfPlaneFraction(in.geo.z) * halfPlaneFraction(in.geo.w);
    intensity = max(intensity, vec3f(0.0));
  } else {
    // The weight of a splat fragment is throughput times mask, so one that adds zero is discarded before its kernel is evaluated.
    if (throughput * mask <= 0.0) {
      discard;
    }
    let kernel = kernels[in.mode.y];
    let kappa = in.geo.xy;
    let e1 = in.cellBox.xy;
    let e2 = in.cellBox.zw;
    if (kernel.kind == KIND_PLATE) {
      // The plate kernel box filtered over the cell's parallelogram in kernel coordinates, by taps on a grid over it.
      let n1 = u32(in.norm.y);
      let n2 = u32(in.norm.z);
      // The taps lie in the parallelogram of the four corner taps, whose plate texel coordinates (as plateSource computes them) bound every texel the taps read.
      // When those texels all lie outside the source's box every tap adds 0, so the fragment is discarded before the taps are read; the margins of 1 and 2 texels hold the floor and the second texel of the bilinear read with rounding to spare.
      let dims = vec2f(textureDimensions(plateTex));
      let tA = (0.5 - 0.5 / f32(n1)) * e1;
      let tB = (0.5 - 0.5 / f32(n2)) * e2;
      var lo = vec2f(1e30);
      var hi = vec2f(-1e30);
      for (var q = 0u; q < 4u; q++) {
        let tau = select(-tA, tA, (q & 1u) != 0u) + select(-tB, tB, (q & 2u) != 0u);
        let sp = kernel.center + kernel.scale * (kappa - tau);
        let tx = vec2f((0.5 - sp.x / params.sensorSize.x) * dims.x, (sp.y / params.sensorSize.y + 0.5) * dims.y) - vec2f(0.5);
        lo = min(lo, tx);
        hi = max(hi, tx);
      }
      if (any(hi + vec2f(2.0) < kernel.box.xy) || any(lo - vec2f(1.0) >= kernel.box.zw)) {
        discard;
      }
      var sum = vec3f(0.0);
      for (var i = 0u; i < n1; i++) {
        for (var j = 0u; j < n2; j++) {
          let tau = ((f32(i) + 0.5) / f32(n1) - 0.5) * e1 + ((f32(j) + 0.5) / f32(n2) - 0.5) * e2;
          sum += plateSource(kernel, kernel.center + kernel.scale * (kappa - tau));
        }
      }
      let local = sum / f32(n1 * n2);
      intensity = intensity * local * kernel.norm.rgb * in.norm.x;
      cap = cap * max(local.r, max(local.g, local.b)) * kernel.invPeak;
    } else {
      // The unit disc box filtered over the cell's parallelogram in kernel coordinates: their overlap.
      intensity = intensity * (discParallelogram(kappa, e1, e2) * in.norm.x);
    }
    if (in.mode.z == 1u) {
      cap = cap * throughput;
    }
  }
  let weight = throughput * mask * shape;
  // A fragment that adds exactly zero is discarded, which skips its blend.
  if (weight <= 0.0 || (in.mode.x != MODE_POINT && max(intensity.r, max(intensity.g, intensity.b)) <= 0.0)) {
    discard;
  }
  return vec4f(intensity * weight, cap);
}

// Resolve of the radiance cap: a full target triangle that reads the scratch target texel by texel and is added into the layer.
// With capRadiance false the scratch sum is added unchanged, which the parity page uses to show the cap does not bite in an unaberrated image.
override capRadiance: bool = true;

@vertex
fn vsResolve(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}

@fragment
fn fsResolve(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let v = textureLoad(scratchIn, vec2i(position.xy), 0);
  if (capRadiance) {
    return vec4f(min(v.rgb, vec3f(v.a)), 0.0);
  }
  return vec4f(v.rgb, 0.0);
}
