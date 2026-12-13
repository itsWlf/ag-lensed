// The output scales of render.flareOutput and render.plateEffectsOutput: the sizes the flare layers and the plate effects are drawn at, and the upsampling of a layer drawn at a reduced size to its output size.
// resample is the CPU reference of kernels/resample.wgsl.
// The filters are cubics of the two parameter family of Mitchell and Netravali, "Reconstruction Filters in Computer Graphics", Computer Graphics (SIGGRAPH '88) 22(4), 1988.

use crate::rig::Rig;

// Taps per axis: the family's support is [-2, 2].
pub const TAPS: usize = 4;

// A filter of render.outputFilter (OUTPUT_FILTERS in rig.rs); the default is Hermite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutputFilter {
    // "hermite": the cubic Hermite with zero end slopes, B = 0 and C = 0, 2|x|^3 - 3x^2 + 1 inside 1 and 0 beyond, which interpolates; its weights are never negative and sum to 1 at every offset.
    #[default]
    Hermite,
    // "cubic": the cubic B-spline, B = 1 and C = 0, whose weights are never negative and sum to 1 at every offset.
    Cubic,
}

impl OutputFilter {
    // The filter of a render.outputFilter value, or None for a name the build does not know.
    pub fn from_name(name: &str) -> Option<OutputFilter> {
        match name {
            "cubic" => Some(OutputFilter::Cubic),
            "hermite" => Some(OutputFilter::Hermite),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            OutputFilter::Cubic => "cubic",
            OutputFilter::Hermite => "hermite",
        }
    }

    // B and C of the Mitchell and Netravali family, the two words kernels/resample.wgsl reads.
    pub fn bc(self) -> (f64, f64) {
        match self {
            OutputFilter::Cubic => (1.0, 0.0),
            OutputFilter::Hermite => (0.0, 0.0),
        }
    }

    // The filter's weight at offset x in source pixels.
    pub fn weight(self, x: f64) -> f64 {
        let (b, c) = self.bc();
        mitchell_netravali(x, b, c)
    }
}

// The cubic of Mitchell and Netravali (1988) at offset x with parameters b and c.
// Each piece is written in the distance to its outer knot, u = 1 - |x| inside 1 and t = 2 - |x| inside 2, the same polynomials expanded there, so a weight near 0 comes from small terms and not from the difference of large ones.
pub fn mitchell_netravali(x: f64, b: f64, c: f64) -> f64 {
    let a = x.abs();
    let v = if a < 1.0 {
        let u = 1.0 - a;
        b + u * ((3.0 * b + 6.0 * c) + u * ((18.0 - 15.0 * b - 12.0 * c) + u * (-12.0 + 9.0 * b + 6.0 * c)))
    } else if a < 2.0 {
        let t = 2.0 - a;
        t * t * ((b + 6.0 * c) * t - 6.0 * c)
    } else {
        0.0
    };
    v / 6.0
}

// The source coordinate of the center of output pixel i, in source pixels with source pixel j centered at j: (i + 0.5) src / dst - 0.5.
pub fn source_coordinate(i: u32, src: u32, dst: u32) -> f64 {
    (i as f64 + 0.5) * src as f64 / dst as f64 - 0.5
}

// The first source pixel of output pixel i and the weights of the TAPS pixels from it, before they are clamped to the edge.
pub fn taps(i: u32, src: u32, dst: u32, filter: OutputFilter) -> (i64, [f64; TAPS]) {
    let x = source_coordinate(i, src, dst);
    let first = x.floor() as i64 - 1;
    let mut w = [0.0; TAPS];
    for (k, wk) in w.iter_mut().enumerate() {
        *wk = filter.weight(x - (first + k as i64) as f64);
    }
    (first, w)
}

// Resamples an image of `sw` by `sh` pixels with `channels` values per pixel, rows top first, to `dw` by `dh` pixels: each output value is the sum over 4 by 4 source pixels of the product of the filter's weights in x and y, with source pixels outside the image read from the nearest edge pixel.
pub fn resample(src: &[f32], sw: u32, sh: u32, channels: usize, dw: u32, dh: u32, filter: OutputFilter) -> Vec<f32> {
    assert_eq!(src.len(), sw as usize * sh as usize * channels, "resample: the image holds width times height times channels values");
    let cols: Vec<(i64, [f64; TAPS])> = (0..dw).map(|i| taps(i, sw, dw, filter)).collect();
    let mut out = vec![0f32; dw as usize * dh as usize * channels];
    let clamp = |j: i64, n: u32| j.clamp(0, n as i64 - 1) as usize;
    let mut acc = vec![0f64; channels];
    for oy in 0..dh {
        let (fy, wy) = taps(oy, sh, dh, filter);
        for (ox, (fx, wx)) in cols.iter().enumerate() {
            acc.iter_mut().for_each(|a| *a = 0.0);
            for (ky, &wyk) in wy.iter().enumerate() {
                let row = clamp(fy + ky as i64, sh) * sw as usize;
                for (kx, &wxk) in wx.iter().enumerate() {
                    let p = (row + clamp(fx + kx as i64, sw)) * channels;
                    let w = wyk * wxk;
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += w * src[p + c] as f64;
                    }
                }
            }
            let o = (oy as usize * dw as usize + ox) * channels;
            for (c, a) in acc.iter().enumerate() {
                out[o + c] = *a as f32;
            }
        }
    }
    out
}

// round(n times s), at least 1, as every layer size is rounded.
pub fn scaled(n: u32, s: f64) -> u32 {
    ((n as f64 * s).round() as u32).max(1)
}

// The sensor resolution the flare layers are drawn for: sensor.cols and sensor.rows times render.flareOutput.
pub fn flare_size(rig: &Rig) -> [u32; 2] {
    [scaled(rig.sensor.cols, rig.render.flare_output), scaled(rig.sensor.rows, rig.render.flare_output)]
}

// The size the ghost layer is drawn at: render.ghostScale of the flare resolution, the ghost layer's own size at flareOutput 1.
pub fn ghost_drawn_size(rig: &Rig) -> [u32; 2] {
    let [c, r] = flare_size(rig);
    [scaled(c, rig.render.ghost_scale), scaled(r, rig.render.ghost_scale)]
}

// The size the pattern layer is drawn at: render.patternScale of the flare resolution, the pattern layer's own size at flareOutput 1.
pub fn pattern_drawn_size(rig: &Rig) -> [u32; 2] {
    let [c, r] = flare_size(rig);
    [scaled(c, rig.render.pattern_scale), scaled(r, rig.render.pattern_scale)]
}

// True when the rig filters or resamples the plate's pixels: the plate relensed through the lens, the lens blur, or the depth of field.
pub fn plate_effects_on(rig: &Rig) -> bool {
    rig.render.primary_source == "relensed" || rig.lens_blur.enabled || rig.depth_of_field.enabled
}

// The size the plate effects are drawn at: sensor.cols and sensor.rows times render.plateEffectsOutput while a plate effect is on, else the sensor resolution.
pub fn plate_effects_size(rig: &Rig) -> [u32; 2] {
    if !plate_effects_on(rig) {
        return [rig.sensor.cols, rig.sensor.rows];
    }
    [scaled(rig.sensor.cols, rig.render.plate_effects_output), scaled(rig.sensor.rows, rig.render.plate_effects_output)]
}
