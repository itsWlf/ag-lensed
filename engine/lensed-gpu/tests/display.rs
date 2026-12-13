// Engine::display against the float readback: the RGBA8 display frame is the linear composite (or the sensor response image) sampled at the display's pixel centers and sRGB encoded, as the browser engine's canvas shows it.
// The reference here encodes Engine::readback on the CPU with the same bilinear sampling (texel centers, clamp to edge), the sRGB transfer function (IEC 61966-2-1), and the display dither of the kernels, rounded to 8 bits.
// The scenes are the gate scenes of the Double Gauss at its 1920 by 1280 sensor: the test emitter alone (the composite) and with every artifact section on (the sensor response replaces the composite).
// At least 99.9 percent of the pixels must agree within one code value; the GPU and the CPU round pow and the bilinear weights differently in the last bits.

use lensed_gpu::display::display_fit;
use lensed_gpu::{Engine, EngineOptions, Image, LayerGains, View};
use lensed_pack::gate::{self, STAGE_FLAGS};
use std::path::PathBuf;

fn scene(name: &str) -> lensed_pack::PackedScene {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let (scene, stages): (&str, &[&str]) = if name == "bare" { ("emitter", &[]) } else { (name, &STAGE_FLAGS) };
    lensed_pack::pack_scene(&gate::scene(scene, &raw, stages, 512, 3).expect("gate scene")).expect("pack")
}

fn srgb(v: f32) -> f64 {
    let c = if v.is_nan() { 0.0 } else { (v as f64).clamp(0.0, 1.0) };
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

// ditherHash of kernels/composite.wgsl.
fn dither_hash(x: u32) -> u32 {
    let mut h = x;
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}

// dither8 of kernels/composite.wgsl for display pixel (x, y), in code values.
fn dither8(encoded: f64, x: u32, y: u32) -> f64 {
    let seed = dither_hash(x ^ dither_hash(y));
    let a = (dither_hash(seed) >> 8) as f64 / 16777216.0;
    let b = (dither_hash(seed ^ 0x9e3779b9) >> 8) as f64 / 16777216.0;
    let amplitude = (encoded.min(1.0 - encoded) * 255.0).clamp(0.0, 1.0);
    (encoded + (a - b) * amplitude / 255.0) * 255.0
}

// rolloff of kernels/composite.wgsl, the highlight rolloff view transform.
fn rolloff(c: [f64; 3]) -> [f64; 3] {
    let shoulder = 0.8;
    let mut c = c;
    let lo = c[0].min(c[1]).min(c[2]);
    if lo < 0.0 {
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        if y <= 0.0 {
            return [0.0; 3];
        }
        let k = -lo / (y - lo);
        c = c.map(|v| v + (y - v) * k);
    }
    let m = c[0].max(c[1]).max(c[2]);
    if m <= shoulder {
        return c;
    }
    let t = shoulder + (1.0 - shoulder) * (1.0 - (-(m - shoulder) / (1.0 - shoulder)).exp());
    let w = 1.0 - shoulder / m;
    c.map(|v| v * (t / m) * (1.0 - w) + t * w)
}

// The CPU reference of a display of w by h pixels: the image fit inside it, sampled bilinearly at the pixel centers, with a black border; with_rolloff applies the highlight rolloff before encoding.
fn reference(image: &Image, w: u32, h: u32, with_rolloff: bool) -> Vec<f64> {
    let fit = display_fit([image.width, image.height], [w, h]);
    let (sw, sh) = (image.width as i64, image.height as i64);
    let at = |x: i64, y: i64, c: usize| image.data[((y.clamp(0, sh - 1) * sw + x.clamp(0, sw - 1)) * 3) as usize + c] as f64;
    let mut out = vec![0.0; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            out[o + 3] = 255.0;
            let u = ((x as f64 + 0.5) / w as f64 - 0.5) / fit[0] as f64 + 0.5;
            let v = ((y as f64 + 0.5) / h as f64 - 0.5) / fit[1] as f64 + 0.5;
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let tx = u * sw as f64 - 0.5;
            let ty = v * sh as f64 - 0.5;
            let (bx, by) = (tx.floor(), ty.floor());
            let (fx, fy) = (tx - bx, ty - by);
            let (x0, y0) = (bx as i64, by as i64);
            let mut linear = [0.0; 3];
            for (c, l) in linear.iter_mut().enumerate() {
                let a = at(x0, y0, c) + (at(x0 + 1, y0, c) - at(x0, y0, c)) * fx;
                let b = at(x0, y0 + 1, c) + (at(x0 + 1, y0 + 1, c) - at(x0, y0 + 1, c)) * fx;
                *l = (a + (b - a) * fy) as f32 as f64;
            }
            if with_rolloff {
                linear = rolloff(linear);
            }
            for (c, l) in linear.iter().enumerate() {
                out[o + c] = dither8(srgb(*l as f32), x, y);
            }
        }
    }
    out
}

// Fraction of pixels whose channels all lie within one code value of the reference, and the largest difference.
fn agreement(frame: &[u8], reference: &[f64]) -> (f64, f64) {
    let mut good = 0usize;
    let mut worst = 0.0f64;
    for (p, q) in frame.chunks(4).zip(reference.chunks(4)) {
        let d = (0..4).map(|c| (p[c] as f64 - q[c]).abs()).fold(0.0, f64::max);
        worst = worst.max(d);
        if d <= 1.0 {
            good += 1;
        }
    }
    (good as f64 / (frame.len() / 4) as f64, worst)
}

fn check(name: &str, with_rolloff: bool) {
    let mut e = match Engine::new(EngineOptions::default()) {
        Ok(e) => e,
        Err(err) => {
            println!("skipped: no engine ({err})");
            return;
        }
    };
    e.set_scene(scene(name)).expect("set_scene");
    let view = View {
        exposure: Some(3.0),
        layer_gains: LayerGains { primary: 0.5, ghost: 2.0, plate_on: true, plate_gain: 1.0 },
        rolloff: with_rolloff,
        ..Default::default()
    };
    for size in [[1920, 1280], [1200, 800], [700, 600]] {
        let frame = e.display(&view, size).expect("display");
        assert_eq!((frame.width, frame.height), (size[0], size[1]));
        assert_eq!(frame.rgba.len(), (size[0] * size[1] * 4) as usize);
        let image = e.readback(3.0).expect("readback");
        let (fraction, worst) = agreement(&frame.rgba, &reference(&image, size[0], size[1], with_rolloff));
        println!("{name} rolloff {with_rolloff} {} by {}: {:.5} of pixels within one code value, largest difference {worst}", size[0], size[1], fraction);
        assert!(fraction >= 0.999, "{name} at {size:?}: {fraction} of pixels within one code value");
    }
}

#[test]
fn display_matches_the_encoded_composite() {
    check("bare", false);
}

#[test]
fn display_matches_the_encoded_response_image() {
    check("emitter", false);
}

#[test]
fn rolloff_display_matches_the_encoded_composite() {
    check("bare", true);
}

#[test]
fn rolloff_display_matches_the_encoded_response_image() {
    check("emitter", true);
}

// The rolloff never leaves a channel negative, keeps colors below the shoulder, and takes light far over the top to white, whatever its hue.
#[test]
fn rolloff_goes_to_white_and_keeps_the_low_range() {
    assert_eq!(rolloff([0.5, 0.25, 0.1]), [0.5, 0.25, 0.1]);
    let magenta = rolloff([16370.7, -2115.9, 34393.2]);
    assert!(magenta.iter().all(|&v| v > 0.999 && v <= 1.0), "{magenta:?}");
    let red = rolloff([2.0, 0.0, 0.0]);
    assert!(red[0] > red[1] && red[1] > 0.5 && red[1] == red[2], "{red:?}");
    assert_eq!(rolloff([-1.0, -0.5, 0.2]), [0.0; 3]);
}
