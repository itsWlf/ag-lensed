//! The surface of a wall of lens.walls, core/wallsurface.js: a seeded waviness height field and circumferential grooves.
//! The waviness is one surface, a value noise of rms slope wavinessRad and correlation length wavinessMm from a seed; the trace reflects off the smooth cylinder or off the normal tilted by a slope pair, and the drawing takes one pair per grid cell, a facet (kernels/ghost_grid.wgsl, facet cells).
//! Every integer step is done in u32 so this, the JavaScript, and kernels/trace.wgsl agree.

use crate::lens::Wall;
use crate::trace::Vec3;

/// Defaults of the surface fields, WALL_SURFACE_DEFAULTS in core/wallsurface.js: no waviness and no grooves.
pub const WAVINESS_RAD_DEFAULT: f64 = 0.0;
pub const WAVINESS_MM_DEFAULT: f64 = 2.0;
pub const GROOVE_MM_DEFAULT: f64 = 0.1;
pub const GROOVE_DEPTH_UM_DEFAULT: f64 = 0.0;
pub const GROOVE_ORDERS_DEFAULT: u32 = 6;
pub const SEED_DEFAULT: u32 = 1;

/// Largest |m| of grooveOrders.
pub const MAX_GROOVE_ORDERS: u32 = 64;

/// Sample count of the midpoint rule of bessel_j.
pub const BESSEL_SAMPLES: usize = 48;

/// The rms of the u derivative of the unit value noise, sqrt(26 / 175) (core/wallsurface.js NOISE_SLOPE_RMS).
pub fn noise_slope_rms() -> f64 {
    (26.0f64 / 175.0).sqrt()
}

/// True when a wall's grooves diffract, so its wall paths are enumerated per groove order.
pub fn has_grooves(wall: &Wall) -> bool {
    wall.groove_depth_um > 0.0
}

/// Math.round of JavaScript: the nearest integer, halves toward +infinity.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// The lattice cells around the circumference of a wall, round(2 pi r / wavinessMm), at least 1, wallCells in core/wallsurface.js.
pub fn wall_cells(radius_mm: f64, waviness_mm: f64) -> u32 {
    js_round((2.0 * std::f64::consts::PI * radius_mm) / waviness_mm).max(1.0) as u32
}

/// A lattice value in [-0.5, 0.5) of the integer point (i, j) and a seed, latticeValue in core/wallsurface.js.
pub fn lattice_value(i: i64, j: i64, seed: u32) -> f64 {
    let iu = i as i32 as u32;
    let ju = j as i32 as u32;
    let mut h = iu.wrapping_mul(0x8da6_b343) ^ ju.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f64 / 16_777_216.0 - 0.5
}

/// Unit value noise at (u, v), periodic in v over `cells`, and its partial derivatives: [h, dh/du, dh/dv], wallNoise in core/wallsurface.js.
pub fn wall_noise(u: f64, v: f64, cells: u32, seed: u32) -> [f64; 3] {
    let fiu = u.floor();
    let fiv = v.floor();
    let fu = u - fiu;
    let fv = v - fiv;
    let iu = fiu as i64;
    let n = cells as i64;
    let j0 = ((fiv as i64 % n) + n) % n;
    let j1 = (j0 + 1) % n;
    let a = lattice_value(iu, j0, seed);
    let b = lattice_value(iu + 1, j0, seed);
    let c = lattice_value(iu, j1, seed);
    let d = lattice_value(iu + 1, j1, seed);
    let su = fu * fu * (3.0 - 2.0 * fu);
    let sv = fv * fv * (3.0 - 2.0 * fv);
    let du = 6.0 * fu * (1.0 - fu);
    let dv = 6.0 * fv * (1.0 - fv);
    let h0 = a + (b - a) * su;
    let h1 = c + (d - c) * su;
    [h0 + (h1 - h0) * sv, du * ((b - a) * (1.0 - sv) + (d - c) * sv), dv * ((c - a) * (1.0 - su) + (d - b) * su)]
}

/// True when a wall's waviness is above 0, so its wall paths are laid out as facet cells (PATH_WAVY).
pub fn has_waviness(wall: &Wall) -> bool {
    wall.waviness_rad > 0.0
}

/// The slopes of the wavy wall at a hit point, [H_z, H_s] in radians, wallSlopes in core/wallsurface.js; [0, 0] on a smooth wall.
pub fn wall_slopes(wall: &Wall, hit: &Vec3) -> [f64; 2] {
    if !(wall.waviness_rad > 0.0) {
        return [0.0, 0.0];
    }
    let r = hit[0].hypot(hit[1]);
    let cells = wall_cells(wall.radius_mm, wall.waviness_mm);
    let l = wall.waviness_mm;
    let theta = hit[1].atan2(hit[0]);
    let v = (theta / (2.0 * std::f64::consts::PI) + 0.5) * cells as f64;
    let [_, hu, hv] = wall_noise(hit[2] / l, v, cells, wall.seed);
    let k = wall.waviness_rad / noise_slope_rms();
    [k * hu, (k * l * hv * cells as f64) / (2.0 * std::f64::consts::PI * r)]
}

/// The inward normal of a wall at a hit point from the smooth inward normal n0, tilted by the slopes tz along the axis and ts around the circumference in radians, wallTiltedNormal in core/wallsurface.js.
pub fn wall_tilted_normal(hit: &Vec3, n0: Vec3, tz: f64, ts: f64) -> Vec3 {
    if tz == 0.0 && ts == 0.0 {
        return n0;
    }
    let r = hit[0].hypot(hit[1]);
    let et = [-hit[1] / r, hit[0] / r];
    let x = n0[0] - ts * et[0];
    let y = n0[1] - ts * et[1];
    let z = n0[2] - tz;
    let len = (x * x + y * y + z * z).sqrt();
    [x / len, y / len, z / len]
}

/// Bessel function of the first kind J_m(x) for an integer m by the midpoint rule with BESSEL_SAMPLES points, besselJ in core/wallsurface.js.
pub fn bessel_j(m: i32, x: f64) -> f64 {
    let mut s = 0.0;
    for i in 0..BESSEL_SAMPLES {
        let t = ((i as f64 + 0.5) * std::f64::consts::PI) / BESSEL_SAMPLES as f64;
        s += (m as f64 * t - x * t.sin()).cos();
    }
    s / BESSEL_SAMPLES as f64
}

/// Groove order m of a wall as a thin sinusoidal phase grating, grooveOrder in core/wallsurface.js: the direction and the order's share J_m(phi)^2, or None when the order is evanescent.
pub fn groove_order(wall: &Wall, spec: &Vec3, cos_i: f64, hit: &Vec3, lambda_nm: f64, m: i32) -> Option<(Vec3, f64)> {
    let lam = lambda_nm * 1e-6;
    let phi = (4.0 * std::f64::consts::PI * wall.groove_depth_um * 1e-3 * cos_i) / lam;
    let j = bessel_j(m, phi);
    let dz = spec[2] + (m as f64 * lam) / wall.groove_mm;
    let r = hit[0].hypot(hit[1]);
    let er = [hit[0] / r, hit[1] / r];
    let et = [-hit[1] / r, hit[0] / r];
    let dt = spec[0] * et[0] + spec[1] * et[1];
    let rest = 1.0 - dz * dz - dt * dt;
    if !(rest > 0.0) {
        return None;
    }
    let dr = -rest.sqrt();
    Some(([dr * er[0] + dt * et[0], dr * er[1] + dt * et[1], dz], j * j))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bessel_values_match_the_tables() {
        // Abramowitz and Stegun, table 9.1.
        assert!((bessel_j(0, 1.0) - 0.765_197_686_6).abs() < 1e-9);
        assert!((bessel_j(1, 1.0) - 0.440_050_585_7).abs() < 1e-9);
        assert!((bessel_j(-1, 1.0) + 0.440_050_585_7).abs() < 1e-9);
        let s: f64 = (-30..=30).map(|k| bessel_j(k, 7.3).powi(2)).sum();
        assert!((s - 1.0).abs() < 1e-12, "{s}");
    }

    #[test]
    fn lattice_values_match_the_javascript() {
        // Values of latticeValue in core/wallsurface.js, also checked in tests/wallsurface.test.js.
        assert_eq!(lattice_value(0, 0, 1), -0.07215380668640137);
        assert_eq!(lattice_value(-3, 7, 9), 0.27350473403930664);
        let n = wall_noise(1.3, 2.7, 5, 4);
        assert!((n[0] + 0.0769985687446594).abs() < 1e-15 && (n[1] - 0.4878105099678039).abs() < 1e-15 && (n[2] + 0.009174913930892939).abs() < 1e-15, "{n:?}");
    }

    #[test]
    fn a_tilted_normal_leans_by_the_slopes() {
        let hit = [12.0, 0.0, 5.0];
        let n0 = [-1.0, 0.0, 0.0];
        assert_eq!(wall_tilted_normal(&hit, n0, 0.0, 0.0), n0);
        let n = wall_tilted_normal(&hit, n0, 0.03, -0.02);
        // e_theta at (12, 0) is (0, 1, 0): the normal leans by -tz along z and by -ts along e_theta.
        let l = (1.0f64 + 0.03 * 0.03 + 0.02 * 0.02).sqrt();
        assert!((n[0] + 1.0 / l).abs() < 1e-15 && (n[1] - 0.02 / l).abs() < 1e-15 && (n[2] + 0.03 / l).abs() < 1e-15, "{n:?}");
    }
}
