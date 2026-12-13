//! Spectral sampling and color conversion: CIE 1931 2 degree observer to a linear working space (core/color.js).

use serde::{Deserialize, Serialize};

/// First wavelength of the color matching function table, in nanometers.
pub const CMF_START: f64 = 360.0;
/// Step of the color matching function table, in nanometers.
pub const CMF_STEP: f64 = 5.0;

/// CIE 1931 2 degree color matching functions x, y, z at 5 nm steps from 360 to 830 nm.
/// Source: CIE 015:2018 Colorimetry, table of the CIE 1931 standard colorimetric observer.
/// Transcribed from the 1 nm table of the Colour and Vision Research Laboratory (CVRL), University College London, http://www.cvrl.org/database/data/cmfs/ciexyz31_1.csv, keeping every fifth row.
pub const CMF_ROWS: [[f64; 3]; 95] = [
    [0.0001299, 0.000003917, 0.0006061],
    [0.0002321, 0.000006965, 0.001086],
    [0.0004149, 0.00001239, 0.001946],
    [0.0007416, 0.00002202, 0.003486],
    [0.001368, 0.000039, 0.00645],
    [0.002236, 0.000064, 0.01055],
    [0.004243, 0.00012, 0.02005],
    [0.00765, 0.000217, 0.03621],
    [0.01431, 0.000396, 0.06785],
    [0.02319, 0.00064, 0.1102],
    [0.04351, 0.00121, 0.2074],
    [0.07763, 0.00218, 0.3713],
    [0.13438, 0.004, 0.6456],
    [0.21477, 0.0073, 1.03905],
    [0.2839, 0.0116, 1.3856],
    [0.3285, 0.01684, 1.62296],
    [0.34828, 0.023, 1.74706],
    [0.34806, 0.0298, 1.7826],
    [0.3362, 0.038, 1.77211],
    [0.3187, 0.048, 1.7441],
    [0.2908, 0.06, 1.6692],
    [0.2511, 0.0739, 1.5281],
    [0.19536, 0.09098, 1.28764],
    [0.1421, 0.1126, 1.0419],
    [0.09564, 0.13902, 0.81295],
    [0.05795, 0.1693, 0.6162],
    [0.03201, 0.20802, 0.46518],
    [0.0147, 0.2586, 0.3533],
    [0.0049, 0.323, 0.272],
    [0.0024, 0.4073, 0.2123],
    [0.0093, 0.503, 0.1582],
    [0.0291, 0.6082, 0.1117],
    [0.06327, 0.71, 0.07825],
    [0.1096, 0.7932, 0.05725],
    [0.1655, 0.862, 0.04216],
    [0.22575, 0.91485, 0.02984],
    [0.2904, 0.954, 0.0203],
    [0.3597, 0.9803, 0.0134],
    [0.43345, 0.99495, 0.00875],
    [0.51205, 1.0, 0.00575],
    [0.5945, 0.995, 0.0039],
    [0.6784, 0.9786, 0.00275],
    [0.7621, 0.952, 0.0021],
    [0.8425, 0.9154, 0.0018],
    [0.9163, 0.87, 0.00165],
    [0.9786, 0.8163, 0.0014],
    [1.0263, 0.757, 0.0011],
    [1.0567, 0.6949, 0.001],
    [1.0622, 0.631, 0.0008],
    [1.0456, 0.5668, 0.0006],
    [1.0026, 0.503, 0.00034],
    [0.9384, 0.4412, 0.00024],
    [0.85445, 0.381, 0.00019],
    [0.7514, 0.321, 0.0001],
    [0.6424, 0.265, 0.00005],
    [0.5419, 0.217, 0.00003],
    [0.4479, 0.175, 0.00002],
    [0.3608, 0.1382, 0.00001],
    [0.2835, 0.107, 0.0],
    [0.2187, 0.0816, 0.0],
    [0.1649, 0.061, 0.0],
    [0.1212, 0.04458, 0.0],
    [0.0874, 0.032, 0.0],
    [0.0636, 0.0232, 0.0],
    [0.04677, 0.017, 0.0],
    [0.0329, 0.01192, 0.0],
    [0.0227, 0.00821, 0.0],
    [0.01584, 0.005723, 0.0],
    [0.0113592, 0.004102, 0.0],
    [0.00811092, 0.002929, 0.0],
    [0.00579035, 0.002091, 0.0],
    [0.00410946, 0.001484, 0.0],
    [0.00289933, 0.001047, 0.0],
    [0.00204919, 0.00074, 0.0],
    [0.00143997, 0.00052, 0.0],
    [0.000999949, 0.0003611, 0.0],
    [0.000690079, 0.0002492, 0.0],
    [0.000476021, 0.0001719, 0.0],
    [0.000332301, 0.00012, 0.0],
    [0.000234826, 0.0000848, 0.0],
    [0.000166151, 0.00006, 0.0],
    [0.000117413, 0.0000424, 0.0],
    [0.0000830753, 0.00003, 0.0],
    [0.0000587065, 0.0000212, 0.0],
    [0.0000415099, 0.00001499, 0.0],
    [0.0000293533, 0.0000106, 0.0],
    [0.0000206738, 0.0000074657, 0.0],
    [0.0000145598, 0.0000052578, 0.0],
    [0.000010254, 0.0000037029, 0.0],
    [0.00000722146, 0.0000026078, 0.0],
    [0.00000508587, 0.0000018366, 0.0],
    [0.00000358165, 0.0000012934, 0.0],
    [0.00000252253, 9.1093e-7, 0.0],
    [0.00000177651, 6.4153e-7, 0.0],
    [0.00000125114, 4.5181e-7, 0.0],
];

/// XYZ to linear Rec. 709 primaries with D65 white, from IEC 61966-2-1 (sRGB), which shares the ITU-R BT.709 primaries.
pub const XYZ_TO_REC709: [f64; 9] = [
    3.2404542, -1.5371385, -0.4985314, //
    -0.9692660, 1.8760108, 0.0415560, //
    0.0556434, -0.2040259, 1.0572252,
];

/// Rec. 709 luminance weights, from ITU-R BT.709.
pub const REC709_LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// XYZ to ACEScg (AP1 primaries, D60 white), from Academy S-2014-004, matching XYZ_2_AP1_MAT of the ACES reference implementation.
pub const XYZ_TO_ACESCG: [f64; 9] = [
    1.6410233797, -0.3248032942, -0.2364246952, //
    -0.6636628587, 1.6153315917, 0.0167563477, //
    0.0117218943, -0.0082844420, 0.9883948585,
];

/// ACEScg (AP1) luminance weights, the Y row of AP1_2_XYZ_MAT.
pub const ACESCG_LUMA: [f64; 3] = [0.2722287168, 0.6740817658, 0.0536895174];

/// Working space colors are accumulated in (`render.colorspace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WorkingSpace {
    /// Linear Rec. 709.
    #[default]
    Rec709,
    /// ACEScg (AP1 primaries, D60 white).
    Acescg,
}

impl WorkingSpace {
    /// The XYZ to RGB matrix of the space, row major.
    pub fn xyz_to_rgb(self) -> &'static [f64; 9] {
        match self {
            WorkingSpace::Rec709 => &XYZ_TO_REC709,
            WorkingSpace::Acescg => &XYZ_TO_ACESCG,
        }
    }

    /// The luminance weights of the space.
    pub fn luma(self) -> &'static [f64; 3] {
        match self {
            WorkingSpace::Rec709 => &REC709_LUMA,
            WorkingSpace::Acescg => &ACESCG_LUMA,
        }
    }

    /// The `render.colorspace` string of the space.
    pub fn name(self) -> &'static str {
        match self {
            WorkingSpace::Rec709 => "rec709",
            WorkingSpace::Acescg => "acescg",
        }
    }

    /// Parses a `render.colorspace` string.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "rec709" => Some(WorkingSpace::Rec709),
            "acescg" => Some(WorkingSpace::Acescg),
            _ => None,
        }
    }
}

/// Luminance of a linear RGB triple in a working space.
pub fn luminance(rgb: [f64; 3], space: WorkingSpace) -> f64 {
    let l = space.luma();
    l[0] * rgb[0] + l[1] * rgb[1] + l[2] * rgb[2]
}

/// `count` wavelengths in nanometers spaced evenly over 400 to 700 inclusive; a single sample is placed at 550 nm.
/// Panics when count is 0, as the JavaScript throws.
pub fn wavelength_samples(count: usize) -> Vec<f64> {
    assert!(count >= 1, "wavelengthSamples: count must be a positive integer");
    if count == 1 {
        return vec![550.0];
    }
    (0..count).map(|i| 400.0 + (300.0 * i as f64) / (count - 1) as f64).collect()
}

/// [x, y, z] of the CIE 1931 2 degree observer at a wavelength, linearly interpolated, zero outside 360 to 830 nm.
pub fn cmf(lambda_nm: f64) -> [f64; 3] {
    let f = (lambda_nm - CMF_START) / CMF_STEP;
    let last = CMF_ROWS.len() - 1;
    if !(f >= 0.0) || f > last as f64 {
        return [0.0; 3];
    }
    let i = (f.floor() as usize).min(last - 1);
    let a = f - i as f64;
    let r0 = CMF_ROWS[i];
    let r1 = CMF_ROWS[i + 1];
    [r0[0] + a * (r1[0] - r0[0]), r0[1] + a * (r1[1] - r0[1]), r0[2] + a * (r1[2] - r0[2])]
}

fn cmf_end() -> f64 {
    CMF_START + CMF_STEP * (CMF_ROWS.len() - 1) as f64
}

// Integrates the piecewise linear color matching functions over [a, b] exactly, with the trapezoid rule on the table knots.
fn integrate_cmf(a: f64, b: f64) -> [f64; 3] {
    let mut out = [0.0; 3];
    if !(b > a) {
        return out;
    }
    let mut xs = vec![a];
    let end = cmf_end();
    let mut k = CMF_START;
    while k <= end {
        if k > a && k < b {
            xs.push(k);
        }
        k += CMF_STEP;
    }
    xs.push(b);
    let mut prev = cmf(a);
    for i in 1..xs.len() {
        let cur = cmf(xs[i]);
        let h = (xs[i] - xs[i - 1]) / 2.0;
        for c in 0..3 {
            out[c] += h * (prev[c] + cur[c]);
        }
        prev = cur;
    }
    out
}

// Per sample, the integral of the color matching functions over the band the sample stands for.
// Band edges are the midpoints between neighboring samples in wavelength order; the outer bands end at 360 and 830 nm.
fn band_integrals(lambdas: &[f64]) -> Vec<[f64; 3]> {
    let mut order: Vec<usize> = (0..lambdas.len()).collect();
    order.sort_by(|&p, &q| lambdas[p].partial_cmp(&lambdas[q]).unwrap_or(std::cmp::Ordering::Equal));
    let lo = CMF_START;
    let hi = cmf_end();
    let mut out = vec![[0.0; 3]; lambdas.len()];
    for r in 0..order.len() {
        let i = order[r];
        let a = if r == 0 { lo } else { (lambdas[order[r - 1]] + lambdas[i]) / 2.0 };
        let b = if r == order.len() - 1 { hi } else { (lambdas[i] + lambdas[order[r + 1]]) / 2.0 };
        out[i] = integrate_cmf(lo.max(a), hi.min(b));
    }
    out
}

fn xyz_to_rgb(xyz: [f64; 3], space: WorkingSpace) -> [f64; 3] {
    let m = space.xyz_to_rgb();
    [m[0] * xyz[0] + m[1] * xyz[1] + m[2] * xyz[2], m[3] * xyz[0] + m[4] * xyz[1] + m[5] * xyz[2], m[6] * xyz[0] + m[7] * xyz[1] + m[8] * xyz[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn det3(a: &[[f64; 3]; 3]) -> f64 {
    a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
}

// Solves the k by k system m z = r for k of 1 to 3 by Cramer's rule; None when it is singular (`solveSmall`).
fn solve_small(m: &[Vec<f64>], r: &[f64]) -> Option<Vec<f64>> {
    match r.len() {
        1 => (m[0][0].abs() > 1e-300).then(|| vec![r[0] / m[0][0]]),
        2 => {
            let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
            if det.abs() < 1e-300 {
                return None;
            }
            Some(vec![(r[0] * m[1][1] - m[0][1] * r[1]) / det, (m[0][0] * r[1] - r[0] * m[1][0]) / det])
        }
        _ => {
            let full = [[m[0][0], m[0][1], m[0][2]], [m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]];
            let det = det3(&full);
            if det.abs() < 1e-300 {
                return None;
            }
            let mut out = Vec::with_capacity(3);
            for c in 0..3 {
                let mut mc = full;
                for i in 0..3 {
                    mc[i][c] = r[i];
                }
                out.push(det3(&mc) / det);
            }
            Some(out)
        }
    }
}

// Non-negative least squares (Lawson and Hanson 1974, Solving Least Squares Problems, chapter 23, algorithm NNLS) for three equations: the x >= 0 minimizing |sum over j of x[j] cols[j] - b| (`nnls3`).
fn nnls3(cols: &[[f64; 3]], b: [f64; 3]) -> Vec<f64> {
    let n = cols.len();
    let mut x = vec![0.0; n];
    let mut passive = vec![false; n];
    let tol = 1e-12 * (b[0].hypot(b[1]).hypot(b[2])).max(1e-300);
    let solve_p = |p: &[usize]| {
        let m: Vec<Vec<f64>> = p.iter().map(|&a| p.iter().map(|&q| dot3(cols[a], cols[q])).collect()).collect();
        let r: Vec<f64> = p.iter().map(|&a| dot3(cols[a], b)).collect();
        solve_small(&m, &r)
    };
    for _ in 0..3 * n {
        let mut r = b;
        for j in 0..n {
            if x[j] != 0.0 {
                for c in 0..3 {
                    r[c] -= cols[j][c] * x[j];
                }
            }
        }
        let mut enter = None;
        let mut best = tol;
        for j in 0..n {
            if passive[j] {
                continue;
            }
            let w = dot3(cols[j], r);
            if w > best {
                best = w;
                enter = Some(j);
            }
        }
        let Some(enter) = enter else { break };
        passive[enter] = true;
        let mut moved = false;
        for _ in 0..3 * n {
            let p: Vec<usize> = (0..n).filter(|&j| passive[j]).collect();
            let z = if p.len() <= 3 { solve_p(&p) } else { None };
            let Some(z) = z else {
                passive[enter] = false;
                break;
            };
            if z.iter().all(|&v| v > 0.0) {
                for (a, &j) in p.iter().enumerate() {
                    x[j] = z[a];
                }
                moved = true;
                break;
            }
            let mut alpha = f64::INFINITY;
            for (a, &j) in p.iter().enumerate() {
                if z[a] <= 0.0 {
                    alpha = alpha.min(x[j] / (x[j] - z[a]));
                }
            }
            for (a, &j) in p.iter().enumerate() {
                x[j] += alpha * (z[a] - x[j]);
                if x[j] <= tol {
                    x[j] = 0.0;
                    passive[j] = false;
                }
            }
        }
        if !moved {
            break;
        }
    }
    x
}

// Moves rgb toward its luminance in the working space until no channel is negative; a color whose luminance is not positive becomes black (`toNonNegative`).
fn to_non_negative(rgb: [f64; 3], space: WorkingSpace) -> [f64; 3] {
    let lo = rgb[0].min(rgb[1]).min(rgb[2]);
    if lo >= 0.0 {
        return rgb;
    }
    let y = luminance(rgb, space);
    if !(y > 0.0) {
        return [0.0; 3];
    }
    let k = -lo / (y - lo);
    rgb.map(|v| (v + (y - v) * k).max(0.0))
}

/// Chromaticities (x, y) of the red, green, and blue primaries and of the white point of the linear input spaces, PRIMARIES in core/color.js and host/py/lensed_host/sources.py.
/// Rec. 709: ITU-R BT.709-6, D65 white; ACEScg: AP1 primaries, Academy S-2014-004; ACES2065-1: AP0 primaries, SMPTE ST 2065-1, with the ACES white point.
pub const PRIMARIES: [(&str, [[f64; 2]; 4]); 3] = [
    ("rec709", [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06], [0.3127, 0.3290]]),
    ("acescg", [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044], [0.32168, 0.33767]]),
    ("aces2065-1", [[0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.0770], [0.32168, 0.33767]]),
];

// Bradford cone response matrix (K. M. Lam, PhD thesis, University of Bradford, 1985).
const BRADFORD: [[f64; 3]; 3] = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];

type M3 = [[f64; 3]; 3];

fn mul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn apply(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn inverse(m: &M3) -> M3 {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let c = |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [c(1, 1, 2, 2) / det, -c(0, 1, 2, 2) / det, c(0, 1, 1, 2) / det],
        [-c(1, 0, 2, 2) / det, c(0, 0, 2, 2) / det, -c(0, 0, 1, 2) / det],
        [c(1, 0, 2, 1) / det, -c(0, 0, 2, 1) / det, c(0, 0, 1, 1) / det],
    ]
}

fn xyz(xy: [f64; 2]) -> [f64; 3] {
    [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]]
}

fn primaries(name: &str) -> Option<[[f64; 2]; 4]> {
    PRIMARIES.iter().find(|p| p.0 == name).map(|p| p.1)
}

// RGB to XYZ matrix from primaries and white point (SMPTE RP 177-1993).
fn rgb_to_xyz(p: &[[f64; 2]; 4]) -> M3 {
    let (r, g, b) = (xyz(p[0]), xyz(p[1]), xyz(p[2]));
    let columns = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = apply(&inverse(&columns), xyz(p[3]));
    [0, 1, 2].map(|i| [columns[i][0] * s[0], columns[i][1] * s[1], columns[i][2] * s[2]])
}

/// The 3 by 3 matrix taking linear RGB in `source` primaries to `target` primaries (PRIMARIES), with a Bradford adaptation between their white points (conversionMatrix in core/color.js).
/// An unknown name is the error: the source when it is unknown, else the target.
pub fn conversion_matrix<'a>(source: &'a str, target: &'a str) -> Result<M3, &'a str> {
    let s = primaries(source).ok_or(source)?;
    let t = primaries(target).ok_or(target)?;
    let (sw, tw) = (apply(&BRADFORD, xyz(s[3])), apply(&BRADFORD, xyz(t[3])));
    let cone = [[tw[0] / sw[0], 0.0, 0.0], [0.0, tw[1] / sw[1], 0.0], [0.0, 0.0, tw[2] / sw[2]]];
    let adapt = mul(&inverse(&BRADFORD), &mul(&cone, &BRADFORD));
    Ok(mul(&inverse(&rgb_to_xyz(&t)), &mul(&adapt, &rgb_to_xyz(&s))))
}

/// One [r, g, b] weight per wavelength so that rgb = sum over i of values[i] * weights[i].
/// Each sample stands for a band of the spectrum, and its weight is the CIE 1931 XYZ integral over that band converted to the working space.
/// A band whose color lies outside the working space is moved toward its luminance until no channel is negative, so no weight is negative.
/// Each channel is divided by the response to a flat spectrum, so a flat spectrum of 1.0 gives [1, 1, 1].
/// With fewer than three samples each weight is the sample's share of luminance Y on all three channels.
/// Panics on an empty wavelength list, as the JavaScript throws.
pub fn spectral_rgb_weights(lambdas: &[f64], space: WorkingSpace) -> Vec<[f64; 3]> {
    let n = lambdas.len();
    assert!(n > 0, "spectralRGBWeights: no wavelengths");
    let bands = band_integrals(lambdas);
    if n < 3 {
        let total: f64 = bands.iter().map(|b| b[1]).sum();
        return bands
            .iter()
            .map(|b| {
                let k = if total > 0.0 { b[1] / total } else { 1.0 / n as f64 };
                [k, k, k]
            })
            .collect();
    }
    let per: Vec<[f64; 3]> = bands.iter().map(|b| to_non_negative(xyz_to_rgb(*b, space), space)).collect();
    let mut flat = [0.0; 3];
    for p in &per {
        for c in 0..3 {
            flat[c] += p[c];
        }
    }
    per.iter().map(|p| [p[0] / flat[0], p[1] / flat[1], p[2] / flat[2]]).collect()
}

/// Integrates spectral samples to linear RGB in the working space, normalized so a flat spectrum of 1.0 gives [1, 1, 1].
pub fn spectrum_to_rgb(lambdas: &[f64], values: &[f64], space: WorkingSpace) -> [f64; 3] {
    let wts = spectral_rgb_weights(lambdas, space);
    let mut out = [0.0; 3];
    for (i, w) in wts.iter().enumerate() {
        for c in 0..3 {
            out[c] += values[i] * w[c];
        }
    }
    out
}

// Smooth spectral basis of rgb_to_spectrum_weights: a constant and the first two cosine terms over 400 to 700 nm.
fn basis(lambda_nm: f64) -> [f64; 3] {
    let t = (lambda_nm - 400.0) / 300.0;
    [1.0, (std::f64::consts::PI * t).cos(), (2.0 * std::f64::consts::PI * t).cos()]
}

fn solve3(a: [f64; 9], b: [f64; 3]) -> Option<[f64; 3]> {
    let [a0, a1, a2, a3, a4, a5, a6, a7, a8] = a;
    let det = a0 * (a4 * a8 - a5 * a7) - a1 * (a3 * a8 - a5 * a6) + a2 * (a3 * a7 - a4 * a6);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = [
        (a4 * a8 - a5 * a7) / det,
        (a2 * a7 - a1 * a8) / det,
        (a1 * a5 - a2 * a4) / det,
        (a5 * a6 - a3 * a8) / det,
        (a0 * a8 - a2 * a6) / det,
        (a2 * a3 - a0 * a5) / det,
        (a3 * a7 - a4 * a6) / det,
        (a1 * a6 - a0 * a7) / det,
        (a0 * a4 - a1 * a3) / det,
    ];
    Some([inv[0] * b[0] + inv[1] * b[1] + inv[2] * b[2], inv[3] * b[0] + inv[4] * b[1] + inv[5] * b[2], inv[6] * b[0] + inv[7] * b[1] + inv[8] * b[2]])
}

/// One weight per wavelength so that spectrum_to_rgb(lambdas, weights, space) reproduces rgb.
/// The spectrum is a combination of 1, cos(pi t), and cos(2 pi t) with t = (lambda - 400) / 300, solved exactly for the given wavelengths.
/// No weight is negative: a color with a negative channel is first moved toward its luminance, and a smooth spectrum that would dip below 0 is mixed toward the non-negative spectrum that best reproduces the color (nnls3) by the least amount that lifts every weight to 0 or more (`rgbToSpectrumWeights`).
/// With fewer than three samples each weight is the luminance of rgb in the working space, or 0 when that is negative.
/// Returns None when the basis is singular for these wavelengths, where the JavaScript throws.
pub fn rgb_to_spectrum_weights(rgb: [f64; 3], lambdas: &[f64], space: WorkingSpace) -> Option<Vec<f64>> {
    if lambdas.len() < 3 {
        let y = luminance(rgb, space).max(0.0);
        return Some(vec![y; lambdas.len()]);
    }
    let rgb = to_non_negative(rgb, space);
    let wts = spectral_rgb_weights(lambdas, space);
    let mut cols = [[0.0; 3]; 3];
    let bases: Vec<[f64; 3]> = lambdas.iter().map(|l| basis(*l)).collect();
    for i in 0..lambdas.len() {
        for k in 0..3 {
            for c in 0..3 {
                cols[k][c] += bases[i][k] * wts[i][c];
            }
        }
    }
    let a = [cols[0][0], cols[1][0], cols[2][0], cols[0][1], cols[1][1], cols[2][1], cols[0][2], cols[1][2], cols[2][2]];
    let c = solve3(a, rgb)?;
    let values: Vec<f64> = bases.iter().map(|b| c[0] * b[0] + c[1] * b[1] + c[2] * b[2]).collect();
    if values.iter().all(|&v| v >= 0.0) {
        return Some(values);
    }
    let target = nnls3(&wts, rgb);
    let mut k: f64 = 0.0;
    for (i, &v) in values.iter().enumerate() {
        if v < 0.0 {
            k = k.max(-v / (target[i] - v));
        }
    }
    Some(values.iter().enumerate().map(|(i, &v)| (v + (target[i] - v) * k).max(0.0)).collect())
}
