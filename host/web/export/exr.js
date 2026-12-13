// Writes EXRs through POST /api/exr/write, answered by the sidecar or by the desktop shell (io/transport.js).
// Layers use the `layer.channel` naming that Nuke reads as layers; a layer named "" writes bare R, G, B.

import { transport } from '../io/transport.js';
import { withWrittenBy } from '../../../core/rig.js';

const TIMEOUT_MS = 600000;

// Channel names of an RGB layer.
function layerChannels(name) {
  return ['R', 'G', 'B'].map((c) => (name ? `${name}.${c}` : c));
}

// Interleaves RGB layers into one pixel interleaved Float32Array, in layer order.
// Each layer is {name, data} with data holding 3 floats per pixel, row 0 at the top.
export function interleave(width, height, layers) {
  const pixels = width * height;
  const stride = layers.length * 3;
  const body = new Float32Array(pixels * stride);
  layers.forEach((layer, k) => {
    const src = layer.data;
    const offset = k * 3;
    for (let i = 0; i < pixels; i++) {
      const o = i * stride + offset;
      body[o] = src[i * 3];
      body[o + 1] = src[i * 3 + 1];
      body[o + 2] = src[i * 3 + 2];
    }
  });
  return body;
}

// Posts a pixel interleaved body with its channel names.
// `metadata` maps header attribute names to strings or numbers.
// Resolves with the sidecar response {ok, path, width, height, channels}.
function postExr(path, width, height, channels, body, metadata) {
  const headers = {
    'Content-Type': 'application/octet-stream',
    'X-Width': String(width),
    'X-Height': String(height),
    'X-Channels': channels.join(','),
  };
  if (metadata) headers['X-Metadata'] = encodeURIComponent(JSON.stringify(metadata));
  return send(path, headers, body);
}

// Content type and leading bytes of a framed layers body, as host/py/lensed_host/exr.py parse_layers_body reads it.
export const LAYERS_CONTENT_TYPE = 'application/x-lensed-layers';
const LAYERS_MAGIC = [0x56, 0x47, 0x4c, 0x59];

// Builds the framed body of one EXR of RGB layers at their own sizes: magic, header length, JSON header padded to 4 bytes, then each layer's bytes.
// `layers` is [{name, width, height, data}], data a Uint8Array of width * height * 3 float16 (half) or float32 values, or null for a black layer.
// `png` is null or {path, exposure}: the sidecar then writes an sRGB preview of the layer named "".
export function layersBody({ width, height, half, layers, metadata = {}, png = null }) {
  const header = {
    width, height, dtype: half ? 'half' : 'float',
    layers: layers.map((l) => ({ name: l.name, width: l.width, height: l.height, bytes: l.data ? l.data.byteLength : 0 })),
    metadata, png,
  };
  const json = new TextEncoder().encode(JSON.stringify(header));
  const prefix = new Uint8Array(8 + json.length + ((4 - (json.length % 4)) % 4));
  prefix.set(LAYERS_MAGIC);
  new DataView(prefix.buffer).setUint32(4, json.length, true);
  prefix.set(json, 8);
  return new Blob([prefix, ...layers.filter((l) => l.data).map((l) => l.data)]);
}

// Writes one EXR from a framed layers body (layersBody); smaller layers are upsampled bilinearly by the sidecar.
// Resolves with the sidecar response {ok, path, width, height, layers, dtype, png} and the body size in `bytes`.
export async function postLayers(path, frame) {
  const body = layersBody(frame);
  const json = await send(path, { 'Content-Type': LAYERS_CONTENT_TYPE }, body);
  return { ...json, bytes: body.size };
}

async function send(path, headers, body) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), TIMEOUT_MS);
  try {
    const res = await transport.request('/api/exr/write?path=' + encodeURIComponent(path), { method: 'POST', headers, body, signal: ctrl.signal });
    const text = await res.text();
    let json = null;
    try { json = JSON.parse(text); } catch { /* not JSON */ }
    if (!res.ok) throw new Error(`/api/exr/write: ${(json && json.error) || text || 'HTTP ' + res.status}`);
    return json;
  } catch (err) {
    if (err.name === 'AbortError') throw new Error('/api/exr/write: timed out');
    throw err;
  } finally {
    clearTimeout(timer);
  }
}

// Writes RGB layers [{name, data}] to one EXR.
export function writeLayers(path, width, height, layers, metadata) {
  const channels = layers.flatMap((l) => layerChannels(l.name));
  return postExr(path, width, height, channels, interleave(width, height, layers), metadata);
}

// Joins an output folder and a file name with a forward slash.
export function joinPath(dir, name) {
  const d = String(dir || '').trim().replace(/\\/g, '/');
  if (!d) return name;
  return d.endsWith('/') ? d + name : `${d}/${name}`;
}

// Metadata every export carries: the rig name and the rig document as JSON, with this app recorded as its writer (meta.writtenBy).
export function rigMetadata(doc) {
  return {
    'lensed:rigName': String(doc?.name || 'untitled'),
    'lensed:rig': JSON.stringify(withWrittenBy(doc, 'lensed-app')),
  };
}
