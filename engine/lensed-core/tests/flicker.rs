//! Source flicker (docs/schema/flicker.md): the gain of a source over frames, read from the flicker section of a rig.

use std::f64::consts::PI;

use lensed_core::flicker::{exposure_window, flicker_emitters, flicker_gain, flicker_source_key, mains_factor, mean_abs_sin, noise_value, FLICKER_COMPONENTS};
use lensed_core::rig::{validate_rig, Rig};
use lensed_core::Emitter;
use serde_json::{json, Value};

const KEYS: [&str; 5] = ["track:0", "track:7", "light:/World/lamp", "manual:0", "emitter:3"];

// A normalized default rig with its flicker section replaced by `patch` over an enabled section with every amount 0.
fn rig_with(patch: Value) -> Rig {
    let mut flicker = json!({ "enabled": true, "fps": 24, "shutterAngle": 180, "seed": 3, "variation": 1, "mains": { "amount": 0, "lineHz": 60 }, "organic": { "amount": 0, "speedHz": 2 }, "twinkle": { "amount": 0, "speedHz": 10 } });
    for (k, v) in patch.as_object().unwrap() {
        match v.as_object() {
            Some(inner) => inner.iter().for_each(|(ik, iv)| flicker[k][ik] = iv.clone()),
            None => flicker[k] = v.clone(),
        }
    }
    let mut raw = Rig::default_normalized().to_value();
    raw["flicker"] = flicker;
    Rig::from_value(&raw).expect("rig").normalize().expect("normalized rig")
}

fn mean_gain(rig: &Rig, key: &str, frames: usize) -> f64 {
    (0..frames).map(|n| flicker_gain(rig, key, n as f64)).sum::<f64>() / frames as f64
}

#[test]
fn defaults_are_off_and_neutral_and_validation_rejects_bad_values() {
    let rig = Rig::default_normalized();
    assert!(!rig.flicker.enabled);
    assert_eq!(rig.flicker.mains.amount, 0.0);
    assert_eq!(rig.flicker.organic.amount, 0.0);
    assert_eq!(rig.flicker.twinkle.amount, 0.0);
    let mut old = rig.to_value();
    old.as_object_mut().unwrap().remove("flicker");
    let filled = Rig::from_value(&old).unwrap().normalize().unwrap();
    assert_eq!(filled.to_value()["flicker"], rig.to_value()["flicker"], "a rig without the section gets the defaults");
    let bad = |flicker: Value, prefix: &str| {
        let mut raw = rig.to_value();
        raw["flicker"] = flicker;
        let errors = validate_rig(&raw).errors;
        assert!(errors.iter().any(|e| e.starts_with(prefix)), "{prefix}: {errors:?}");
    };
    bad(json!({ "fps": 0 }), "flicker:");
    bad(json!({ "shutterAngle": 400 }), "flicker:");
    bad(json!({ "variation": 1.5 }), "flicker:");
    bad(json!({ "seed": -1 }), "flicker:");
    bad(json!({ "mains": { "lineHz": 55 } }), "flicker.mains");
    bad(json!({ "organic": { "amount": 2 } }), "flicker.organic");
    bad(json!({ "twinkle": { "speedHz": 0 } }), "flicker.twinkle");
    let mut raw = rig.to_value();
    raw["flicker"] = json!({ "enabled": true, "mains": { "amount": 1, "lineHz": 50 } });
    assert!(validate_rig(&raw).ok);
}

#[test]
fn flicker_off_or_every_amount_zero_gives_exactly_one() {
    let off = rig_with(json!({ "enabled": false, "mains": { "amount": 1 }, "organic": { "amount": 1 }, "twinkle": { "amount": 1 } }));
    let zero = rig_with(json!({}));
    for key in KEYS {
        for n in [0.0, 1.0, 5.0, 1001.0, 123457.0] {
            assert_eq!(flicker_gain(&off, key, n), 1.0);
            assert_eq!(flicker_gain(&zero, key, n), 1.0);
        }
    }
    let list = vec![Emitter { dir: [0.0, 0.0, -1.0], radiance: [1.0, 2.0, 3.0], ..Default::default() }];
    assert!(matches!(flicker_emitters(&off, &list, 4.0), std::borrow::Cow::Borrowed(_)), "flicker off returns the same list");
}

#[test]
fn the_mean_over_many_frames_is_one_for_each_kind() {
    let kinds = [
        ("mains", rig_with(json!({ "fps": 23.976, "mains": { "amount": 1 } }))),
        ("mains50", rig_with(json!({ "fps": 24, "mains": { "amount": 0.7, "lineHz": 50 } }))),
        ("organic", rig_with(json!({ "organic": { "amount": 1, "speedHz": 1.3 } }))),
        ("twinkle", rig_with(json!({ "twinkle": { "amount": 1, "speedHz": 9 } }))),
    ];
    for (name, rig) in &kinds {
        for key in KEYS {
            let m = mean_gain(rig, key, 24000);
            assert!((m - 1.0).abs() < 5e-3, "{name} {key}: mean {m}");
        }
    }
}

#[test]
fn the_mains_closed_form_matches_a_numeric_integral_over_the_shutter() {
    for (fps, angle, line_hz, d) in [(24.0, 180.0, 60.0, 1.0), (23.976, 172.8, 60.0, 0.6), (25.0, 360.0, 50.0, 0.3), (30.0, 11.25, 60.0, 0.9)] {
        let rig = rig_with(json!({ "fps": fps, "shutterAngle": angle, "mains": { "amount": d, "lineHz": line_hz } }));
        let fl = &rig.flicker;
        for n in [0.0, 3.0, 17.0, 1001.0] {
            for p in [0.0, 0.13, 0.71] {
                let (t0, exposure) = exposure_window(fl, n);
                let steps = 20000;
                let mut s = 0.0;
                for i in 0..steps {
                    let t = t0 + ((i as f64 + 0.5) / steps as f64) * exposure;
                    s += (1.0 - d + d * (2.0 * PI * line_hz * t + 2.0 * PI * p).sin().abs()) / (1.0 - d + (2.0 * d) / PI);
                }
                let numeric = s / steps as f64;
                let closed = mains_factor(fl, n, p);
                assert!((closed - numeric).abs() < 1e-6, "fps {fps} angle {angle} frame {n} phase {p}: {closed} vs {numeric}");
            }
        }
    }
    // The mean of |sin| over a whole number of half periods is 2 / pi from any start.
    for x0 in [0.0, 0.3, 7.9] {
        assert!((mean_abs_sin(x0, 3.0) - 2.0 / PI).abs() < 1e-12);
    }
}

#[test]
fn the_noise_closed_form_matches_a_numeric_integral_over_the_shutter() {
    let rig = rig_with(json!({ "fps": 24, "shutterAngle": 180 }));
    let fl = &rig.flicker;
    let j = [0.1, 0.5, 0.9, 0.3];
    let p = [0.2, 0.7, 0.4, 0.95];
    for speed in [0.7, 6.0, 40.0] {
        for n in [0.0, 9.0, 250.0] {
            let (t0, exposure) = exposure_window(fl, n);
            let steps = 20000;
            let mut s = 0.0;
            for i in 0..steps {
                let t = t0 + ((i as f64 + 0.5) / steps as f64) * exposure;
                let mut v = 0.0;
                let mut norm = 0.0;
                for k in 0..FLICKER_COMPONENTS {
                    let g = speed * 2f64.powi(k as i32) * (0.8 + 0.4 * j[k]);
                    v += 2f64.powi(-(k as i32)) * (2.0 * PI * (g * t + p[k])).sin();
                    norm += 2f64.powi(-(k as i32));
                }
                s += v / norm;
            }
            let numeric = s / steps as f64;
            let closed = noise_value(speed, n, fl, &j, &p);
            assert!((closed - numeric).abs() < 1e-6, "speed {speed} frame {n}: {closed} vs {numeric}");
            assert!(closed.abs() <= 1.0);
        }
    }
}

#[test]
fn a_shutter_holding_a_whole_number_of_pulses_records_no_mains_flicker() {
    // 144 degrees at 24 fps is 1 / 60 s, two pulses of 120 Hz.
    let rig = rig_with(json!({ "fps": 24, "shutterAngle": 144, "mains": { "amount": 1, "lineHz": 60 } }));
    for key in KEYS {
        for n in 0..50 {
            assert!((flicker_gain(&rig, key, n as f64) - 1.0).abs() < 1e-12);
        }
    }
}

#[test]
fn mains_aliasing_repeats_every_six_frames_under_50_hz_and_holds_still_under_60_hz_at_24_fps() {
    let r50 = rig_with(json!({ "fps": 24, "shutterAngle": 45, "mains": { "amount": 1, "lineHz": 50 } }));
    let r60 = rig_with(json!({ "fps": 24, "mains": { "amount": 1, "lineHz": 60 } }));
    let g = |rig: &Rig, n: usize| flicker_gain(rig, "track:0", n as f64);
    let mut spread = 0f64;
    for n in 0..60 {
        assert!((g(&r50, n + 6) - g(&r50, n)).abs() < 1e-9);
        assert!((g(&r60, n + 1) - g(&r60, n)).abs() < 1e-9);
        spread = spread.max((g(&r50, n) - g(&r50, 0)).abs());
    }
    assert!(spread > 0.05, "the 50 Hz beat is visible");
}

#[test]
fn gains_are_deterministic_follow_the_seed_and_variation_sets_how_sources_differ() {
    let patch = |extra: Value| {
        let mut p = json!({ "mains": { "amount": 0.8 }, "organic": { "amount": 0.5, "speedHz": 3 }, "twinkle": { "amount": 0.2, "speedHz": 20 }, "fps": 25 });
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        rig_with(p)
    };
    let a = patch(json!({}));
    let b = patch(json!({}));
    let other = patch(json!({ "seed": 4 }));
    let same = patch(json!({ "variation": 0 }));
    let mut seed_diff = 0f64;
    let mut key_diff = 0f64;
    for n in 0..40 {
        let n = n as f64;
        assert_eq!(flicker_gain(&a, "track:7", n), flicker_gain(&b, "track:7", n));
        seed_diff = seed_diff.max((flicker_gain(&a, "track:7", n) - flicker_gain(&other, "track:7", n)).abs());
        key_diff = key_diff.max((flicker_gain(&a, "track:7", n) - flicker_gain(&a, "track:8", n)).abs());
        for key in KEYS {
            assert_eq!(flicker_gain(&same, key, n), flicker_gain(&same, KEYS[0], n), "variation 0 flickers every source the same");
        }
    }
    assert!(seed_diff > 0.05);
    assert!(key_diff > 0.05);
}

#[test]
fn source_keys_and_the_emitter_list() {
    let key = |e: Emitter| flicker_source_key(&e, 9);
    assert_eq!(key(Emitter { track_id: Some(4), light_path: Some("/a".into()), manual_index: Some(0), ..Default::default() }), "track:4");
    assert_eq!(key(Emitter { light_path: Some("/World/lamp".into()), manual_index: Some(0), ..Default::default() }), "light:/World/lamp");
    assert_eq!(key(Emitter { manual_index: Some(0), ..Default::default() }), "manual:0");
    assert_eq!(key(Emitter { radiance: [1.0, 1.0, 1.0], ..Default::default() }), "emitter:9");
    let rig = rig_with(json!({ "organic": { "amount": 0.9 } }));
    let list = vec![
        Emitter { dir: [0.0, 0.0, -1.0], radiance: [1.0, 2.0, 3.0], track_id: Some(2), ..Default::default() },
        Emitter { dir: [0.0, 0.1, -1.0], radiance: [4.0, 4.0, 4.0], ..Default::default() },
    ];
    let out = flicker_emitters(&rig, &list, 11.0);
    assert_eq!(out.len(), list.len());
    for (i, e) in out.iter().enumerate() {
        let g = flicker_gain(&rig, &flicker_source_key(&list[i], i), 11.0);
        assert_eq!(e.flicker_gain, Some(g));
        assert_eq!(e.radiance, list[i].radiance.map(|v| v * g));
        assert_eq!(e.dir, list[i].dir);
    }
    assert_eq!(list[0].radiance, [1.0, 2.0, 3.0], "the input list is not changed");
}
