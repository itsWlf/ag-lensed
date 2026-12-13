// EXR and PNG output of the native renders, as the sidecar writes them for the browser path (host/py/lensed_host/exr.py write_layers, write, and write_preview).
// A layer named "" writes bare R, G, B and others write name.R, name.G, name.B, all in one single part file at the sensor size.
// Layers smaller than the image (the ghost resolution layers) are upsampled bilinearly as the composite does: texel centers at (i + 0.5) / size, clamp to edge.
// The desktop app and lensed render write through write_layers; LayerFile holds the choices on which they differ, and crate::output builds their layer lists and attributes.

use std::path::Path;

use exr::meta::attribute::{AttributeValue, Text};
use exr::prelude::*;
use half::slice::HalfFloatSliceExt;
use lensed_core::bands::for_rows;

// A header attribute value: numbers are written as the sidecar writes the JSON numbers it receives, integral ones as int and the others as float.
#[derive(Clone, Debug)]
pub enum Meta {
    Text(String),
    Int(i32),
    Float(f32),
}

impl Meta {
    pub fn number(v: f64) -> Meta {
        if v.fract() == 0.0 && v.abs() <= i32::MAX as f64 {
            Meta::Int(v as i32)
        } else {
            Meta::Float(v as f32)
        }
    }

    pub fn text(v: impl Into<String>) -> Meta {
        Meta::Text(v.into())
    }
}

// One RGB layer of an output file: interleaved values at width by height, rows top first, or None for a black layer.
pub struct OutLayer {
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub data: Option<Vec<f32>>,
}

// How write_layers upsamples a layer smaller than the image.
// The two give the same values, except that Lit writes +0.0 where All computes -0.0 from texels of -0.0 outside the lit region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upsample {
    // Computes only the output pixels that read a nonzero source texel (upsample).
    Lit,
    // Computes every output pixel (upsample_all).
    All,
}

// The choices of one layered file.
#[derive(Clone, Copy, Debug)]
pub struct LayerFile {
    // Float16 samples; float32 otherwise.
    pub half: bool,
    pub upsample: Upsample,
}

// Source index pairs and weights of the bilinear upsampling along one axis, _bilinear_axis in host/py/lensed_host/exr.py.
fn axis(n_out: usize, n_in: usize) -> Vec<(usize, usize, f32)> {
    (0..n_out)
        .map(|i| {
            let t = (i as f64 + 0.5) * (n_in as f64 / n_out as f64) - 0.5;
            let base = t.floor();
            let i0 = base.clamp(0.0, (n_in - 1) as f64) as usize;
            let i1 = (base + 1.0).clamp(0.0, (n_in - 1) as f64) as usize;
            (i0, i1, (t - base) as f32)
        })
        .collect()
}

// The first and last index of `taps` that read a source index in [lo, hi], as span in upsample_bilinear of host/py/lensed_host/exr.py.
fn span(taps: &[(usize, usize, f32)], lo: usize, hi: usize) -> (usize, usize) {
    let hit = |t: &(usize, usize, f32)| (t.0 >= lo && t.0 <= hi) || (t.1 >= lo && t.1 <= hi);
    let first = taps.iter().position(hit).unwrap_or(0);
    let last = taps.iter().rposition(hit).map_or(0, |i| i + 1);
    (first, last)
}

// Interleaved RGB at width by height from a layer at its own size; only the output pixels that read a nonzero source texel are computed.
pub fn upsample(src: &[f32], w: usize, h: usize, width: usize, height: usize) -> Vec<f32> {
    if (w, h) == (width, height) {
        return src.to_vec();
    }
    let mut out = vec![0f32; width * height * 3];
    let (mut r0, mut r1, mut c0, mut c1) = (usize::MAX, 0, usize::MAX, 0);
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 3;
            if src[o] != 0.0 || src[o + 1] != 0.0 || src[o + 2] != 0.0 {
                r0 = r0.min(y);
                r1 = r1.max(y);
                c0 = c0.min(x);
                c1 = c1.max(x);
            }
        }
    }
    if r0 == usize::MAX {
        return out;
    }
    let ys = axis(height, h);
    let xs = axis(width, w);
    let (y0, y1) = span(&ys, r0, r1);
    let (x0, x1) = span(&xs, c0, c1);
    for (y, &(ya, yb, fy)) in ys.iter().enumerate().take(y1).skip(y0) {
        for (x, &(xa, xb, fx)) in xs.iter().enumerate().take(x1).skip(x0) {
            for c in 0..3 {
                let at = |yy: usize, xx: usize| src[(yy * w + xx) * 3 + c];
                let top = at(ya, xa) * (1.0 - fx) + at(ya, xb) * fx;
                let bottom = at(yb, xa) * (1.0 - fx) + at(yb, xb) * fx;
                out[(y * width + x) * 3 + c] = top * (1.0 - fy) + bottom * fy;
            }
        }
    }
    out
}

// Bilinear upsampling of interleaved RGB from (w, h) to (width, height), every output pixel computed; a source of that size is returned as it is.
// Rows are split across the available cores; each output value depends only on the source, so the result does not depend on the split.
pub fn upsample_all(src: Vec<f32>, w: usize, h: usize, width: usize, height: usize) -> Vec<f32> {
    if (w, h) == (width, height) {
        return src;
    }
    let xs = axis(width, w);
    let ys = axis(height, h);
    let mut out = vec![0f32; width * height * 3];
    let row_len = width * 3;
    for_rows(&mut out, row_len, |y, row| {
        let (y0, y1, fy) = ys[y];
        let (r0, r1) = (&src[y0 * w * 3..(y0 + 1) * w * 3], &src[y1 * w * 3..(y1 + 1) * w * 3]);
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            for c in 0..3 {
                let top = r0[x0 * 3 + c] * (1.0 - fx) + r0[x1 * 3 + c] * fx;
                let bottom = r1[x0 * 3 + c] * (1.0 - fx) + r1[x1 * 3 + c] * fx;
                row[x * 3 + c] = top * (1.0 - fy) + bottom * fy;
            }
        }
    });
    out
}

// The three channels of one layer, float16 when half.
fn channels_of(name: &str, rgb: Option<&[f32]>, pixels: usize, half: bool) -> Vec<AnyChannel<FlatSamples>> {
    ["R", "G", "B"]
        .iter()
        .enumerate()
        .map(|(c, ch)| {
            let label = if name.is_empty() { ch.to_string() } else { format!("{name}.{ch}") };
            let samples = match (rgb, half) {
                (Some(v), true) => {
                    let plane: Vec<f32> = v.iter().skip(c).step_by(3).copied().collect();
                    let mut h = vec![f16::ZERO; plane.len()];
                    h.convert_from_f32_slice(&plane);
                    FlatSamples::F16(h)
                }
                (Some(v), false) => FlatSamples::F32(v.iter().skip(c).step_by(3).copied().collect()),
                (None, true) => FlatSamples::F16(vec![f16::ZERO; pixels]),
                (None, false) => FlatSamples::F32(vec![0.0; pixels]),
            };
            AnyChannel::new(label.as_str(), samples)
        })
        .collect()
}

fn attribute(v: &Meta) -> AttributeValue {
    match v {
        // Header text is stored as bytes; UTF-8 is kept as is, as OpenImageIO writes it.
        Meta::Text(s) => AttributeValue::Text(Text::from_slice_unchecked(s.as_bytes())),
        Meta::Int(i) => AttributeValue::I32(*i),
        Meta::Float(f) => AttributeValue::F32(*f),
    }
}

fn write(
    path: &Path,
    width: usize,
    height: usize,
    channels: Vec<AnyChannel<FlatSamples>>,
    metadata: &[(String, Meta)],
    compression: Compression,
) -> std::result::Result<u64, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut attributes = LayerAttributes::default();
    for (k, v) in metadata {
        attributes.other.insert(Text::from_slice_unchecked(k.as_bytes()), attribute(v));
    }
    let encoding = Encoding { compression, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing };
    let layer = exr::image::Layer::new((width, height), attributes, encoding, AnyChannels::sort(channels.into_iter().collect()));
    exr::image::Image::from_layer(layer).write().to_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

// A layered EXR (write_layers in host/py/lensed_host/exr.py): every layer upsampled to width by height, float16 or float32 as `file` says, lossless zip with one scanline per block; returns the file size in bytes.
pub fn write_layers(
    path: &Path,
    width: usize,
    height: usize,
    layers: &[OutLayer],
    file: &LayerFile,
    metadata: &[(String, Meta)],
) -> std::result::Result<u64, String> {
    let half = file.half;
    if layers.is_empty() {
        return Err("no layers to write".into());
    }
    let mut names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err("layer names must be distinct".into());
    }
    let pixels = width * height;
    // Layers are upsampled and split into channels on every core, in contiguous runs so the channel order is kept.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(layers.len());
    let per = layers.len().div_ceil(threads);
    let channels: Vec<AnyChannel<FlatSamples>> = std::thread::scope(|scope| {
        let jobs: Vec<_> = layers
            .chunks(per)
            .map(|run| {
                scope.spawn(move || {
                    let mut out = Vec::with_capacity(run.len() * 3);
                    for l in run {
                        let full = l.data.as_ref().map(|d| match file.upsample {
                            Upsample::Lit => upsample(d, l.width, l.height, width, height),
                            Upsample::All => upsample_all(d.clone(), l.width, l.height, width, height),
                        });
                        out.extend(channels_of(&l.name, full.as_deref(), pixels, half));
                    }
                    out
                })
            })
            .collect();
        jobs.into_iter().flat_map(|j| j.join().expect("a layer conversion thread panicked")).collect()
    });
    write(path, width, height, channels, metadata, Compression::ZIP1)
}

// A float32 EXR of named RGB layers at one size (write in host/py/lensed_host/exr.py, zip with 16 scanline blocks), as the STMaps are written; returns the file size in bytes.
pub fn write_float(path: &Path, width: usize, height: usize, layers: &[(&str, &[f32])], metadata: &[(String, Meta)]) -> std::result::Result<u64, String> {
    let mut channels = Vec::with_capacity(layers.len() * 3);
    for (name, data) in layers {
        channels.extend(channels_of(name, Some(data), width * height, false));
    }
    write(path, width, height, channels, metadata, Compression::ZIP16)
}

// A float32 EXR of named channels at one size from pixel interleaved values (write in host/py/lensed_host/exr.py, zip with 16 scanline blocks); returns the file size in bytes.
pub fn write_channels(
    path: &Path,
    width: usize,
    height: usize,
    names: &[String],
    values: &[f32],
    metadata: &[(String, Meta)],
) -> std::result::Result<u64, String> {
    let count = names.len();
    if count == 0 || values.len() != width * height * count {
        return Err("channels must share one (height, width) shape".into());
    }
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort_unstable();
    if sorted.windows(2).any(|w| w[0] == w[1]) {
        return Err("channel names must be distinct".into());
    }
    let channels = names
        .iter()
        .enumerate()
        .map(|(c, name)| AnyChannel::new(name.as_str(), FlatSamples::F32(values.iter().skip(c).step_by(count).copied().collect())))
        .collect();
    write(path, width, height, channels, metadata, Compression::ZIP16)
}

// sRGB transfer of a linear value clipped to [0, 1] (IEC 61966-2-1), _srgb_encode in host/py/lensed_host/exr.py.
fn srgb_encode(v: f32) -> f32 {
    let l = v.clamp(0.0, 1.0);
    if l <= 0.0031308 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

// An 8 bit sRGB PNG of linear Rec. 709 RGB after multiplying by 2 ^ exposure, write_preview in host/py/lensed_host/exr.py.
pub fn write_preview(path: &Path, rgb: &[f32], width: usize, height: usize, exposure: f64) -> std::result::Result<(), String> {
    let gain = 2f32.powf(exposure as f32);
    let bytes: Vec<u8> = rgb.iter().map(|v| (srgb_encode(v * gain) * 255.0).round() as u8).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    image::save_buffer_with_format(path, &bytes, width as u32, height as u32, image::ColorType::Rgb8, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The bounding box shortcut gives the same values as upsampling every pixel.
    #[test]
    fn upsample_skips_only_black_regions() {
        let (w, h) = (6, 4);
        let mut src = vec![0f32; w * h * 3];
        src[(2 * w + 3) * 3] = 4.0;
        src[(w + 2) * 3 + 1] = 2.0;
        let out = upsample(&src, w, h, 24, 16);
        let xs = axis(24, w);
        let ys = axis(16, h);
        for (y, &(ya, yb, fy)) in ys.iter().enumerate() {
            for (x, &(xa, xb, fx)) in xs.iter().enumerate() {
                for c in 0..3 {
                    let at = |yy: usize, xx: usize| src[(yy * w + xx) * 3 + c];
                    let want = (at(ya, xa) * (1.0 - fx) + at(ya, xb) * fx) * (1.0 - fy) + (at(yb, xa) * (1.0 - fx) + at(yb, xb) * fx) * fy;
                    assert_eq!(out[(y * 24 + x) * 3 + c], want);
                }
            }
        }
    }

    // The parallel upsampling of every pixel gives the values of the lit region shortcut for a source without -0.0.
    #[test]
    fn upsample_all_matches_the_lit_region_shortcut() {
        let (w, h) = (7, 5);
        let src: Vec<f32> = (0..w * h * 3).map(|i| if i % 11 < 4 { 0.0 } else { (i as f32 * 0.37).sin() * 3.0 }).collect();
        let lit = upsample(&src, w, h, 28, 20);
        let all = upsample_all(src.clone(), w, h, 28, 20);
        assert!(lit.iter().zip(&all).all(|(a, b)| a.to_bits() == b.to_bits()));
        assert_eq!(upsample_all(src.clone(), w, h, w, h), src);
        assert!(upsample_all(vec![2.0f32; 4 * 3 * 3], 4, 3, 16, 12).iter().all(|v| (v - 2.0).abs() < 1e-6));
    }

    // The slice conversion to float16 gives the bits of the conversion of one value at a time.
    #[test]
    fn half_slice_conversion_matches_single_values() {
        let values: Vec<f32> = (0..=u32::MAX / 7919).map(|i| f32::from_bits(i.wrapping_mul(7919))).filter(|v| !v.is_nan()).collect();
        let mut slice = vec![f16::ZERO; values.len()];
        slice.convert_from_f32_slice(&values);
        assert!(values.iter().zip(&slice).all(|(v, h)| f16::from_f32(*v).to_bits() == h.to_bits()));
    }

    #[test]
    fn integral_numbers_are_ints() {
        assert!(matches!(Meta::number(3.0), Meta::Int(3)));
        assert!(matches!(Meta::number(0.25), Meta::Float(f) if f == 0.25));
    }
}
