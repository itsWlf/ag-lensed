// Emitter spectra, core/spectra.js: the smooth fit of an emitter's RGB (color::rgb_to_spectrum_weights) or a tabulated lamp spectrum named on the emitter (`spectrum`).
// A tabulated spectrum is averaged over the band each wavelength sample stands for, the bands of spectral_rgb_weights, and scaled so the traced color has the luminance of the emitter's RGB.
// Sources of the tables are cited in core/spectra.js.

use crate::color::{luminance, rgb_to_spectrum_weights, spectral_rgb_weights, WorkingSpace, CMF_ROWS, CMF_START, CMF_STEP};

/// Values of an emitter's `spectrum`; "smooth" (the default, and a missing field) is the fit of its RGB.
pub const SPECTRUM_PRESETS: [&str; 4] = ["smooth", "sodium", "led", "fluorescent"];

/// First wavelength and step in nm of the tabulated presets.
pub const SPECTRUM_TABLE_START: f64 = 380.0;
pub const SPECTRUM_TABLE_STEP: f64 = 5.0;

// CIE LED-B3 relative spectral power, 380 to 780 nm at 5 nm.
const LED_B3: [f64; 81] = [
    0.00, 0.00, 0.01, 0.02, 0.05, 0.11, 0.25, 0.56, 1.20, 2.37, 4.24, 7.17, 12.11, 17.70, 18.87, 14.58, 9.90, 7.53, 6.02, 5.11, 5.17, 5.82, 6.77, 7.88, 8.94,
    9.82, 10.52, 11.06, 11.51, 11.93, 12.37, 12.83, 13.31, 13.79, 14.26, 14.68, 15.08, 15.42, 15.72, 15.97, 16.18, 16.37, 16.50, 16.55, 16.50, 16.32, 16.00,
    15.54, 14.96, 14.27, 13.48, 12.62, 11.71, 10.78, 9.85, 8.93, 8.04, 7.20, 6.42, 5.69, 5.02, 4.42, 3.88, 3.39, 2.95, 2.56, 2.22, 1.92, 1.65, 1.43, 1.23,
    1.06, 0.91, 0.78, 0.68, 0.58, 0.50, 0.43, 0.37, 0.32, 0.28,
];

// CIE F11 relative spectral power, 380 to 780 nm at 5 nm.
const F11: [f64; 81] = [
    0.91, 0.63, 0.46, 0.37, 1.29, 12.68, 1.59, 1.79, 2.46, 3.33, 4.49, 33.94, 12.13, 6.95, 7.19, 7.12, 6.72, 6.13, 5.46, 4.79, 5.66, 14.29, 14.96, 8.97, 4.72,
    2.33, 1.47, 1.10, 0.89, 0.83, 1.18, 4.90, 39.59, 72.84, 32.61, 7.52, 2.83, 1.96, 1.67, 4.43, 11.28, 14.76, 12.73, 9.74, 7.33, 9.72, 55.27, 42.58, 13.18,
    13.16, 12.26, 5.11, 2.07, 2.34, 3.58, 3.01, 2.48, 2.14, 1.54, 1.33, 1.46, 1.94, 2.00, 1.20, 1.35, 4.10, 5.58, 2.51, 0.57, 0.27, 0.23, 0.21, 0.24, 0.24,
    0.20, 0.24, 0.32, 0.26, 0.16, 0.12, 0.09,
];

// The Na I D2 and D1 lines, [nm, relative power].
const SODIUM_LINES: [[f64; 2]; 2] = [[588.995, 2.0], [589.592, 1.0]];

/// True when `name` is a valid emitter spectrum: None (smooth) or one of SPECTRUM_PRESETS.
pub fn is_spectrum_name(name: Option<&str>) -> bool {
    name.is_none_or(|n| SPECTRUM_PRESETS.contains(&n))
}

/// The table and the lines of a preset (SPECTRUM_DATA in core/spectra.js), None for an unknown name or smooth.
pub fn preset_data(name: &str) -> Option<(&'static [f64], &'static [[f64; 2]])> {
    match name {
        "sodium" => Some((&[], &SODIUM_LINES)),
        "led" => Some((&LED_B3, &[])),
        "fluorescent" => Some((&F11, &[])),
        _ => None,
    }
}

// Value of a table at lambda, linear between knots, 0 outside the table.
fn table_at(table: &[f64], lambda: f64) -> f64 {
    let x = (lambda - SPECTRUM_TABLE_START) / SPECTRUM_TABLE_STEP;
    if x < 0.0 || x > (table.len() - 1) as f64 {
        return 0.0;
    }
    let k = (x.floor() as usize).min(table.len() - 2);
    let f = x - k as f64;
    table[k] * (1.0 - f) + table[k + 1] * f
}

// Integral of a table over [a, b] with the trapezoid rule on the table knots, exact for the piecewise linear table.
fn table_integral(table: &[f64], a: f64, b: f64) -> f64 {
    if !(b > a) {
        return 0.0;
    }
    let mut xs = vec![a];
    for k in 0..table.len() {
        let l = SPECTRUM_TABLE_START + k as f64 * SPECTRUM_TABLE_STEP;
        if l > a && l < b {
            xs.push(l);
        }
    }
    xs.push(b);
    let mut s = 0.0;
    for i in 1..xs.len() {
        s += (xs[i] - xs[i - 1]) / 2.0 * (table_at(table, xs[i - 1]) + table_at(table, xs[i]));
    }
    s
}

/// The band [a, b] in nm of every sample, as spectral_rgb_weights bands them (`spectrumBands`).
pub fn spectrum_bands(lambdas: &[f64]) -> Vec<[f64; 2]> {
    let lo = CMF_START;
    let hi = CMF_START + CMF_STEP * (CMF_ROWS.len() - 1) as f64;
    let mut order: Vec<usize> = (0..lambdas.len()).collect();
    order.sort_by(|&p, &q| lambdas[p].partial_cmp(&lambdas[q]).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![[0.0; 2]; lambdas.len()];
    for r in 0..order.len() {
        let i = order[r];
        let a = if r == 0 { lo } else { (lambdas[order[r - 1]] + lambdas[i]) / 2.0 };
        let b = if r == order.len() - 1 { hi } else { (lambdas[i] + lambdas[order[r + 1]]) / 2.0 };
        out[i] = [lo.max(a), hi.min(b)];
    }
    out
}

/// Per sample, the mean relative power of a preset over the sample's band (`presetBandPower`); None for an unknown name.
pub fn preset_band_power(name: &str, lambdas: &[f64]) -> Option<Vec<f64>> {
    let (table, lines) = preset_data(name)?;
    let bands = spectrum_bands(lambdas);
    let top = bands.iter().fold(f64::NEG_INFINITY, |m, b| m.max(b[1]));
    Some(
        bands
            .iter()
            .map(|&[a, b]| {
                let width = b - a;
                if !(width > 0.0) {
                    return 0.0;
                }
                let mut s = if table.is_empty() { 0.0 } else { table_integral(table, a, b) };
                for &[l, p] in lines {
                    if l >= a && (l < b || (b == top && l <= b)) {
                        s += p;
                    }
                }
                s / width
            })
            .collect(),
    )
}

/// One weight per wavelength sample for an emitter of RGB radiance `rgb` and spectrum `name` (`emitterSpectrumWeights`).
/// None or "smooth" is rgb_to_spectrum_weights; a preset is preset_band_power scaled so the traced color has the luminance of rgb, or all 0 when that luminance is not above 0.
/// Returns None for an unknown name or a singular smooth basis.
pub fn emitter_spectrum_weights(rgb: [f64; 3], name: Option<&str>, lambdas: &[f64], space: WorkingSpace) -> Option<Vec<f64>> {
    let name = match name {
        None | Some("smooth") => return rgb_to_spectrum_weights(rgb, lambdas, space),
        Some(n) => n,
    };
    let power = preset_band_power(name, lambdas)?;
    let wts = spectral_rgb_weights(lambdas, space);
    let mut y = 0.0;
    for i in 0..power.len() {
        y += power[i] * luminance(wts[i], space);
    }
    let target = luminance(rgb, space).max(0.0);
    if !(y > 0.0) || !(target > 0.0) {
        return Some(vec![0.0; power.len()]);
    }
    let k = target / y;
    Some(power.iter().map(|p| p * k).collect())
}

// ---- Layers built per emitter from its light: the starburst, the glare, and the lens contamination patterns (core/spectra.js) ----

/// The weights per wavelength sample of a lamp spectrum that trace to a color of luminance 1 (`spectrumUnitPower`), or None for the smooth spectrum or an unknown name.
pub fn spectrum_unit_power(name: Option<&str>, lambdas: &[f64], space: WorkingSpace) -> Option<Vec<f64>> {
    match name {
        None | Some("smooth") => None,
        Some(_) => emitter_spectrum_weights([1.0, 1.0, 1.0], name, lambdas, space),
    }
}

/// The per channel scale of an emitter's patterns (`emitterLayerScale`): its RGB radiance for the smooth spectrum, the luminance of that radiance in every channel for a lamp spectrum.
pub fn emitter_layer_scale(radiance: [f64; 3], name: Option<&str>, space: WorkingSpace) -> [f64; 3] {
    match name {
        None | Some("smooth") => radiance,
        Some(_) => {
            let y = luminance(radiance, space).max(0.0);
            [y, y, y]
        }
    }
}

/// The RGB color of an emitter's layers that take one color for all wavelengths (`emitterLayerColor`): its radiance for the smooth spectrum, else the color its spectrum traces to at the samples, at the luminance of its radiance.
pub fn emitter_layer_color(radiance: [f64; 3], name: Option<&str>, lambdas: &[f64], space: WorkingSpace) -> [f64; 3] {
    let Some(unit) = spectrum_unit_power(name, lambdas, space) else { return radiance };
    let y = emitter_layer_scale(radiance, name, space)[0];
    let wts = spectral_rgb_weights(lambdas, space);
    let mut out = [0.0; 3];
    for w in 0..lambdas.len() {
        for c in 0..3 {
            out[c] += unit[w] * wts[w][c];
        }
    }
    [out[0] * y, out[1] * y, out[2] * y]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{spectrum_to_rgb, wavelength_samples};

    #[test]
    fn presets_keep_the_luminance_and_sodium_lands_in_one_band() {
        for n in [3, 5, 9, 13] {
            let l = wavelength_samples(n);
            for name in SPECTRUM_PRESETS {
                let w = emitter_spectrum_weights([2.0, 2.0, 2.0], Some(name), &l, WorkingSpace::Rec709).unwrap();
                let y = luminance(spectrum_to_rgb(&l, &w, WorkingSpace::Rec709), WorkingSpace::Rec709);
                assert!((y - 2.0).abs() < 1e-9, "{name} at {n}: {y}");
            }
            let s = emitter_spectrum_weights([1.0, 1.0, 1.0], Some("sodium"), &l, WorkingSpace::Rec709).unwrap();
            assert_eq!(s.iter().filter(|v| **v > 0.0).count(), 1);
        }
        assert!(emitter_spectrum_weights([1.0; 3], Some("neon"), &wavelength_samples(9), WorkingSpace::Rec709).is_none());
    }
}
