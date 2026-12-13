// Browser side plate decoders under Node: PNG through decodePNG, Radiance HDR through decodeHDR, and the color rule of docs/INPUTS.md.
// Test images are encoded here, so every case has known pixel values and known bright blobs.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { deflateSync } from 'node:zlib';
import { decodePNG, isPNG, rgba8ToLinear, srgbToLinear, downsample, linearToRgba8 } from '../host/web/io/image.js';
import { decodeHDR } from '../host/web/io/hdr.js';
import { cleanPath, extension, stem, lensFileAccept } from '../host/web/io/files.js';
import { emittersFromLuminance } from '../core/sources.js';
import { readJSON, near } from './fixtures/helpers.js';

const W = 64;
const H = 48;
// Blobs as [col0, row0, size]; their centroids are col0 + size / 2 and row0 + size / 2.
const BLOBS = [[10, 8, 3], [40, 30, 4], [52, 6, 2]];

// sRGB encoding of linear v in [0, 1], IEC 61966-2-1.
function encode(v) {
  return v <= 0.0031308 ? 12.92 * v : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
}

// A linear test plate: background 0.05, blobs at 1.
function linearPlate() {
  const data = new Float32Array(W * H * 3).fill(0.05);
  for (const [c0, r0, size] of BLOBS) {
    for (let y = r0; y < r0 + size; y++) for (let x = c0; x < c0 + size; x++) data.fill(1, (y * W + x) * 3, (y * W + x) * 3 + 3);
  }
  return data;
}

function crc32(bytes) {
  let c = ~0;
  for (const b of bytes) {
    c ^= b;
    for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
  }
  return ~c >>> 0;
}

function chunk(type, body) {
  const out = Buffer.alloc(12 + body.length);
  out.writeUInt32BE(body.length, 0);
  out.write(type, 4, 'latin1');
  Buffer.from(body).copy(out, 8);
  out.writeUInt32BE(crc32(out.subarray(4, 8 + body.length)), 8 + body.length);
  return out;
}

// Applies PNG filter type f to one scanline, given the previous unfiltered scanline.
function filterLine(f, line, prev, bpp) {
  const out = new Uint8Array(line.length);
  for (let i = 0; i < line.length; i++) {
    const a = i >= bpp ? line[i - bpp] : 0;
    const b = prev[i];
    const c = i >= bpp ? prev[i - bpp] : 0;
    let pred = 0;
    if (f === 1) pred = a;
    else if (f === 2) pred = b;
    else if (f === 3) pred = (a + b) >> 1;
    else if (f === 4) {
      const p = a + b - c;
      const pa = Math.abs(p - a);
      const pb = Math.abs(p - b);
      const pc = Math.abs(p - c);
      pred = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
    }
    out[i] = (line[i] - pred) & 255;
  }
  return out;
}

// Encodes integer samples (one array of `channels` values per pixel, row major) as a PNG.
// Rows cycle through the five filter types, and `interlace` writes Adam7 passes.
function encodePNG({ width, height, depth, colorType, samples, palette, trns, interlace = 0 }) {
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[colorType];
  const bits = depth * channels;
  const bpp = Math.max(1, bits >> 3);
  const passes = interlace ? [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]] : [[0, 0, 1, 1]];
  const rows = [];
  let f = 0;
  for (const [x0, y0, dx, dy] of passes) {
    const pw = Math.ceil((width - x0) / dx);
    const ph = Math.ceil((height - y0) / dy);
    if (pw <= 0 || ph <= 0) continue;
    const stride = Math.ceil((pw * bits) / 8);
    let prev = new Uint8Array(stride);
    for (let r = 0; r < ph; r++) {
      const line = new Uint8Array(stride);
      for (let col = 0; col < pw; col++) {
        const s = samples[(y0 + r * dy) * width + x0 + col * dx];
        for (let c = 0; c < channels; c++) {
          const bit = (col * channels + c) * depth;
          if (depth === 16) {
            line[bit >> 3] = s[c] >> 8;
            line[(bit >> 3) + 1] = s[c] & 255;
          } else {
            line[bit >> 3] |= s[c] << (8 - depth - (bit & 7));
          }
        }
      }
      rows.push(Uint8Array.of(f), filterLine(f, line, prev, bpp));
      prev = line;
      f = (f + 1) % 5;
    }
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([depth, colorType, 0, 0, interlace], 8);
  const raw = Buffer.concat(rows.map((r) => Buffer.from(r)));
  const parts = [Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', header)];
  if (palette) parts.push(chunk('PLTE', palette));
  if (trns) parts.push(chunk('tRNS', trns));
  // Split the image data over two IDAT chunks, as encoders may.
  const z = deflateSync(raw);
  const half = z.length >> 1;
  parts.push(chunk('IDAT', z.subarray(0, half)), chunk('IDAT', z.subarray(half)), chunk('IEND', new Uint8Array(0)));
  const out = Buffer.concat(parts);
  return out.buffer.slice(out.byteOffset, out.byteOffset + out.length);
}

// RGB samples at `depth` bits from the linear plate.
function plateSamples(depth) {
  const max = (1 << depth) - 1;
  const lin = linearPlate();
  const out = [];
  for (let i = 0; i < W * H; i++) out.push([0, 1, 2].map((c) => Math.round(encode(lin[i * 3 + c]) * max)));
  return out;
}

function pixel(image, col, row) {
  const o = (row * image.width + col) * 3;
  return Array.from(image.data.slice(o, o + 3));
}

function plateRig() {
  const rig = readJSON('lenses/dgauss.50mm.json');
  rig.sensor.cols = W;
  rig.sensor.rows = H;
  rig.sources.threshold = 0.5;
  rig.sources.minPixels = 1;
  return rig;
}

// Checks that extraction finds the three blobs at their centroids.
function checkBlobs(image) {
  const emitters = emittersFromLuminance(image, plateRig());
  assert.equal(emitters.length, BLOBS.length);
  for (const [c0, r0, size] of BLOBS) {
    const hit = emitters.find((e) => Math.hypot(e.pixel[0] - (c0 + size / 2), e.pixel[1] - (r0 + size / 2)) < 1e-6);
    assert.ok(hit, `blob at ${c0}, ${r0} found`);
  }
}

test('decodePNG: 8 bit RGB is linearized and keeps blob positions', async () => {
  const image = await decodePNG(encodePNG({ width: W, height: H, depth: 8, colorType: 2, samples: plateSamples(8) }));
  assert.equal(image.width, W);
  assert.equal(image.height, H);
  near(pixel(image, 0, 0)[0], srgbToLinear(Math.round(encode(0.05) * 255) / 255), 1e-6, 'background');
  assert.deepEqual(pixel(image, 11, 9), [1, 1, 1]);
  checkBlobs(image);
});

test('decodePNG: 16 bit RGB keeps 16 bit precision', async () => {
  const image = await decodePNG(encodePNG({ width: W, height: H, depth: 16, colorType: 2, samples: plateSamples(16) }));
  near(pixel(image, 0, 0)[1], 0.05, 2e-5, '16 bit background');
  checkBlobs(image);
});

test('decodePNG: Adam7 interlaced image matches the non interlaced one', async () => {
  const flat = await decodePNG(encodePNG({ width: W, height: H, depth: 8, colorType: 2, samples: plateSamples(8) }));
  const laced = await decodePNG(encodePNG({ width: W, height: H, depth: 8, colorType: 2, samples: plateSamples(8), interlace: 1 }));
  assert.deepEqual(Array.from(laced.data), Array.from(flat.data));
});

test('decodePNG: straight alpha is applied after linearizing', async () => {
  const samples = plateSamples(8).map((s) => [...s, 255]);
  // Half transparent white at (1, 1).
  samples[W + 1] = [255, 255, 255, 128];
  const image = await decodePNG(encodePNG({ width: W, height: H, depth: 8, colorType: 6, samples }));
  near(pixel(image, 1, 1)[0], 128 / 255, 1e-6, 'white times alpha');
});

test('decodePNG: gray, low bit depth, and palette with tRNS', async () => {
  const gray = await decodePNG(encodePNG({ width: 9, height: 2, depth: 1, colorType: 0, samples: Array.from({ length: 18 }, (_, i) => [i % 2]) }));
  assert.deepEqual(pixel(gray, 0, 0), [0, 0, 0]);
  assert.deepEqual(pixel(gray, 1, 0), [1, 1, 1]);
  const palette = Uint8Array.of(0, 0, 0, 255, 255, 255, 255, 0, 0);
  const trns = Uint8Array.of(255, 255, 0);
  const indexed = await decodePNG(encodePNG({ width: 3, height: 1, depth: 2, colorType: 3, samples: [[0], [1], [2]], palette, trns }));
  assert.deepEqual(pixel(indexed, 0, 0), [0, 0, 0]);
  assert.deepEqual(pixel(indexed, 1, 0), [1, 1, 1]);
  assert.deepEqual(pixel(indexed, 2, 0), [0, 0, 0], 'fully transparent palette entry composites to black');
  const ga = await decodePNG(encodePNG({ width: 1, height: 1, depth: 16, colorType: 4, samples: [[65535, 32768]] }));
  near(pixel(ga, 0, 0)[0], 32768 / 65535, 1e-6, 'gray alpha');
});

test('decodePNG: rejects files that are not PNG or are cut short', async () => {
  await assert.rejects(decodePNG(new Uint8Array([1, 2, 3]).buffer), /signature/);
  const full = new Uint8Array(encodePNG({ width: W, height: H, depth: 8, colorType: 2, samples: plateSamples(8) }));
  await assert.rejects(decodePNG(full.slice(0, 40).buffer));
  assert.ok(isPNG(full));
});

test('rgba8ToLinear: sRGB to linear with straight alpha', () => {
  const data = rgba8ToLinear(Uint8ClampedArray.of(255, 128, 0, 255, 255, 255, 255, 0), 2, 1);
  near(data[0], 1, 1e-7);
  near(data[1], srgbToLinear(128 / 255), 1e-7);
  assert.equal(data[2], 0);
  assert.deepEqual(Array.from(data.slice(3)), [0, 0, 0]);
});

// Radiance RGBE encoding with the mantissa rounding of the decoder, (m + 0.5) * 2^(e - 136).
function rgbe(r, g, b) {
  const v = Math.max(r, g, b);
  if (v < 1e-32) return [0, 0, 0, 0];
  const e = Math.floor(Math.log2(v)) + 1;
  const scale = 256 / Math.pow(2, e);
  return [Math.floor(r * scale), Math.floor(g * scale), Math.floor(b * scale), e + 128];
}

function rleComponent(values) {
  const out = [];
  let i = 0;
  while (i < values.length) {
    let run = 1;
    while (i + run < values.length && run < 127 && values[i + run] === values[i]) run++;
    if (run >= 3) {
      out.push(128 + run, values[i]);
      i += run;
      continue;
    }
    const start = i;
    while (i < values.length && i - start < 128 && !(i + 2 < values.length && values[i] === values[i + 1] && values[i] === values[i + 2])) i++;
    out.push(i - start, ...values.slice(start, i));
  }
  return out;
}

// Encodes the linear plate times `gain` as a Radiance HDR file.
function encodeHDR({ rle, eol = '\n', gain = 20, bottomUp = false }) {
  const lin = linearPlate();
  const head = ['#?RADIANCE', 'FORMAT=32-bit_rle_rgbe', 'EXPOSURE=1.0', '', bottomUp ? `+Y ${H} +X ${W}` : `-Y ${H} +X ${W}`, ''].join(eol);
  const bytes = [...Buffer.from(head, 'latin1')];
  for (let r = 0; r < H; r++) {
    const row = bottomUp ? H - 1 - r : r;
    const px = [];
    for (let x = 0; x < W; x++) {
      const i = (row * W + x) * 3;
      px.push(rgbe(lin[i] * gain, lin[i + 1] * gain, lin[i + 2] * gain));
    }
    if (!rle) {
      for (const p of px) bytes.push(...p);
      continue;
    }
    bytes.push(2, 2, W >> 8, W & 255);
    for (let c = 0; c < 4; c++) bytes.push(...rleComponent(px.map((p) => p[c])));
  }
  return Uint8Array.from(bytes).buffer;
}

test('decodeHDR: flat, run length encoded, CRLF header, and bottom up files agree', () => {
  const reference = decodeHDR(encodeHDR({ rle: false }));
  near(pixel(reference, 11, 9)[0], 20, 20 / 256, 'blob radiance');
  near(pixel(reference, 0, 0)[0], 1, 1 / 128, 'background radiance');
  for (const options of [{ rle: true }, { rle: true, eol: '\r\n' }, { rle: false, bottomUp: true }]) {
    const image = decodeHDR(encodeHDR(options));
    assert.deepEqual(Array.from(image.data), Array.from(reference.data), JSON.stringify(options));
  }
  const rig = plateRig();
  rig.sources.threshold = 5;
  const emitters = emittersFromLuminance(reference, rig);
  assert.equal(emitters.length, BLOBS.length);
});

test('downsample: box average over the display, edge blocks averaged over their own pixels', () => {
  const image = { width: 5, height: 3, data: new Float32Array(45).map((_, i) => Math.floor(i / 3)) };
  const small = downsample(image, 2);
  assert.equal(small.step, 3);
  assert.equal(small.width, 2);
  assert.equal(small.height, 1);
  // Block 0 holds columns 0 to 2 of rows 0 to 2, block 1 columns 3 and 4.
  near(small.data[0], (0 + 1 + 2 + 5 + 6 + 7 + 10 + 11 + 12) / 9, 1e-6);
  near(small.data[3], (3 + 4 + 8 + 9 + 13 + 14) / 6, 1e-6);
  assert.equal(downsample(image, 8).data, image.data);
  const rgba = linearToRgba8({ data: Float32Array.of(0, 0.5, 2) }, 0);
  assert.deepEqual(Array.from(rgba), [0, Math.round(encode(0.5) * 255), 255, 255]);
});

test('cleanPath, extension, and stem', () => {
  assert.equal(cleanPath('  "C:\\shots\\plate.exr" '), 'C:\\shots\\plate.exr');
  assert.equal(cleanPath("'/Volumes/a b/plate.exr'"), '/Volumes/a b/plate.exr');
  assert.equal(cleanPath('file:///C:/shots/my%20plate.exr'), 'C:/shots/my plate.exr');
  assert.equal(cleanPath('file:///home/me/plate.exr'), '/home/me/plate.exr');
  assert.equal(cleanPath('plate.exr'), 'plate.exr');
  assert.equal(extension('shot.0001.EXR'), 'exr');
  assert.equal(stem('C:\\a\\shot.0001.exr'), 'shot.0001');
});

test('the Open picker accepts every lens file type a drop opens', () => {
  const accepted = lensFileAccept().split(',');
  for (const ext of ['.json', '.txt', '.dat', '.lens', '.zmx']) assert.ok(accepted.includes(ext), ext);
});
