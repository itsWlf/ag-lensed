// @ts-check
// Radiance RGBE (.hdr) decoder.
// Format reference: Greg Ward, "Real Pixels", Graphics Gems II (1991), and the Radiance file format notes (radsite.lbl.gov/radiance/refer/filefmts.pdf).
// Supports 32-bit_rle_rgbe with new style run length encoding, old style runs, and flat scanlines.
// Returns {width, height, data: Float32Array} RGB linear with row 0 at the top.

export function decodeHDR(buffer) {
  const bytes = new Uint8Array(buffer);
  let pos = 0;

  // Header lines end in LF; a trailing CR from files written with CRLF line ends is dropped.
  const readLine = () => {
    let s = '';
    while (pos < bytes.length) {
      const c = bytes[pos++];
      if (c === 0x0a) return s.endsWith('\r') ? s.slice(0, -1) : s;
      s += String.fromCharCode(c);
      if (s.length > 4096) throw new Error('HDR: header line too long');
    }
    throw new Error('HDR: unexpected end of header');
  };

  const magic = readLine();
  if (!magic.startsWith('#?')) throw new Error('HDR: missing #? signature');

  let format = '';
  let exposure = 1;
  for (;;) {
    const line = readLine();
    if (line.trim() === '') break;
    if (line.startsWith('FORMAT=')) format = line.slice(7).trim();
    else if (line.startsWith('EXPOSURE=')) exposure *= parseFloat(line.slice(9)) || 1;
  }
  if (format && format !== '32-bit_rle_rgbe') throw new Error('HDR: unsupported format ' + format);

  // The resolution line orders the axes, for example "-Y 512 +X 768".
  const res = readLine().trim().split(/\s+/);
  if (res.length !== 4 || res[0][1] !== 'Y' || res[2][1] !== 'X') {
    throw new Error('HDR: unsupported resolution line ' + res.join(' '));
  }
  const height = parseInt(res[1], 10);
  const width = parseInt(res[3], 10);
  const topDown = res[0][0] === '-';
  const leftRight = res[2][0] === '+';
  if (!(width > 0 && height > 0)) throw new Error('HDR: bad resolution');

  const data = new Float32Array(width * height * 3);
  const scan = new Uint8Array(width * 4);
  // Radiance stores a multiplier in EXPOSURE, so dividing restores the original radiance.
  const scale = 1 / exposure;

  for (let y = 0; y < height; y++) {
    readScanline(scan, width);
    const row = topDown ? y : height - 1 - y;
    for (let x = 0; x < width; x++) {
      const col = leftRight ? x : width - 1 - x;
      const e = scan[x * 4 + 3];
      const o = (row * width + col) * 3;
      if (e === 0) {
        data[o] = data[o + 1] = data[o + 2] = 0;
      } else {
        // Radiance colr_color: (mantissa + 0.5) * 2^(e - 136).
        const f = Math.pow(2, e - 136) * scale;
        data[o] = (scan[x * 4] + 0.5) * f;
        data[o + 1] = (scan[x * 4 + 1] + 0.5) * f;
        data[o + 2] = (scan[x * 4 + 2] + 0.5) * f;
      }
    }
  }
  return { width, height, data };

  function need(n) {
    if (pos + n > bytes.length) throw new Error('HDR: truncated pixel data');
  }

  function readScanline(out, w) {
    need(4);
    const isNewRLE = w >= 8 && w < 0x8000 && bytes[pos] === 2 && bytes[pos + 1] === 2 && (bytes[pos + 2] & 0x80) === 0;
    if (!isNewRLE) {
      readOldScanline(out, w);
      return;
    }
    const encodedWidth = (bytes[pos + 2] << 8) | bytes[pos + 3];
    if (encodedWidth !== w) throw new Error('HDR: scanline width mismatch');
    pos += 4;
    // New style: each of the four components is stored as its own run length encoded plane.
    for (let c = 0; c < 4; c++) {
      let x = 0;
      while (x < w) {
        need(1);
        let count = bytes[pos++];
        if (count > 128) {
          count -= 128;
          need(1);
          const v = bytes[pos++];
          if (x + count > w) throw new Error('HDR: run overflows scanline');
          for (let i = 0; i < count; i++) out[(x++) * 4 + c] = v;
        } else {
          if (count === 0 || x + count > w) throw new Error('HDR: bad literal run');
          need(count);
          for (let i = 0; i < count; i++) out[(x++) * 4 + c] = bytes[pos++];
        }
      }
    }
  }

  function readOldScanline(out, w) {
    // Old style: flat RGBE pixels where (1, 1, 1, n) repeats the previous pixel with a shifting count.
    let x = 0;
    let shift = 0;
    while (x < w) {
      need(4);
      const r = bytes[pos], g = bytes[pos + 1], b = bytes[pos + 2], e = bytes[pos + 3];
      pos += 4;
      if (r === 1 && g === 1 && b === 1) {
        if (x === 0) throw new Error('HDR: run at scanline start');
        const count = e << shift;
        if (x + count > w) throw new Error('HDR: run overflows scanline');
        for (let i = 0; i < count; i++) {
          out.copyWithin(x * 4, (x - 1) * 4, x * 4);
          x++;
        }
        shift += 8;
      } else {
        out[x * 4] = r;
        out[x * 4 + 1] = g;
        out[x * 4 + 2] = b;
        out[x * 4 + 3] = e;
        x++;
        shift = 0;
      }
    }
  }
}
