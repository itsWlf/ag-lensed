// plateImage(plate) returns the linear image of a plate the app holds, which the viewport and the export jobs hand to the renderer.
// Browser plates carry it, a video frame is read from the sidecar as floats at up to EXR_BRACKET_SIZE pixels on the longer side, and any other sidecar plate is rebuilt from exposure brackets of the sidecar preview.

import { decodePNG } from '../io/image.js';
import { sidecar } from '../io/sidecar.js';
import { EXR_BRACKETS, EXR_BRACKET_SIZE, BRACKET_CLIP } from './constants.js';

// The EXR bracket settings are in host/web/gpu/constants.js.
export { EXR_BRACKETS, EXR_BRACKET_SIZE };

const images = new WeakMap();

// Returns {width, height, data: Float32Array RGB linear} for an app plate, or null when it has no image.
// Browser plates already hold the linear data.
// EXR plates are read through /api/exr/preview at each exposure in EXR_BRACKETS, as 8 bit sRGB PNGs that clip at 1: each pixel takes the brightest bracket in which no channel reaches BRACKET_CLIP, divided by that bracket's gain.
// With brackets 4 stops apart the 8 bit quantization keeps values within about 3 percent, and values up to 2^16 times BRACKET_CLIP are represented.
// The preview uses the sidecar's default color channel guess and converts the plate's colorspace (plate.colorspace, a host link's or the scene's) or else the header hint to Rec. 709, as extraction does.
export function plateImage(plate) {
  if (!plate) return Promise.resolve(null);
  if (plate.data && plate.width && plate.height) return Promise.resolve({ width: plate.width, height: plate.height, data: plate.data });
  if (plate.kind !== 'exr' || !plate.path) return Promise.resolve(null);
  let p = images.get(plate);
  if (!p) {
    // A video frame is read as linear floats in one request; any other sidecar plate is rebuilt from its previews.
    p = plate.video ? sidecar.videoFrame(plate.path, Number.isInteger(plate.frame) ? plate.frame : 0, plate.inputSpace || null, EXR_BRACKET_SIZE) : exrBrackets(plate);
    images.set(plate, p);
    p.catch(() => images.delete(plate));
  }
  return p;
}

async function exrBrackets(plate) {
  const frame = Number.isInteger(plate.frame) ? plate.frame : null;
  const decoded = [];
  for (const stops of EXR_BRACKETS) {
    const blob = await sidecar.exrPreview(plate.path, null, stops, EXR_BRACKET_SIZE, frame, plate.colorspace || null, plate.inputSpace || null);
    decoded.push({ gain: 2 ** stops, image: await decodePNG(await blob.arrayBuffer()) });
  }
  const { width, height } = decoded[0].image;
  const data = new Float32Array(width * height * 3);
  for (let i = 0; i < width * height; i++) {
    const o = i * 3;
    let chosen = decoded[decoded.length - 1];
    for (const d of decoded) {
      const v = d.image.data;
      if (Math.max(v[o], v[o + 1], v[o + 2]) < BRACKET_CLIP) {
        chosen = d;
        break;
      }
    }
    const v = chosen.image.data;
    data[o] = v[o] / chosen.gain;
    data[o + 1] = v[o + 1] / chosen.gain;
    data[o + 2] = v[o + 2] / chosen.gain;
  }
  return { width, height, data };
}
