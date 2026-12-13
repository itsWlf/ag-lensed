// Batched 2D FFT of the depth of field convolution (kernels/dof_conv.wgsl): lines (rows or columns) of up to 1024 complex values transformed in workgroup memory by the radix 2 Cooley-Tukey algorithm, 1024 / n lines per workgroup.
// Images are n by n complex values, image b at offset b * n * n, row major.

struct FftParams {
  n: u32,
  logN: u32,
  // 0 transforms rows, 1 columns.
  cols: u32,
  // 1 for the inverse transform (conjugate twiddles, no scaling).
  inverse: u32,
  // Images in this dispatch, and the first.
  count: u32,
  first: u32,
  pad0: u32,
  pad1: u32,
};

@group(0) @binding(0) var<uniform> fp: FftParams;
@group(0) @binding(1) var<storage, read_write> data: array<vec2f>;

// The workgroup's lines, line l at l * n, loaded in bit reversed order and transformed in place.
var<workgroup> buf: array<vec2f, 1024>;
// The twiddles exp(-i pi j / (n / 2)) for j below n / 2, conjugated for the inverse.
var<workgroup> twiddle: array<vec2f, 512>;

// Element e of line `line` of image img.
fn address(img: u32, line: u32, e: u32) -> u32 {
  let base = img * fp.n * fp.n;
  if (fp.cols == 1u) {
    return base + e * fp.n + line;
  }
  return base + line * fp.n + e;
}

// Workgroup x takes lines x * (1024 / n) to (x + 1) * (1024 / n) - 1, workgroup y the image of the dispatch.
// Neighboring threads read neighboring addresses: along a row for rows, across the workgroup's columns for columns.
@compute @workgroup_size(256)
fn fftLines(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_id) lid: vec3u) {
  let n = fp.n;
  let h = n / 2u;
  let lines = 1024u / n;
  let line0 = wg.x * lines;
  let img = fp.first + wg.y;
  let t = lid.x;
  let total = lines * n;
  for (var j = t; j < h; j += 256u) {
    let ang = -3.14159265358979 * f32(j) / f32(h);
    twiddle[j] = vec2f(cos(ang), select(sin(ang), -sin(ang), fp.inverse == 1u));
  }
  for (var i = t; i < total; i += 256u) {
    var l: u32;
    var e: u32;
    if (fp.cols == 1u) {
      l = i % lines;
      e = i / lines;
    } else {
      l = i / n;
      e = i % n;
    }
    buf[l * n + (reverseBits(e) >> (32u - fp.logN))] = data[address(img, line0 + l, e)];
  }
  workgroupBarrier();
  var p = 1u;
  for (var s = 0u; s < fp.logN; s++) {
    // Butterflies of half size p: n / 2 per line.
    for (var i = t; i < lines * h; i += 256u) {
      let l = i / h;
      let b = i % h;
      let k = b & (p - 1u);
      let j = l * n + ((b - k) << 1u) + k;
      let w = twiddle[k * (h / p)];
      let a = buf[j];
      let c = buf[j + p];
      let cw = vec2f(c.x * w.x - c.y * w.y, c.x * w.y + c.y * w.x);
      buf[j] = a + cw;
      buf[j + p] = a - cw;
    }
    workgroupBarrier();
    p = p << 1u;
  }
  for (var i = t; i < total; i += 256u) {
    var l: u32;
    var e: u32;
    if (fp.cols == 1u) {
      l = i % lines;
      e = i / lines;
    } else {
      l = i / n;
      e = i % n;
    }
    data[address(img, line0 + l, e)] = buf[l * n + e];
  }
}
