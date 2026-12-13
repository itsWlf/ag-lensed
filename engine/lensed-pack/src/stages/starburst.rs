// Starburst stage tables: the iris diffraction texture and its mip levels, the billboards, and the parameters (core/starburst.js).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use lensed_core::color::{spectral_rgb_weights, WorkingSpace};
use lensed_core::cutoff::{field_context, field_of_direction, fit_field, probe_field_geometry, FIELD_STEP_DEG};
use lensed_core::rig::{Iris, AUTO_FOCUS_LAMBDA_NM};
use lensed_core::spectra::{emitter_layer_scale, spectrum_unit_power, SPECTRUM_PRESETS};
use lensed_core::trace::{encounter_sequence, medium_indices, propagate_to_z, trace_sequence};
use lensed_core::util::hypot2;
use lensed_core::{iris_edge_radius, paraxial_trace, Emitter, Rig, SurfaceType};

use crate::bytes::{f32_bytes, from_half, padded16, to_half_js, u16_bytes};
use crate::incremental::Recent;
use crate::optics::{chief_ray_image, iris_scale_of, plate_holds, source_share, normalize3, starburst_anamorphic_ratio, starburst_texel_mm, STARBURST_PADDING, STARBURST_SIZE};
use crate::scene::{self, Blob, SharedBlob};
use crate::stages::{contamination, StageContext};
use crate::textures::TextureImages;
use crate::Error;

// Bytes of one Billboard in kernels/starburst.wgsl (center, half extent, core radius, color, field transform, core fill).
pub const BILLBOARD_BYTES: usize = 64;

// Bytes of Params in kernels/starburst.wgsl.
pub const PARAMS_BYTES: usize = 32;

// Value the texture's largest texel is scaled to.
pub const TEXTURE_PEAK: f64 = 16384.0;

// Width of a radial profile bin in full resolution texels.
pub const PROFILE_BIN: f64 = 0.5;

// Largest mip energy correction of a billboard.
pub const MIP_CORRECTION_MAX: f64 = 4.0;

// Core radii a billboard's quad reaches at least, so it holds the core fill exp(-(r / r0)^2) to exp(-9).
pub const CORE_FILL_REACH: f64 = 3.0;

// In place radix 2 FFT of a complex sequence, fft in core/starburst.js.
// Sign convention: X[k] = sum over n of x[n] exp(-2 pi i k n / N), with no normalization.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n == im.len() && n >= 1 && n.is_power_of_two(), "fft: length must be a power of two");
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len >> 1;
        let ang = (-2.0 * std::f64::consts::PI) / len as f64;
        let wr = ang.cos();
        let wi = ang.sin();
        let mut start = 0;
        while start < n {
            let mut cr = 1.0;
            let mut ci = 0.0;
            for k in 0..half {
                let a = start + k;
                let b = a + half;
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
            start += len;
        }
        len <<= 1;
    }
}

// In place 2D FFT of an n by n complex array stored row major, rows first and then columns, fft2d in core/starburst.js.
pub fn fft2d(re: &mut [f64], im: &mut [f64], n: usize) {
    let mut rr = vec![0.0; n];
    let mut ri = vec![0.0; n];
    for y in 0..n {
        let o = y * n;
        rr.copy_from_slice(&re[o..o + n]);
        ri.copy_from_slice(&im[o..o + n]);
        fft(&mut rr, &mut ri);
        re[o..o + n].copy_from_slice(&rr);
        im[o..o + n].copy_from_slice(&ri);
    }
    for x in 0..n {
        for y in 0..n {
            rr[y] = re[y * n + x];
            ri[y] = im[y * n + x];
        }
        fft(&mut rr, &mut ri);
        for y in 0..n {
            re[y * n + x] = rr[y];
            im[y * n + x] = ri[y];
        }
    }
}

// The iris mask over stop UV [-half_width, half_width] on both axes as a size by size raster, row major, rasterIris in core/starburst.js.
// Texel x grows with u and texel y grows with -v; the edge is antialiased over one texel and the stop rim at radius 1 also bounds the mask.
pub fn raster_iris(iris: &Iris, scale: f64, size: usize, half_width: f64) -> Vec<f64> {
    let mut out = vec![0.0; size * size];
    let texel = (2.0 * half_width) / size as f64;
    for y in 0..size {
        let v = half_width - (y as f64 + 0.5) * texel;
        for x in 0..size {
            let u = (x as f64 + 0.5) * texel - half_width;
            let r = hypot2(u, v);
            let phi = v.atan2(u);
            let opening = ((iris_edge_radius(iris, scale, phi) - r) / texel + 0.5).clamp(0.0, 1.0);
            let rim = ((1.0 - r) / texel + 0.5).clamp(0.0, 1.0);
            out[y * size + x] = opening.min(rim);
        }
    }
    out
}

// Power spectrum of the iris mask with the zero frequency at texel (size / 2, size / 2), normalized so the texels sum to 1, irisPowerSpectrum in core/starburst.js.
// With lens contamination the mask is multiplied by the specular screen at lambda_nm (contamination::apply_starburst_screen), with the texture images `images`, before the FFT, and the texels sum to the energy of that screen over the clean pupil's.
// `mask`, when given, replaces the iris raster: the iris cut to the vignetted pupil of a field bucket (starburst_cut_mask).
fn iris_power_spectrum(rig: &Rig, images: &TextureImages, scale: f64, size: usize, lambda_nm: f64, mask: Option<&[f64]>) -> Result<Vec<f64>, Error> {
    let half_width = STARBURST_PADDING * scale;
    let mut re = match mask {
        Some(m) => m.to_vec(),
        None => raster_iris(&rig.iris, scale, size, half_width),
    };
    let mut im = vec![0.0; size * size];
    let model = contamination::model(rig, images)?;
    let mut clean = 0.0;
    if let Some(model) = &model {
        for v in &re {
            clean += v * v;
        }
        let shares = contamination::scatter_fractions(rig, model, &[]).shares;
        contamination::apply_starburst_screen(model, &shares, &mut re, &mut im, size, half_width, lambda_nm);
    }
    fft2d(&mut re, &mut im, size);
    let mut out = vec![0.0; size * size];
    let h = size >> 1;
    let mut sum = 0.0;
    for y in 0..size {
        let sy = (y + h) % size;
        for x in 0..size {
            let sx = (x + h) % size;
            let i = y * size + x;
            let p = re[i] * re[i] + im[i] * im[i];
            out[sy * size + sx] = p;
            sum += p;
        }
    }
    let norm = if model.is_some() { clean * size as f64 * size as f64 } else { sum };
    if norm > 0.0 {
        for v in out.iter_mut() {
            *v /= norm;
        }
    }
    Ok(out)
}

// Bilinear sample of a size by size array at texel coordinates (x, y), zero outside, bilinear in core/starburst.js; the texture samples through Tap and sample, which give its bits.
#[cfg(test)]
fn bilinear(a: &[f64], size: usize, x: f64, y: f64) -> f64 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let mut s = 0.0;
    for j in 0..2 {
        let yy = y0 + j as f64;
        if yy < 0.0 || yy >= size as f64 {
            continue;
        }
        let wy = if j == 1 { fy } else { 1.0 - fy };
        for i in 0..2 {
            let xx = x0 + i as f64;
            if xx < 0.0 || xx >= size as f64 {
                continue;
            }
            s += (if i == 1 { fx } else { 1.0 - fx }) * wy * a[yy as usize * size + xx as usize];
        }
    }
    s
}

// One axis of a bilinear sample at texel coordinate t: the two texels, their weights, and whether each lies inside the array.
#[derive(Clone, Copy)]
struct Tap {
    index: [usize; 2],
    w: [f64; 2],
    inside: [bool; 2],
}

impl Tap {
    fn at(t: f64, size: usize) -> Tap {
        let t0 = t.floor();
        let f = t - t0;
        let mut tap = Tap { index: [0; 2], w: [1.0 - f, f], inside: [false; 2] };
        for i in 0..2 {
            let v = t0 + i as f64;
            if v >= 0.0 && v < size as f64 {
                tap.index[i] = v as usize;
                tap.inside[i] = true;
            }
        }
        tap
    }
}

// bilinear at the coordinates of two taps, with the same products added in the same order, so it gives the same bits.
fn sample(a: &[f64], size: usize, x: &Tap, y: &Tap) -> f64 {
    let mut s = 0.0;
    for j in 0..2 {
        if !y.inside[j] {
            continue;
        }
        let row = y.index[j] * size;
        for i in 0..2 {
            if x.inside[i] {
                s += x.w[i] * y.w[j] * a[row + x.index[i]];
            }
        }
    }
    s
}

// The RGB starburst texture of a rig, starburstTexture in core/starburst.js.
pub struct Texture {
    pub size: usize,
    // size * size * 3 linear Rec. 709 values in float32, row major, texel x along +u and texel y along -v.
    pub data: Vec<f32>,
    // Texel index of the zero frequency on both axes, size / 2.
    pub center: usize,
    // Shortest wavelength, at which one texel is starburst_texel_mm(rig, lambda_ref_nm) on the sensor.
    pub lambda_ref_nm: f64,
}

// Builds the starburst texture of a normalized rig for a list of wavelengths, starburstTexture in core/starburst.js.
// The data accumulates in float32, as the Float32Array of the JavaScript does.
// Most sub steps a wavelength band of the starburst is averaged over (STARBURST_BAND_STEPS).
pub const STARBURST_BAND_STEPS: usize = 32;

// [low, high] in nanometers of the band each wavelength sample stands for (`starburstBands`): edges at the midpoints between neighboring samples, the outer edges half the neighboring spacing beyond the outer samples.
pub fn starburst_bands(wavelengths: &[f64]) -> Vec<[f64; 2]> {
    let mut order: Vec<usize> = (0..wavelengths.len()).collect();
    order.sort_by(|&p, &q| wavelengths[p].partial_cmp(&wavelengths[q]).unwrap());
    let mut out = vec![[0.0; 2]; wavelengths.len()];
    for r in 0..order.len() {
        let l = wavelengths[order[r]];
        let prev = if r > 0 { Some(wavelengths[order[r - 1]]) } else { None };
        let next = if r + 1 < order.len() { Some(wavelengths[order[r + 1]]) } else { None };
        let lo = match (prev, next) {
            (Some(p), _) => (p + l) / 2.0,
            (None, Some(n)) => l - (n - l) / 2.0,
            (None, None) => l,
        };
        let hi = match (next, prev) {
            (Some(n), _) => (l + n) / 2.0,
            (None, Some(p)) => l + (l - p) / 2.0,
            (None, None) => l,
        };
        out[order[r]] = [lo, hi];
    }
    out
}

// `mask` (optional) is the iris cut to a vignetted pupil (starburst_cut_mask), at `size`.
// `spectrum` (optional) names a lamp spectrum: each wavelength's pattern is weighted by spectrum_unit_power times its CIE weights.
// `images` holds the texture images of the rig's lens contamination.
pub fn starburst_texture(
    rig: &Rig,
    images: &TextureImages,
    wavelengths: &[f64],
    size: usize,
    mask: Option<&[f64]>,
    spectrum: Option<&str>,
) -> Result<Texture, Error> {
    if size < 4 || !size.is_power_of_two() {
        return Err(Error::new("starburstTexture: size must be a power of two >= 4"));
    }
    if wavelengths.is_empty() {
        return Err(Error::new("starburstTexture: no wavelengths"));
    }
    let scale = iris_scale_of(rig)?;
    let falloff = if rig.starburst.falloff.is_finite() { rig.starburst.falloff } else { 2.0 };
    let lambda_ref = wavelengths.iter().copied().fold(f64::INFINITY, f64::min);
    if mask.is_some_and(|m| m.len() != size * size) {
        return Err(Error::new("starburstTexture: the mask does not match the texture size"));
    }
    let base = iris_power_spectrum(rig, images, scale, size, lambda_ref, mask)?;
    let unit = spectrum_unit_power(spectrum, wavelengths, WorkingSpace::Rec709);
    let mut weights = spectral_rgb_weights(wavelengths, WorkingSpace::Rec709);
    if let Some(u) = &unit {
        for (w, c) in weights.iter_mut().enumerate() {
            *c = [c[0] * u[w], c[1] * u[w], c[2] * u[w]];
        }
    }
    let h = size >> 1;
    let hf = h as f64;
    let mut data = vec![0.0f32; size * size * 3];
    let bands = starburst_bands(wavelengths);
    for w in 0..wavelengths.len() {
        if unit.as_ref().is_some_and(|u| !(u[w] > 0.0)) {
            continue;
        }
        // The mean of the reference pattern stretched by m = lambda / lambda_ref over sub steps across the sample's band (`starburstTexture`).
        let [lo, hi] = bands[w];
        let steps = (((hi - lo) / lambda_ref) * hf / 2.0).ceil().max(1.0).min(STARBURST_BAND_STEPS as f64) as usize;
        let [wr, wg, wb] = weights[w];
        let mut step = vec![0.0f64; size * size];
        for j in 0..steps {
            let m = (lo + ((j as f64 + 0.5) * (hi - lo)) / steps as f64) / lambda_ref;
            let inv = 1.0 / m;
            let k = (inv * inv) / steps as f64;
            // The columns' sample positions of this step, the same for every row.
            let taps: Vec<Tap> = (0..size).map(|x| Tap::at(hf + (x as f64 - hf) * inv, size)).collect();
            let mut sum = 0.0;
            for y in 0..size {
                let row = Tap::at(hf + (y as f64 - hf) * inv, size);
                for x in 0..size {
                    let p = k * (if m == 1.0 { base[y * size + x] } else { sample(&base, size, &taps[x], &row) });
                    step[y * size + x] = p;
                    sum += p;
                }
            }
            // A stretched pattern keeps the energy of the reference texels it maps inside the texture, which bilinear resampling of a sharp core does not hold exactly (stretched_energy).
            let renorm = if m == 1.0 || !(sum > 0.0) { 1.0 } else { stretched_energy(&base, size, m) / steps as f64 / sum };
            for (i, &p) in step.iter().enumerate() {
                if p == 0.0 {
                    continue;
                }
                let p = p * renorm;
                let o = i * 3;
                data[o] = (data[o] as f64 + wr * p) as f32;
                data[o + 1] = (data[o + 1] as f64 + wg * p) as f32;
                data[o + 2] = (data[o + 2] as f64 + wb * p) as f32;
            }
        }
    }
    for y in 0..size {
        for x in 0..size {
            let dx = x as f64 - hf;
            let dy = y as f64 - hf;
            let rho2 = (dx * dx + dy * dy) / (hf * hf);
            let f = if rho2 >= 1.0 {
                0.0
            } else if falloff == 0.0 {
                1.0
            } else {
                (1.0 - rho2).powf(falloff)
            };
            let o = (y * size + x) * 3;
            for c in 0..3 {
                data[o + c] = (data[o + c] as f64 * f) as f32;
            }
        }
    }
    Ok(Texture { size, data, center: h, lambda_ref_nm: lambda_ref })
}

// The energy of the reference pattern `base` that a stretch by m about the center keeps inside the texture: the texels whose distance from the center times m is at most size / 2 - 0.5 on both axes, stretchedEnergy in core/starburst.js.
pub fn stretched_energy(base: &[f64], size: usize, m: f64) -> f64 {
    let h = (size >> 1) as f64;
    let reach = (h - 0.5) / m;
    let mut sum = 0.0;
    for y in 0..size {
        if (y as f64 - h).abs() > reach {
            continue;
        }
        for x in 0..size {
            if (x as f64 - h).abs() <= reach {
                sum += base[y * size + x];
            }
        }
    }
    sum
}

// One mip level: its size, its RGBA float16 bits, and its RGB float32 data.
pub struct MipLevel {
    pub size: usize,
    pub half: Vec<u16>,
    pub data: Vec<f32>,
}

// The mip chain of an RGB texture as RGBA float16 levels, each the 2 by 2 box average of the one before.
pub fn mip_levels(data: &[f32], size: usize, scale: f64) -> Vec<MipLevel> {
    let mut levels = vec![];
    let mut cur = data.to_vec();
    let mut n = size;
    loop {
        let mut half = vec![0u16; n * n * 4];
        for i in 0..n * n {
            for c in 0..3 {
                half[i * 4 + c] = to_half_js((cur[i * 3 + c] as f64 * scale) as f32);
            }
        }
        if n == 1 {
            levels.push(MipLevel { size: n, half, data: cur });
            break;
        }
        let m = n >> 1;
        let mut next = vec![0.0f32; m * m * 3];
        for y in 0..m {
            for x in 0..m {
                for c in 0..3 {
                    let a = ((2 * y) * n + 2 * x) * 3 + c;
                    let b = ((2 * y + 1) * n + 2 * x) * 3 + c;
                    next[(y * m + x) * 3 + c] = (0.25 * (cur[a] as f64 + cur[a + 3] as f64 + cur[b] as f64 + cur[b + 3] as f64)) as f32;
                }
            }
        }
        levels.push(MipLevel { size: n, half, data: std::mem::replace(&mut cur, next) });
        n = m;
    }
    levels
}

// The energy of an RGB mip level, summed over channels, binned by distance from the pattern center in full resolution texels.
pub fn radial_profile(data: &[f32], n: usize, mip: usize, size: usize, center: usize) -> Vec<f64> {
    let k = 2f64.powi(mip as i32);
    let c = (center as f64 + 0.5) / k;
    let mut bins = vec![0.0; ((std::f64::consts::SQRT_2 * size as f64) / PROFILE_BIN).ceil() as usize + 2];
    for y in 0..n {
        for x in 0..n {
            let r = hypot2(x as f64 + 0.5 - c, y as f64 + 0.5 - c) * k;
            let o = (y * n + x) * 3;
            bins[(r / PROFILE_BIN).floor() as usize] += (data[o] as f64 + data[o + 1] as f64 + data[o + 2] as f64) * k * k;
        }
    }
    bins
}

// Energy of a radial profile after the fade 1 - exp(-(r / r0)^2), with r0 in full resolution texels.
pub fn faded_energy(bins: &[f64], r0: f64) -> f64 {
    let mut sum = 0.0;
    for (b, &v) in bins.iter().enumerate() {
        if v == 0.0 {
            continue;
        }
        let q = ((b as f64 + 0.5) * PROFILE_BIN) / r0;
        sum += v * (1.0 - (-q * q).exp());
    }
    sum
}

// What the stage keeps of a built texture: the scale to TEXTURE_PEAK, the float16 levels, the radial profile of every level, and the texture's energy per channel.
pub struct TextureInfo {
    size: usize,
    center: usize,
    lambda_ref_nm: f64,
    scale: f64,
    levels: Vec<Vec<u16>>,
    profiles: Vec<Vec<f64>>,
    totals: [f64; 3],
}

// The energy per channel of a texture, the sum of its full resolution level's values over the scale.
fn level_totals(level: &[u16], scale: f64) -> [f64; 3] {
    let mut t = [0.0; 3];
    for px in level.chunks(4) {
        for c in 0..3 {
            t[c] += from_half(px[c]) as f64;
        }
    }
    t.map(|v| v / scale)
}

// Builds the texture and its mip levels and profiles.
fn texture_info(rig: &Rig, images: &TextureImages, lambdas: &[f64], mask: Option<&[f64]>, spectrum: Option<&str>) -> Result<TextureInfo, Error> {
    let tex = starburst_texture(rig, images, lambdas, STARBURST_SIZE, mask, spectrum)?;
    let mut peak = 0.0f32;
    for &v in &tex.data {
        if v > peak {
            peak = v;
        }
    }
    let scale = if peak > 0.0 { TEXTURE_PEAK / peak as f64 } else { 1.0 };
    let levels = mip_levels(&tex.data, tex.size, scale);
    let profiles = levels.iter().enumerate().map(|(mip, l)| radial_profile(&l.data, l.size, mip, tex.size, tex.center)).collect();
    let levels: Vec<Vec<u16>> = levels.into_iter().map(|l| l.half).collect();
    // The totals are taken from the float16 level the billboards sample, so a texture read back from a job's bytes has the same ones.
    let totals = level_totals(&levels[0], scale);
    Ok(TextureInfo { size: tex.size, center: tex.center, lambda_ref_nm: tex.lambda_ref_nm, scale, levels, profiles, totals })
}

// ---- Field dependent starburst (starburst.fieldDependent), the field section of core/starburst.js ----

// Rays per side of the grid traced over the surviving region of a field bucket, STARBURST_CUT_GRID in core/starburst.js.
pub const STARBURST_CUT_GRID: usize = 360;

// Subsamples per texel side of the coverage raster, STARBURST_CUT_SUBSAMPLES.
pub const STARBURST_CUT_SUBSAMPLES: usize = 4;

// Factor the stop's semi diameter is widened by in the trace of the coverage, STARBURST_CUT_STOP_WIDEN.
pub const STARBURST_CUT_STOP_WIDEN: f64 = 2.0;

// The last radial bucket below 90 degrees, as the field table's.
pub const LAST_BUCKET: i64 = 89;

// The half sector the azimuth folds into, starburstFieldFold: pi / blades for a polygon iris, 0 for a round one.
pub fn starburst_field_fold(iris: &Iris) -> f64 {
    if iris.blades < 3 || iris.roundness >= 1.0 {
        return 0.0;
    }
    std::f64::consts::PI / iris.blades as f64
}

// The number of azimuth buckets of radial bucket k, starburstAzimuthCount.
pub fn starburst_azimuth_count(iris: &Iris, k: i64) -> usize {
    let fold = starburst_field_fold(iris);
    if fold == 0.0 || k <= 0 {
        return 1;
    }
    1 + (fold * k as f64).ceil() as usize
}

// The azimuth at which azimuth bucket b of radial bucket k is built, starburstBucketAzimuth.
pub fn starburst_bucket_azimuth(iris: &Iris, k: i64, b: usize) -> f64 {
    let n = starburst_azimuth_count(iris, k);
    iris.rotation + if n > 1 { (b as f64 * starburst_field_fold(iris)) / (n - 1) as f64 } else { 0.0 }
}

fn rotation2(a: f64) -> [f64; 4] {
    let (s, c) = (a.sin(), a.cos());
    [c, -s, s, c]
}

fn mul2(p: [f64; 4], q: [f64; 4]) -> [f64; 4] {
    [p[0] * q[0] + p[1] * q[2], p[0] * q[1] + p[1] * q[3], p[2] * q[0] + p[3] * q[2], p[2] * q[1] + p[3] * q[3]]
}

// One bucket of a placed emitter's blend: radial bucket k, azimuth bucket b, and its bilinear weight.
#[derive(Clone, Copy, Debug)]
pub struct FieldBucket {
    pub k: i64,
    pub b: usize,
    pub weight: f64,
}

// A placed emitter, starburstFieldPlace in core/starburst.js: its field angle and azimuth, the fold, the transform to its buckets' patterns, and the buckets of its blend.
#[derive(Clone, Debug)]
pub struct FieldPlace {
    pub theta: f64,
    pub phi: f64,
    pub fold: f64,
    pub psi: f64,
    pub sectors: f64,
    pub mirrored: bool,
    pub transform: [f64; 4],
    pub buckets: Vec<FieldBucket>,
}

// Places an emitter's field dependent pattern for a unit direction toward it, starburstFieldPlace.
pub fn starburst_field_place(iris: &Iris, dir: &[f64; 3]) -> Option<FieldPlace> {
    let f = field_of_direction(dir)?;
    let phi = f.axis[1].atan2(f.axis[0]);
    let fold = starburst_field_fold(iris);
    let (mut psi, mut sectors, mut mirrored) = (0.0, 0.0, false);
    let transform = if fold > 0.0 {
        let sector = 2.0 * fold;
        let rel = phi - iris.rotation;
        sectors = (rel / sector).floor();
        let r = rel - sectors * sector;
        if r <= fold {
            psi = r;
        } else {
            psi = sector - r;
            mirrored = true;
        }
        if !mirrored {
            rotation2(-sectors * sector)
        } else {
            let rho = iris.rotation;
            let mirror = [(2.0 * rho).cos(), (2.0 * rho).sin(), (2.0 * rho).sin(), -(2.0 * rho).cos()];
            mul2(mul2(rotation2(sector), mirror), rotation2(-sectors * sector))
        }
    } else {
        rotation2(iris.rotation - phi)
    };
    let mut buckets = vec![];
    for (k, wk) in [(f.k, 1.0 - f.w), (f.k + 1, f.w)] {
        if !(wk > 0.0) {
            continue;
        }
        let n = starburst_azimuth_count(iris, k);
        if n == 1 {
            buckets.push(FieldBucket { k, b: 0, weight: wk });
            continue;
        }
        let t = (psi * (n - 1) as f64) / fold;
        let b = ((n - 1) as f64).min(t.floor()) as usize;
        let u = if b == n - 1 { 0.0 } else { t - b as f64 };
        if 1.0 - u > 0.0 {
            buckets.push(FieldBucket { k, b, weight: wk * (1.0 - u) });
        }
        if u > 0.0 {
            buckets.push(FieldBucket { k, b: b + 1, weight: wk * u });
        }
    }
    Some(FieldPlace { theta: f.theta, phi, fold, psi, sectors, mirrored, transform, buckets })
}

// The coverage grid of a radial bucket, starburstCutGrid: n by n stop UV points, row major, and their alive flags.
pub struct CutGrid {
    pub empty: bool,
    pub n: usize,
    pub u: Vec<f64>,
    pub v: Vec<f64>,
    pub alive: Vec<bool>,
}

// Traces the coverage of radial bucket k of a normalized rig, starburstCutGrid.
pub fn starburst_cut_grid(rig: &Rig, k: i64) -> Result<CutGrid, Error> {
    let ctx = field_context(rig)?;
    let scale = iris_scale_of(rig)?;
    let tan = ((k as f64 * FIELD_STEP_DEG * std::f64::consts::PI) / 180.0).tan();
    let probe = Rc::new(probe_field_geometry(&rig.lens, None, &ctx, tan)?);
    let Some(fit) = fit_field(&probe, scale, None) else {
        return Ok(CutGrid { empty: true, n: 0, u: vec![], v: vec![], alive: vec![] });
    };
    let f = probe.fine.as_ref().expect("a fit has a fine block");
    let r0 = fit.r_lo - f.dr;
    let r1 = fit.r_hi + f.dr;
    let t1 = fit.t_hi + f.dt;
    let t0 = -t1;
    let widen = STARBURST_CUT_STOP_WIDEN;
    let mut lens = rig.lens.clone();
    for s in lens.surfaces.iter_mut() {
        if s.kind == SurfaceType::Stop {
            s.semi_diameter *= widen;
        }
    }
    let media = medium_indices(&lens, ctx.lambda_nm)?;
    let seq = encounter_sequence(&lens, None)?;
    let back = ctx.start_z - ctx.entrance_z;
    let g = STARBURST_CUT_GRID;
    let n = g + 1;
    let mut u = vec![0.0; n * n];
    let mut v = vec![0.0; n * n];
    let mut alive = vec![false; n * n];
    for j in 0..n {
        let y = t0 + ((t1 - t0) * j as f64) / g as f64;
        for i in 0..n {
            let x = r0 + ((r1 - r0) * i as f64) / g as f64;
            let res = trace_sequence(&lens, &[x + back * tan, y, ctx.start_z], &[tan, 0.0, 1.0], ctx.lambda_nm, &media, &seq, false);
            let Some(uv) = res.stop_uv else { continue };
            if !res.alive || propagate_to_z(&res.pos, &res.dir, ctx.sensor_z).is_none() {
                continue;
            }
            let q = j * n + i;
            alive[q] = true;
            u[q] = uv[0] * widen;
            v[q] = uv[1] * widen;
        }
    }
    Ok(CutGrid { empty: false, n, u, v, alive })
}

// A coverage grid rasterized into the iris raster, starburstCutMask: the mask (None when nothing is cut), its share of the iris raster's sum, and whether the pupil is cut.
pub struct CutMask {
    pub mask: Option<Vec<f64>>,
    pub share: f64,
    pub cut: bool,
}

// Rasterizes a coverage grid rotated to azimuth phi into the iris raster of a normalized rig, starburstCutMask.
pub fn starburst_cut_mask(rig: &Rig, grid: &CutGrid, phi: f64, size: usize) -> Result<CutMask, Error> {
    if grid.empty {
        return Ok(CutMask { mask: None, share: 0.0, cut: true });
    }
    let scale = iris_scale_of(rig)?;
    let half_width = STARBURST_PADDING * scale;
    let iris = raster_iris(&rig.iris, scale, size, half_width);
    let texel = (2.0 * half_width) / size as f64;
    let sub = STARBURST_CUT_SUBSAMPLES;
    let sub_n = size * sub;
    let mut covered = vec![0u8; sub_n * sub_n];
    let n = grid.n;
    let (c, s) = (phi.cos(), phi.sin());
    let mut px = vec![0.0; n * n];
    let mut py = vec![0.0; n * n];
    for q in 0..n * n {
        if !grid.alive[q] {
            continue;
        }
        let ur = c * grid.u[q] - s * grid.v[q];
        let vr = s * grid.u[q] + c * grid.v[q];
        px[q] = ((ur + half_width) / texel) * sub as f64;
        py[q] = ((half_width - vr) / texel) * sub as f64;
    }
    let last = (sub_n - 1) as f64;
    let mut tri = |a: usize, b: usize, d: usize| {
        let (ax, ay, bx, by, cx, cy) = (px[a], py[a], px[b], py[b], px[d], py[d]);
        let x0 = ax.min(bx).min(cx).floor().max(0.0);
        let x1 = ax.max(bx).max(cx).ceil().min(last);
        let y0 = ay.min(by).min(cy).floor().max(0.0);
        let y1 = ay.max(by).max(cy).ceil().min(last);
        let det = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
        if det == 0.0 || x1 < x0 || y1 < y0 {
            return;
        }
        for y in y0 as usize..=y1 as usize {
            let sy = y as f64 + 0.5;
            for x in x0 as usize..=x1 as usize {
                let sx = x as f64 + 0.5;
                let w1 = ((bx - sx) * (cy - sy) - (cx - sx) * (by - sy)) / det;
                let w2 = ((cx - sx) * (ay - sy) - (ax - sx) * (cy - sy)) / det;
                let w3 = 1.0 - w1 - w2;
                if w1 >= 0.0 && w2 >= 0.0 && w3 >= 0.0 {
                    covered[y * sub_n + x] = 1;
                }
            }
        }
    };
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = j * n + i;
            let b = a + 1;
            let e = a + n;
            let d = e + 1;
            if !(grid.alive[a] && grid.alive[b] && grid.alive[e] && grid.alive[d]) {
                continue;
            }
            tri(a, b, d);
            tri(a, d, e);
        }
    }
    let mut mask = vec![0.0; size * size];
    let mut cut = false;
    let mut iris_sum = 0.0;
    let mut mask_sum = 0.0;
    let per = sub * sub;
    for y in 0..size {
        for x in 0..size {
            let t = y * size + x;
            let w = iris[t];
            iris_sum += w;
            if w == 0.0 {
                continue;
            }
            let mut count = 0usize;
            for b in 0..sub {
                let row = (y * sub + b) * sub_n + x * sub;
                for a in 0..sub {
                    count += covered[row + a] as usize;
                }
            }
            if count < per {
                cut = true;
            }
            mask[t] = (w * count as f64) / per as f64;
            mask_sum += mask[t];
        }
    }
    if !cut {
        return Ok(CutMask { mask: None, share: 1.0, cut: false });
    }
    Ok(CutMask { mask: Some(mask), share: if iris_sum > 0.0 { mask_sum / iris_sum } else { 0.0 }, cut: true })
}

// The key of a field bucket: the spectrum index, the radial bucket, and the azimuth bucket.
type BucketKey = (usize, i64, usize);

// One field bucket: its share, whether its pupil is cut, and its pattern with the float16 levels as bytes when one was built.
pub struct FieldEntry {
    pub share: f64,
    pub cut: bool,
    pub pattern: Option<(TextureInfo, Vec<SharedBlob>)>,
}

// The field buckets of one texture key: entries by (spectrum, k, b) with the spectrum's index in SPECTRUM_PRESETS, the coverage grids by k, and the iris patterns of the lamp spectra by index.
#[derive(Default)]
pub struct FieldCache {
    entries: HashMap<BucketKey, FieldEntry>,
    grids: HashMap<i64, CutGrid>,
    lamps: HashMap<usize, (TextureInfo, Vec<SharedBlob>)>,
    // The share of a source's energy the direct path delivers, by whole degree field bucket, the axial count at -1 (optics::delivered_share).
    delivered: HashMap<i64, f64>,
}

// The index in SPECTRUM_PRESETS of an emitter's spectrum, 0 for smooth.
fn spectrum_index(e: &Emitter) -> usize {
    match e.spectrum.as_deref() {
        None => 0,
        Some(n) => SPECTRUM_PRESETS.iter().position(|&p| p == n).unwrap_or(0),
    }
}

// The lamp spectrum name of a spectrum index, None for smooth.
fn lamp_of(index: usize) -> Option<&'static str> {
    if index == 0 {
        None
    } else {
        Some(SPECTRUM_PRESETS[index])
    }
}

// The buckets a field dependent rig's emitters need: each emitter's place (None where it draws nothing) and every bucket of their blends.
fn field_needs(rig: &Rig, emitters: &[Emitter]) -> (Vec<Option<FieldPlace>>, BTreeSet<BucketKey>) {
    let mut places = vec![];
    let mut buckets = BTreeSet::new();
    for e in emitters {
        let r = e.radiance;
        let dir = normalize3(e.dir);
        if (r[0] == 0.0 && r[1] == 0.0 && r[2] == 0.0) || !(dir[2] < 0.0) {
            places.push(None);
            continue;
        }
        let p = starburst_field_place(&rig.iris, &dir);
        if let Some(p) = &p {
            for q in &p.buckets {
                if q.k <= LAST_BUCKET {
                    buckets.insert((spectrum_index(e), q.k, q.b));
                }
            }
        }
        places.push(p);
    }
    (places, buckets)
}

impl FieldCache {
    // Builds every needed bucket the cache lacks on worker threads, as the browser builds them in workers.
    fn fill(&mut self, rig: &Rig, images: &TextureImages, lambdas: &[f64], buckets: &BTreeSet<BucketKey>) -> Result<(), Error> {
        let jobs: Vec<BucketKey> = buckets.iter().copied().filter(|kb| !self.entries.contains_key(kb)).collect();
        if jobs.is_empty() {
            return Ok(());
        }
        let mut ks: Vec<i64> = jobs.iter().map(|j| j.1).collect();
        ks.sort();
        ks.dedup();
        for k in ks {
            if let Entry::Vacant(e) = self.grids.entry(k) {
                e.insert(starburst_cut_grid(rig, k)?);
            }
        }
        let threads = lensed_core::bands::workers(jobs.len());
        let grids = &self.grids;
        // The jobs of worker t of `threads`: every job whose index is t modulo the count.
        let band = |t: usize| -> Vec<Result<(BucketKey, FieldEntry), Error>> {
            let mut out = vec![];
            for (i, &(sp, k, b)) in jobs.iter().enumerate() {
                if i % threads != t {
                    continue;
                }
                out.push((|| {
                    let m = starburst_cut_mask(rig, &grids[&k], starburst_bucket_azimuth(&rig.iris, k, b), STARBURST_SIZE)?;
                    let built = if m.cut && m.share > 0.0 {
                        let info = texture_info(rig, images, lambdas, m.mask.as_deref(), lamp_of(sp))?;
                        let levels = info.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
                        Some((info, levels))
                    } else {
                        None
                    };
                    Ok(((sp, k, b), FieldEntry { share: m.share, cut: m.cut, pattern: built }))
                })());
            }
            out
        };
        // One worker runs on the calling thread.
        let results = if threads == 1 {
            band(0)
        } else {
            std::thread::scope(|scope| {
                let handles: Vec<_> = (0..threads).map(|t| scope.spawn(move || band(t))).collect();
                handles.into_iter().flat_map(|h| h.join().expect("starburst field thread")).collect()
            })
        };
        for r in results {
            let (kb, entry) = r?;
            self.entries.insert(kb, entry);
        }
        Ok(())
    }
}

// The billboard table, its instance count, and the draws.
// `anamorphic` is the texel's sensor pitch across over its pitch down (starburst_anamorphic_ratio), so a texel covers pitch squared times it.
// Each emitter's billboards carry starburst.gain times the energy its light on the sensor carries (optics::source_share: what its direct path delivers, the share the disk gives up, or all of it for a source the plate holds).
// With starburst.fieldDependent each emitter draws one billboard per bucket of its blend through its transform, with the bucket's weight times its energy share over the sum of them; a bucket whose pupil is not cut draws the iris pattern of the emitter's spectrum.
// The fade takes the pattern out of the emitter's geometric image; the energy it takes is drawn there as the fade's complement exp(-(r / r0)^2), the core fill, so a billboard draws its whole share.
// A lamp emitter draws the patterns of its spectrum, scaled by its luminance (emitter_layer_scale); groups are ordered by spectrum, the iris pattern first, then the field buckets.
#[allow(clippy::too_many_arguments)]
fn billboards(
    ctx: &StageContext,
    info: &TextureInfo,
    cache: &mut FieldCache,
    field: bool,
    places: &[Option<FieldPlace>],
    pitch_mm: f64,
    pre_scale: f64,
    lod: f64,
    anamorphic: f64,
) -> Result<(Vec<u8>, u32, Draws, Vec<f32>), Error> {
    let rig = ctx.rig;
    let lo = lod.floor() as usize;
    let mut outlines: Vec<f32> = vec![];
    let t = lod - lo as f64;
    let sensor = &rig.sensor;
    let pixel_area = (sensor.width / sensor.cols as f64) * (sensor.height / sensor.rows as f64);
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let efl = para.efl.abs();
    let half_extent = 0.5 * info.size as f64 * pitch_mm;
    let stride = BILLBOARD_BYTES / 4;
    // Rows by texture: (spectrum, None) the iris pattern of the spectrum, (spectrum, Some((k, b))) a field bucket.
    let mut groups: BTreeMap<GroupKey, Vec<[f32; 16]>> = BTreeMap::new();
    for (i, e) in ctx.emitters.iter().enumerate() {
        let radiance = e.radiance;
        if radiance[0] == 0.0 && radiance[1] == 0.0 && radiance[2] == 0.0 {
            continue;
        }
        let dir = normalize3(e.dir);
        if !(dir[2] < 0.0) {
            continue;
        }
        // An emitter with a wave image is centered on its traced image's centroid and needs no chief ray: a chief ray cut by the hood or the barrel leaves its image and far field in place.
        let fade = ctx.wave_fades.and_then(|f| f.get(i).cloned().flatten());
        let hit = if fade.is_some() { None } else { chief_ray_image(rig, e, AUTO_FOCUS_LAMBDA_NM)? };
        if fade.is_none() && hit.is_none() {
            continue;
        }
        let delivered = source_share(rig, e, ctx.plate.is_some(), &mut cache.delivered)?;
        if !(delivered > 0.0) {
            continue;
        }
        let identity = [1.0, 0.0, 0.0, 1.0];
        let sp = spectrum_index(e);
        let scale = emitter_layer_scale(radiance, lamp_of(sp), WorkingSpace::Rec709);
        // A lamp emitter whose iris pattern has not arrived draws the smooth iris pattern in its spectrum's color.
        let iris_sp = if cache.lamps.contains_key(&sp) { sp } else { 0 };
        let iris_info: &TextureInfo = if iris_sp == 0 { info } else { &cache.lamps[&sp].0 };
        // The parts of the emitter: (texture key, its info, weight, transform).
        let mut parts: Vec<(GroupKey, &TextureInfo, f64, [f64; 4])> = vec![((iris_sp, None), iris_info, 1.0, identity)];
        if field {
            let Some(p) = &places[i] else { continue };
            parts.clear();
            // A bucket that has not arrived draws the iris pattern at the share of a bucket of the same emitter that has, or 1.
            let stood = p.buckets.iter().filter(|q| q.k <= LAST_BUCKET).find_map(|q| cache.entries.get(&(sp, q.k, q.b))).map_or(1.0, |fe| fe.share);
            for q in &p.buckets {
                if q.k > LAST_BUCKET {
                    continue;
                }
                let Some(fe) = cache.entries.get(&(sp, q.k, q.b)) else {
                    let weight = q.weight * stood;
                    if weight > 0.0 {
                        parts.push(((iris_sp, None), iris_info, weight, identity));
                    }
                    continue;
                };
                let weight = q.weight * fe.share;
                if !(weight > 0.0) {
                    continue;
                }
                match (&fe.pattern, fe.cut) {
                    (Some((fi, _)), true) => parts.push(((sp, Some((q.k, q.b))), fi, weight, p.transform)),
                    _ => parts.push(((iris_sp, None), iris_info, weight, identity)),
                }
            }
        }
        let a = if e.angular_radius > 0.0 { e.angular_radius } else { 0.0 };
        let omega = if a > 0.0 { 2.0 * std::f64::consts::PI * (1.0 - a.cos()) } else { pixel_area / (efl * efl) };
        let image_radius = efl * a.tan();
        let core_radius = (pixel_area / std::f64::consts::PI).max(image_radius * image_radius).sqrt();
        let r0 = core_radius / pitch_mm;
        let weights: f64 = parts.iter().map(|p| p.2).sum();
        let disk = !(e.light_path.is_some() || plate_holds(rig, e, ctx.plate.is_some()));
        // An emitter with a wave image: the billboard draws the far field of its traced pupil, the Fraunhofer pattern of the pupil's outline (stages::wave::WaveFar, the iris with the cuts of the hood, the rims, and the walls) at its physical scale computed per pixel from the outline's edges (kernels/starburst.wgsl), times 1 - K(u)^2, the light the wave image's smoothed edge leaves out, spread over the traced image's footprint.
        // It carries the emitter's delivered light at gain 1, draws no core fill, and reaches the whole frame; the texture is not read.
        // Words: the traced image's centroid, the half extent, the fade negated, the color over the pupil's area, the distance from the pupil plane to the sensor in mm, the first edge in the edge table (stages::wave::far_edges) and the edge count, the traced image's radius, the pixel pitch, and the core fill 0, 0, 0, 1; the pre-scale scales only the color and the fill.
        if let Some(far) = fade {
            let energy = omega * delivered * -dir[2] * efl * efl * pre_scale;
            let pixel = (sensor.width / ctx.pattern_size[0] as f64).min(sensor.height / ctx.pattern_size[1] as f64);
            // Centered on the traced image's centroid, which the image's footprint spreads the far field about.
            let first = outlines.len() / 4;
            outlines.extend(far.edges.iter().flat_map(|e| e.map(|v| v as f32)));
            // The color carries the energy over the pupil's area, the far field's normalization.
            let energy = if far.area > 0.0 { energy / far.area } else { 0.0 };
            let row = [
                far.centroid[0] as f32,
                far.centroid[1] as f32,
                sensor.width.hypot(sensor.height) as f32,
                -(far.fade as f32),
                (energy * scale[0]) as f32,
                (energy * scale[1]) as f32,
                (energy * scale[2]) as f32,
                far.d as f32,
                first as f32,
                far.edges.len() as f32,
                far.radius as f32,
                pixel as f32,
                0.0,
                0.0,
                0.0,
                1.0,
            ];
            groups.entry((iris_sp, None)).or_default().push(row);
            continue;
        }
        let Some(hit) = hit else { continue };
        for (key, ti, weight, transform) in parts {
            let hi = (ti.levels.len() - 1).min(lo + 1);
            let per_energy = (rig.starburst.gain * pre_scale) / (pitch_mm * pitch_mm * anamorphic * ti.scale);
            let energy = omega * delivered * -dir[2] * efl * efl * per_energy * (weight / weights);
            let p = &ti.profiles;
            let drawn = (1.0 - t) * faded_energy(&p[lo], r0) + t * faded_energy(&p[hi], r0);
            let correction = if drawn > 0.0 { MIP_CORRECTION_MAX.min(faded_energy(&p[0], r0) / drawn) } else { 0.0 };
            // The core fill holds the part of the texture's energy the billboard does not draw, per channel, spread as exp(-(r / r0)^2) over pi r0^2 times the anamorphic ratio.
            // A source that draws no disk (a scene light, or a plate source while the plate is the primary image, meshes::path_meshes) draws no fill: the plate holds its core.
            let total: f64 = ti.totals.iter().sum();
            let kept = if total > 0.0 && disk { (1.0 - (correction * drawn) / total).max(0.0) } else { 0.0 };
            let fill = (energy * ti.scale * pitch_mm * pitch_mm * kept) / (std::f64::consts::PI * core_radius * core_radius);
            let row = [
                hit.x as f32,
                hit.y as f32,
                half_extent as f32,
                core_radius as f32,
                (correction * energy * scale[0]) as f32,
                (correction * energy * scale[1]) as f32,
                (correction * energy * scale[2]) as f32,
                0.0,
                transform[0] as f32,
                transform[1] as f32,
                transform[2] as f32,
                transform[3] as f32,
                (fill * ti.totals[0] * scale[0]) as f32,
                (fill * ti.totals[1] * scale[1]) as f32,
                (fill * ti.totals[2] * scale[2]) as f32,
                // The quad reaches CORE_FILL_REACH core radii, where the fill is exp(-9) of its center value, when that is beyond the texture.
                (CORE_FILL_REACH * core_radius / half_extent).max(1.0) as f32,
            ];
            groups.entry(key).or_default().push(row);
        }
    }
    let count: usize = groups.values().map(|g| g.len()).sum();
    let mut data = vec![0.0f32; count.max(1) * stride];
    let mut draws = vec![];
    let mut at = 0usize;
    // Per spectrum in SPECTRUM_PRESETS order, the iris pattern draws first (None sorts first), then the field buckets in radial and azimuth order.
    for (key, rows) in &groups {
        draws.push((*key, at as u32, rows.len() as u32));
        for row in rows {
            data[at * stride..(at + 1) * stride].copy_from_slice(row);
            at += 1;
        }
    }
    let bytes = count.max(1) * BILLBOARD_BYTES;
    Ok((padded16(f32_bytes(&data[..bytes / 4])), count as u32, draws, outlines))
}

// A billboard group: the spectrum's index in SPECTRUM_PRESETS, and None for its iris pattern or Some((k, b)) for a field bucket.
type GroupKey = (usize, Option<(i64, usize)>);

// The draws of the billboard table: a group, its first instance, and its instance count.
type Draws = Vec<(GroupKey, u32, u32)>;

// Textures kept.
pub const STARBURST_TEXTURES: usize = 4;

// What the iris pattern is built from: the iris, its radius in stop UV, starburst.falloff, and the wavelengths, and with lens contamination the parts of the rig the pupil screen reads (crate::incremental::starburst_key) with the texture images it names (TextureImages::stamp_contamination).
#[derive(Clone, PartialEq)]
pub enum TextureKey {
    Clean { iris: Box<Iris>, scale: u64, falloff: u64, lambdas: Vec<f64> },
    Contaminated(Box<Rig>, Vec<f64>),
}

fn texture_key(rig: &Rig, images: &TextureImages, lambdas: &[f64]) -> Result<TextureKey, Error> {
    if crate::pack::contamination_active(rig) {
        return Ok(TextureKey::Contaminated(Box::new(field_key(rig, images)), lambdas.to_vec()));
    }
    Ok(TextureKey::Clean { iris: Box::new(rig.iris.clone()), scale: iris_scale_of(rig)?.to_bits(), falloff: rig.starburst.falloff.to_bits(), lambdas: lambdas.to_vec() })
}

// What the field patterns and lamp patterns are keyed on: the parts of the rig they read (crate::incremental::starburst_key) with the texture images of its lens contamination.
fn field_key(rig: &Rig, images: &TextureImages) -> Rig {
    images.stamp_contamination(crate::incremental::starburst_key(rig))
}

// The iris patterns of the last STARBURST_TEXTURES texture keys, each with its float16 levels as bytes, and the field buckets and lamp patterns of the last rigs packed, keyed on the parts of the rig they were built from (crate::incremental::starburst_key) and the wavelengths.
// While `deferred` is set, the patterns the cache lacks are left to jobs of the host (crate::probes): the iris pattern, and every field bucket.
// The pack then draws the billboards from the most recent iris pattern, or none when there is no pattern yet, and draws a field bucket that has not arrived as the iris pattern; `pending` and `field_wait` name what it waits for.
#[derive(Default)]
pub struct TextureCache {
    textures: Recent<TextureKey, (TextureInfo, Vec<SharedBlob>)>,
    fields: Recent<(Rig, Vec<f64>), FieldCache>,
    pub(crate) deferred: bool,
    // The key and wavelengths of the iris pattern the last pack lacked.
    pub(crate) pending: Option<(TextureKey, Vec<f64>)>,
    // The field buckets the last pack lacked, of the first entry of `fields`.
    pub(crate) field_wait: Vec<BucketKey>,
    // The iris patterns of lamp spectra the last pack lacked, by spectrum index, of the first entry of `fields`.
    pub(crate) lamp_wait: Vec<usize>,
    // The jobs handed out, by number: iris patterns, and field buckets and lamp patterns with the key of their field cache.
    jobs: Vec<(u32, TextureKey)>,
    field_jobs: Vec<(u32, (Rig, Vec<f64>), BucketKey)>,
    lamp_jobs: Vec<(u32, (Rig, Vec<f64>), usize)>,
    next_job: u32,
}

// A job of the host: the iris pattern at `lambdas`, with `lamp` the iris pattern of that lamp spectrum (its index in SPECTRUM_PRESETS), or with `bucket` the field bucket (spectrum index, radial bucket, azimuth bucket) at them.
pub struct PatternJob {
    pub id: u32,
    pub lambdas: Vec<f64>,
    pub bucket: Option<BucketKey>,
    pub lamp: Option<usize>,
    // True when the job is built from the rig the last pack drew; false when any rig with the same iris, lens, and starburst falloff serves (an iris pattern without lens contamination).
    pub drawn: bool,
}

impl TextureCache {
    // True when the last pack drew the starburst without a pattern it waits for.
    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some() || !self.field_wait.is_empty() || !self.lamp_wait.is_empty()
    }

    // Forgets what the last pack waited for; a scene without the starburst waits for nothing.
    pub(crate) fn wait_for_nothing(&mut self) {
        self.pending = None;
        self.field_wait.clear();
        self.lamp_wait.clear();
    }

    // The next job for a pattern the last pack lacked and no job is out for: the iris pattern first, then the patterns of lamp spectra, then the field buckets.
    pub(crate) fn next_job(&mut self) -> Option<PatternJob> {
        if let Some((key, lambdas)) = self.pending.as_ref() {
            if !self.jobs.iter().any(|(_, k)| k == key) {
                self.next_job = self.next_job.wrapping_add(1);
                self.jobs.push((self.next_job, key.clone()));
                return Some(PatternJob {
                    id: self.next_job,
                    lambdas: lambdas.clone(),
                    bucket: None,
                    lamp: None,
                    drawn: matches!(key, TextureKey::Contaminated(..)),
                });
            }
        }
        let (key, _) = self.fields.0.first()?;
        if let Some(&sp) = self.lamp_wait.iter().find(|&&sp| !self.lamp_jobs.iter().any(|(_, k, j)| *j == sp && k == key)) {
            self.next_job = self.next_job.wrapping_add(1);
            self.lamp_jobs.push((self.next_job, key.clone(), sp));
            return Some(PatternJob { id: self.next_job, lambdas: key.1.clone(), bucket: None, lamp: Some(sp), drawn: true });
        }
        let bucket = *self.field_wait.iter().find(|b| !self.field_jobs.iter().any(|(_, k, jb)| jb == *b && k == key))?;
        self.next_job = self.next_job.wrapping_add(1);
        self.field_jobs.push((self.next_job, key.clone(), bucket));
        Some(PatternJob { id: self.next_job, lambdas: key.1.clone(), bucket: Some(bucket), lamp: None, drawn: true })
    }

    // Keeps the pattern job `id` built (texture_job, lamp_job, or field_job), or forgets the job with None; true when the last pack waited for it.
    pub(crate) fn insert(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        let short = || Error::new("starburst job: the bytes end early");
        if let Some(at) = self.jobs.iter().position(|(n, _)| *n == id) {
            let (_, key) = self.jobs.remove(at);
            let Some(bytes) = bytes else { return Ok(false) };
            let mut r = ByteReader { data: bytes, at: 0 };
            let echo = r.text().ok_or_else(short)?;
            let info = r.info().ok_or_else(short)?;
            if echo != key_echo(&key) {
                return Err(Error::new("starburst job: the pattern was built for another rig"));
            }
            let levels = info.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
            let waited = self.pending.as_ref().is_some_and(|(k, _)| *k == key);
            if waited {
                self.pending = None;
            }
            // A pattern the last pack did not wait for is kept behind the one it drew.
            let first = if waited { None } else { self.textures.0.first().map(|(k, _)| k.clone()) };
            self.textures.insert(key, (info, levels), STARBURST_TEXTURES);
            if let Some(k) = first {
                self.textures.touch(&k);
            }
            return Ok(waited);
        }
        if let Some(at) = self.lamp_jobs.iter().position(|(n, ..)| *n == id) {
            let (_, key, sp) = self.lamp_jobs.remove(at);
            let Some(bytes) = bytes else { return Ok(false) };
            let mut r = ByteReader { data: bytes, at: 0 };
            let echo = r.text().ok_or_else(short)?;
            let index = r.word().ok_or_else(short)? as usize;
            let info = r.info().ok_or_else(short)?;
            if echo != field_echo(&key.0) || index != sp {
                return Err(Error::new("starburst job: the lamp pattern was built for another rig"));
            }
            let Some(at) = self.fields.0.iter().position(|(k, _)| *k == key) else { return Ok(false) };
            let levels = info.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
            self.fields.0[at].1.lamps.insert(sp, (info, levels));
            let waited = at == 0 && self.lamp_wait.contains(&sp);
            self.lamp_wait.retain(|&s| !(at == 0 && s == sp));
            return Ok(waited);
        }
        let Some(at) = self.field_jobs.iter().position(|(n, ..)| *n == id) else { return Ok(false) };
        let (_, key, bucket) = self.field_jobs.remove(at);
        let Some(bytes) = bytes else { return Ok(false) };
        let mut r = ByteReader { data: bytes, at: 0 };
        let echo = r.text().ok_or_else(short)?;
        let share = f64::from_bits(r.word().ok_or_else(short)?);
        let cut = r.word().ok_or_else(short)? != 0;
        let pattern = if r.word().ok_or_else(short)? != 0 {
            let info = r.info().ok_or_else(short)?;
            let levels = info.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
            Some((info, levels))
        } else {
            None
        };
        if echo != field_echo(&key.0) {
            return Err(Error::new("starburst job: the field pattern was built for another rig"));
        }
        let Some(at) = self.fields.0.iter().position(|(k, _)| *k == key) else { return Ok(false) };
        self.fields.0[at].1.entries.insert(bucket, FieldEntry { share, cut, pattern });
        let waited = at == 0 && self.field_wait.contains(&bucket);
        self.field_wait.retain(|b| !(at == 0 && *b == bucket));
        Ok(waited)
    }
}

// What an iris pattern job's bytes carry of the key they were built for: the iris as JSON text and the bits of its radius and of the falloff, or with lens contamination the parts of the rig the pattern reads as JSON text.
fn key_echo(key: &TextureKey) -> String {
    match key {
        TextureKey::Clean { iris, scale, falloff, .. } => format!("{} {scale} {falloff}", serde_json::to_string(iris).unwrap_or_default()),
        TextureKey::Contaminated(rig, _) => field_echo(rig),
    }
}

// What a field bucket job's bytes carry of the key they were built for: the parts of the rig the field patterns read (crate::incremental::starburst_key), as JSON text.
fn field_echo(key: &Rig) -> String {
    serde_json::to_string(key).unwrap_or_default()
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn put_info(out: &mut Vec<u8>, info: &TextureInfo) {
    for v in [info.size as u64, info.center as u64, info.lambda_ref_nm.to_bits(), info.scale.to_bits(), info.levels.len() as u64] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for (level, profile) in info.levels.iter().zip(&info.profiles) {
        out.extend_from_slice(&(level.len() as u64).to_le_bytes());
        out.extend_from_slice(&u16_bytes(level));
        out.extend_from_slice(&(profile.len() as u64).to_le_bytes());
        for v in profile {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

// Reads what put_text and put_info wrote, None when the bytes end early.
struct ByteReader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> ByteReader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    fn word(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let n = self.word()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }

    fn info(&mut self) -> Option<TextureInfo> {
        let [size, center, lambda_ref, scale, count] = [self.word()?, self.word()?, self.word()?, self.word()?, self.word()?];
        let (mut levels, mut profiles): (Vec<Vec<u16>>, Vec<Vec<f64>>) = (Vec::new(), Vec::new());
        for _ in 0..count {
            let n = self.word()? as usize;
            levels.push(self.take(n.checked_mul(2)?)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).collect());
            let n = self.word()? as usize;
            profiles.push(self.take(n.checked_mul(8)?)?.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect());
        }
        let scale = f64::from_bits(scale);
        let totals = level_totals(levels.first()?, scale);
        Some(TextureInfo { size: size as usize, center: center as usize, lambda_ref_nm: f64::from_bits(lambda_ref), scale, levels, profiles, totals })
    }
}

// The bytes TextureCache::insert takes for the iris pattern of a rig at `lambdas`, with the texture images `images`, built on any thread.
pub fn texture_job(rig: &Rig, images: &TextureImages, lambdas: &[f64]) -> Result<Vec<u8>, Error> {
    let key = texture_key(rig, images, lambdas)?;
    let info = texture_info(rig, images, lambdas, None, None)?;
    let mut out = Vec::new();
    put_text(&mut out, &key_echo(&key));
    put_info(&mut out, &info);
    Ok(out)
}

// The bytes TextureCache::insert takes for the iris pattern of lamp spectrum `sp` (its index in SPECTRUM_PRESETS) of a rig at `lambdas`, with the texture images `images`, built on any thread.
pub fn lamp_job(rig: &Rig, images: &TextureImages, lambdas: &[f64], sp: usize) -> Result<Vec<u8>, Error> {
    if sp == 0 || sp >= SPECTRUM_PRESETS.len() {
        return Err(Error::new("starburst job: a lamp spectrum index is 1 to the number of presets minus 1"));
    }
    let info = texture_info(rig, images, lambdas, None, lamp_of(sp))?;
    let mut out = Vec::new();
    put_text(&mut out, &field_echo(&field_key(rig, images)));
    out.extend_from_slice(&(sp as u64).to_le_bytes());
    put_info(&mut out, &info);
    Ok(out)
}

// The bytes TextureCache::insert takes for field bucket (spectrum index `sp`, radial bucket `k`, azimuth bucket `b`) of a rig at `lambdas`, built on any thread: its share, whether its pupil is cut, and its pattern when it is.
// `grids` keeps the coverage grids of the rig by radial bucket between jobs, and `images` holds the texture images of its lens contamination.
#[allow(clippy::too_many_arguments)]
pub fn field_job(rig: &Rig, images: &TextureImages, lambdas: &[f64], sp: usize, k: i64, b: usize, grids: &mut HashMap<i64, CutGrid>) -> Result<Vec<u8>, Error> {
    if let Entry::Vacant(e) = grids.entry(k) {
        e.insert(starburst_cut_grid(rig, k)?);
    }
    let m = starburst_cut_mask(rig, &grids[&k], starburst_bucket_azimuth(&rig.iris, k, b), STARBURST_SIZE)?;
    let pattern =
        if m.cut && m.share > 0.0 { Some(texture_info(rig, images, lambdas, m.mask.as_deref(), lamp_of(sp.min(SPECTRUM_PRESETS.len() - 1)))?) } else { None };
    let mut out = Vec::new();
    put_text(&mut out, &field_echo(&field_key(rig, images)));
    for v in [m.share.to_bits(), m.cut as u64, pattern.is_some() as u64] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    if let Some(info) = &pattern {
        put_info(&mut out, info);
    }
    Ok(out)
}

// The starburst section of the packed scene for an export frame.
// The billboards draw into a texture at the sensor size with pre-scale 1, and the rig is the frame rig.
pub fn pack(ctx: &StageContext) -> Result<scene::Starburst, Error> {
    pack_cached(ctx, &mut TextureCache::default())
}

// As pack, building the texture only when the parts of the rig it reads or the wavelengths differ from those `cache` holds it for.
pub fn pack_cached(ctx: &StageContext, cache: &mut TextureCache) -> Result<scene::Starburst, Error> {
    let rig = ctx.rig;
    let pre_scale = 1.0;
    let key = texture_key(rig, ctx.images, ctx.lambdas)?;
    if cache.textures.touch(&key) {
        cache.pending = None;
    } else if cache.deferred {
        // The host builds the pattern; until it arrives the billboards draw from the most recent one.
        cache.pending = Some((key, ctx.lambdas.to_vec()));
    } else {
        cache.pending = None;
        let _span = lensed_core::profile::span("pack.stages.starburst.texture");
        let info = texture_info(rig, ctx.images, ctx.lambdas, None, None)?;
        let levels = info.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
        cache.textures.insert(key, (info, levels), STARBURST_TEXTURES);
    }
    let TextureCache { textures, fields, deferred, field_wait, lamp_wait, .. } = cache;
    let Some((info, levels)) = textures.first() else {
        // No pattern has been built yet: the section draws nothing until the first arrives.
        return Ok(scene::Starburst {
            params: Blob(vec![0; PARAMS_BYTES]),
            billboards: Blob(padded16(vec![0; BILLBOARD_BYTES])),
            count: 0,
            texture: None,
            fields: vec![],
            draws: vec![],
            outlines: Blob(vec![]),
        });
    };
    let field = rig.starburst.field_dependent;
    let field_cache = fields.entry_of((field_key(rig, ctx.images), ctx.lambdas.to_vec()), STARBURST_TEXTURES, || Ok(FieldCache::default()))?;
    // The iris pattern of every lamp spectrum the emitters carry; while deferred, the host builds those the cache lacks.
    let mut used: Vec<usize> = ctx.emitters.iter().map(spectrum_index).filter(|&i| i > 0).collect();
    used.sort();
    used.dedup();
    lamp_wait.clear();
    for sp in used {
        if *deferred && !field_cache.lamps.contains_key(&sp) {
            lamp_wait.push(sp);
        } else if let Entry::Vacant(e) = field_cache.lamps.entry(sp) {
            let li = texture_info(rig, ctx.images, ctx.lambdas, None, lamp_of(sp))?;
            let ll = li.levels.iter().map(|l| SharedBlob::new(u16_bytes(l))).collect();
            e.insert((li, ll));
        }
    }
    let places = if field {
        let (places, buckets) = field_needs(rig, ctx.emitters);
        if *deferred {
            // The host builds the buckets the cache lacks; until one arrives it draws as the iris pattern.
            *field_wait = buckets.iter().copied().filter(|kb| !field_cache.entries.contains_key(kb)).collect();
        } else {
            field_wait.clear();
            field_cache.fill(rig, ctx.images, ctx.lambdas, &buckets)?;
        }
        places
    } else {
        field_wait.clear();
        vec![]
    };
    // One target pixel covers this many texels on the finer axis; the mip level is its base 2 logarithm.
    let pitch = starburst_texel_mm(rig, info.lambda_ref_nm)? * rig.starburst.size;
    let anamorphic = starburst_anamorphic_ratio(rig)?;
    let texels_x = (rig.sensor.width / ctx.pattern_size[0] as f64) / (pitch * anamorphic);
    let texels_y = (rig.sensor.height / ctx.pattern_size[1] as f64) / pitch;
    let lod = texels_x.min(texels_y).log2().min((info.levels.len() - 1) as f64).max(0.0);
    let (billboards, count, groups, outlines) = billboards(ctx, info, field_cache, field, &places, pitch, pre_scale, lod, anamorphic)?;
    // encode writes the parameters only when a billboard is drawn; the buffer is created at PARAMS_BYTES and stays zero otherwise.
    let params = if count > 0 {
        f32_bytes(&[
            rig.sensor.width as f32,
            rig.sensor.height as f32,
            ((info.center as f64 + 0.5) / info.size as f64) as f32,
            lod as f32,
            anamorphic as f32,
            0.0,
            0.0,
            0.0,
        ])
    } else {
        vec![0; PARAMS_BYTES]
    };
    let mut fields = vec![];
    let mut draws = vec![];
    // Texture 0 is the smooth iris pattern; every other texture drawn (a lamp's iris pattern, a field bucket) follows in `fields` in draw order.
    for (key, first, n) in groups {
        let texture = match key {
            (0, None) => 0,
            (sp, None) => {
                let (li, ll) = &field_cache.lamps[&sp];
                fields.push(scene::StarburstTexture { size: li.size as u32, levels: ll.clone() });
                fields.len() as u32
            }
            (sp, Some((k, b))) => {
                let (fi, fl) = field_cache.entries[&(sp, k, b)].pattern.as_ref().expect("a drawn bucket has a pattern");
                fields.push(scene::StarburstTexture { size: fi.size as u32, levels: fl.clone() });
                fields.len() as u32
            }
        };
        draws.push(scene::StarburstDraw { texture, first, count: n });
    }
    Ok(scene::Starburst {
        params: Blob(params),
        billboards: Blob(billboards),
        count,
        texture: Some(scene::StarburstTexture { size: info.size as u32, levels: levels.clone() }),
        fields,
        draws,
        outlines: Blob(padded16(f32_bytes(&outlines))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // sample at two taps gives the bits of bilinear at the same coordinates, inside, at the edges, and outside the array.
    #[test]
    fn a_sample_at_taps_is_bilinear() {
        let size = 16;
        let a: Vec<f64> = (0..size * size).map(|i| ((i as f64) * 0.731).sin().abs() * 3.0 + (i % 7) as f64 * 1e-3).collect();
        let hf = (size / 2) as f64;
        for inv in [1.0, 0.999, 0.87, 0.5, 1.0 / 1.37, 1.3] {
            for y in -2..size as i64 + 2 {
                for x in -2..size as i64 + 2 {
                    let (sx, sy) = (hf + (x as f64 - hf) * inv, hf + (y as f64 - hf) * inv + 0.25);
                    let want = bilinear(&a, size, sx, sy);
                    let got = sample(&a, size, &Tap::at(sx, size), &Tap::at(sy, size));
                    assert_eq!(got.to_bits(), want.to_bits(), "at ({sx}, {sy})");
                }
            }
        }
    }
}
