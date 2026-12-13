// @ts-check
// Browser side image decoding for plates.
// Every decoder returns {width, height, data: Float32Array RGB linear, display: canvas}.
// Color rule (docs/INPUTS.md): PNG and JPG are sRGB encoded (IEC 61966-2-1) and linearized, HDR is linear.
// PNG and JPG alpha is straight, so linear color is multiplied by alpha, which composites the plate over black.
// Embedded gamma, chromaticity, and ICC data are ignored, so the browser and the sidecar decode the same values.

import { decodeHDR } from './hdr.js';

// Longest side of a display canvas; larger plates are box averaged before tone mapping.
export const DISPLAY_MAX_SIZE = 2048;

const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

// sRGB to linear transfer, IEC 61966-2-1.
export function srgbToLinear(c) {
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

const SRGB8_TO_LINEAR = new Float32Array(256);
for (let i = 0; i < 256; i++) SRGB8_TO_LINEAR[i] = srgbToLinear(i / 255);
let srgb16ToLinear = null;

function linearToSrgb8(v) {
  if (!(v > 0)) return 0;
  if (v >= 1) return 255;
  const c = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
  return Math.round(c * 255);
}

// Converts sRGB encoded RGBA8 with straight alpha to linear RGB composited over black.
export function rgba8ToLinear(rgba, width, height) {
  const data = new Float32Array(width * height * 3);
  for (let i = 0, j = 0; j < data.length; i += 4, j += 3) {
    const a = rgba[i + 3] / 255;
    data[j] = SRGB8_TO_LINEAR[rgba[i]] * a;
    data[j + 1] = SRGB8_TO_LINEAR[rgba[i + 1]] * a;
    data[j + 2] = SRGB8_TO_LINEAR[rgba[i + 2]] * a;
  }
  return data;
}

// True when the bytes start with the PNG signature.
export function isPNG(bytes) {
  return bytes.length >= 8 && PNG_SIGNATURE.every((b, i) => bytes[i] === b);
}

// Inflates zlib data with the platform DecompressionStream, available in browsers and in Node.
async function inflate(bytes) {
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

// Decodes a PNG ArrayBuffer to linear float RGB, following the color rule above.
// Format reference: PNG Specification, Third Edition (W3C, 2025), sections 7 to 11.
// Supports every color type and bit depth, palette and tRNS transparency, and Adam7 interlacing.
export async function decodePNG(buffer) {
  const bytes = new Uint8Array(buffer);
  if (!isPNG(bytes)) throw new Error('PNG: missing signature');
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 8;
  let header = null;
  let palette = null;
  let trns = null;
  const idat = [];
  while (pos + 8 <= bytes.length) {
    const length = view.getUint32(pos);
    const type = String.fromCharCode(bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]);
    const start = pos + 8;
    if (start + length > bytes.length) throw new Error('PNG: truncated chunk ' + type);
    const body = bytes.subarray(start, start + length);
    if (type === 'IHDR') {
      header = {
        width: view.getUint32(start), height: view.getUint32(start + 4),
        depth: body[8], colorType: body[9], interlace: body[12],
      };
    } else if (type === 'PLTE') palette = body;
    else if (type === 'tRNS') trns = body;
    else if (type === 'IDAT') idat.push(body);
    else if (type === 'IEND') break;
    pos = start + length + 4;
  }
  if (!header) throw new Error('PNG: missing IHDR');
  const { width, height, depth, colorType, interlace } = header;
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[colorType];
  if (!channels || ![1, 2, 4, 8, 16].includes(depth)) throw new Error(`PNG: unsupported color type ${colorType} at depth ${depth}`);
  if (colorType === 3 && !palette) throw new Error('PNG: palette image without PLTE');
  const total = idat.reduce((n, c) => n + c.length, 0);
  const packed = new Uint8Array(total);
  let offset = 0;
  for (const c of idat) {
    packed.set(c, offset);
    offset += c.length;
  }
  const raw = await inflate(packed);

  // Samples per pixel as integers, then converted to linear RGB.
  const max = (1 << depth) - 1;
  const bitsPerPixel = depth * channels;
  const bpp = Math.max(1, bitsPerPixel >> 3);
  const data = new Float32Array(width * height * 3);
  let lut = null;
  if (depth === 16) lut = srgb16ToLinear || (srgb16ToLinear = Float32Array.from({ length: 65536 }, (_, i) => srgbToLinear(i / 65535)));
  else if (depth === 8) lut = SRGB8_TO_LINEAR;
  else lut = Float32Array.from({ length: max + 1 }, (_, i) => srgbToLinear(i / max));
  const trnsGray = trns && colorType === 0 ? (trns[0] << 8) | trns[1] : -1;
  const trnsRGB = trns && colorType === 2 ? [(trns[0] << 8) | trns[1], (trns[2] << 8) | trns[3], (trns[4] << 8) | trns[5]] : null;

  // Writes one pixel from its integer samples s.
  const s = new Array(4);
  const put = (x, y) => {
    const o = (y * width + x) * 3;
    let r, g, b, a = 1;
    if (colorType === 3) {
      const k = s[0];
      if (3 * k + 2 >= palette.length) throw new Error('PNG: palette index out of range');
      r = SRGB8_TO_LINEAR[palette[3 * k]];
      g = SRGB8_TO_LINEAR[palette[3 * k + 1]];
      b = SRGB8_TO_LINEAR[palette[3 * k + 2]];
      if (trns && k < trns.length) a = trns[k] / 255;
    } else if (colorType === 0 || colorType === 4) {
      r = g = b = lut[s[0]];
      if (colorType === 4) a = s[1] / max;
      else if (s[0] === trnsGray) a = 0;
    } else {
      r = lut[s[0]];
      g = lut[s[1]];
      b = lut[s[2]];
      if (colorType === 6) a = s[3] / max;
      else if (trnsRGB && s[0] === trnsRGB[0] && s[1] === trnsRGB[1] && s[2] === trnsRGB[2]) a = 0;
    }
    data[o] = r * a;
    data[o + 1] = g * a;
    data[o + 2] = b * a;
  };

  // Adam7 passes as [x0, y0, dx, dy]; a non interlaced image is one pass over every pixel.
  const passes = interlace === 1
    ? [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]]
    : [[0, 0, 1, 1]];
  let at = 0;
  for (const [x0, y0, dx, dy] of passes) {
    const pw = Math.ceil((width - x0) / dx);
    const ph = Math.ceil((height - y0) / dy);
    if (pw <= 0 || ph <= 0) continue;
    const stride = Math.ceil((pw * bitsPerPixel) / 8);
    let prev = new Uint8Array(stride);
    let line = new Uint8Array(stride);
    for (let row = 0; row < ph; row++) {
      if (at + 1 + stride > raw.length) throw new Error('PNG: truncated image data');
      const filter = raw[at];
      line.set(raw.subarray(at + 1, at + 1 + stride));
      at += 1 + stride;
      unfilter(filter, line, prev, bpp);
      for (let col = 0; col < pw; col++) {
        for (let c = 0; c < channels; c++) {
          if (depth === 16) {
            const i = (col * channels + c) * 2;
            s[c] = (line[i] << 8) | line[i + 1];
          } else if (depth === 8) {
            s[c] = line[col * channels + c];
          } else {
            const bit = (col * channels + c) * depth;
            s[c] = (line[bit >> 3] >> (8 - depth - (bit & 7))) & max;
          }
        }
        put(x0 + col * dx, y0 + row * dy);
      }
      [prev, line] = [line, prev];
    }
  }
  return { width, height, data };
}

// Reverses one PNG scanline filter in place (PNG Specification section 9).
function unfilter(filter, line, prev, bpp) {
  const n = line.length;
  switch (filter) {
    case 0:
      return;
    case 1:
      for (let i = bpp; i < n; i++) line[i] = (line[i] + line[i - bpp]) & 255;
      return;
    case 2:
      for (let i = 0; i < n; i++) line[i] = (line[i] + prev[i]) & 255;
      return;
    case 3:
      for (let i = 0; i < n; i++) line[i] = (line[i] + (((i >= bpp ? line[i - bpp] : 0) + prev[i]) >> 1)) & 255;
      return;
    case 4:
      for (let i = 0; i < n; i++) {
        const a = i >= bpp ? line[i - bpp] : 0;
        const b = prev[i];
        const c = i >= bpp ? prev[i - bpp] : 0;
        const p = a + b - c;
        const pa = Math.abs(p - a);
        const pb = Math.abs(p - b);
        const pc = Math.abs(p - c);
        line[i] = (line[i] + (pa <= pb && pa <= pc ? a : pb <= pc ? b : c)) & 255;
      }
      return;
    default:
      throw new Error('PNG: bad filter type ' + filter);
  }
}

// Decodes a PNG or JPG Blob to linear float.
// PNG goes through decodePNG, so 16 bit samples keep their precision; other types go through the browser without color management.
export async function decodeBitmap(blob) {
  const buffer = await blob.arrayBuffer();
  let image;
  if (isPNG(new Uint8Array(buffer, 0, Math.min(8, buffer.byteLength)))) {
    image = await decodePNG(buffer);
  } else {
    const bitmap = await createImageBitmap(blob, { colorSpaceConversion: 'none', premultiplyAlpha: 'none' });
    const { width, height } = bitmap;
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close?.();
    image = { width, height, data: rgba8ToLinear(ctx.getImageData(0, 0, width, height).data, width, height) };
  }
  return { ...image, display: displayCanvas(image, 0) };
}

// Decodes a Radiance HDR ArrayBuffer and builds a display canvas from it.
export function decodeHdrFile(buffer) {
  const image = decodeHDR(buffer);
  return { ...image, display: displayCanvas(image, 0) };
}

// Box averages linear float RGB by an integer step so that the longer side is at most maxSize.
// Returns {width, height, data, step}; the input is returned unchanged when it already fits.
export function downsample(image, maxSize = DISPLAY_MAX_SIZE) {
  const { width, height, data } = image;
  const step = Math.max(1, Math.ceil(Math.max(width, height) / maxSize));
  if (step === 1) return { width, height, data, step };
  const w = Math.ceil(width / step);
  const h = Math.ceil(height / step);
  const out = new Float32Array(w * h * 3);
  for (let y = 0; y < height; y++) {
    const row = ((y / step) | 0) * w;
    for (let x = 0; x < width; x++) {
      const o = (row + ((x / step) | 0)) * 3;
      const i = (y * width + x) * 3;
      out[o] += data[i];
      out[o + 1] += data[i + 1];
      out[o + 2] += data[i + 2];
    }
  }
  for (let by = 0; by < h; by++) {
    const rows = Math.min(step, height - by * step);
    for (let bx = 0; bx < w; bx++) {
      const area = rows * Math.min(step, width - bx * step);
      const o = (by * w + bx) * 3;
      out[o] /= area;
      out[o + 1] /= area;
      out[o + 2] /= area;
    }
  }
  return { width: w, height: h, data: out, step };
}

// Encodes linear float RGB with an exposure in stops to sRGB RGBA8.
export function linearToRgba8(image, exposureStops = 0) {
  const { data } = image;
  const gain = Math.pow(2, exposureStops);
  const px = new Uint8ClampedArray((data.length / 3) * 4);
  for (let i = 0, j = 0; j < data.length; i += 4, j += 3) {
    px[i] = linearToSrgb8(data[j] * gain);
    px[i + 1] = linearToSrgb8(data[j + 1] * gain);
    px[i + 2] = linearToSrgb8(data[j + 2] * gain);
    px[i + 3] = 255;
  }
  return px;
}

// Builds an 8 bit sRGB canvas from linear float RGB with an exposure in stops.
// The canvas is at most maxSize on its longer side, so callers draw it scaled to the plate size.
function displayCanvas(image, exposureStops = 0, maxSize = DISPLAY_MAX_SIZE) {
  const small = downsample(image, maxSize);
  const canvas = document.createElement('canvas');
  canvas.width = small.width;
  canvas.height = small.height;
  const ctx = canvas.getContext('2d');
  const out = ctx.createImageData(small.width, small.height);
  out.data.set(linearToRgba8(small, exposureStops));
  ctx.putImageData(out, 0, 0);
  return canvas;
}

// Decodes a PNG served by the sidecar into a display canvas without float data.
export async function blobToCanvas(blob) {
  const bitmap = await createImageBitmap(blob);
  const canvas = document.createElement('canvas');
  canvas.width = bitmap.width;
  canvas.height = bitmap.height;
  canvas.getContext('2d').drawImage(bitmap, 0, 0);
  bitmap.close?.();
  return canvas;
}
