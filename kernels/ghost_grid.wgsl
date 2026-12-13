// Ghost ray grid, after Hullin et al. 2011 section 5.
// This file is appended to trace.wgsl, which owns bind group 0.
// One invocation traces one grid vertex of one mesh, where a mesh is one (emitter, path, wavelength) triple.
// The grid is gridSize by gridSize vertices on the plane z = entranceZ, a rectangle placed per mesh on the CPU (GridPlacer in engine/lensed-pack/src/bounds.rs).
// Its radial side runs along the emitter's slope direction and its tangential side across it.
// Ray directions come from the emitter: parallel for distant emitters, diverging from the emitter position for finite distances.
// The emitter sits at dir times distanceMm from the first surface vertex, the lens frame origin, as focusZ in core/sensor.js measures object distance.
// Rays are traced with clipping off: semi diameters are recorded as relRadius and the stop rim is applied by the iris mask, so edges are cut per fragment.
//
// Source Jacobian.
// For an extended emitter (Emitter.extended 1) the buildJacobian pass traces each vertex ray again with two tilted rays through the same entrance plane point q, toward the source points at kernel coordinates (1, 0) and (0, 1) (tiltA and tiltB, set on the CPU, see host/web/gpu/renderer.js).
// The sensor offsets of those rays from the vertex ray are the columns of the map from kernel coordinates to sensor offsets at this vertex, the local Jacobian of sensor position with respect to source direction, scaled to the source.
// It is written to jacOut as (column A, column B) in mm; ghost_quads.wgsl draws every cell of the mesh convolved with the source kernel mapped through it.
// The tilt is the source's own size (its angular radius, or its equal area radius on the plate), so a column is the secant over the source rather than a derivative, which needs no step constant.
// A tilted ray that dies is retried toward the mirrored source point and its offset negated.
// A column with both rays dead is taken as the other column turned by 90 degrees, and with all four dead both columns are 0, which ghost_quads.wgsl lifts to its floor.
//
// Facet cells.
// A wall path off a wall with waviness (PATH_WAVY in its PathInfo flags) reflects off one surface, the waviness field of core/wallsurface.js, which has facets of about wavinessMm with slopes of rms wavinessRad.
// The grid's rays cannot follow the field ray by ray: neighboring rays meet facets of different slopes, so quads between them fold and stretch, and they land in no order.
// So the path's grid is laid out as facet cells: (g / 2)^2 cells of four unshared corners each, 4 entries per cell, where g is the path's grid, twice the rig's so the cells are as many as any ghost's (path_meshes in engine/lensed-pack/src/meshes.rs).
// Each corner is traced off the smooth wall to its hit, the field's slopes there are the corner's tilt (facetTilt, wallSlopes), and the corner is traced again with that tilt, so the cell's quad is the image of its patch of the surface, stretches with the slopes' change across the cell, lands wherever its facet sends it, and deforms smoothly as the source moves.
// The cells must resolve the facets: a cell that spans several facets samples their slopes at random and its quad invents a streak, so the image is checked against the same surface traced ray by ray on the CPU (tests/parity.js, the wavy wall image), and a finer rig grid resolves finer facets.
// Cells do not share corners, so a cell never folds against its neighbors; where neighboring facets differ the cells part or overlap, which is what a faceted mirror does, and each keeps its energy.
// The source Jacobian of an extended emitter is taken with the corner's tilt.
// gridSize and cellsPerMesh are the rig's; the trace reads the chunk's own (ChunkParams).
// irisSize is the iris mask's size in texels and irisMaxLod its coarsest mip level (ghost_quads.wgsl irisLodOf).
// markedJacobian is 1 when markJacobian (ghost_quads.wgsl) runs before buildJacobian, and 0 otherwise.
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

// A chunk's meshes share one grid size: the rig's, or ghosts.culledGridSize for the coarse range of culled meshes (build_meshes in engine/lensed-pack/src/meshes.rs).
struct ChunkParams {
  meshBase: u32,
  meshCount: u32,
  gridSize: u32,
  cellsPerMesh: u32,
};

// One (emitter, path, wavelength) triple.
// color is the per mesh RGB scale: spectral weight, CMF weight, gain, tint, solid angle, pupil cell area, and exposure normalization.
// footprint is the minimum sensor area in mm^2 a cell is spread over.
// grid is the grid rectangle on the entrance plane: center x, center y, half radial extent, half tangential extent, in mm.
// Bit MESH_SKIP of wave marks a mesh the grid passes and cullCells leave out; the wavelength index is the bits below it.
struct Mesh {
  emitter: u32,
  path: u32,
  wave: u32,
  footprint: f32,
  color: vec4f,
  grid: vec4f,
};

// tiltA and tiltB are unit directions toward the source points at kernel coordinates (1, 0) and (0, 1), read when extended is 1.
struct Emitter {
  dir: vec3f,
  distanceMm: f32,
  tiltA: vec3f,
  extended: u32,
  tiltB: vec3f,
  pad0: u32,
};

// Encounter range in the encounter buffer.
// irisBlur is the path's iris edge blur in stop UV units (ghostIrisBlur in core/ghosts.js), 0 for the direct path.
struct PathInfo {
  encStart: u32,
  encCount: u32,
  irisBlur: f32,
  // PATH_WAVY (ghost_quads.wgsl) for a wall path off a wall with waviness.
  flags: u32,
};

// PathInfo.flags: the path reflects off a wall with waviness (lens.walls[n].wavinessRad above 0), laid out as facet cells (the header).
const PATH_WAVY = 1u;

// Mesh.wave bit set by the native engine on a mesh whose grid, Jacobian, density, and cull inputs are those of a mesh that listed no cell in an earlier frame (trace.rs DeadMeshes); the browser host never sets it.
// buildGrid writes nothing for such a mesh, markJacobian marks none of its vertices, vertexDensity writes nothing, and cullCells lists none of its cells.
const MESH_SKIP = 0x80000000u;

// stopUV is two float16 values, u in the low 16 bits and v in the high 16 bits, rounded toward zero by halfBits.
// alive is 0 when the ray missed a surface or was totally internally reflected.
struct GridVertex {
  pos: vec2f,
  stopUV: u32,
  throughput: f32,
  relRadius: f32,
  alive: u32,
};

@group(1) @binding(0) var<uniform> grid: GridParams;
@group(1) @binding(1) var<uniform> chunk: ChunkParams;
@group(1) @binding(2) var<storage, read> meshes: array<Mesh>;
@group(1) @binding(3) var<storage, read> emitters: array<Emitter>;
@group(1) @binding(4) var<storage, read> paths: array<PathInfo>;
@group(1) @binding(5) var<storage, read_write> gridOut: array<GridVertex>;
// Bound only for buildJacobian, whose layout leaves out gridOut.
@group(1) @binding(6) var<storage, read_write> jacOut: array<vec4f>;

// Float16 bits of x rounded toward zero, with integer operations.
// pack2x16float leaves the rounding direction to the implementation: Direct3D (the browser on Windows) truncates and the NVIDIA Vulkan driver rounds to nearest, which moves stop UV by half a float16 step on average and the iris mask edge with it.
// Values at or above 65536 in magnitude give the largest finite float16, as rounding toward zero does; infinities and NaN keep their class.
fn halfBits(x: f32) -> u32 {
  let b = bitcast<u32>(x);
  let sign = (b >> 16u) & 0x8000u;
  let e = (b >> 23u) & 0xffu;
  let m = b & 0x7fffffu;
  if (e == 255u) {
    return sign | 0x7c00u | select(0u, 0x200u, m != 0u);
  }
  if (e >= 143u) {
    return sign | 0x7bffu;
  }
  if (e >= 113u) {
    return sign | ((e - 112u) << 10u) | (m >> 13u);
  }
  // Below the smallest normal float16 the value is a multiple of 2^-24, and below 2^-24 it is zero.
  if (e >= 103u) {
    return sign | ((m | 0x800000u) >> (126u - e));
  }
  return sign;
}

// Two values as float16 bits rounded toward zero, x in the low 16 bits.
fn packHalf2(v: vec2f) -> u32 {
  return halfBits(v.x) | (halfBits(v.y) << 16u);
}

// Sensor point of the ray from the source point at dirToSource times distanceMm through entrance plane point q, in xy, with z 1 when it lands and 0 when it dies, with the wall tilted by `tilt` (facetTilt).
fn landing(dirToSource: vec3f, distanceMm: f32, q: vec3f, mesh: Mesh, path: PathInfo, tilt: vec2f) -> vec3f {
  let d = normalize3(-dirToSource + q / distanceMm);
  let origin = along3(q, (grid.startZ - grid.entranceZ) / d.z, d);
  let r = traceRay(origin, d, mesh.wave, path.encStart, path.encCount, false, tilt);
  let onSensor = propagateToZ(r.pos, r.dir, lensInfo.sensorZ);
  return vec3f(onSensor.xy, select(0.0, 1.0, r.alive && onSensor.w != 0.0));
}

// Sensor offset per unit kernel coordinate along one tilt, with z 1 when found and 0 when both the tilt and its mirror die.
fn tiltColumn(dir: vec3f, tilt: vec3f, distanceMm: f32, q: vec3f, p0: vec2f, mesh: Mesh, path: PathInfo, facet: vec2f) -> vec3f {
  let a = landing(tilt, distanceMm, q, mesh, path, facet);
  if (a.z > 0.0) {
    return vec3f(a.xy - p0, 1.0);
  }
  // The mirror of the tilt about the source direction points at the opposite source point.
  let b = landing(normalize3(along3(-tilt, 2.0 * dot3(dir, tilt), dir)), distanceMm, q, mesh, path, facet);
  if (b.z > 0.0) {
    return vec3f(p0 - b.xy, 1.0);
  }
  return vec3f(0.0);
}

// The smooth wall hit of the ray through entrance plane point q of a wavy wall path, with w 1 when it reached a wall and 0 when not, and the wall's Surface entry.
struct WallHit {
  hit: vec3f,
  found: bool,
  surface: u32,
};

fn smoothHit(mesh: Mesh, emitter: Emitter, path: PathInfo, q: vec3f) -> WallHit {
  let d = normalize3(-emitter.dir + q / emitter.distanceMm);
  let origin = along3(q, (grid.startZ - grid.entranceZ) / d.z, d);
  let r = traceRay(origin, d, mesh.wave, path.encStart, path.encCount, false, vec2f(0.0));
  var out: WallHit;
  out.hit = r.wallHit;
  out.found = r.wallSurface != 0u;
  out.surface = r.wallSurface;
  return out;
}

// Entrance plane point of grid vertex vertexIndex of a mesh.
fn gridPoint(mesh: Mesh, emitter: Emitter, vertexIndex: u32) -> vec3f {
  let g = chunk.gridSize;
  let span = f32(max(g, 2u) - 1u);
  // (2 i - span) / span is exact up to the division, which every backend rounds alike; -1 + 2 i / span is rewritten and fused by the native compilers and not by the browser (the header of trace.wgsl).
  // opaque keeps the native compilers from folding the division into the products of gridPointAt, which Vulkan and DirectX 12 did differently.
  let gu = opaque((2.0 * f32(vertexIndex % g) - span) / span);
  let gv = opaque((2.0 * f32(vertexIndex / g) - span) / span);
  return gridPointAt(mesh, emitter, gu, gv);
}

// Entrance plane point at grid coordinates (gu, gv) in [-1, 1] of a mesh's rectangle.
fn gridPointAt(mesh: Mesh, emitter: Emitter, gu: f32, gv: f32) -> vec3f {
  // Chief direction from the emitter toward the lens, and the unit radial axis along its slope, (1, 0) on axis.
  let toward = -emitter.dir;
  let slope = toward.xy / toward.z;
  let slopeLength = length2(slope);
  let a = select(vec2f(1.0, 0.0), slope / slopeLength, slopeLength > 0.0);
  return vec3f(along2(along2(mesh.grid.xy, mesh.grid.z * gu, a), mesh.grid.w * gv, vec2f(-a.y, a.x)), grid.entranceZ);
}

// Entrance plane point of a facet cell's corner (0 to 3) on the (gridSize / 2)^2 cell lattice of a wavy wall path.
fn facetPoint(mesh: Mesh, emitter: Emitter, cell: u32, corner: u32) -> vec3f {
  let cg = chunk.gridSize / 2u;
  let i = f32(cell % cg) + f32(corner & 1u);
  let j = f32(cell / cg) + f32(corner >> 1u);
  let span = f32(cg);
  return gridPointAt(mesh, emitter, opaque((2.0 * i - span) / span), opaque((2.0 * j - span) / span));
}

// The tilt at entrance plane point q of a wavy wall path: the waviness field's slopes where the ray through q, off the smooth wall, meets the wall; (0, 0) when it reaches no wall.
fn facetTilt(mesh: Mesh, emitter: Emitter, path: PathInfo, q: vec3f) -> vec2f {
  let h = smoothHit(mesh, emitter, path, q);
  if (!h.found) {
    return vec2f(0.0);
  }
  return wallSlopes(surfaces[h.surface], h.hit);
}

@compute @workgroup_size(64)
fn buildGrid(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) wid: vec3u) {
  let g = chunk.gridSize;
  let vertexIndex = gid.x;
  let meshLocal = wid.y;
  if (vertexIndex >= g * g || meshLocal >= chunk.meshCount) {
    return;
  }
  let mesh = meshes[chunk.meshBase + meshLocal];
  if ((mesh.wave & MESH_SKIP) != 0u) {
    return;
  }
  let emitter = emitters[mesh.emitter];
  let path = paths[mesh.path];
  var q = gridPoint(mesh, emitter, vertexIndex);
  var tilt = vec2f(0.0);
  if ((path.flags & PATH_WAVY) != 0u) {
    // A facet cell: entry 4 cell + corner, traced with the corner's own tilt.
    let cell = vertexIndex / 4u;
    let cg = g / 2u;
    if (cell >= cg * cg) {
      var dead: GridVertex;
      dead.alive = 0u;
      gridOut[meshLocal * g * g + vertexIndex] = dead;
      return;
    }
    q = facetPoint(mesh, emitter, cell, vertexIndex % 4u);
    tilt = facetTilt(mesh, emitter, path, q);
  }
  // Direction from the emitter at dir * distanceMm to q, written as -dir + q / distanceMm so large distances reach the parallel bundle without float32 cancellation.
  let d = normalize3(-emitter.dir + q / emitter.distanceMm);
  let origin = along3(q, (grid.startZ - grid.entranceZ) / d.z, d);

  let r = traceRay(origin, d, mesh.wave, path.encStart, path.encCount, false, tilt);

  let onSensor = propagateToZ(r.pos, r.dir, lensInfo.sensorZ);

  var out: GridVertex;
  out.pos = onSensor.xy;
  // Stop UV is clamped so far outliers stay finite in float16; the mask is already 0 beyond radius 1.
  out.stopUV = packHalf2(clamp(r.stopUV, vec2f(-4.0), vec2f(4.0)));
  out.throughput = r.throughput;
  out.relRadius = r.relRadius;
  out.alive = select(0u, 1u, r.alive && onSensor.w != 0.0);
  gridOut[meshLocal * g * g + vertexIndex] = out;
}

// Source Jacobian of each vertex of an extended emitter's mesh, a separate pass run only on chunks that hold one (see the header); a facet cell's corner takes its own tilt.
// It traces the vertex ray again rather than reading gridOut, which keeps the pass within eight storage buffers per stage.
@compute @workgroup_size(64)
fn buildJacobian(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) wid: vec3u) {
  let g = chunk.gridSize;
  let vertexIndex = gid.x;
  let meshLocal = wid.y;
  if (vertexIndex >= g * g || meshLocal >= chunk.meshCount) {
    return;
  }
  let mesh = meshes[chunk.meshBase + meshLocal];
  let emitter = emitters[mesh.emitter];
  if (emitter.extended == 0u) {
    return;
  }
  // With markedJacobian 1, markJacobian has written 1 into x of every vertex a cell reaching the iris reads, and a vertex marked 0 is written 0 without a trace.
  let at = meshLocal * g * g + vertexIndex;
  if (grid.markedJacobian != 0u && jacOut[at].x == 0.0) {
    jacOut[at] = vec4f(0.0);
    return;
  }
  let path = paths[mesh.path];
  var q = gridPoint(mesh, emitter, vertexIndex);
  var tilt = vec2f(0.0);
  if ((path.flags & PATH_WAVY) != 0u) {
    let cell = vertexIndex / 4u;
    let cg = g / 2u;
    if (cell >= cg * cg) {
      jacOut[meshLocal * g * g + vertexIndex] = vec4f(0.0);
      return;
    }
    q = facetPoint(mesh, emitter, cell, vertexIndex % 4u);
    tilt = facetTilt(mesh, emitter, path, q);
  }
  var colA = vec2f(0.0);
  var colB = vec2f(0.0);
  let p = landing(emitter.dir, emitter.distanceMm, q, mesh, path, tilt);
  if (p.z > 0.0) {
    let ca = tiltColumn(emitter.dir, emitter.tiltA, emitter.distanceMm, q, p.xy, mesh, path, tilt);
    let cb = tiltColumn(emitter.dir, emitter.tiltB, emitter.distanceMm, q, p.xy, mesh, path, tilt);
    colA = select(vec2f(cb.y, -cb.x), ca.xy, ca.z > 0.0);
    colB = select(vec2f(-ca.y, ca.x), cb.xy, cb.z > 0.0);
  }
  jacOut[meshLocal * g * g + vertexIndex] = vec4f(colA, colB);
}
