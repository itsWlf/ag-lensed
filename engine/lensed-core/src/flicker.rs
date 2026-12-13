//! Source flicker: a per source brightness gain for one frame, applied to each emitter's radiance before anything is drawn.
//! The model, its sources, and the source identity rules are documented in docs/schema/flicker.md; tests/js_parity.rs compares the gains with the frozen values of tests/fixtures/js_core.json.

use std::borrow::Cow;
use std::f64::consts::PI;

use crate::rig::{Flicker, Rig};
use crate::sources::Emitter;

/// Sines per noise kind.
pub const FLICKER_COMPONENTS: usize = 4;

/// Hash slot of the mains phase.
pub const SLOT_MAINS: u32 = 0;

/// Hash slot base of the organic noise: frequency jitters at base + k, phases at base + 8 + k.
pub const SLOT_ORGANIC: u32 = 16;

/// Hash slot base of the twinkle noise.
pub const SLOT_TWINKLE: u32 = 32;

/// Values of flicker.mains.lineHz.
pub const FLICKER_LINE_HZ: &[f64] = &[50.0, 60.0];

const TWO_POW_32: f64 = 4294967296.0;

/// 32 bit integer hash (the lowbias32 finalizer of Wellons, "Hash function prospector", 2018).
pub fn mix32(x: u32) -> u32 {
    let mut h = x;
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}

/// 32 bit FNV-1a hash of the UTF-8 bytes of a string.
pub fn fnv1a32(text: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in text.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// The stream every source shares, the hash of the empty string.
pub fn common_stream() -> u32 {
    fnv1a32("")
}

/// Random number in [0, 1) of a seed, a stream hash, and a slot.
pub fn flicker_unit(seed: u32, stream: u32, slot: u32) -> f64 {
    mix32(mix32(mix32(seed) ^ stream) ^ slot) as f64 / TWO_POW_32
}

/// The key that identifies an emitter across frames: "track:<trackId>", "light:<lightPath>", "manual:<manualIndex>", or "emitter:<index>", in that order of preference.
pub fn flicker_source_key(e: &Emitter, index: usize) -> String {
    if let Some(id) = e.track_id {
        return format!("track:{id}");
    }
    if let Some(path) = e.light_path.as_deref().filter(|p| !p.is_empty()) {
        return format!("light:{path}");
    }
    if let Some(i) = e.manual_index {
        return format!("manual:{i}");
    }
    format!("emitter:{index}")
}

/// Start of frame n's exposure and the exposure time, in seconds.
pub fn exposure_window(fl: &Flicker, frame: f64) -> (f64, f64) {
    (frame / fl.fps, fl.shutter_angle / 360.0 / fl.fps)
}

/// Mean of |sin(pi x)| over [x0, x0 + dx] (x in half periods), dx > 0.
pub fn mean_abs_sin(x0: f64, dx: f64) -> f64 {
    let r0 = x0 - x0.floor();
    let x1 = r0 + dx;
    let k = x1.floor();
    let big_f = |kk: f64, r: f64| 2.0 * kk + 1.0 - (PI * r).cos();
    (big_f(k, x1 - k) - big_f(0.0, r0)) / (PI * dx)
}

/// The mains factor over the exposure window of frame n for phase fraction p.
pub fn mains_factor(fl: &Flicker, frame: f64, p: f64) -> f64 {
    let d = fl.mains.amount;
    if d == 0.0 {
        return 1.0;
    }
    let (t0, t) = exposure_window(fl, frame);
    let f = fl.mains.line_hz;
    let avg = mean_abs_sin(2.0 * f * t0 + 2.0 * p, 2.0 * f * t);
    (1.0 - d + d * avg) / (1.0 - d + (2.0 * d) / PI)
}

/// The noise N of one kind over the exposure window of frame n, in [-1, 1], for its component jitters j and phase fractions p.
pub fn noise_value(speed_hz: f64, frame: f64, fl: &Flicker, j: &[f64; FLICKER_COMPONENTS], p: &[f64; FLICKER_COMPONENTS]) -> f64 {
    let (t0, t) = exposure_window(fl, frame);
    let t_mid = t0 + t / 2.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for k in 0..FLICKER_COMPONENTS {
        let a = 2f64.powi(-(k as i32));
        let g = speed_hz * 2f64.powi(k as i32) * (0.8 + 0.4 * j[k]);
        let cycles = g * t_mid + p[k];
        let x = PI * g * t;
        let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
        sum += a * (2.0 * PI * (cycles - cycles.floor())).sin() * sinc;
        norm += a;
    }
    sum / norm
}

// Phase fraction and frequency jitter of one slot for a source stream.
fn blend(fl: &Flicker, stream: u32, slot: u32) -> (f64, f64) {
    let v = fl.variation;
    let c = flicker_unit(fl.seed, common_stream(), slot);
    let s = flicker_unit(fl.seed, stream, slot);
    (c + v * s, c + v * (s - c))
}

// The noise factor 1 + amount * N of one kind for a source stream.
fn noise_factor(fl: &Flicker, amount: f64, speed_hz: f64, base: u32, stream: u32, frame: f64) -> f64 {
    if amount == 0.0 {
        return 1.0;
    }
    let mut j = [0.0; FLICKER_COMPONENTS];
    let mut p = [0.0; FLICKER_COMPONENTS];
    for k in 0..FLICKER_COMPONENTS {
        j[k] = blend(fl, stream, base + k as u32).1;
        p[k] = blend(fl, stream, base + 8 + k as u32).0;
    }
    1.0 + amount * noise_value(speed_hz, frame, fl, &j, &p)
}

/// The brightness gain of the source named `source_key` at frame number `frame`; 1 when flicker is off.
pub fn flicker_gain(rig: &Rig, source_key: &str, frame: f64) -> f64 {
    if !rig.flicker.enabled {
        return 1.0;
    }
    section_gain(&rig.flicker, source_key, frame)
}

/// flicker_gain for a flicker section, whether or not it is enabled.
pub fn section_gain(fl: &Flicker, source_key: &str, frame: f64) -> f64 {
    let n = if frame.is_finite() { frame } else { 0.0 };
    let stream = fnv1a32(source_key);
    let mains = mains_factor(fl, n, blend(fl, stream, SLOT_MAINS).0);
    mains
        * noise_factor(fl, fl.organic.amount, fl.organic.speed_hz, SLOT_ORGANIC, stream, n)
        * noise_factor(fl, fl.twinkle.amount, fl.twinkle.speed_hz, SLOT_TWINKLE, stream, n)
}

/// The emitters of frame `frame` with the flicker gain applied: each a copy with its radiance scaled and flicker_gain set to the gain.
/// With flicker off the list is borrowed unchanged.
pub fn flicker_emitters<'a>(rig: &Rig, emitters: &'a [Emitter], frame: f64) -> Cow<'a, [Emitter]> {
    if !rig.flicker.enabled {
        return Cow::Borrowed(emitters);
    }
    Cow::Owned(
        emitters
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let g = flicker_gain(rig, &flicker_source_key(e, i), frame);
                Emitter { radiance: [e.radiance[0] * g, e.radiance[1] * g, e.radiance[2] * g], flicker_gain: Some(g), ..e.clone() }
            })
            .collect(),
    )
}
