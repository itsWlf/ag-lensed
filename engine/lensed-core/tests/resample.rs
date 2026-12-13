// Checks of the output scales and the upsampling of a layer drawn at a reduced size (lensed_core::resample), the CPU reference of kernels/resample.wgsl.
// The reference kernels are written out from their published closed forms: the uniform cubic B-spline (de Boor, A Practical Guide to Splines, 1978), which is the Mitchell and Netravali filter with B = 1 and C = 0, and the cubic convolution kernel of Keys, "Cubic convolution interpolation for digital image processing", IEEE Trans. ASSP 29(6), 1981, with a = -1/2, which is B = 0 and C = 1/2.

use lensed_core::resample::{
    flare_size, ghost_drawn_size, mitchell_netravali, pattern_drawn_size, plate_effects_size, resample, scaled, taps, OutputFilter, TAPS,
};
use lensed_core::Rig;

// The uniform cubic B-spline: 2/3 - x^2 + |x|^3 / 2 inside 1, (2 - |x|)^3 / 6 inside 2, 0 beyond.
fn bspline(x: f64) -> f64 {
    let a = x.abs();
    if a < 1.0 {
        2.0 / 3.0 - a * a + a * a * a / 2.0
    } else if a < 2.0 {
        (2.0 - a).powi(3) / 6.0
    } else {
        0.0
    }
}

// The kernel of Keys (1981) with a = -1/2.
fn keys(x: f64) -> f64 {
    let a = -0.5;
    let s = x.abs();
    if s < 1.0 {
        (a + 2.0) * s * s * s - (a + 3.0) * s * s + 1.0
    } else if s < 2.0 {
        a * s * s * s - 5.0 * a * s * s + 8.0 * a * s - 4.0 * a
    } else {
        0.0
    }
}

// Offsets over the support and past it, with the knots.
fn offsets() -> Vec<f64> {
    (-2600..=2600).map(|i| i as f64 / 1000.0).chain([-2.0, -1.0, 0.0, 1.0, 2.0]).collect()
}

#[test]
fn the_cubic_filter_is_the_cubic_b_spline() {
    for x in offsets() {
        assert!((OutputFilter::Cubic.weight(x) - bspline(x)).abs() < 1e-15, "x = {x}");
    }
    assert_eq!(OutputFilter::Cubic.bc(), (1.0, 0.0));
    assert_eq!(OutputFilter::from_name("cubic"), Some(OutputFilter::Cubic));
    assert_eq!(OutputFilter::from_name("lanczos"), None);
    assert_eq!(OutputFilter::Cubic.name(), "cubic");
}

// The cubic Hermite with zero end slopes: 2|x|^3 - 3x^2 + 1 inside 1, 0 beyond.
fn hermite(x: f64) -> f64 {
    let a = x.abs();
    if a < 1.0 {
        2.0 * a * a * a - 3.0 * a * a + 1.0
    } else {
        0.0
    }
}

#[test]
fn the_hermite_filter_interpolates() {
    for x in offsets() {
        assert!((OutputFilter::Hermite.weight(x) - hermite(x)).abs() < 1e-15, "x = {x}");
    }
    assert_eq!(OutputFilter::from_name("hermite"), Some(OutputFilter::Hermite));
    // At an output pixel centered on a source pixel the source value comes back.
    let src = image(6, 4, 3);
    let out = resample(&src, 6, 4, 3, 18, 12, OutputFilter::Hermite);
    for y in 0..4u32 {
        for x in 0..6u32 {
            for c in 0..3u32 {
                let (a, b) = (out[(((3 * y + 1) * 18 + 3 * x + 1) * 3 + c) as usize], src[((y * 6 + x) * 3 + c) as usize]);
                assert!((a - b).abs() <= 1e-6 * b.abs().max(1.0), "{x}, {y}: {a} against {b}");
            }
        }
    }
}

#[test]
fn the_family_gives_the_keys_kernel_at_b_0_c_one_half() {
    // The two polynomials are arranged differently, and near 2 their terms of up to 16 cancel, so they agree to a few units of rounding of those terms.
    for x in offsets() {
        let (a, b) = (mitchell_netravali(x, 0.0, 0.5), keys(x));
        assert!((a - b).abs() < 16.0 * 8.0 * f64::EPSILON, "x = {x}: {a} against {b}");
    }
}

#[test]
fn the_cubic_weights_are_never_negative_and_sum_to_one() {
    for (src, dst) in [(240, 1920), (60, 480), (7, 13), (1, 5), (135, 270), (101, 808)] {
        for i in 0..dst {
            for filter in [OutputFilter::Cubic, OutputFilter::Hermite] {
                let (_, w) = taps(i, src, dst, filter);
                assert!(w.iter().all(|&v| v >= 0.0), "{filter:?}, {src} to {dst}, pixel {i}: {w:?}");
                assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-14, "{filter:?}, {src} to {dst}, pixel {i}: {w:?}");
            }
        }
    }
}

// The upsampled image computed as the definition reads, one output value at a time, with the closed form B-spline.
fn reference(src: &[f32], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<f32> {
    let mut out = vec![0f32; (dw * dh * 3) as usize];
    for oy in 0..dh {
        let y = (oy as f64 + 0.5) * sh as f64 / dh as f64 - 0.5;
        for ox in 0..dw {
            let x = (ox as f64 + 0.5) * sw as f64 / dw as f64 - 0.5;
            for c in 0..3 {
                let mut v = 0.0;
                for j in (y.floor() as i64 - 1)..=(y.floor() as i64 + 2) {
                    for i in (x.floor() as i64 - 1)..=(x.floor() as i64 + 2) {
                        let (ci, cj) = (i.clamp(0, sw as i64 - 1) as usize, j.clamp(0, sh as i64 - 1) as usize);
                        v += bspline(x - i as f64) * bspline(y - j as f64) * src[(cj * sw as usize + ci) * 3 + c] as f64;
                    }
                }
                out[((oy * dw + ox) * 3 + c as u32) as usize] = v as f32;
            }
        }
    }
    out
}

// A deterministic image of positive values with sharp spots, as a flare layer has.
fn image(w: u32, h: u32, seed: u32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(2654435761).wrapping_add(1);
    (0..w * h * 3)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let u = s as f32 / u32::MAX as f32;
            if u > 0.97 {
                1000.0 * u
            } else {
                u
            }
        })
        .collect()
}

#[test]
fn resample_matches_the_definition() {
    for (sw, sh, k) in [(17u32, 11u32, 2u32), (12, 9, 4), (5, 7, 8), (30, 20, 3)] {
        let src = image(sw, sh, sw * 31 + sh);
        let (dw, dh) = (sw * k, sh * k);
        let got = resample(&src, sw, sh, 3, dw, dh, OutputFilter::Cubic);
        let want = reference(&src, sw, sh, dw, dh);
        let worst = got.iter().zip(&want).map(|(a, b)| ((a - b).abs() / b.abs().max(1.0)) as f64).fold(0.0, f64::max);
        assert!(worst < 1e-6, "{sw} by {sh} times {k}: largest relative difference {worst:e}");
    }
    // A size that is not a multiple of the source's, as the rounded layer sizes are.
    let src = image(23, 13, 7);
    let got = resample(&src, 23, 13, 3, 91, 50, OutputFilter::Cubic);
    let want = reference(&src, 23, 13, 91, 50);
    let worst = got.iter().zip(&want).map(|(a, b)| ((a - b).abs() / b.abs().max(1.0)) as f64).fold(0.0, f64::max);
    assert!(worst < 1e-6, "23 by 13 to 91 by 50: largest relative difference {worst:e}");
    assert_eq!(TAPS, 4);
}

#[test]
fn a_uniform_layer_stays_uniform() {
    let src = vec![2.5f32; 9 * 6 * 3];
    for (dw, dh) in [(18, 12), (36, 24), (72, 48), (31, 17)] {
        let out = resample(&src, 9, 6, 3, dw, dh, OutputFilter::Cubic);
        assert!(out.iter().all(|&v| (v - 2.5).abs() < 1e-6), "{dw} by {dh}");
    }
}

// The sum of every value of an image.
fn total(v: &[f32]) -> f64 {
    v.iter().map(|&x| x as f64).sum()
}

#[test]
fn an_integer_factor_keeps_the_energy_of_light_away_from_the_edges() {
    // Each source pixel two or more pixels from the edge gives k^2 output pixels a total weight of exactly k^2 (the weights at the k phases sum to 1 per axis), so the mean is kept up to float rounding.
    for k in [2u32, 4, 8] {
        let (sw, sh) = (40u32, 24u32);
        let mut src = image(sw, sh, k);
        for y in 0..sh {
            for x in 0..sw {
                if x < 2 || y < 2 || x >= sw - 2 || y >= sh - 2 {
                    for c in 0..3 {
                        src[((y * sw + x) * 3 + c) as usize] = 0.0;
                    }
                }
            }
        }
        let out = resample(&src, sw, sh, 3, sw * k, sh * k, OutputFilter::Cubic);
        let (a, b) = (total(&src) / (sw * sh) as f64, total(&out) / (sw * sh * k * k) as f64);
        println!("factor {k}, light away from the edges: mean {a:.9} drawn, {b:.9} upsampled, relative difference {:e}", (b - a) / a);
        assert!(((b - a) / a).abs() < 1e-6, "factor {k}: mean {a} drawn, {b} upsampled");
    }
}

#[test]
fn the_mean_of_light_at_the_edges() {
    // With light on the edge pixels the nearest edge pixel stands in for the pixels past the edge, which moves the mean; the change is printed, not bounded.
    for k in [2u32, 4, 8] {
        let (sw, sh) = (240u32, 135u32);
        let src = image(sw, sh, 100 + k);
        let out = resample(&src, sw, sh, 3, sw * k, sh * k, OutputFilter::Cubic);
        let (a, b) = (total(&src) / (sw * sh) as f64, total(&out) / (sw * sh * k * k) as f64);
        println!("factor {k}, light over the whole layer: mean {a:.9} drawn, {b:.9} upsampled, relative difference {:e}", (b - a) / a);
        assert!(b > 0.0 && out.iter().all(|&v| v >= 0.0));
    }
}

#[test]
fn the_drawn_sizes_follow_the_output_scales() {
    let mut rig = Rig::default_normalized();
    assert_eq!((rig.render.flare_output, rig.render.plate_effects_output, rig.render.output_filter.as_str()), (1.0, 1.0, "hermite"));
    assert_eq!(OutputFilter::default(), OutputFilter::Hermite);
    for (cols, rows) in [(1920u32, 1280u32), (1920, 1080), (4096, 2160), (1001, 557), (3, 2)] {
        rig.sensor.cols = cols;
        rig.sensor.rows = rows;
        for gs in [1.0, 0.5, 0.25, 0.125, 0.0625] {
            rig.render.ghost_scale = gs;
            rig.render.pattern_scale = gs;
            rig.render.flare_output = 1.0;
            let full_ghost = [scaled(cols, gs), scaled(rows, gs)];
            // At Full the drawn sizes are the layers' own sizes.
            assert_eq!(ghost_drawn_size(&rig), full_ghost);
            assert_eq!(pattern_drawn_size(&rig), full_ghost);
            assert_eq!(flare_size(&rig), [cols, rows]);
            for f in [0.5, 0.25, 0.125] {
                rig.render.flare_output = f;
                let g = ghost_drawn_size(&rig);
                assert!(g[0] <= full_ghost[0] && g[1] <= full_ghost[1], "{cols} by {rows}, ghost scale {gs}, flare output {f}: {g:?} against {full_ghost:?}");
                assert_eq!(flare_size(&rig), [scaled(cols, f), scaled(rows, f)]);
            }
        }
    }
    let mut rig = Rig::default_normalized();
    rig.render.plate_effects_output = 0.25;
    // No plate effect: the plate stays at the sensor resolution.
    assert_eq!(plate_effects_size(&rig), [rig.sensor.cols, rig.sensor.rows]);
    rig.lens_blur.enabled = true;
    assert_eq!(plate_effects_size(&rig), [480, 320]);
    rig.lens_blur.enabled = false;
    rig.render.primary_source = "relensed".into();
    assert_eq!(plate_effects_size(&rig), [480, 320]);
}
