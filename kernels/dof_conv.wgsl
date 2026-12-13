// Tile convolutions of the depth of field (kernels/dof.wgsl), around kernels/dof_fft.wgsl, and the compositing of the bands.
// A depth band's sources are splatted into convSrc (convW by convH, five channels: light, coverage, and the green light nearer content can hide); each field node's hat support is cut into blocks of side block, and each block that holds sources, weighted by the node's bilinear hat, is loaded into an n by n transform with a margin of r on every side, multiplied by the node's kernels' transforms, transformed back, and added into accum.
// Transform images: block t of the batch owns images 2t (red + i green) and 2t + 1 (blue + i coverage), each of the first `thirds` blocks also image 2 tiles + t (the hideable green), and kernel k owns images kernelBase + 2k (its red kernel + i its green kernel) and kernelBase + 2k + 1 (its blue kernel).
// The two parts of a packed transform are separated through the symmetry of the transforms of real images, Z(-f) = conj(Z(f)); the coverage takes the green kernel over its sum, the hideable green the green kernel.
// A block past the first `thirds` holds no source with green light and a hideable share below 1, so its hideable green equals its green, and its convolved green goes to both channels.

struct ConvParams {
  n: u32,
  tile: u32,
  r: u32,
  convW: u32,
  convH: u32,
  tiles: u32,
  kernelBase: u32,
  kernels: u32,
  outW: u32,
  outH: u32,
  // Conv pixels per output pixel.
  scale: f32,
  // The canvas margin in output pixels.
  margin: f32,
  // The block side in conv pixels; blocks are n - 2 r - 1 or fewer conv pixels across.
  block: u32,
  // layerComposite: 1 when the band before was the next nearer band of the grid.
  adjacent: u32,
  // The blocks of the batch, from the first, whose hideable green takes its own transform.
  thirds: u32,
  pad2: u32,
};

@group(0) @binding(0) var<uniform> cp: ConvParams;
// The band's source image as float bits (bandSplat).
@group(0) @binding(1) var<storage, read_write> convSrc: array<u32>;
@group(0) @binding(2) var<storage, read_write> fftData: array<vec2f>;
// Two entries per block of the batch: the conv pixel (x0, y0, as i32 bits) of its first sample, its node's kernel index in the batch, and its node's hat center's fraction past its conv pixel (16 bits per axis); then the block's offset (ox, oy) from the origin of its node's hat support and its coverage scale (float bits, blockScale).
// The hat support is 2 tile + 1 conv pixels across, centered tile conv pixels plus the fraction past its origin.
@group(0) @binding(3) var<storage, read_write> tileInfo: array<vec4u>;
// Kernel windows, three channel planes of n by n each per kernel, drawn by the mesh in kernel mode.
@group(0) @binding(4) var<storage, read_write> kernelAcc: array<f32>;
// The conv resolution sum of every band as density per output pixel, five channels, float bits added by compare and swap.
@group(0) @binding(5) var<storage, read_write> accum: array<atomic<u32>>;
// The frame's output resolution sum (float bits).
@group(0) @binding(6) var<storage, read_write> scattered: array<atomic<u32>>;
// One band's light and coverage per output pixel (entry 2 i) and its hideable green (entry 2 i + 1, x), the composite of the bands so far (RGB), and per output pixel the coverage of the bands before the last one and the last band's coverage.
@group(0) @binding(7) var<storage, read_write> bandImage: array<vec4f>;
@group(0) @binding(8) var<storage, read_write> composite: array<f32>;
@group(0) @binding(9) var<storage, read_write> pending: array<vec2f>;

fn addAccum(i: u32, v: f32) {
  let add = v * cp.scale * cp.scale;
  var prev = atomicLoad(&accum[i]);
  loop {
    let r = atomicCompareExchangeWeak(&accum[i], prev, bitcast<u32>(bitcast<f32>(prev) + add));
    if (r.exchanged) {
      break;
    }
    prev = r.old_value;
  }
}

fn cmul(a: vec2f, b: vec2f) -> vec2f {
  return vec2f(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

fn conj(a: vec2f) -> vec2f {
  return vec2f(a.x, -a.y);
}

// Kernel k's windows into its two transform images, rolled so each window's center lands on index (0, 0).
@compute @workgroup_size(16, 16)
fn kernelLoad(@builtin(global_invocation_id) gid: vec3u) {
  let n = cp.n;
  if (gid.x >= n || gid.y >= n || gid.z >= cp.kernels) {
    return;
  }
  let sx = (gid.x + n / 2u) % n;
  let sy = (gid.y + n / 2u) % n;
  let plane = n * n;
  let src = gid.z * 3u * plane + sy * n + sx;
  let dst = (cp.kernelBase + 2u * gid.z) * plane + gid.y * n + gid.x;
  fftData[dst] = vec2f(kernelAcc[src], kernelAcc[src + plane]);
  fftData[dst + plane] = vec2f(kernelAcc[src + 2u * plane], 0.0);
}

// Block t's transforms times its kernel's transforms: the packed red and green separated, each multiplied by its own kernel, and packed again; the packed blue and coverage likewise, the coverage by the green kernel; a block's own hideable green by the green kernel.
// Each thread takes frequency f and its mirror -f together, since both read both.
@compute @workgroup_size(16, 16)
fn tileMultiply(@builtin(global_invocation_id) gid: vec3u) {
  let n = cp.n;
  if (gid.x >= n || gid.y >= n || gid.z >= cp.tiles) {
    return;
  }
  let plane = n * n;
  let kb = (cp.kernelBase + 2u * tileInfo[2u * gid.z].z) * plane;
  let tb = 2u * gid.z * plane;
  let f = gid.y * n + gid.x;
  let m = ((n - gid.y) % n) * n + (n - gid.x) % n;
  if (m < f) {
    return;
  }
  {
    let z = fftData[tb + plane + f];
    let zm = conj(fftData[tb + plane + m]);
    let w = fftData[kb + f];
    let wm = conj(fftData[kb + m]);
    let xb = 0.5 * (z + zm);
    let xa = cmul(z - zm, vec2f(0.0, -0.5));
    let kgr = cmul(w - wm, vec2f(0.0, -0.5));
    // The coverage is convolved with the green kernel; tileRowsAccum divides it by the kernel's sum (its transform at frequency 0), a blur that keeps a full coverage at 1.
    let kg0 = fftData[kb].y;
    let pb = cmul(xb, fftData[kb + plane + f]);
    let pa = select(vec2f(0.0), cmul(xa, kgr), kg0 > 0.0);
    fftData[tb + plane + f] = pb + cmul(vec2f(0.0, 1.0), pa);
    if (m != f) {
      fftData[tb + plane + m] = conj(pb) + cmul(vec2f(0.0, 1.0), conj(pa));
    }
  }
  let z = fftData[tb + f];
  let zm = conj(fftData[tb + m]);
  let w = fftData[kb + f];
  let wm = conj(fftData[kb + m]);
  // The transforms of the red and green images and of the red and green kernels at f.
  let xr = 0.5 * (z + zm);
  let xg = cmul(z - zm, vec2f(0.0, -0.5));
  let kr = 0.5 * (w + wm);
  let kg = cmul(w - wm, vec2f(0.0, -0.5));
  // The hideable green image is real, so its transform at -f is the conjugate of its value at f, as the green kernel's is.
  if (gid.z < cp.thirds) {
    let hb = (2u * cp.tiles + gid.z) * plane;
    fftData[hb + f] = cmul(fftData[hb + f], kg);
    if (m != f) {
      fftData[hb + m] = cmul(fftData[hb + m], conj(kg));
    }
  }
  let pr = cmul(xr, kr);
  let pg = cmul(xg, kg);
  // Packed again as red + i green; at -f each product is the conjugate of its value at f.
  fftData[tb + f] = pr + cmul(vec2f(0.0, 1.0), pg);
  if (m != f) {
    fftData[tb + m] = conj(pr) + cmul(vec2f(0.0, 1.0), conj(pg));
  }
}

// The conv resolution sum of a band into its band image: the density of light and coverage at each output pixel center, bilinear over conv pixels.
// Each thread owns its output pixel and the scale passes run in turn, so plain loads and stores suffice.
@compute @workgroup_size(16, 16)
fn upsample(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cp.outW || gid.y >= cp.outH) {
    return;
  }
  let p = (vec2f(f32(gid.x), f32(gid.y)) + 0.5 + cp.margin) * cp.scale - 0.5;
  let p0 = floor(p);
  let f = p - p0;
  var c = vec4f(0.0);
  var e = 0.0;
  for (var dy = 0; dy < 2; dy++) {
    for (var dx = 0; dx < 2; dx++) {
      let qx = clamp(i32(p0.x) + dx, 0, i32(cp.convW) - 1);
      let qy = clamp(i32(p0.y) + dy, 0, i32(cp.convH) - 1);
      let wgt = select(1.0 - f.x, f.x, dx == 1) * select(1.0 - f.y, f.y, dy == 1);
      let o = (u32(qy) * cp.convW + u32(qx)) * 5u;
      c += wgt * vec4f(bitcast<f32>(atomicLoad(&accum[o])), bitcast<f32>(atomicLoad(&accum[o + 1u])), bitcast<f32>(atomicLoad(&accum[o + 2u])), bitcast<f32>(atomicLoad(&accum[o + 3u])));
      e += wgt * bitcast<f32>(atomicLoad(&accum[o + 4u]));
    }
  }
  let b = 2u * (gid.y * cp.outW + gid.x);
  bandImage[b] = bandImage[b] + c;
  bandImage[b + 1u].x = bandImage[b + 1u].x + e;
}

// The rows the fused row passes hold: rows of a block's three images, at most 1024 values, loaded in bit reversed order and transformed in place.
var<workgroup> rowBuf: array<vec2f, 1024>;
// The twiddles exp(-i pi j / (n / 2)) for j below n / 2, conjugated for the inverse.
var<workgroup> rowTwiddle: array<vec2f, 512>;

// Transforms the lines of rowBuf in place, `lines` lines of n values loaded in bit reversed order, by the radix 2 Cooley-Tukey algorithm (as kernels/dof_fft.wgsl).
fn rowTransform(t: u32, lines: u32, inverse: bool) {
  let n = cp.n;
  let h = n / 2u;
  for (var j = t; j < h; j += 256u) {
    let ang = -3.14159265358979 * f32(j) / f32(h);
    rowTwiddle[j] = vec2f(cos(ang), select(sin(ang), -sin(ang), inverse));
  }
  workgroupBarrier();
  var p = 1u;
  loop {
    if (p >= n) {
      break;
    }
    for (var i = t; i < lines * h; i += 256u) {
      let l = i / h;
      let b = i % h;
      let k = b & (p - 1u);
      let j = l * n + ((b - k) << 1u) + k;
      let w = rowTwiddle[k * (h / p)];
      let a = rowBuf[j];
      let c = rowBuf[j + p];
      let cw = vec2f(c.x * w.x - c.y * w.y, c.x * w.y + c.y * w.x);
      rowBuf[j] = a + cw;
      rowBuf[j + p] = a - cw;
    }
    workgroupBarrier();
    p = p << 1u;
  }
}

// Bit reversed position of index e of a line of n values.
fn reversed(e: u32) -> u32 {
  return reverseBits(e) >> (32u - countTrailingZeros(cp.n));
}

// The image and row of line li of block t: lines 2 y and 2 y + 1 hold row y of its red and green image and of its blue and coverage image, line 2 n + y row y of its hideable green image.
fn blockLine(t: u32, li: u32) -> vec2u {
  let n = cp.n;
  if (li < 2u * n) {
    return vec2u(2u * t + li % 2u, li / 2u);
  }
  return vec2u(2u * cp.tiles + t, li - 2u * n);
}

// The sums of the squares of block t's blue light and coverage samples, per thread.
var<workgroup> scaleBlue: array<f32, 256>;
var<workgroup> scaleCover: array<f32, 256>;

// One workgroup per block: its coverage scale into its block entry, the power of two nearest the ratio of the root sum of squares of its blue light to that of its coverage over the samples tileRows loads, 1 where either is 0.
// The coverage shares a transform with the blue light, whose rounding grows with the root sum of squares of both, so the coverage is carried at the blue light's magnitude and keeps its own precision.
@compute @workgroup_size(256)
fn blockScale(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_index) t: u32) {
  let tile = wg.x;
  if (tile >= cp.tiles) {
    return;
  }
  let info = tileInfo[2u * tile];
  let off = tileInfo[2u * tile + 1u].xy;
  var mb = 0.0;
  var ma = 0.0;
  for (var i = t; i < cp.block * cp.block; i += 256u) {
    let gx = i % cp.block;
    let gy = i / cp.block;
    let cx = bitcast<i32>(info.x) + i32(gx);
    let cy = bitcast<i32>(info.y) + i32(gy);
    if (off.x + gx <= 2u * cp.tile && off.y + gy <= 2u * cp.tile && cx >= 0 && cy >= 0 && cx < i32(cp.convW) && cy < i32(cp.convH)) {
      let o = (u32(cy) * cp.convW + u32(cx)) * 5u;
      let b = bitcast<f32>(convSrc[o + 2u]);
      let a = bitcast<f32>(convSrc[o + 3u]);
      mb += b * b;
      ma += a * a;
    }
  }
  scaleBlue[t] = mb;
  scaleCover[t] = ma;
  workgroupBarrier();
  for (var h = 128u; h > 0u; h >>= 1u) {
    if (t < h) {
      scaleBlue[t] += scaleBlue[t + h];
      scaleCover[t] += scaleCover[t + h];
    }
    workgroupBarrier();
  }
  if (t == 0u) {
    var k = 1.0;
    if (scaleBlue[0] > 0.0 && scaleCover[0] > 0.0) {
      k = exp2(clamp(round(0.5 * log2(scaleBlue[0] / scaleCover[0])), -60.0, 60.0));
    }
    tileInfo[2u * tile + 1u].z = bitcast<u32>(k);
  }
}

// Block t's source samples, weighted by its node's hat, loaded and transformed along rows, zero over the margin.
// The hat falls linearly over a node spacing on each side, so the weights of all nodes sum to one and the kernels interpolate linearly across the field (Nagy and O'Leary 1998).
// A block has 3 n lines (blockLine), 2 n past the first `thirds` blocks; workgroup x takes lines x * 1024 / n onward of block workgroup y.
@compute @workgroup_size(256)
fn tileRows(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_index) t: u32) {
  let n = cp.n;
  let lines = 1024u / n;
  let tile = wg.y;
  let l0 = wg.x * lines;
  if (l0 >= 2u * n && tile >= cp.thirds) {
    return;
  }
  let info = tileInfo[2u * tile];
  let off = tileInfo[2u * tile + 1u].xy;
  let covScale = bitcast<f32>(tileInfo[2u * tile + 1u].z);
  let hi = cp.tile;
  let s = f32(cp.tile);
  let fr = vec2f(f32(info.w & 0xffffu), f32(info.w >> 16u)) / 65535.0;
  for (var i = t; i < lines * n; i += 256u) {
    let li = l0 + i / n;
    let gy = blockLine(tile, li).y;
    let part = select(li % 2u, 2u, li >= 2u * n);
    let gx = i % n;
    var c = vec4f(0.0);
    var e = 0.0;
    let ax = off.x + gx - cp.r;
    let ay = off.y + gy - cp.r;
    if (gx >= cp.r && gy >= cp.r && gx < cp.r + cp.block && gy < cp.r + cp.block && ax <= 2u * hi && ay <= 2u * hi) {
      let cx = bitcast<i32>(info.x) + i32(gx) - i32(cp.r);
      let cy = bitcast<i32>(info.y) + i32(gy) - i32(cp.r);
      if (cx >= 0 && cy >= 0 && cx < i32(cp.convW) && cy < i32(cp.convH)) {
        let hx = clamp((s - abs(f32(ax) - f32(hi) - fr.x)) / s, 0.0, 1.0);
        let hy = clamp((s - abs(f32(ay) - f32(hi) - fr.y)) / s, 0.0, 1.0);
        let o = (u32(cy) * cp.convW + u32(cx)) * 5u;
        c = vec4f(bitcast<f32>(convSrc[o]), bitcast<f32>(convSrc[o + 1u]), bitcast<f32>(convSrc[o + 2u]), bitcast<f32>(convSrc[o + 3u])) * hx * hy;
        e = bitcast<f32>(convSrc[o + 4u]) * hx * hy;
      }
    }
    rowBuf[(i / n) * n + reversed(gx)] = select(select(vec2f(e, 0.0), vec2f(c.z, c.w * covScale), part == 1u), c.xy, part == 0u);
  }
  workgroupBarrier();
  rowTransform(t, lines, false);
  let plane = n * n;
  for (var i = t; i < lines * n; i += 256u) {
    let b = blockLine(tile, l0 + i / n);
    fftData[b.x * plane + b.y * n + i % n] = rowBuf[i];
  }
}

// Block t's images transformed back along rows and added into accum over its support and margin, lines as in tileRows.
// A block past the first `thirds` adds its convolved green to the hideable green as well.
@compute @workgroup_size(256)
fn tileRowsAccum(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_index) t: u32) {
  let n = cp.n;
  let lines = 1024u / n;
  let tile = wg.y;
  let l0 = wg.x * lines;
  let own = tile < cp.thirds;
  if (l0 >= 2u * n && !own) {
    return;
  }
  let plane = n * n;
  for (var i = t; i < lines * n; i += 256u) {
    let b = blockLine(tile, l0 + i / n);
    rowBuf[(i / n) * n + reversed(i % n)] = fftData[b.x * plane + b.y * n + i % n];
  }
  workgroupBarrier();
  rowTransform(t, lines, true);
  let info = tileInfo[2u * tile];
  let inv = 1.0 / f32(plane);
  // The coverage comes back times its block's scale and the green kernel's sum.
  let kg0 = fftData[(cp.kernelBase + 2u * info.z) * plane].y;
  let covInv = select(0.0, inv / (bitcast<f32>(tileInfo[2u * tile + 1u].z) * kg0), kg0 > 0.0);
  for (var i = t; i < lines * n; i += 256u) {
    let li = l0 + i / n;
    let gx = i % n;
    let cx = bitcast<i32>(info.x) + i32(gx) - i32(cp.r);
    let cy = bitcast<i32>(info.y) + i32(blockLine(tile, li).y) - i32(cp.r);
    if (cx >= 0 && cy >= 0 && cx < i32(cp.convW) && cy < i32(cp.convH)) {
      let o = (u32(cy) * cp.convW + u32(cx)) * 5u;
      let v = rowBuf[i] * inv;
      let part = select(li % 2u, 2u, li >= 2u * n);
      if (part == 0u) {
        addAccum(o, v.x);
        addAccum(o + 1u, v.y);
        if (!own && v.y != 0.0) {
          addAccum(o + 4u, v.y);
        }
      } else if (part == 1u) {
        addAccum(o + 2u, v.x);
        if (v.y != 0.0) {
          addAccum(o + 3u, rowBuf[i].y * covInv);
        }
      } else if (v.x != 0.0) {
        addAccum(o + 4u, v.x);
      }
    }
  }
}

// One thread per output pixel: the band image composited under the nearer bands, the bands taken from the nearest.
// The band's light adds to the composite less the share the bands at least two steps of the band grid nearer hide: the lesser of the sum of their coverage and the band's hideable share, its hideable green over its green (1 where its green is not above 0).
// The next nearer band does not hide it, so a pixel whose light lies in two neighboring bands does not hide its own farther part, and coverages add as the pixels of a plate partition its camera's view.
// pending holds the coverage of the bands before the last one and the last band's coverage; with adjacent the last band is the next nearer band and is added to the sum after the band is drawn, else before.
@compute @workgroup_size(16, 16)
fn layerComposite(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cp.outW || gid.y >= cp.outH) {
    return;
  }
  let b = gid.y * cp.outW + gid.x;
  let band = bandImage[2u * b];
  let hide = select(1.0, clamp(bandImage[2u * b + 1u].x / band.y, 0.0, 1.0), band.y > 0.0);
  let a = max(band.w, 0.0);
  var sum = pending[b].x;
  let last = pending[b].y;
  if (cp.adjacent != 1u) {
    sum += last;
  }
  let open = 1.0 - min(hide, min(sum, 1.0));
  for (var ch = 0u; ch < 3u; ch++) {
    composite[3u * b + ch] += open * band[ch];
  }
  if (cp.adjacent == 1u) {
    sum += last;
  }
  pending[b] = vec2f(sum, a);
  bandImage[2u * b] = vec4f(0.0);
  bandImage[2u * b + 1u] = vec4f(0.0);
}

// One thread per output pixel: the composite added into the output sum.
@compute @workgroup_size(16, 16)
fn layerFinish(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= cp.outW || gid.y >= cp.outH) {
    return;
  }
  let b = gid.y * cp.outW + gid.x;
  for (var ch = 0u; ch < 3u; ch++) {
    let o = 3u * b + ch;
    atomicStore(&scattered[o], bitcast<u32>(bitcast<f32>(atomicLoad(&scattered[o])) + composite[o]));
  }
}
