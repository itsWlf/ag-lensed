// Depth of field of a layered plate through the lens (rig.depthOfField), appended to kernels/trace.wgsl.
// The plate holds up to three layers of premultiplied RGBA and inverse depth (1 / m from the plate camera center, 0 at infinity, -1 where a pixel holds nothing), nearest first.
// Each depth band's light and coverage are convolved with kernels traced through the lens (bandSplat, the mesh kernels, kernels/dof_conv.wgsl) and the bands are composited over each other nearest in front; in full mode the brightest pixels are also splatted one by one with a visibility walk per ray (meshRaster in source mode).
// Every trace takes the wavelength index cfg.wave, and the exact splat carries the channel weights cfg.waveWeight of that wavelength; a kernel record carries its own wavelength index and channel weights.
// engine/lensed-gpu/src/dof.rs drives the passes; docs/schema/depthoffield.md describes the method.

struct Dof {
  // Output and plate sizes in pixels, the plate layers, and the encounters of the direct path.
  ow: u32,
  oh: u32,
  pw: u32,
  ph: u32,
  layers: u32,
  encCount: u32,
  // Cells across the mesh pupil grid.
  meshGrid: u32,
  // Full mode: the nodes of the kernel extent table across and down the plate, x | y << 16.
  extNodes: u32,
  // Sensor width and height in mm, and the plate pinhole: plate pixels per unit tangent and the plate center in pixels.
  sw: f32,
  sh: f32,
  fx: f32,
  fy: f32,
  cx: f32,
  cy: f32,
  // Half width of the axis centered pupil grid a pupil window starts its seed lattice from and falls back to, on the entrance pupil plane in mm, that plane's z, the frontmost z of the first surface out to 4 times its semi diameter (dof_front_z of lensed_pack), and the sensor z.
  reach: f32,
  zEp: f32,
  frontZ: f32,
  sensorZ: f32,
  // The nearest inverse depth of the plate (1 / m) and plate pixels per output pixel.
  qMax: f32,
  platePerOut: f32,
  irisScale: f32,
  irisRotation: f32,
  irisRoundness: f32,
  irisBlades: u32,
  // A source's own layer is skipped by its visibility walk where nearer than selfTol times its inverse depth.
  selfTol: f32,
  hizLevels: u32,
  // The inverse focus distance (1 / m) and the thin lens blur radius in output pixels per unit of |q - focusQ|.
  focusQ: f32,
  // The 550 nm entrance pupil z of the x z section, where a chief ray crosses x = 0 (zEp for a lens whose sections agree).
  zEpX: f32,
  blurSlope: f32,
  // Kernel mode: the srcRecs entry of the pupil window of the chunk's first record, one entry per record in record order, given by the reach pass (kernelReach); 0 when meshWindow searches the windows.
  windowRecs: u32,
  pad2: u32,
  flags: u32,
  pad3: u32,
  pad4: u32,
  pad5: u32,
  pad6: u32,
  pad7: u32,
  // Kernel mode (kernelN > 0): each source draws into its own kernelN by kernelN window per channel, at kernelScale window pixels per output pixel.
  kernelN: u32,
  kernelScale: f32,
  meshCellPx: f32,
  // The wavelength index traced, the entrance pupil plane's z minus the plate camera center's in mm, and the entrance pupil radius in mm.
  wave: u32,
  pad8: u32,
  anchorDz: f32,
  rEp: f32,
  // The channel weights of wavelength wave (spectralRGBWeights).
  waveWeight: vec3f,
  // Full mode: the luminance where a pixel's light starts moving to the exact splat, all of it at twice this.
  exactT: f32,
  // The wavelength index of 550 nm (the chief map), the traced wavelengths, the output pixels the in focus image of one plate pixel covers at the frame center, and the working space's luminance weights.
  waveCenter: u32,
  waves: u32,
  inFocusArea: f32,
  // Full mode: the kernel radius in output pixels where a pixel's light starts moving to the exact splat, all of it at twice this; 0 sends every pixel over exactT.
  exactBlurPx: f32,
  luma: vec3f,
  // Full mode: the depth bands of the kernel extent table.
  extBands: u32,
  // Contamination screens (dustTex): texels per side, 1 when on, and per element the pupil radius in mm hits are scaled by and the half width of the screen in those units.
  dustSize: u32,
  dustOn: u32,
  frontR: f32,
  frontC: f32,
  rearR: f32,
  rearC: f32,
  // Full mode: the inverse depth of the kernel extent table's first band and the band step (1 / m).
  extQ0: f32,
  extDq: f32,
};

// flags: bit 0 skips empty steps of the visibility walk by the Hi-Z pyramid, bit 1 is full mode.
const FLAG_HIZ: u32 = 1u;
const FLAG_FULL: u32 = 2u;
// Values per mesh vertex record.
const VREC: u32 = 4u;
// The coarse lattice every source traces first: MESH_MIN_CELLS cells across the pupil.
const MESH_MIN_CELLS: u32 = 16u;
// Rays per axis of the pupil grid of each kernel extent (DOF_EXTENT_PUPIL of lensed_pack).
const EXT_PUPIL: u32 = 16u;
// The kernel extent table starts at this entry of bandGeom, four values per entry.
const EXT_BASE: u32 = 4096u;
// The pupil window (pupil_window of lensed_pack, DOF_WINDOW_*): the iris circle's points, the Newton steps per march step and the stop distance that counts as solved, the smallest march step, and the seed lattice's points per axis.
const WINDOW_POINTS: u32 = 16u;
const WINDOW_STEPS: u32 = 12u;
const WINDOW_TOL: f32 = 1e-4;
const WINDOW_MIN_STEP: f32 = 0.015625;
const WINDOW_SEED: u32 = 8u;
// The first value of source s in meshStrides: its stride word, then per traced wavelength (in kernel mode only the first) its pupil window's center and half widths as float bits.
fn strideBase(s: u32) -> u32 {
  return s * (1u + 4u * cfg.waves);
}

var<private> kWin: u32 = 0u;
// Pixels on a side of a workgroup's bins in kernel mode (kernelBins).
const KERNEL_BINS: u32 = 48u;
// The current kernel's samples per pixel axis (meshBox), 0 outside kernel mode.
var<private> meshSubK: u32 = 0u;
var<private> kOff: vec2f = vec2f(0.0);
// The source of the chunk rasterCell draws, and the half widths of its pupil window in mm.
var<private> meshSrc: u32 = 0u;
var<private> meshHalf: vec2f = vec2f(0.0);
// The spline splats of the two triangles of the mesh cell meshRaster draws, each a point in pixel units and its light, made by meshRaster after both triangles from one call of splatSpline.
// The NVIDIA Vulkan compiler of driver 621.01 (nvgpucomp64.dll) stops with an illegal instruction in some compiles of meshRaster with a splatSpline call at each of its eight sites (docs/schema/depthoffield.md, Measured).
var<private> splinePoints: array<vec3f, 6>;
var<private> splineCount: u32 = 0u;

@group(1) @binding(0) var<uniform> cfg: Dof;
// Premultiplied RGBA and inverse depth per layer, at layer * pw * ph + pixel.
@group(1) @binding(1) var<storage, read> plateRgba: array<vec4f>;
@group(1) @binding(2) var<storage, read> plateInvZ: array<f32>;
// Output resolution sums as float bits added by compare and swap: the band composite and the exact splat; in kernel mode the kernel windows.
@group(1) @binding(3) var<storage, read_write> scattered: array<atomic<u32>>;
// stats[4 + c]: the center kernel's sum of channel c as float bits.
@group(1) @binding(4) var<storage, read_write> stats: array<atomic<u32>>;
// The resolved frame, RGB per output pixel.
@group(1) @binding(5) var<storage, read_write> frame: array<f32>;
// The Hi-Z pyramid of the exact splat's visibility walk, levels 1 to hizLevels one after another: per tile (least and greatest inverse depth of the nearer layers, greatest and least of the last layer), with least 3e38 and greatest -1 where a tile holds nothing.
@group(1) @binding(6) var<storage, read_write> hizTiles: array<vec4f>;
// The mesh vertex records of one chunk of sources.
@group(1) @binding(7) var<storage, read_write> meshVertsBuf: array<vec4f>;
// Per source of the chunk: the mesh's vertex stride, and in bits 20 to 27 the samples per pixel axis (meshBox).
@group(1) @binding(8) var<storage, read_write> meshStrides: array<u32>;
// The mesh sources, two vec4f each: (plate u, plate v, inverse depth, layer) and (r, g, b, kernel window); in kernel mode the layer holds the wavelength index and r, g, b its channel weights.
@group(1) @binding(9) var<storage, read> srcRecs: array<vec4f>;
// Per node of a grid over the plate: where the 550 nm chief ray from that plate point at infinity lands, in output pixels.
@group(1) @binding(10) var<storage, read_write> chiefMap: array<vec2f>;
// The band's source image at conv resolution, five channels (light, coverage, and the green light nearer content can hide), float bits.
@group(1) @binding(11) var<storage, read_write> convSrcOut: array<atomic<u32>>;
// The band's sources: plate index and band weight bits.
@group(1) @binding(12) var<storage, read_write> bandList: array<vec2u>;
// Band geometry: [0] = (qlo bits, dq bits, bands, flag base word), [1 + b] = (cell side bits, k0 bits, cells across | down << 16, flag offset of band b).
@group(1) @binding(13) var<storage, read> bandGeom: array<vec4u>;
// Band work words: [0, bands] source counts, [bands + 1, 2 bands + 1] fill cursors, then four words per activity cell from 4 times the flag base; depthRange uses words 0 and 1.
@group(1) @binding(14) var<storage, read_write> bandWork: array<atomic<u32>>;

struct ConvSide {
  nodes: vec2u,
  convSize: vec2u,
  scale: f32,
  // The canvas margin in output pixels on every side.
  margin: f32,
  // The pass's scale weight.
  passWeight: f32,
  pad: u32,
};
@group(1) @binding(15) var<uniform> convSide: ConvSide;
// Per traced wavelength: its channel weights and wavelength index.
@group(1) @binding(16) var<storage, read> slotTable: array<vec4f>;
// The intensity transmission of the front element's contamination screen then the rear's, box filtered pyramids of dustSize texels per side at level 0 (lensed_pack DofDust).
@group(1) @binding(17) var<storage, read> dustTex: array<f32>;
// Per plate pixel of every layer, the share of its light that nearer content can hide in the band composite (dof_hideable in engine/lensed-gpu/src/dof.rs).
@group(1) @binding(18) var<storage, read> plateHideable: array<f32>;

// x: the Hi-Z level, y: the kernel mode's mesh stride floor, z: the first source, w: the source count of the dispatch.
@group(2) @binding(0) var<uniform> ring: vec4u;

// ---------------------------------------------------------------------------
// The exact splat's share.
// ---------------------------------------------------------------------------

// Entry n of the kernel extent table: band n / nodes, node n % nodes.
fn extEntry(n: u32) -> f32 {
  return bitcast<f32>(bandGeom[EXT_BASE + n / 4u][n % 4u]);
}

// The kernel radius in output pixels of plate pixel i (kernel_radius_at of lensed_pack): the extent table bilinear across its nodes and linear across its bands in inverse depth.
fn kernelRadius(i: u32) -> f32 {
  let nx = cfg.extNodes & 0xffffu;
  let ny = cfg.extNodes >> 16u;
  let p = i % (cfg.pw * cfg.ph);
  let gx = clamp((f32(p % cfg.pw) + 0.5) / f32(cfg.pw) * f32(nx - 1u), 0.0, f32(nx - 1u) - 1e-4);
  let gy = clamp((f32(p / cfg.pw) + 0.5) / f32(cfg.ph) * f32(ny - 1u), 0.0, f32(ny - 1u) - 1e-4);
  let ix = u32(gx);
  let iy = u32(gy);
  let fx = gx - f32(ix);
  let fy = gy - f32(iy);
  let t = clamp((plateInvZ[i] - cfg.extQ0) / cfg.extDq, 0.0, f32(cfg.extBands - 1u) - 1e-4);
  let b = u32(t);
  let fb = t - f32(b);
  var r = vec2f(0.0);
  for (var k = 0u; k < 2u; k++) {
    let o = (b + k) * nx * ny + iy * nx + ix;
    r[k] = mix(mix(extEntry(o), extEntry(o + 1u), fx), mix(extEntry(o + nx), extEntry(o + nx + 1u), fx), fy);
  }
  return mix(r.x, r.y, fb);
}

// The share of plate pixel i's light the exact splat takes in full mode: linear in luminance from exactT to twice it, times linear in its kernel radius from exactBlurPx to twice it (dof_exact_share of lensed_pack).
fn exactShare(i: u32) -> f32 {
  if ((cfg.flags & FLAG_FULL) == 0u) {
    return 0.0;
  }
  let y = dot(plateRgba[i].rgb, cfg.luma);
  let lum = clamp((y - cfg.exactT) / max(cfg.exactT, 1e-9), 0.0, 1.0);
  if (lum <= 0.0 || cfg.exactBlurPx <= 0.0) {
    return lum;
  }
  if (cfg.extBands < 2u || plateInvZ[i] < 0.0) {
    return 0.0;
  }
  return lum * clamp((kernelRadius(i) - cfg.exactBlurPx) / cfg.exactBlurPx, 0.0, 1.0);
}

// cos of the angle between the axis and the plate camera's ray through plate position (u, v).
fn cosPlate(u: f32, v: f32) -> f32 {
  let a = (u - cfg.cx) / cfg.fx;
  let b = (v - cfg.cy) / cfg.fy;
  return inverseSqrt(1.0 + a * a + b * b);
}

// The flux of a plate pixel at inverse depth q through the pupil relative to one at the focus distance: its patch subtends the same angle at the plate camera center, and the pupil lies dz farther, so the flux goes as (z / (z + dz))^2 = 1 / (1 + dz q)^2.
fn depthFlux(q: f32) -> f32 {
  let dz = cfg.anchorDz / 1000.0;
  let a = (1.0 + dz * cfg.focusQ) / (1.0 + dz * max(q, 0.0));
  return a * a;
}

// cos^3 of the angle between the axis and a ray of slope t.
fn cos3Slope(t: vec2f) -> f32 {
  let c = inverseSqrt(1.0 + dot(t, t));
  return c * c * c;
}

// ---------------------------------------------------------------------------
// The Hi-Z pyramid of the exact splat's visibility walk.
// ---------------------------------------------------------------------------

fn hizSize(lv: u32) -> vec2u {
  let tile = 1u << lv;
  return vec2u((cfg.pw + tile - 1u) / tile, (cfg.ph + tile - 1u) / tile);
}

fn hizOffset(lv: u32) -> u32 {
  var o = 0u;
  for (var l = 1u; l < lv; l++) {
    let sz = hizSize(l);
    o += sz.x * sz.y;
  }
  return o;
}

// The union of the bounds of the level lv tiles under the plate pixel box [u0, u1] by [v0, v1], empty where the box lies off the plate.
fn hizBound(lv: u32, u0: f32, u1: f32, v0: f32, v1: f32) -> vec4f {
  var b = vec4f(3.0e38, -1.0, -1.0, 3.0e38);
  if (u1 < 0.0 || v1 < 0.0 || u0 >= f32(cfg.pw) || v0 >= f32(cfg.ph)) {
    return b;
  }
  let tile = f32(1u << lv);
  let sz = hizSize(lv);
  let o = hizOffset(lv);
  let tx0 = u32(max(u0, 0.0) / tile);
  let ty0 = u32(max(v0, 0.0) / tile);
  let tx1 = min(u32(min(u1, f32(cfg.pw) - 1.0) / tile), sz.x - 1u);
  let ty1 = min(u32(min(v1, f32(cfg.ph) - 1.0) / tile), sz.y - 1u);
  for (var ty = ty0; ty <= ty1; ty++) {
    for (var tx = tx0; tx <= tx1; tx++) {
      let t = hizTiles[o + ty * sz.x + tx];
      b = vec4f(min(b.x, t.x), max(b.y, t.y), max(b.z, t.z), min(b.w, t.w));
    }
  }
  return b;
}

// One thread per tile of level ring.x: level 1 from the plates' 2 by 2 pixels, higher levels from the 2 by 2 tiles below.
@compute @workgroup_size(8, 8)
fn hizBuild(@builtin(global_invocation_id) gid: vec3u) {
  let lv = ring.x;
  let sz = hizSize(lv);
  if (gid.x >= sz.x || gid.y >= sz.y) {
    return;
  }
  var b = vec4f(3.0e38, -1.0, -1.0, 3.0e38);
  if (lv == 1u) {
    let plane = cfg.pw * cfg.ph;
    for (var dy = 0u; dy < 2u; dy++) {
      for (var dx = 0u; dx < 2u; dx++) {
        let u = gid.x * 2u + dx;
        let v = gid.y * 2u + dy;
        if (u >= cfg.pw || v >= cfg.ph) {
          continue;
        }
        for (var li = 0u; li < cfg.layers; li++) {
          let q = plateInvZ[li * plane + v * cfg.pw + u];
          if (q < 0.0) {
            continue;
          }
          if (li + 1u == cfg.layers) {
            b.z = max(b.z, q);
            b.w = min(b.w, q);
          } else {
            b.x = min(b.x, q);
            b.y = max(b.y, q);
          }
        }
      }
    }
  } else {
    let below = hizSize(lv - 1u);
    let o = hizOffset(lv - 1u);
    for (var dy = 0u; dy < 2u; dy++) {
      for (var dx = 0u; dx < 2u; dx++) {
        let tx = gid.x * 2u + dx;
        let ty = gid.y * 2u + dy;
        if (tx >= below.x || ty >= below.y) {
          continue;
        }
        let t = hizTiles[o + ty * below.x + tx];
        b = vec4f(min(b.x, t.x), max(b.y, t.y), max(b.z, t.z), min(b.w, t.w));
      }
    }
  }
  hizTiles[hizOffset(lv) + gid.y * sz.x + gid.x] = b;
}

// ---------------------------------------------------------------------------
// The lens.
// ---------------------------------------------------------------------------

// Radius of the iris edge at polar angle phi in stop UV units, polygon_edge_radius of engine/lensed-core/src/iris.rs.
fn dofIrisEdge(phi: f32) -> f32 {
  let s = cfg.irisScale;
  if (cfg.irisBlades < 3u) {
    return s;
  }
  let n = f32(cfg.irisBlades);
  let sector = 2.0 * TRACE_PI / n;
  let a = phi - cfg.irisRotation;
  let rel = a - sector * floor(a / sector) - 0.5 * sector;
  let polygon = s * cos(TRACE_PI / n) / cos(rel);
  return mix(polygon, s, clamp(cfg.irisRoundness, 0.0, 1.0));
}

struct Landing {
  x: vec2f,
  stopUV: vec2f,
  // The ray's hits on the first and the last surface, lens x and y in mm.
  front: vec2f,
  rear: vec2f,
  rel: f32,
  alive: bool,
};

// The ray through entrance pupil plane point e (mm) with slope t, traced at wavelength index wave to the sensor without clipping: where it lands, its stop point, and its worst rim ratio.
fn landAt(e: vec2f, t: vec2f, wave: u32) -> Landing {
  var out: Landing;
  out.alive = false;
  let l = sqrt(dot(t, t) + 1.0);
  let d = vec3f(t, 1.0) / l;
  // The ray starts 1 mm in front of the first surface, so it meets that surface as a ray from its source would.
  let back = (cfg.zEp - (cfg.frontZ - 1.0)) / d.z;
  let o = vec3f(e - back * d.xy, cfg.zEp - back * d.z);
  let r = traceRay(o, d, wave, 0u, cfg.encCount, false, vec2f(0.0));
  if (!r.alive || r.dir.z == 0.0) {
    return out;
  }
  let s = (cfg.sensorZ - r.pos.z) / r.dir.z;
  out.x = r.pos.xy + s * r.dir.xy;
  out.stopUV = r.stopUV;
  out.rel = r.relRadius;
  out.rear = r.pos.xy;
  let tf = intersectSurface(surfaces[0], o, d);
  out.front = o.xy + max(tf, 0.0) * d.xy;
  out.alive = true;
  return out;
}

// The screens are box filtered pyramids: level l has dustSize >> l texels per side, the levels one after another, the front's pyramid then the rear's.
fn dustLevelOffset(el: u32, l: u32) -> u32 {
  var total = 0u;
  var at = 0u;
  var n = cfg.dustSize;
  var k = 0u;
  loop {
    if (n == 0u) {
      break;
    }
    if (k == l) {
      at = total;
    }
    total += n * n;
    n = n >> 1u;
    k++;
  }
  return el * total + at;
}

// Level l of element el's screen at screen coordinates uv, bilinear, 1 outside the screen.
fn dustLevel(el: u32, l: u32, uv: vec2f) -> f32 {
  let n = max(cfg.dustSize >> l, 1u);
  let c = select(cfg.frontC, cfg.rearC, el == 1u);
  if (abs(uv.x) > c || abs(uv.y) > c) {
    return 1.0;
  }
  let fx = clamp((uv.x / c + 1.0) * 0.5 * f32(n) - 0.5, 0.0, f32(n) - 1.001);
  let fy = clamp((1.0 - uv.y / c) * 0.5 * f32(n) - 0.5, 0.0, f32(n) - 1.001);
  let x0 = u32(fx);
  let y0 = u32(fy);
  let x1 = min(x0 + 1u, n - 1u);
  let y1 = min(y0 + 1u, n - 1u);
  let ax = fx - f32(x0);
  let ay = fy - f32(y0);
  let o = dustLevelOffset(el, l);
  return mix(mix(dustTex[o + y0 * n + x0], dustTex[o + y0 * n + x1], ax), mix(dustTex[o + y1 * n + x0], dustTex[o + y1 * n + x1], ax), ay);
}

// Element el's screen averaged over a square patch of area patchArea (screen units squared) centered at uv: 4 by 4 taps on the level whose texel is a quarter to a half of the patch's side.
fn dustPatch(el: u32, uv: vec2f, patchArea: f32) -> f32 {
  let c = select(cfg.frontC, cfg.rearC, el == 1u);
  let texel = 2.0 * c / f32(cfg.dustSize);
  let side = sqrt(max(patchArea, 0.0));
  if (side <= texel) {
    return dustLevel(el, 0u, uv);
  }
  let l = u32(clamp(floor(log2(side / (4.0 * texel))), 0.0, f32(countTrailingZeros(cfg.dustSize))));
  var sum = 0.0;
  for (var j = 0u; j < 4u; j++) {
    for (var i = 0u; i < 4u; i++) {
      let off = (vec2f(f32(i), f32(j)) - 1.5) * 0.25 * side;
      sum += dustLevel(el, l, uv + off);
    }
  }
  return sum / 16.0;
}

// The transmission of both screens for a sample at screen coordinates fr (front xy, rear zw) covering patches of area patches.x on the front and patches.y on the rear.
fn dustTransmission(fr: vec4f, patches: vec2f) -> f32 {
  if (cfg.dustOn == 0u) {
    return 1.0;
  }
  return dustPatch(0u, fr.xy, patches.x) * dustPatch(1u, fr.zw, patches.y);
}

// Whether a ray with these rim ratio and stop coordinates passes every aperture.
fn passes(rel: f32, stopUV: vec2f) -> bool {
  return rel <= 1.0 && dofIrisEdge(atan2(stopUV.y, stopUV.x)) >= length(stopUV);
}

// ---------------------------------------------------------------------------
// The pupil window.
// ---------------------------------------------------------------------------

struct StopHit {
  uv: vec2f,
  ok: bool,
};

// The stop point, in stop units, of the ray from lens space point sp (x, y, and its distance in front of the entrance pupil plane in mm) through entrance pupil plane point e, traced without clipping.
fn windowStop(e: vec2f, sp: vec3f, wave: u32) -> StopHit {
  let L = landAt(e, (e - sp.xy) / sp.z, wave);
  return StopHit(L.stopUV, L.alive);
}

struct WindowSolve {
  e: vec2f,
  ok: bool,
};

// The entrance pupil plane point whose ray crosses the stop at goal, by quasi Newton steps from e0: the Jacobian of e0 by one sided differences of a hundredth of the entrance pupil radius, updated after each step by Broyden's rank one update (Broyden 1965).
// Each difference steps by +h, or by -h where the ray at +h does not trace, so a start at the edge of the traceable region takes its Jacobian from inside it.
fn windowSolve(goal: vec2f, e0: vec2f, sp: vec3f, wave: u32) -> WindowSolve {
  let h = 1e-2 * max(cfg.rEp, 1e-3);
  // The start, its two offsets by +h, and those by -h where the offset by +h fails, traced through one call of windowStop.
  var hits: array<StopHit, 5>;
  for (var k = 0u; k < 5u; k++) {
    hits[k] = StopHit(vec2f(0.0), false);
    if ((k == 3u && hits[1].ok) || (k == 4u && hits[2].ok)) {
      continue;
    }
    var ep = e0;
    if (k == 1u) {
      ep = e0 + vec2f(h, 0.0);
    } else if (k == 2u) {
      ep = e0 + vec2f(0.0, h);
    } else if (k == 3u) {
      ep = e0 - vec2f(h, 0.0);
    } else if (k == 4u) {
      ep = e0 - vec2f(0.0, h);
    }
    hits[k] = windowStop(ep, sp, wave);
  }
  let f0 = hits[0];
  var b = hits[1];
  var hb = h;
  if (!b.ok) {
    b = hits[3];
    hb = -h;
  }
  var c = hits[2];
  var hc = h;
  if (!c.ok) {
    c = hits[4];
    hc = -h;
  }
  if (!f0.ok || !b.ok || !c.ok) {
    return WindowSolve(e0, false);
  }
  var j00 = (b.uv.x - f0.uv.x) / hb;
  var j01 = (c.uv.x - f0.uv.x) / hc;
  var j10 = (b.uv.y - f0.uv.y) / hb;
  var j11 = (c.uv.y - f0.uv.y) / hc;
  var e = e0;
  var f = f0;
  for (var it = 0u; it < WINDOW_STEPS; it++) {
    let r = f.uv - goal;
    if (length(r) < WINDOW_TOL) {
      return WindowSolve(e, true);
    }
    let det = j00 * j11 - j01 * j10;
    if (det == 0.0) {
      return WindowSolve(e, false);
    }
    let de = -vec2f(j11 * r.x - j01 * r.y, -j10 * r.x + j00 * r.y) / det;
    e = e + de;
    let f1 = windowStop(e, sp, wave);
    if (!f1.ok) {
      return WindowSolve(e, false);
    }
    // The update makes the Jacobian map the step just taken onto the change of the stop point it gave.
    let du = f1.uv - f.uv - vec2f(j00 * de.x + j01 * de.y, j10 * de.x + j11 * de.y);
    let ss = dot(de, de);
    if (ss > 0.0) {
      j00 = j00 + du.x * de.x / ss;
      j01 = j01 + du.x * de.y / ss;
      j10 = j10 + du.y * de.x / ss;
      j11 = j11 + du.y * de.y / ss;
    }
    f = f1;
  }
  return WindowSolve(e, length(f.uv - goal) < WINDOW_TOL);
}

// The farthest point of the march from e0 (stop point uv0) toward stop point goal: its first step the whole way, each step solved by windowSolve, a failed step halved down to WINDOW_MIN_STEP of the way.
fn windowMarch(e0: vec2f, uv0: vec2f, goal: vec2f, sp: vec3f, wave: u32) -> vec2f {
  var e = e0;
  var t = 0.0;
  var dt = 1.0;
  loop {
    if (t >= 1.0 || dt < WINDOW_MIN_STEP) {
      break;
    }
    let t1 = min(t + dt, 1.0);
    let r = windowSolve(uv0 + (goal - uv0) * t1, e, sp, wave);
    if (r.ok) {
      e = r.e;
      t = t1;
      dt = min(2.0 * dt, 1.0);
    } else {
      dt = 0.5 * dt;
    }
  }
  return e;
}

// The state of pupilWindowGroup shared by its workgroup.
var<workgroup> winCenter: vec4f;
var<workgroup> winFound: u32;
var<workgroup> winPts: array<vec2f, WINDOW_POINTS>;
var<workgroup> winOut: vec4f;
// Per thread, the stop distance, lattice index, and stop point of the nearest traceable seed it traced.
var<workgroup> seedDist: array<f32, 64>;
var<workgroup> seedIndex: array<u32, 64>;
var<workgroup> seedUV: array<vec2f, 64>;
var<workgroup> seedFound: u32;

// Point i of the seed lattice at scale span: column i % WINDOW_SEED and row i / WINDOW_SEED over the pupil grid of half width span cfg.reach.
fn seedPoint(i: u32, span: f32) -> vec2f {
  return (vec2f((2.0 * f32(i % WINDOW_SEED) + 1.0) / f32(WINDOW_SEED), (2.0 * f32(i / WINDOW_SEED) + 1.0) / f32(WINDOW_SEED)) - 1.0) * span * cfg.reach;
}

// The pupil window of a source at sp at wavelength index wave, pupil_window of lensed_pack: the center (xy) and half widths (zw) in mm, on the entrance pupil plane, of the box its pupil grid spans.
// Called by every thread of a workgroup of `size` threads, at least WINDOW_POINTS and at most 64, lid its local index.
// The seed is the traceable point nearest the stop center among the axis point and a WINDOW_SEED lattice over the pupil grid of half width cfg.reach, else among that lattice scaled by 2, 4, then 8; a tie goes to the axis, then to the lattice point of the lowest index.
// Thread k traces the lattice points k, k + size, and so on, and thread 0 takes the nearest of the threads' seeds and marches from it to the stop center.
// Thread k then marches toward point k of the iris's circumscribed circle, and the box bounds the points reached, its half widths over cos(pi / WINDOW_POINTS).
// Without a seed or a traceable center the window is the axis centered pupil grid of half width cfg.reach.
fn pupilWindowGroup(sp: vec3f, wave: u32, lid: u32, size: u32) -> vec4f {
  let axis = windowStop(vec2f(0.0), sp, wave);
  var e0 = vec2f(0.0);
  var uv0 = axis.uv;
  var best = select(3.0e38, length(axis.uv), axis.ok);
  var found = axis.ok;
  // Whether a seed was found by the last lattice, as thread 0 found it, the same for every thread.
  var seeded = false;
  var span = 1.0;
  for (var lv = 0u; lv < 4u; lv++) {
    if (lv > 0u && seeded) {
      break;
    }
    var d = 3.0e38;
    var di = 0xffffffffu;
    var duv = vec2f(0.0);
    for (var i = lid; i < WINDOW_SEED * WINDOW_SEED; i += size) {
      let f = windowStop(seedPoint(i, span), sp, wave);
      if (f.ok && length(f.uv) < d) {
        d = length(f.uv);
        di = i;
        duv = f.uv;
      }
    }
    seedDist[lid] = d;
    seedIndex[lid] = di;
    seedUV[lid] = duv;
    workgroupBarrier();
    if (lid == 0u) {
      var gd = 3.0e38;
      var gi = 0xffffffffu;
      var gk = 0u;
      for (var k = 0u; k < size; k++) {
        if (seedIndex[k] != 0xffffffffu && (seedDist[k] < gd || (seedDist[k] == gd && seedIndex[k] < gi))) {
          gd = seedDist[k];
          gi = seedIndex[k];
          gk = k;
        }
      }
      if (gi != 0xffffffffu && gd < best) {
        best = gd;
        e0 = seedPoint(gi, span);
        uv0 = seedUV[gk];
        found = true;
      }
      seedFound = select(0u, 1u, found);
    }
    seeded = workgroupUniformLoad(&seedFound) == 1u;
    span = 2.0 * span;
  }
  if (lid == 0u) {
    winFound = 0u;
  }
  // Two legs through one call of windowMarch: thread 0 marches from the seed to the stop center, then each thread below WINDOW_POINTS marches from the center toward its point of the iris circle.
  var ok = 0u;
  var c = vec4f(0.0);
  for (var leg = 0u; leg < 2u; leg++) {
    var go = lid == 0u && seeded;
    var start = e0;
    var startUV = uv0;
    var goal = vec2f(0.0);
    if (leg == 1u) {
      go = ok == 1u && lid < WINDOW_POINTS;
      start = c.xy;
      startUV = c.zw;
      let a = 2.0 * TRACE_PI * f32(lid) / f32(WINDOW_POINTS);
      goal = min(cfg.irisScale, 1.0) * vec2f(cos(a), sin(a));
    }
    var reached = start;
    if (go) {
      reached = windowMarch(start, startUV, goal, sp, wave);
    }
    if (leg == 0u) {
      if (go) {
        let fc = windowStop(reached, sp, wave);
        winCenter = vec4f(reached, fc.uv);
        winFound = select(0u, 1u, fc.ok);
      }
      ok = workgroupUniformLoad(&winFound);
      c = winCenter;
    } else if (go) {
      winPts[lid] = reached;
    }
  }
  workgroupBarrier();
  if (lid == 0u) {
    if (ok == 1u) {
      var lo = c.xy;
      var hi = c.xy;
      for (var k = 0u; k < WINDOW_POINTS; k++) {
        lo = min(lo, winPts[k]);
        hi = max(hi, winPts[k]);
      }
      winOut = vec4f(0.5 * (lo + hi), 0.5 * (hi - lo) / cos(TRACE_PI / f32(WINDOW_POINTS)));
    } else {
      winOut = vec4f(0.0, 0.0, cfg.reach, cfg.reach);
    }
  }
  return workgroupUniformLoad(&winOut);
}

// One workgroup per source of the chunk and wavelength: its pupil window into meshStrides, in kernel mode at its record's wavelength, else at traced wavelength workgroup y.
// In kernel mode with cfg.windowRecs above 0 the window is the record's entry there, else it is searched (pupilWindowGroup).
@compute @workgroup_size(16)
fn meshWindow(@builtin(workgroup_id) wid: vec3u, @builtin(local_invocation_index) lid: u32) {
  let s = wid.x;
  if (s >= ring.w || wid.y >= cfg.waves) {
    return;
  }
  var wave = wid.y;
  if (cfg.kernelN > 0u) {
    wave = meshWave(ring.z + s);
  }
  var w: vec4f;
  if (cfg.kernelN > 0u && cfg.windowRecs > 0u) {
    w = srcRecs[cfg.windowRecs + ring.z + s];
  } else {
    w = pupilWindowGroup(meshSource(ring.z + s).sp, wave, lid, 16u);
  }
  if (lid == 0u) {
    let o = strideBase(s) + 1u + 4u * wid.y;
    meshStrides[o] = bitcast<u32>(w.x);
    meshStrides[o + 1u] = bitcast<u32>(w.y);
    meshStrides[o + 2u] = bitcast<u32>(w.z);
    meshStrides[o + 3u] = bitcast<u32>(w.w);
  }
}

// The pupil window of source s of the chunk at the wavelength traced (meshWindow).
fn meshWindowOf(s: u32) -> vec4f {
  let o = strideBase(s) + 1u + 4u * select(cfg.wave, 0u, cfg.kernelN > 0u);
  return vec4f(bitcast<f32>(meshStrides[o]), bitcast<f32>(meshStrides[o + 1u]), bitcast<f32>(meshStrides[o + 2u]), bitcast<f32>(meshStrides[o + 3u]));
}

// The wavelength index of traced wavelength slot s.
fn slotWave(s: u32) -> u32 {
  return u32(slotTable[s].w);
}

// ---------------------------------------------------------------------------
// The mesh: kernels (kernel mode) and the exact splat of full mode.
// ---------------------------------------------------------------------------

// The transmission of the nearer plates along the ray from the source at inverse depth q0 on layer li toward pupil point em (m) with slope tt.
// The ray crosses the plate camera center's plane at em - tt dz; with Hi-Z on, blocks of steps whose tiles hold no depth in their range are skipped.
fn visibility(em: vec2f, tt: vec2f, q0: f32, li: u32) -> f32 {
  let plane = cfg.pw * cfg.ph;
  let ec = em - tt * (cfg.anchorDz / 1000.0);
  let qs = q0 * 1.0001;
  let span = max(abs(cfg.fx * ec.x * cfg.qMax), abs(cfg.fy * ec.y * cfg.qMax));
  let steps = u32(max(ceil(2.0 * span), 1.0));
  let hiz = (cfg.flags & FLAG_HIZ) != 0u;
  var qPrev = qs;
  var transmit = 1.0;
  var s = 1u;
  loop {
    if (s > steps) {
      break;
    }
    if (hiz) {
      var skipped = false;
      for (var lv = cfg.hizLevels; lv >= 1u; lv--) {
        let n = 2u * (1u << lv);
        if (s + n - 1u > steps) {
          continue;
        }
        let qa = qs + (cfg.qMax - qs) * f32(s) / f32(steps);
        let qb = qs + (cfg.qMax - qs) * f32(s + n - 1u) / f32(steps);
        let ua = cfg.cx + cfg.fx * (ec.x * qa - tt.x);
        let va = cfg.cy - cfg.fy * (ec.y * qa - tt.y);
        let ub = cfg.cx + cfg.fx * (ec.x * qb - tt.x);
        let vb = cfg.cy - cfg.fy * (ec.y * qb - tt.y);
        let bd = hizBound(lv, min(ua, ub), max(ua, ub), min(va, vb), max(va, vb));
        let shellClear = bd.y <= qPrev || bd.x > qb;
        let solidClear = bd.z <= qPrev || bd.w > qb;
        if (shellClear && solidClear) {
          s += n;
          qPrev = qb;
          skipped = true;
          break;
        }
      }
      if (skipped) {
        continue;
      }
    }
    let q = qs + (cfg.qMax - qs) * f32(s) / f32(steps);
    if (q > qPrev) {
      let uu = cfg.cx + cfg.fx * (ec.x * q - tt.x);
      let vv = cfg.cy - cfg.fy * (ec.y * q - tt.y);
      if (uu >= 0.0 && vv >= 0.0 && uu < f32(cfg.pw) && vv < f32(cfg.ph)) {
        let pp = u32(vv) * cfg.pw + u32(uu);
        for (var lo = 0u; lo < cfg.layers; lo++) {
          let sdep = plateInvZ[lo * plane + pp];
          let own = lo == li && sdep < q0 * cfg.selfTol;
          if (!own && sdep >= 0.0 && qPrev < sdep && sdep <= q) {
            transmit *= 1.0 - clamp(plateRgba[lo * plane + pp].a, 0.0, 1.0);
          }
        }
      }
      qPrev = q;
      if (transmit < 1e-4) {
        return 0.0;
      }
    }
    s++;
  }
  return transmit;
}

struct MeshSource {
  // The source point: lens space x and y in mm, and its distance in front of the entrance pupil plane in mm.
  sp: vec3f,
  q0: f32,
  li: u32,
  ex: vec3f,
};

// Source n of the chunk: its plate point at its inverse depth (10 km for a point at infinity), and its light times the wavelength's channel weights.
fn meshSource(n: u32) -> MeshSource {
  let a = srcRecs[2u * n];
  let b = srcRecs[2u * n + 1u];
  var out: MeshSource;
  let zMm = 1000.0 / max(a.z, 1e-4);
  out.sp = vec3f((a.x - cfg.cx) / cfg.fx * zMm, -(a.y - cfg.cy) / cfg.fy * zMm, zMm + cfg.anchorDz);
  out.q0 = a.z;
  out.li = u32(a.w);
  out.ex = b.xyz * cfg.waveWeight;
  return out;
}

// The wavelength index source n is traced at: its record's in kernel mode, cfg.wave otherwise.
fn meshWave(n: u32) -> u32 {
  if (cfg.kernelN > 0u) {
    return u32(srcRecs[2u * n].w);
  }
  return cfg.wave;
}

// Vertex (i, j) of the mesh pupil grid of source s of the chunk, over its pupil window.
fn meshPupil(s: u32, i: u32, j: u32) -> vec2f {
  let g = f32(cfg.meshGrid);
  let w = meshWindowOf(s);
  return w.xy + vec2f(2.0 * f32(i) / g - 1.0, 2.0 * f32(j) / g - 1.0) * w.zw;
}

// Vertex index of thread t on a lattice of stride k over the (meshGrid + 1)^2 vertices, or side * side when t is past the lattice.
fn latticeVertex(t: u32, k: u32) -> u32 {
  let g = cfg.meshGrid;
  let n = g / k + 1u;
  if (t >= n * n) {
    return (g + 1u) * (g + 1u);
  }
  return (t / n) * k * (g + 1u) + (t % n) * k;
}

// ring.x 0 traces the coarse lattice; ring.x 1 traces the rest of the source's own stride lattice (meshStrides, from meshBox).
// Each vertex records where its ray lands, its stop point and rim ratio, its transmission (the visibility walk of a source in source mode), and cos^3 of its slope, the flux its pupil cell receives per unit area (Lambert's cosine law at the source and at the pupil plane).
@compute @workgroup_size(64)
fn meshVerts(@builtin(global_invocation_id) gid: vec3u) {
  let g = cfg.meshGrid;
  let side = g + 1u;
  let s = gid.y;
  if (s >= ring.w) {
    return;
  }
  let cs = max(g / MESH_MIN_CELLS, 1u);
  var k = cs;
  if (ring.x != 0u) {
    k = meshStrides[strideBase(s)] & 0xffffu;
  }
  let vtx = latticeVertex(gid.x, k);
  if (vtx >= side * side) {
    return;
  }
  let vi = vtx % side;
  let vj = vtx / side;
  if (ring.x != 0u && vi % cs == 0u && vj % cs == 0u) {
    return;
  }
  let ms = meshSource(ring.z + s);
  let sp = ms.sp;
  let e = meshPupil(s, vi, vj);
  let tt = (e - sp.xy) / sp.z;
  let base = (s * side * side + vtx) * VREC;
  let L = landAt(e, tt, meshWave(ring.z + s));
  if (!L.alive) {
    meshVertsBuf[base] = vec4f(0.0);
    meshVertsBuf[base + 1u] = vec4f(0.0);
    meshVertsBuf[base + 3u] = vec4f(0.0);
    return;
  }
  var transmit = 1.0;
  if (cfg.kernelN == 0u) {
    transmit = visibility(e / 1000.0, tt, ms.q0, ms.li);
  }
  meshVertsBuf[base] = vec4f(L.x, L.stopUV);
  meshVertsBuf[base + 1u] = vec4f(L.rel, transmit, cos3Slope(tt), 1.0);
  meshVertsBuf[base + 2u] = vec4f(L.front / max(cfg.frontR, 1e-6), L.rear / max(cfg.rearR, 1e-6));
}

// One thread per vertex: its brightness weight, the flux per unit pupil area over the sensor area the mesh covers per unit cell there, so the light of a cell is spread over its image as its density.
@compute @workgroup_size(64)
fn meshShape(@builtin(global_invocation_id) gid: vec3u) {
  let g = cfg.meshGrid;
  let side = g + 1u;
  let s = gid.y;
  if (s >= ring.w) {
    return;
  }
  let base = s * side * side;
  let k = meshStrides[strideBase(s)] & 0xffffu;
  let vtx = latticeVertex(gid.x, k);
  if (vtx >= side * side) {
    return;
  }
  let rec = meshVertsBuf[(base + vtx) * VREC + 1u];
  if (rec.w == 0.0) {
    return;
  }
  let i = vtx % side;
  let j = vtx / side;
  let toPx = vec2f(-f32(cfg.ow) / cfg.sw, f32(cfg.oh) / cfg.sh);
  let here = meshVertsBuf[(base + vtx) * VREC].xy * toPx;
  var dxi = vec2f(0.0);
  var dxj = vec2f(0.0);
  var ok = 0u;
  {
    let ip = min(i + k, g);
    let im = select(i - k, 0u, i < k);
    let rp = meshVertsBuf[(base + j * side + ip) * VREC + 1u].w > 0.0 && ip != i;
    let rm = meshVertsBuf[(base + j * side + im) * VREC + 1u].w > 0.0 && im != i;
    let xp = meshVertsBuf[(base + j * side + ip) * VREC].xy * toPx;
    let xm = meshVertsBuf[(base + j * side + im) * VREC].xy * toPx;
    if (rp && rm) {
      dxi = (xp - xm) * f32(k) / f32(ip - im);
      ok++;
    } else if (rp) {
      dxi = xp - here;
      ok++;
    } else if (rm) {
      dxi = here - xm;
      ok++;
    }
  }
  {
    let jp = min(j + k, g);
    let jm = select(j - k, 0u, j < k);
    let rp = meshVertsBuf[(base + jp * side + i) * VREC + 1u].w > 0.0 && jp != j;
    let rm = meshVertsBuf[(base + jm * side + i) * VREC + 1u].w > 0.0 && jm != j;
    let xp = meshVertsBuf[(base + jp * side + i) * VREC].xy * toPx;
    let xm = meshVertsBuf[(base + jm * side + i) * VREC].xy * toPx;
    if (rp && rm) {
      dxj = (xp - xm) * f32(k) / f32(jp - jm);
      ok++;
    } else if (rp) {
      dxj = xp - here;
      ok++;
    } else if (rm) {
      dxj = here - xm;
      ok++;
    }
  }
  let jac = abs(dxi.x * dxj.y - dxi.y * dxj.x);
  var weight = -1.0;
  if (ok == 2u && jac > 0.0) {
    weight = rec.z / jac;
  }
  meshVertsBuf[(base + vtx) * VREC + 3u] = vec4f(weight, 0.0, 0.0, 0.0);
}

// The share of a sample inside the rim (rel <= 1) and the iris: each edge's signed distance through a ramp as wide as the finer of one pixel and one pupil cell.
// dRel and dSt are the changes of rel and of the stop point per pixel; cellRel and cellIris the changes of rel and of the iris edge distance over the triangle's pupil cell.
// Over a pixel the ramp is the edge box filtered over the pixel, so a large image's rim changes smoothly as it grows; over a pupil cell it is the edge box filtered over the cell, so a small image passes the aperture's true area.
// perPixel false takes the pupil cell ramps alone, for a triangle whose image has no area at float32 resolution.
fn meshCoverage(rel: f32, st: vec2f, dRel: vec2f, dStX: vec2f, dStY: vec2f, cellRel: f32, cellIris: f32, perPixel: bool) -> f32 {
  let gRim = select(cellRel, min(length(dRel), cellRel), perPixel);
  var cov = select(select(0.0, 1.0, rel <= 1.0), clamp(0.5 + (1.0 - rel) / gRim, 0.0, 1.0), gRim > 1e-9);
  if (cov <= 0.0) {
    return 0.0;
  }
  let e0 = dofIrisEdge(atan2(st.y, st.x)) - length(st);
  var gIris = cellIris;
  if (perPixel) {
    let h = 0.25;
    let sx = st + dStX * h;
    let sy = st + dStY * h;
    let ex = dofIrisEdge(atan2(sx.y, sx.x)) - length(sx);
    let ey = dofIrisEdge(atan2(sy.y, sy.x)) - length(sy);
    gIris = min(length(vec2f(ex - e0, ey - e0)) / h, cellIris);
  }
  cov *= select(select(0.0, 1.0, e0 >= 0.0), clamp(0.5 + e0 / gIris, 0.0, 1.0), gIris > 1e-9);
  return cov;
}

// The distance from the stop center to the triangle of stop points a, b, c, 0 when the triangle holds the center.
fn stopDistance(a: vec2f, b: vec2f, c: vec2f) -> f32 {
  let ca = (b.x - a.x) * (-a.y) - (b.y - a.y) * (-a.x);
  let cb = (c.x - b.x) * (-b.y) - (c.y - b.y) * (-b.x);
  let cc = (a.x - c.x) * (-c.y) - (a.y - c.y) * (-c.x);
  if ((ca >= 0.0 && cb >= 0.0 && cc >= 0.0) || (ca <= 0.0 && cb <= 0.0 && cc <= 0.0)) {
    return 0.0;
  }
  return min(min(segmentDistance(a, b), segmentDistance(b, c)), segmentDistance(c, a));
}

// The distance from the origin to the segment from a to b.
fn segmentDistance(a: vec2f, b: vec2f) -> f32 {
  let d = b - a;
  let t = clamp(-dot(a, d) / max(dot(d, d), 1e-30), 0.0, 1.0);
  return length(a + t * d);
}

// The iris edge distance of a vertex's stop point.
fn irisDistance(st: vec2f) -> f32 {
  return dofIrisEdge(atan2(st.y, st.x)) - length(st);
}

fn addScattered(i: u32, v: f32) {
  var old = atomicLoad(&scattered[i]);
  loop {
    let r = atomicCompareExchangeWeak(&scattered[i], old, bitcast<u32>(bitcast<f32>(old) + v));
    if (r.exchanged) {
      break;
    }
    old = r.old_value;
  }
}

// Light w times ex into pixel (px, py): of the kernel window kWin, one plane per channel, in kernel mode; of the output otherwise.
fn splatPixel(px: i32, py: i32, w: f32, ex: vec3f) {
  if (cfg.kernelN > 0u) {
    let n = i32(cfg.kernelN);
    if (px < 0 || py < 0 || px >= n || py >= n) {
      return;
    }
    if (binPixel(px, py, w)) {
      return;
    }
    let plane = cfg.kernelN * cfg.kernelN;
    let o = kWin * 3u * plane + u32(py) * cfg.kernelN + u32(px);
    addScattered(o, w * ex.x);
    addScattered(o + plane, w * ex.y);
    addScattered(o + 2u * plane, w * ex.z);
    return;
  }
  if (px < 0 || py < 0 || px >= i32(cfg.ow) || py >= i32(cfg.oh)) {
    return;
  }
  let o = (u32(py) * cfg.ow + u32(px)) * 3u;
  addScattered(o, w * ex.x);
  addScattered(o + 1u, w * ex.y);
  addScattered(o + 2u, w * ex.z);
}

// Light w times ex into the 4 by 4 pixels around point p (pixel units, centers at half integers) by cubic B-spline weights.
fn splatSpline(p: vec2f, w: f32, ex: vec3f) {
  let ctr = p - 0.5;
  let c0 = floor(ctr);
  let f = ctr - c0;
  let f2 = f * f;
  let f3 = f2 * f;
  let bx = array<f32, 4>((1.0 - f.x) * (1.0 - f.x) * (1.0 - f.x) / 6.0, (3.0 * f3.x - 6.0 * f2.x + 4.0) / 6.0, (-3.0 * f3.x + 3.0 * f2.x + 3.0 * f.x + 1.0) / 6.0, f3.x / 6.0);
  let by = array<f32, 4>((1.0 - f.y) * (1.0 - f.y) * (1.0 - f.y) / 6.0, (3.0 * f3.y - 6.0 * f2.y + 4.0) / 6.0, (-3.0 * f3.y + 3.0 * f2.y + 3.0 * f.y + 1.0) / 6.0, f3.y / 6.0);
  for (var dy = 0; dy < 4; dy++) {
    for (var dx = 0; dx < 4; dx++) {
      splatPixel(i32(c0.x) + dx - 1, i32(c0.y) + dy - 1, w * bx[dx] * by[dy], ex);
    }
  }
}

// Queues light w at point p for the spline splat of meshRaster.
// A cell's two triangles queue at most 6 points: 3 corners each, or 1 centroid each.
fn queueSpline(p: vec2f, w: f32) {
  if (splineCount < 6u) {
    splinePoints[splineCount] = vec3f(p, w);
    splineCount += 1u;
  }
}

// A triangle with a corner whose ray misses a surface or reflects totally: each live corner that passes the rims and the iris carries a third of the triangle's light to its landing.
// A dead corner lies outside a rim, so it carries none, and the share of the cell inside the apertures is kept as the corners sample it.
fn splatCorners(a: u32, b: u32, c: u32, ex: vec3f, stride: f32) {
  let g = f32(cfg.meshGrid);
  let cell = (2.0 * meshHalf.x / g * stride) * (2.0 * meshHalf.y / g * stride);
  let toPx = vec2f(-f32(cfg.ow) / cfg.sw, f32(cfg.oh) / cfg.sh);
  let off = vec2f(0.5 * f32(cfg.ow), 0.5 * f32(cfg.oh));
  let corners = array<u32, 3>(a, b, c);
  for (var k = 0u; k < 3u; k++) {
    let v0 = meshVertsBuf[corners[k]];
    let v1 = meshVertsBuf[corners[k] + 1u];
    if (v1.w == 0.0 || !passes(v1.x, v0.zw)) {
      continue;
    }
    var p = v0.xy * toPx + off;
    if (cfg.kernelN > 0u) {
      p = p * cfg.kernelScale + kOff;
    }
    let v2 = meshVertsBuf[corners[k] + 2u];
    let w = 0.5 * cell * v1.z / 3.0 * v1.y * dustTransmission(v2, vec2f(0.0));
    queueSpline(p, w);
  }
}

fn splatTriangle(a: u32, b: u32, c: u32, ia: vec2u, ib: vec2u, ic: vec2u, ex: vec3f, sp: vec3f, q0: f32, li: u32, stride: f32) {
  let A0 = meshVertsBuf[a];
  let A1 = meshVertsBuf[a + 1u];
  let B0 = meshVertsBuf[b];
  let B1 = meshVertsBuf[b + 1u];
  let C0 = meshVertsBuf[c];
  let C1 = meshVertsBuf[c + 1u];
  if (A1.w == 0.0 || B1.w == 0.0 || C1.w == 0.0) {
    splatCorners(a, b, c, ex, stride);
    return;
  }
  let A2 = meshVertsBuf[a + 2u];
  let B2 = meshVertsBuf[b + 2u];
  let C2 = meshVertsBuf[c + 2u];
  // The triangle's area on the front and rear elements in screen units.
  let elementArea = vec2f(0.5 * abs((B2.x - A2.x) * (C2.y - A2.y) - (C2.x - A2.x) * (B2.y - A2.y)), 0.5 * abs((B2.z - A2.z) * (C2.w - A2.w) - (C2.z - A2.z) * (B2.w - A2.w)));
  // The corners' brightness weights, normalized so the triangle's light is unchanged.
  var shape = vec3f(1.0);
  let wA = meshVertsBuf[a + 3u].x;
  let wB = meshVertsBuf[b + 3u].x;
  let wC = meshVertsBuf[c + 3u].x;
  if (wA > 0.0 && wB > 0.0 && wC > 0.0) {
    shape = vec3f(wA, wB, wC) * 3.0 / (wA + wB + wC);
  }
  let toPx = vec2f(-f32(cfg.ow) / cfg.sw, f32(cfg.oh) / cfg.sh);
  let off = vec2f(0.5 * f32(cfg.ow), 0.5 * f32(cfg.oh));
  var pa = A0.xy * toPx + off;
  var pb = B0.xy * toPx + off;
  var pc = C0.xy * toPx + off;
  var bound = vec2f(f32(cfg.ow), f32(cfg.oh));
  if (cfg.kernelN > 0u) {
    pa = pa * cfg.kernelScale + kOff;
    pb = pb * cfg.kernelScale + kOff;
    pc = pc * cfg.kernelScale + kOff;
    bound = vec2f(f32(cfg.kernelN));
  }
  let area = 0.5 * abs((pb.x - pa.x) * (pc.y - pa.y) - (pc.x - pa.x) * (pb.y - pa.y));
  let g = f32(cfg.meshGrid);
  let cell = (2.0 * meshHalf.x / g * stride) * (2.0 * meshHalf.y / g * stride);
  let light = 0.5 * cell * (A1.z + B1.z + C1.z) / 3.0;
  let mixed = max(max(A1.y, B1.y), C1.y) - min(min(A1.y, B1.y), C1.y) > 1e-3;
  let lo = max(floor(min(min(pa, pb), pc)), vec2f(0.0));
  let hi = min(ceil(max(max(pa, pb), pc)), bound);
  if (hi.x - lo.x > 2048.0 || hi.y - lo.y > 2048.0) {
    return;
  }
  let den = (pb.y - pc.y) * (pa.x - pc.x) + (pc.x - pb.x) * (pa.y - pc.y);
  // A triangle whose image is a point at float32 resolution (den 0, as for the sharply focused kernels of a small iris) keeps its light: it goes to the small triangle splat with the ramps over its pupil cell.
  let pointImage = den == 0.0;
  let sub = select(2u, meshSubK, meshSubK > 0u);
  // The changes of the barycentric weights per pixel, and from them of rel and of the stop point.
  let invDen = select(1.0 / den, 0.0, pointImage);
  let dwa = vec2f(pb.y - pc.y, pc.x - pb.x) * invDen;
  let dwb = vec2f(pc.y - pa.y, pa.x - pc.x) * invDen;
  let dwc = -dwa - dwb;
  let dRel = dwa * A1.x + dwb * B1.x + dwc * C1.x;
  let dStX = A0.zw * dwa.x + B0.zw * dwb.x + C0.zw * dwc.x;
  let dStY = A0.zw * dwa.y + B0.zw * dwb.y + C0.zw * dwc.y;
  let cellRel = max(max(abs(B1.x - A1.x), abs(C1.x - A1.x)), abs(C1.x - B1.x));
  let iA = irisDistance(A0.zw);
  let iB = irisDistance(B0.zw);
  let iC = irisDistance(C0.zw);
  let cellIris = max(max(abs(iB - iA), abs(iC - iA)), abs(iC - iB));
  // A triangle whose every point lies past a rim or past the iris by more than half its ramp is skipped: rel and the stop point are linear over it, and the iris edge lies within irisScale of the stop center.
  if (min(min(A1.x, B1.x), C1.x) >= 1.0 + 0.5 * cellRel || stopDistance(A0.zw, B0.zw, C0.zw) >= cfg.irisScale + 0.5 * cellIris) {
    return;
  }
  // A triangle under four pixels in area goes whole to the 4 by 4 pixels around its centroid by cubic B-spline weights, with its edge coverage and transmission at the centroid, so its energy moves continuously as the mesh moves.
  if (area < 4.0 || pointImage) {
    let relC = (A1.x + B1.x + C1.x) / 3.0;
    let stC = (A0.zw + B0.zw + C0.zw) / 3.0;
    let covC = meshCoverage(relC, stC, dRel, dStX, dStY, cellRel, cellIris, !pointImage);
    if (covC <= 0.0) {
      return;
    }
    var trC = (A1.y + B1.y + C1.y) / 3.0;
    if (mixed) {
      let e = (meshPupil(meshSrc, ia.x, ia.y) + meshPupil(meshSrc, ib.x, ib.y) + meshPupil(meshSrc, ic.x, ic.y)) / 3.0;
      trC = visibility(e / 1000.0, (e - sp.xy) / sp.z, q0, li);
    }
    trC *= covC * dustTransmission((A2 + B2 + C2) / 3.0, elementArea) * (shape.x + shape.y + shape.z) / 3.0;
    queueSpline((pa + pb + pc) / 3.0, light * trC);
    return;
  }
  let perSample = light / area / f32(sub * sub);
  for (var y = i32(lo.y); y < i32(hi.y); y++) {
    for (var x = i32(lo.x); x < i32(hi.x); x++) {
      var sum = 0.0;
      for (var sy = 0u; sy < sub; sy++) {
        for (var sx = 0u; sx < sub; sx++) {
          let q = vec2f(f32(x) + (f32(sx) + 0.5) / f32(sub), f32(y) + (f32(sy) + 0.5) / f32(sub));
          let wa = ((pb.y - pc.y) * (q.x - pc.x) + (pc.x - pb.x) * (q.y - pc.y)) / den;
          let wb = ((pc.y - pa.y) * (q.x - pc.x) + (pa.x - pc.x) * (q.y - pc.y)) / den;
          let wc = 1.0 - wa - wb;
          if (wa < 0.0 || wb < 0.0 || wc < 0.0) {
            continue;
          }
          let rel = wa * A1.x + wb * B1.x + wc * C1.x;
          let st = wa * A0.zw + wb * B0.zw + wc * C0.zw;
          let cov = meshCoverage(rel, st, dRel, dStX, dStY, cellRel, cellIris, true);
          if (cov <= 0.0) {
            continue;
          }
          var tr = cov * (wa * A1.y + wb * B1.y + wc * C1.y);
          if (mixed) {
            let e = wa * meshPupil(meshSrc, ia.x, ia.y) + wb * meshPupil(meshSrc, ib.x, ib.y) + wc * meshPupil(meshSrc, ic.x, ic.y);
            tr = cov * visibility(e / 1000.0, (e - sp.xy) / sp.z, q0, li);
          }
          tr *= dustTransmission(wa * A2 + wb * B2 + wc * C2, elementArea / (f32(sub * sub) * area));
          sum += tr * (wa * shape.x + wb * shape.y + wc * shape.z);
        }
      }
      if (sum > 0.0) {
        splatPixel(x, y, perSample * sum, ex);
      }
    }
  }
}

// The corners of each thread's share of a source's coarse lattice image, reduced over the workgroup by meshBox.
var<workgroup> boxLo: array<vec2f, 64>;
var<workgroup> boxHi: array<vec2f, 64>;

// One workgroup per source: the size of its image from the coarse lattice, and from it the vertex stride whose cells are at most meshCellPx output pixels across, with at least 32 cells across the grid; meshStrides[strideBase(s)] holds the stride and, in bits 20 to 27, the samples per pixel axis.
// Kernels take stride 1 and a sample count per pixel axis that grows as they shrink (about 48 over the diameter, 2 to 16), so their rasterized shape changes continuously with their size.
@compute @workgroup_size(64)
fn meshBox(@builtin(workgroup_id) wid: vec3u, @builtin(local_invocation_index) lid: u32) {
  let s = wid.x;
  let g = cfg.meshGrid;
  let side = g + 1u;
  let base = s * side * side;
  let toPx = vec2f(-f32(cfg.ow) / cfg.sw, f32(cfg.oh) / cfg.sh);
  var lo = vec2f(3.0e38);
  var hi = vec2f(-3.0e38);
  let cs = max(g / MESH_MIN_CELLS, 1u);
  let across = g / cs + 1u;
  if (s < ring.w) {
    for (var t = lid; t < across * across; t += 64u) {
      let v = (t / across) * cs * side + (t % across) * cs;
      if (meshVertsBuf[(base + v) * VREC + 1u].w > 0.0) {
        let p = meshVertsBuf[(base + v) * VREC].xy * toPx;
        lo = min(lo, p);
        hi = max(hi, p);
      }
    }
  }
  boxLo[lid] = lo;
  boxHi[lid] = hi;
  workgroupBarrier();
  for (var half = 32u; half > 0u; half >>= 1u) {
    if (lid < half) {
      boxLo[lid] = min(boxLo[lid], boxLo[lid + half]);
      boxHi[lid] = max(boxHi[lid], boxHi[lid + half]);
    }
    workgroupBarrier();
  }
  if (lid != 0u || s >= ring.w) {
    return;
  }
  lo = boxLo[0];
  hi = boxHi[0];
  let d = max(hi.x - lo.x, hi.y - lo.y);
  var stride = 1u;
  var sub = 2u;
  if (cfg.kernelN > 0u) {
    sub = u32(clamp(ceil(48.0 / max(d * cfg.kernelScale, 1.0)), 2.0, 16.0));
  } else {
    let most = max(g / 32u, 1u);
    loop {
      if (stride >= most || f32(stride * 2u) * d / f32(g) > cfg.meshCellPx) {
        break;
      }
      stride *= 2u;
    }
  }
  meshStrides[strideBase(s)] = stride | (sub << 20u);
}

// One workgroup's light near the center of its kernel's window in kernel mode (float bits), KERNEL_BINS pixels on a side around window pixel kernelN / 2, added to the window once the workgroup's cells are drawn.
// Every thread of a workgroup draws a cell of the same source.
var<workgroup> kernelBins: array<atomic<u32>, 2304>;

// The light w at window pixel (px, py) into the workgroup's bins, false when the pixel lies outside them.
fn binPixel(px: i32, py: i32, w: f32) -> bool {
  let bx = px - (i32(cfg.kernelN / 2u) - i32(KERNEL_BINS / 2u));
  let by = py - (i32(cfg.kernelN / 2u) - i32(KERNEL_BINS / 2u));
  if (bx < 0 || by < 0 || bx >= i32(KERNEL_BINS) || by >= i32(KERNEL_BINS)) {
    return false;
  }
  let i = u32(by) * KERNEL_BINS + u32(bx);
  var old = atomicLoad(&kernelBins[i]);
  loop {
    let r = atomicCompareExchangeWeak(&kernelBins[i], old, bitcast<u32>(bitcast<f32>(old) + w));
    if (r.exchanged) {
      break;
    }
    old = r.old_value;
  }
  return true;
}

@compute @workgroup_size(64)
fn meshRaster(@builtin(global_invocation_id) gid: vec3u, @builtin(local_invocation_index) lid: u32) {
  let kernelMode = cfg.kernelN > 0u;
  if (kernelMode) {
    for (var b = lid; b < KERNEL_BINS * KERNEL_BINS; b += 64u) {
      atomicStore(&kernelBins[b], 0u);
    }
  }
  workgroupBarrier();
  rasterCell(gid);
  workgroupBarrier();
  let s = gid.y;
  if (kernelMode && s < ring.w) {
    let ex = meshSource(ring.z + s).ex;
    let win = u32(srcRecs[2u * (ring.z + s) + 1u].w);
    let plane = cfg.kernelN * cfg.kernelN;
    let x0 = i32(cfg.kernelN / 2u) - i32(KERNEL_BINS / 2u);
    for (var b = lid; b < KERNEL_BINS * KERNEL_BINS; b += 64u) {
      let w = bitcast<f32>(atomicLoad(&kernelBins[b]));
      let px = x0 + i32(b % KERNEL_BINS);
      let py = x0 + i32(b / KERNEL_BINS);
      if (w != 0.0 && px >= 0 && py >= 0 && px < i32(cfg.kernelN) && py < i32(cfg.kernelN)) {
        let o = win * 3u * plane + u32(py) * cfg.kernelN + u32(px);
        addScattered(o, w * ex.x);
        addScattered(o + plane, w * ex.y);
        addScattered(o + 2u * plane, w * ex.z);
      }
    }
  }
}

// One thread per cell of a source's mesh: its two triangles drawn.
fn rasterCell(gid: vec3u) {
  let g = cfg.meshGrid;
  let side = g + 1u;
  let cellIdx = gid.x;
  let s = gid.y;
  if (cellIdx >= g * g || s >= ring.w) {
    return;
  }
  let ms = meshSource(ring.z + s);
  let info = meshStrides[strideBase(s)];
  meshSrc = s;
  meshHalf = meshWindowOf(s).zw;
  let k = info & 0xffffu;
  meshSubK = (info >> 20u) & 0xffu;
  if (cfg.kernelN > 0u) {
    // The chief ray image of the source's point at its depth (where bandSplat places it) lands at the center of window pixel kernelN / 2, which the transform rolls to index 0.
    kWin = u32(srcRecs[2u * (ring.z + s) + 1u].w);
    let rec = srcRecs[2u * (ring.z + s)];
    kOff = vec2f(0.5 * f32(cfg.kernelN) + 0.5) - chiefAtQ(rec.x, rec.y, rec.z) * cfg.kernelScale;
  }
  let gc = g / k;
  if (cellIdx >= gc * gc) {
    return;
  }
  let i = (cellIdx % gc) * k;
  let j = (cellIdx / gc) * k;
  let base = s * side * side;
  let v00 = (base + j * side + i) * VREC;
  let v10 = (base + j * side + i + k) * VREC;
  let v01 = (base + (j + k) * side + i) * VREC;
  let v11 = (base + (j + k) * side + i + k) * VREC;
  splineCount = 0u;
  splatTriangle(v00, v10, v11, vec2u(i, j), vec2u(i + k, j), vec2u(i + k, j + k), ms.ex, ms.sp, ms.q0, ms.li, f32(k));
  splatTriangle(v00, v11, v01, vec2u(i, j), vec2u(i + k, j + k), vec2u(i, j + k), ms.ex, ms.sp, ms.q0, ms.li, f32(k));
  for (var n = 0u; n < splineCount; n++) {
    splatSpline(splinePoints[n].xy, splinePoints[n].z, ms.ex);
  }
}

// The partial sums of the rays of one wavelength of a kernel extent: weight, weighted x and y, weighted squared distance.
var<workgroup> extSums: array<vec4f, 64>;

// One workgroup per entry of the kernel extent table, written to scattered as float bits: band ring.x + workgroup y at inverse depth extQ0 + (workgroup y) extDq, node workgroup x of ring.z by ring.w nodes over the plate.
// The kernel is that of the band passes at the node's plate point (10 km for inverse depth 0): an EXT_PUPIL by EXT_PUPIL grid over its pupil window at each traced wavelength (pupilWindowGroup), each ray that passes the rims and the iris weighted by cos^3 of its slope and its wavelength's luminance.
// Its radius is sqrt(2) times the weighted rms distance of the landings from the centroid of their own wavelength in output pixels, the radius of a uniform disc with the same second moment (kernel_extent of lensed_pack).
@compute @workgroup_size(64)
fn exactExtent(@builtin(workgroup_id) wid: vec3u, @builtin(local_invocation_index) lid: u32) {
  let nx = ring.z;
  let ny = ring.w;
  let node = wid.x;
  let u = f32(node % nx) / f32(nx - 1u) * f32(cfg.pw);
  let v = f32(node / nx) / f32(ny - 1u) * f32(cfg.ph);
  let q = cfg.extQ0 + f32(wid.y) * cfg.extDq;
  let zMm = 1000.0 / max(q, 1e-4);
  let sp = vec3f((u - cfg.cx) / cfg.fx * zMm, -(v - cfg.cy) / cfg.fy * zMm, zMm + cfg.anchorDz);
  // The landings are summed about the chief map point of the node, which keeps the sums small in float32.
  let origin = chiefAt(u, v);
  let cells = EXT_PUPIL * EXT_PUPIL;
  var total = 0.0;
  var spread = 0.0;
  for (var w = 0u; w < cfg.waves; w++) {
    let win = pupilWindowGroup(sp, slotWave(w), lid, 64u);
    var acc = vec4f(0.0);
    for (var c = lid; c < cells; c += 64u) {
      let e = win.xy + vec2f((2.0 * f32(c % EXT_PUPIL) + 1.0) / f32(EXT_PUPIL) - 1.0, (2.0 * f32(c / EXT_PUPIL) + 1.0) / f32(EXT_PUPIL) - 1.0) * win.zw;
      let tt = (e - sp.xy) / sp.z;
      let L = landAt(e, tt, slotWave(w));
      if (!L.alive || !passes(L.rel, L.stopUV)) {
        continue;
      }
      let wt = cos3Slope(tt) * max(dot(slotTable[w].xyz, cfg.luma), 0.0);
      let p = vec2f((0.5 - L.x.x / cfg.sw) * f32(cfg.ow), (L.x.y / cfg.sh + 0.5) * f32(cfg.oh)) - origin;
      acc += vec4f(wt, wt * p.x, wt * p.y, wt * dot(p, p));
    }
    extSums[lid] = acc;
    workgroupBarrier();
    for (var hs = 32u; hs > 0u; hs = hs >> 1u) {
      if (lid < hs) {
        extSums[lid] += extSums[lid + hs];
      }
      workgroupBarrier();
    }
    if (lid == 0u) {
      let m = extSums[0];
      if (m.x > 0.0) {
        let ctr = m.yz / m.x;
        total += m.x;
        spread += max(m.w - m.x * dot(ctr, ctr), 0.0);
      }
    }
    workgroupBarrier();
  }
  if (lid == 0u) {
    var radius = 0.0;
    if (total > 0.0) {
      radius = sqrt(2.0 * spread / total);
    }
    atomicStore(&scattered[wid.y * nx * ny + node], bitcast<u32>(radius));
  }
}

var<workgroup> reachMax: array<f32, 64>;

// One workgroup per kernel record ring.z + workgroup x of srcRecs (plate u, plate v, inverse depth), written to scattered as float bits: the reach of the kernel the band passes draw for that record.
// The reach is the largest distance in output pixels from the kernel's window center (the chief map point at its depth) of a landing of the mesh's coarse lattice over its pupil window at every traced wavelength (pupilWindowGroup), rays that pass the rims and the iris.
// The pupil window of each traced wavelength w goes to scattered from word ring.x + 4 (cfg.waves (ring.z + workgroup x) + w), center and half widths, for the band passes (meshWindow).
@compute @workgroup_size(64)
fn kernelReach(@builtin(workgroup_id) wid: vec3u, @builtin(local_invocation_index) lid: u32) {
  let rec = srcRecs[2u * wid.x];
  let zMm = 1000.0 / max(rec.z, 1e-4);
  let sp = vec3f((rec.x - cfg.cx) / cfg.fx * zMm, -(rec.y - cfg.cy) / cfg.fy * zMm, zMm + cfg.anchorDz);
  let origin = chiefAtQ(rec.x, rec.y, rec.z);
  let g = cfg.meshGrid;
  let side = g + 1u;
  let k = max(g / MESH_MIN_CELLS, 1u);
  let across = g / k + 1u;
  let cells = across * across;
  var far = 0.0;
  for (var w = 0u; w < cfg.waves; w++) {
    let win = pupilWindowGroup(sp, w, lid, 64u);
    if (lid == 0u) {
      let o = ring.x + 4u * (cfg.waves * (ring.z + wid.x) + w);
      atomicStore(&scattered[o], bitcast<u32>(win.x));
      atomicStore(&scattered[o + 1u], bitcast<u32>(win.y));
      atomicStore(&scattered[o + 2u], bitcast<u32>(win.z));
      atomicStore(&scattered[o + 3u], bitcast<u32>(win.w));
    }
    for (var c = lid; c < cells; c += 64u) {
      let vtx = latticeVertex(c, k);
      let e = win.xy + vec2f(2.0 * f32(vtx % side) / f32(g) - 1.0, 2.0 * f32(vtx / side) / f32(g) - 1.0) * win.zw;
      let tt = (e - sp.xy) / sp.z;
      let L = landAt(e, tt, w);
      if (!L.alive || !passes(L.rel, L.stopUV)) {
        continue;
      }
      let p = vec2f((0.5 - L.x.x / cfg.sw) * f32(cfg.ow), (L.x.y / cfg.sh + 0.5) * f32(cfg.oh)) - origin;
      far = max(far, length(p));
    }
  }
  reachMax[lid] = far;
  workgroupBarrier();
  for (var hs = 32u; hs > 0u; hs = hs >> 1u) {
    if (lid < hs) {
      reachMax[lid] = max(reachMax[lid], reachMax[lid + hs]);
    }
    workgroupBarrier();
  }
  if (lid == 0u) {
    atomicStore(&scattered[ring.z + wid.x], bitcast<u32>(reachMax[0]));
  }
}

// One thread per window texel and channel of kernel window 0: the window's sum per channel into stats[4 + c], the normalization of every kernel and of the exact splat.
@compute @workgroup_size(64)
fn kernelSum(@builtin(global_invocation_id) gid: vec3u, @builtin(num_workgroups) groups: vec3u) {
  let t = gid.x + gid.y * groups.x * 64u;
  let plane = cfg.kernelN * cfg.kernelN;
  if (t >= 3u * plane) {
    return;
  }
  let v = bitcast<f32>(atomicLoad(&scattered[t]));
  if (v == 0.0) {
    return;
  }
  let i = 4u + t / plane;
  var old = atomicLoad(&stats[i]);
  loop {
    let r = atomicCompareExchangeWeak(&stats[i], old, bitcast<u32>(bitcast<f32>(old) + v));
    if (r.exchanged) {
      break;
    }
    old = r.old_value;
  }
}

// ---------------------------------------------------------------------------
// The convolution's sources.
// ---------------------------------------------------------------------------

// One thread per chief map node: where the 550 nm chief ray from that plate point at infinity lands, in output pixels, or -1e9 where it fails.
@compute @workgroup_size(8, 8)
fn chiefBuild(@builtin(global_invocation_id) gid: vec3u) {
  let nodes = convSide.nodes;
  if (gid.x >= nodes.x || gid.y >= nodes.y) {
    return;
  }
  let u = f32(gid.x) / f32(nodes.x - 1u) * f32(cfg.pw);
  let v = f32(gid.y) / f32(nodes.y - 1u) * f32(cfg.ph);
  let tt = vec2f(-(u - cfg.cx) / cfg.fx, (v - cfg.cy) / cfg.fy);
  // The chief ray crosses x = 0 at zEpX and y = 0 at zEp, so it meets the entrance pupil plane at x = tt.x (zEp - zEpX).
  let L = landAt(vec2f(tt.x * (cfg.zEp - cfg.zEpX), 0.0), tt, cfg.waveCenter);
  var p = vec2f(-1.0e9);
  if (L.alive) {
    p = vec2f((0.5 - L.x.x / cfg.sw) * f32(cfg.ow), (L.x.y / cfg.sh + 0.5) * f32(cfg.oh));
  }
  chiefMap[gid.y * nodes.x + gid.x] = p;
}

// The chief map at plate position (u, v), bilinear over its nodes, extended linearly past the plate's edges from the edge cells.
fn chiefAt(u: f32, v: f32) -> vec2f {
  let nodes = convSide.nodes;
  let gx = u / f32(cfg.pw) * f32(nodes.x - 1u);
  let gy = v / f32(cfg.ph) * f32(nodes.y - 1u);
  let i = u32(clamp(floor(gx), 0.0, f32(nodes.x - 2u)));
  let j = u32(clamp(floor(gy), 0.0, f32(nodes.y - 2u)));
  let fx = gx - f32(i);
  let fy = gy - f32(j);
  let a = chiefMap[j * nodes.x + i];
  let b = chiefMap[j * nodes.x + i + 1u];
  let c = chiefMap[(j + 1u) * nodes.x + i];
  let d = chiefMap[(j + 1u) * nodes.x + i + 1u];
  return mix(mix(a, b, fx), mix(c, d, fx), fy);
}

// Where the 550 nm ray from plate point (u, v) at inverse depth q through the entrance pupil center lands, in output pixels.
// Its slope is that of the point at infinity times z / (z + dz), dz the distance from the plate camera center to the entrance pupil plane, so it is the chief map at the plate point scaled about the plate center by 1 / (1 + dz q).
fn chiefAtQ(u: f32, v: f32, q: f32) -> vec2f {
  let k = 1.0 / max(1.0 + cfg.anchorDz / 1000.0 * max(q, 0.0), 1e-3);
  return chiefAt(cfg.cx + (u - cfg.cx) * k, cfg.cy + (v - cfg.cy) * k);
}

fn addConv(i: u32, v: f32) {
  var prev = atomicLoad(&convSrcOut[i]);
  loop {
    let r = atomicCompareExchangeWeak(&convSrcOut[i], prev, bitcast<u32>(bitcast<f32>(prev) + v));
    if (r.exchanged) {
      break;
    }
    prev = r.old_value;
  }
}

// One thread per plate pixel and layer: the inverse depth range of the plate pixels with content, as float bits (non-negative floats order as their bits).
@compute @workgroup_size(8, 8)
fn depthRange(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cfg.pw || gid.y >= cfg.ph || gid.z >= cfg.layers) {
    return;
  }
  let q = plateInvZ[gid.z * cfg.pw * cfg.ph + gid.y * cfg.pw + gid.x];
  if (q >= 0.0) {
    atomicMin(&bandWork[0], bitcast<u32>(q));
    atomicMax(&bandWork[1], bitcast<u32>(q));
  }
}

// A plate pixel's convolution source test: with content, and with coverage or with light the exact splat leaves.
fn bandSource(i: u32) -> bool {
  let c = plateRgba[i];
  return plateInvZ[i] >= 0.0 && (c.a > 0.0 || (exactShare(i) < 1.0 && (c.x > 0.0 || c.y > 0.0 || c.z > 0.0)));
}

// The activity cell of band b under plate pixel (u, v) at inverse depth q, where bandSplat places it, counted from the flag base.
fn bandTileWord(b: u32, u: f32, v: f32, q: f32) -> u32 {
  let g = bandGeom[1u + b];
  let cell = bitcast<f32>(g.x);
  let k0 = bitcast<f32>(g.y);
  let c = chiefAtQ(u, v, q);
  let across = g.z & 0xffffu;
  let down = g.z >> 16u;
  let tx = u32(clamp(floor(c.x / cell) - k0, 0.0, f32(across - 1u)));
  let ty = u32(clamp(floor(c.y / cell) - k0, 0.0, f32(down - 1u)));
  return bandGeom[0].w + g.w + ty * across + tx;
}

// One thread per plate pixel and layer: each convolution source counts toward its two depth bands (linear weights in inverse depth) and marks the activity cell it lands in for each (word 2), and word 3 of that cell when it has green light and a hideable share below 1.
@compute @workgroup_size(8, 8)
fn bandCount(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cfg.pw || gid.y >= cfg.ph || gid.z >= cfg.layers) {
    return;
  }
  let i = gid.z * cfg.pw * cfg.ph + gid.y * cfg.pw + gid.x;
  if (!bandSource(i)) {
    return;
  }
  let h = bandGeom[0];
  let t = (plateInvZ[i] - bitcast<f32>(h.x)) / bitcast<f32>(h.y);
  let b0 = u32(max(floor(t), 0.0));
  let f = t - f32(b0);
  let u = f32(gid.x) + 0.5;
  let v = f32(gid.y) + 0.5;
  let partial = plateHideable[i] < 1.0 && plateRgba[i].y != 0.0;
  for (var k = 0u; k < 2u; k++) {
    let b = b0 + k;
    let wgt = select(1.0 - f, f, k == 1u);
    if (wgt <= 0.0 || b > h.z) {
      continue;
    }
    atomicAdd(&bandWork[b], 1u);
    let tw = bandTileWord(b, u, v, plateInvZ[i]) * 4u;
    atomicMax(&bandWork[tw + 2u], 1u);
    if (partial) {
      atomicMax(&bandWork[tw + 3u], 1u);
    }
  }
}

// One thread per plate pixel and layer: each convolution source writes its entries (plate index, band weight bits) into its bands' list ranges.
@compute @workgroup_size(8, 8)
fn bandFill(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cfg.pw || gid.y >= cfg.ph || gid.z >= cfg.layers) {
    return;
  }
  let i = gid.z * cfg.pw * cfg.ph + gid.y * cfg.pw + gid.x;
  if (!bandSource(i)) {
    return;
  }
  let h = bandGeom[0];
  let t = (plateInvZ[i] - bitcast<f32>(h.x)) / bitcast<f32>(h.y);
  let b0 = u32(max(floor(t), 0.0));
  let f = t - f32(b0);
  for (var k = 0u; k < 2u; k++) {
    let b = b0 + k;
    let wgt = select(1.0 - f, f, k == 1u);
    if (wgt <= 0.0 || b > h.z) {
      continue;
    }
    let slot = atomicAdd(&bandWork[h.z + 1u + b], 1u);
    // Bit 31 of the index marks the pixel's nearest band, which takes its whole coverage.
    let nearest = select((f < 0.5), (f >= 0.5), k == 1u);
    bandList[slot] = vec2u(i | select(0u, 0x80000000u, nearest), bitcast<u32>(wgt));
  }
}

// The share of plate pixel i's light and coverage that the other layers' pixels nearer than it at the same plate position (or at its depth on an earlier layer) leave open, where those lie less than two band steps nearer, which the band composite does not hide: one less the sum of their coverage, at least 0.
fn layerOpen(i: u32) -> f32 {
  if (cfg.layers < 2u) {
    return 1.0;
  }
  let plane = cfg.pw * cfg.ph;
  let li = i / plane;
  let q = plateInvZ[i];
  let step = 2.0 * bitcast<f32>(bandGeom[0].y);
  var sum = 0.0;
  for (var lj = 0u; lj < cfg.layers; lj++) {
    let j = lj * plane + i % plane;
    let qj = plateInvZ[j];
    let nearer = qj > q || (qj == q && lj < li);
    if (lj != li && qj >= 0.0 && nearer && qj - q < step) {
      sum += clamp(plateRgba[j].a, 0.0, 1.0);
    }
  }
  return max(1.0 - sum, 0.0);
}

// The share of the interval [a, b] of conv pixels inside conv pixel j, whose center lies at j.
fn boxShare(a: f32, b: f32, j: i32) -> f32 {
  return max(min(b, f32(j) + 0.5) - max(a, f32(j) - 0.5), 0.0) / (b - a);
}

// One thread per entry of the band's list: the source's light times its band weight, the share the exact splat leaves, cos of its plate angle, its depth flux, and the pass weight, spread over the box its plate pixel's chief ray image at its depth covers, by area over conv pixels.
// The box spans the images of the pixel's edge midpoints, so the boxes of neighboring pixels abut and a uniform plate fills the conv pixels evenly at any magnification.
@compute @workgroup_size(64)
fn bandSplat(@builtin(global_invocation_id) gid: vec3u, @builtin(num_workgroups) groups: vec3u) {
  let t = gid.x + gid.y * groups.x * 64u;
  if (t >= ring.w) {
    return;
  }
  let entry = bandList[ring.z + t];
  let idx = entry.x & 0x7fffffffu;
  let plane = cfg.pw * cfg.ph;
  let p = idx % plane;
  let u = f32(p % cfg.pw) + 0.5;
  let v = f32(p / cfg.pw) + 0.5;
  let geo = cosPlate(u, v) * depthFlux(plateInvZ[idx]) * convSide.passWeight * layerOpen(idx);
  let c = plateRgba[idx].rgb * (1.0 - exactShare(idx)) * bitcast<f32>(entry.y) * geo;
  let s = convSide.scale;
  let m = convSide.margin;
  let q = plateInvZ[idx];
  let xa = (chiefAtQ(u - 0.5, v, q).x + m) * s - 0.5;
  let xb = (chiefAtQ(u + 0.5, v, q).x + m) * s - 0.5;
  let ya = (chiefAtQ(u, v - 0.5, q).y + m) * s - 0.5;
  let yb = (chiefAtQ(u, v + 0.5, q).y + m) * s - 0.5;
  let pos = (chiefAtQ(u, v, q) + m) * s - 0.5;
  // Half widths from 1e-3 to 1.5 conv pixels keep the shares finite and the box within 4 conv pixels per axis.
  let hx = clamp(0.5 * abs(xb - xa), 1e-3, 1.5);
  let hy = clamp(0.5 * abs(yb - ya), 1e-3, 1.5);
  let x0 = pos.x - hx;
  let x1 = pos.x + hx;
  let y0 = pos.y - hy;
  let y1 = pos.y + hy;
  // The coverage goes whole to the pixel's nearest band, as the coverage of the box times the box's area in output pixels, so that abutting boxes of full coverage give 1 per output pixel.
  let a = select(0.0, plateRgba[idx].a * layerOpen(idx) * convSide.passWeight * 4.0 * hx * hy / (s * s), (entry.x & 0x80000000u) != 0u);
  // The green light nearer content can hide, the fifth channel, which gives the share of the band's light the composite hides (layerComposite in kernels/dof_conv.wgsl).
  let hideable = plateHideable[idx];
  let size = convSide.convSize;
  let jx0 = i32(floor(x0 + 0.5));
  let jy0 = i32(floor(y0 + 0.5));
  let jx1 = min(i32(floor(x1 + 0.5)), jx0 + 3);
  let jy1 = min(i32(floor(y1 + 0.5)), jy0 + 3);
  for (var qy = jy0; qy <= jy1; qy++) {
    if (qy < 0 || qy >= i32(size.y)) {
      continue;
    }
    let wy = boxShare(y0, y1, qy);
    for (var qx = jx0; qx <= jx1; qx++) {
      if (qx < 0 || qx >= i32(size.x)) {
        continue;
      }
      let wgt = boxShare(x0, x1, qx) * wy;
      if (wgt <= 0.0) {
        continue;
      }
      let o = (u32(qy) * size.x + u32(qx)) * 5u;
      addConv(o, wgt * c.x);
      addConv(o + 1u, wgt * c.y);
      addConv(o + 2u, wgt * c.z);
      if (a > 0.0) {
        addConv(o + 3u, wgt * a);
      }
      if (hideable > 0.0) {
        addConv(o + 4u, wgt * c.y * hideable);
      }
    }
  }
}

// ---------------------------------------------------------------------------
// The frame.
// ---------------------------------------------------------------------------

// One thread per output pixel and channel: the band composite and the exact splat over the center kernel's sum.
// A plate pixel carries its radiance times the output area of its in focus image at the frame center, so an in focus point on the axis keeps its plate value.
@compute @workgroup_size(64)
fn resolve(@builtin(global_invocation_id) gid: vec3u, @builtin(num_workgroups) groups: vec3u) {
  let i = gid.x + gid.y * groups.x * 64u;
  if (i >= cfg.ow * cfg.oh * 3u) {
    return;
  }
  let kc = bitcast<f32>(atomicLoad(&stats[4u + i % 3u]));
  frame[i] = select(0.0, bitcast<f32>(atomicLoad(&scattered[i])) * cfg.inFocusArea / kc, kc > 0.0);
}
