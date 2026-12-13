// @ts-check
// The output scales of render.flareOutput and render.plateEffectsOutput: the sizes the flare layers and the plate effects are drawn at, and the upsampling of a layer drawn at a reduced size to its output size.
// The same functions as engine/lensed-core/src/resample.rs; resample is the CPU reference of kernels/resample.wgsl.
// The filters are cubics of the two parameter family of Mitchell and Netravali, "Reconstruction Filters in Computer Graphics", Computer Graphics (SIGGRAPH '88) 22(4), 1988.
// Pure module, no DOM, no fetch.

// Taps per axis: the family's support is [-2, 2].
export const RESAMPLE_TAPS = 4;

// B and C of each render.outputFilter value (OUTPUT_FILTERS in core/rig.js): "hermite", the default, is the cubic Hermite with zero end slopes, 2|x|^3 - 3x^2 + 1 inside 1, which interpolates, and "cubic" the cubic B-spline.
// The weights of both are never negative and sum to 1 at every offset.
export const OUTPUT_FILTER_BC = { hermite: [0, 0], cubic: [1, 0] };

// The cubic of Mitchell and Netravali (1988) at offset x with parameters b and c.
// Each piece is written in the distance to its outer knot, u = 1 - |x| inside 1 and t = 2 - |x| inside 2, so a weight near 0 comes from small terms and not from the difference of large ones.
export function mitchellNetravali(x, b, c) {
  const a = Math.abs(x);
  let v = 0;
  if (a < 1) {
    const u = 1 - a;
    v = b + u * ((3 * b + 6 * c) + u * ((18 - 15 * b - 12 * c) + u * (-12 + 9 * b + 6 * c)));
  } else if (a < 2) {
    const t = 2 - a;
    v = t * t * ((b + 6 * c) * t - 6 * c);
  }
  return v / 6;
}

// The weight of filter `name` at offset x in source pixels.
export function filterWeight(name, x) {
  const bc = OUTPUT_FILTER_BC[name];
  if (!bc) throw new Error(`resample: unknown filter ${name}`);
  return mitchellNetravali(x, bc[0], bc[1]);
}

// The source coordinate of the center of output pixel i, in source pixels with source pixel j centered at j.
export function sourceCoordinate(i, src, dst) {
  return ((i + 0.5) * src) / dst - 0.5;
}

// Resamples an image {width, height, data} with `channels` values per pixel, rows top first, to dw by dh pixels with filter `name`: each output value sums 4 by 4 source pixels times the filter's weights in x and y, reading outside pixels from the nearest edge pixel.
export function resample(image, channels, dw, dh, name = 'hermite') {
  const { width: sw, height: sh, data } = image;
  if (data.length !== sw * sh * channels) throw new Error('resample: the image holds width times height times channels values');
  const taps = (i, src, dst) => {
    const x = sourceCoordinate(i, src, dst);
    const first = Math.floor(x) - 1;
    const w = [];
    for (let k = 0; k < RESAMPLE_TAPS; k++) w.push(filterWeight(name, x - (first + k)));
    return { first, w };
  };
  const clamp = (j, n) => Math.min(n - 1, Math.max(0, j));
  const cols = Array.from({ length: dw }, (_, i) => taps(i, sw, dw));
  const out = new Float32Array(dw * dh * channels);
  const acc = new Float64Array(channels);
  for (let oy = 0; oy < dh; oy++) {
    const ty = taps(oy, sh, dh);
    for (let ox = 0; ox < dw; ox++) {
      const tx = cols[ox];
      acc.fill(0);
      for (let ky = 0; ky < RESAMPLE_TAPS; ky++) {
        const row = clamp(ty.first + ky, sh) * sw;
        for (let kx = 0; kx < RESAMPLE_TAPS; kx++) {
          const p = (row + clamp(tx.first + kx, sw)) * channels;
          const w = ty.w[ky] * tx.w[kx];
          for (let c = 0; c < channels; c++) acc[c] += w * data[p + c];
        }
      }
      const o = (oy * dw + ox) * channels;
      for (let c = 0; c < channels; c++) out[o + c] = acc[c];
    }
  }
  return { width: dw, height: dh, data: out };
}

// round(n times s), at least 1, as every layer size is rounded.
export function scaled(n, s) {
  return Math.max(1, Math.round(n * s));
}

// The sensor resolution the flare layers are drawn for: sensor.cols and sensor.rows times render.flareOutput.
export function flareSize(rig) {
  const f = rig.render.flareOutput ?? 1;
  return [scaled(rig.sensor.cols, f), scaled(rig.sensor.rows, f)];
}

// The size the ghost layer is drawn at: render.ghostScale of the flare resolution.
export function ghostDrawnSize(rig) {
  const [c, r] = flareSize(rig);
  return [scaled(c, rig.render.ghostScale), scaled(r, rig.render.ghostScale)];
}

// The size the pattern layer is drawn at: render.patternScale of the flare resolution.
export function patternDrawnSize(rig) {
  const [c, r] = flareSize(rig);
  return [scaled(c, rig.render.patternScale), scaled(r, rig.render.patternScale)];
}

// True when the rig filters or resamples the plate's pixels: the plate relensed through the lens, the lens blur, or the depth of field.
export function plateEffectsOn(rig) {
  return rig.render.primarySource === 'relensed' || !!rig.lensBlur?.enabled || !!rig.depthOfField?.enabled;
}

// The size the plate effects are drawn at: the sensor resolution times render.plateEffectsOutput while a plate effect is on, else the sensor resolution.
export function plateEffectsSize(rig) {
  if (!plateEffectsOn(rig)) return [rig.sensor.cols, rig.sensor.rows];
  const p = rig.render.plateEffectsOutput ?? 1;
  return [scaled(rig.sensor.cols, p), scaled(rig.sensor.rows, p)];
}
