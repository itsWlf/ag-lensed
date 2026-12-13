// The sensor dust gain model: cone radius, overlap fraction, shadow reach, stopping down, the texture taps, and the particle sizes.
// The expected values of tests/fixtures/sensor_dust.json are frozen: this file reads them and nothing writes them.
// Every setting comes from the rig the fixture names, with the sensor.dust section the fixture holds.

mod common;

use common::*;
use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::{paraxial_trace, Rig};
use lensed_pack::optics::iris_scale_of;
use lensed_pack::stages::sensor_dust::{
    circle_overlap, particle_gain, sample_dust_image, sensor_dust_geometry, sensor_dust_model, shadow_radius_mm, texture_gain, DustImage, Geometry,
    SENSOR_DUST_TAPS,
};
use serde_json::{json, Value};

fn fixture() -> Value {
    let text = std::fs::read_to_string(repo_dir().join("engine/lensed-pack/tests/fixtures/sensor_dust.json")).expect("sensor_dust.json");
    serde_json::from_str(&text).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

// The fixture's rig at an f-number, with the fixture's sensor.dust section and `patch` over it.
fn rig_at(fx: &Value, f_number: f64, patch: Value) -> Rig {
    let text = std::fs::read_to_string(repo_dir().join(fx["lens"].as_str().unwrap())).expect("the fixture's lens");
    let mut raw: Value = serde_json::from_str(&text).unwrap();
    let mut dust = fx["dust"].clone();
    for (k, v) in patch.as_object().unwrap() {
        dust[k] = v.clone();
    }
    if raw.get("iris").is_none() {
        raw["iris"] = json!({});
    }
    raw["iris"]["fNumber"] = json!(f_number);
    if raw.get("sensor").is_none() {
        raw["sensor"] = json!({});
    }
    raw["sensor"]["dust"] = dust;
    // The fixture's values were recorded with the sensor on the paraxial image (sensor.focusPlane "paraxial").
    raw["sensor"]["focusPlane"] = json!("paraxial");
    Rig::from_value(&raw).expect("rig").normalize().expect("normalized rig")
}

fn near(actual: f64, expected: f64, tol: f64, label: &str) {
    assert!((actual - expected).abs() <= tol, "{label}: expected {expected}, got {actual} (error {:e}, tolerance {tol:e})", (actual - expected).abs());
}

fn assert_geometry(g: &Geometry, want: &Value, label: &str) {
    near(g.cone_radius_mm, f(&want["coneRadiusMm"]), 1e-12, &format!("{label} cone radius"));
    near(g.pupil_distance_mm, f(&want["pupilDistanceMm"]), 1e-9, &format!("{label} pupil distance"));
    near(g.distance_mm, f(&want["distanceMm"]), 0.0, &format!("{label} distance"));
    near(g.magnification, f(&want["magnification"]), 1e-12, &format!("{label} magnification"));
}

#[test]
fn circle_overlap_covers_the_disjoint_contained_and_partial_cases() {
    near(circle_overlap(1.0, 1.0, 3.0), 0.0, 0.0, "disjoint");
    near(circle_overlap(1.0, 3.0, 0.5), std::f64::consts::PI, 1e-12, "contained");
    // Two unit circles one radius apart overlap by 2 pi / 3 - sqrt(3) / 2.
    near(circle_overlap(1.0, 1.0, 1.0), 2.0 * std::f64::consts::PI / 3.0 - 3f64.sqrt() / 2.0, 1e-12, "partial");
    let fx = fixture();
    for c in fx["overlap"].as_array().unwrap() {
        let (a, b, d) = (f(&c["a"]), f(&c["b"]), f(&c["d"]));
        near(circle_overlap(a, b, d), f(&c["area"]), 1e-14, &format!("overlap of {a}, {b} at {d}"));
    }
}

#[test]
fn the_cone_radius_at_the_dust_plane_follows_the_exit_pupil_and_scales_with_one_over_n() {
    let fx = fixture();
    for stop in fx["stops"].as_array().unwrap() {
        let n = f(&stop["fNumber"]);
        let rig = rig_at(&fx, n, json!({}));
        let g = sensor_dust_geometry(&rig).expect("geometry");
        let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM).expect("paraxial trace");
        let want = rig.sensor.dust.distance_mm * para.exit_pupil_radius * iris_scale_of(&rig).expect("iris scale") / (rig.sensor.z.mm() - para.exit_pupil_z);
        near(g.cone_radius_mm, want, 1e-12, &format!("cone radius at f/{n}"));
        assert_geometry(&g, &stop["geometry"], &format!("f/{n}"));
    }
    let a = sensor_dust_geometry(&rig_at(&fx, 4.0, json!({}))).unwrap().cone_radius_mm;
    let b = sensor_dust_geometry(&rig_at(&fx, 16.0, json!({}))).unwrap().cone_radius_mm;
    near(a / b, 4.0, 1e-9, "cone radius ratio between f/4 and f/16");
}

#[test]
fn a_shadow_reaches_a_plus_rho_magnified_and_darkens_when_stopped_down() {
    let fx = fixture();
    let a = 0.02;
    let mut last = f64::INFINITY;
    for n in [2.8, 5.6, 11.0, 22.0] {
        let rig = rig_at(&fx, n, json!({}));
        let g = sensor_dust_geometry(&rig).expect("geometry");
        let gain = rig.sensor.dust.gain;
        let reach = shadow_radius_mm(&rig, a).expect("shadow radius");
        // Outermost radius with a shadow, found along +x in steps of 1 micrometer.
        let mut edge = 0.0;
        let mut x = 0.0;
        while x < 3.0 * reach {
            if particle_gain(&g, gain, [0.0, 0.0, a], x, 0.0) < 1.0 {
                edge = x;
            }
            x += 0.001;
        }
        near(edge, reach, 0.002, &format!("shadow radius at f/{n}"));
        let center = particle_gain(&g, gain, [0.0, 0.0, a], 0.0, 0.0);
        let want = if a < g.cone_radius_mm { 1.0 - (a / g.cone_radius_mm).powi(2) } else { 0.0 };
        near(center, want, 1e-6, &format!("center gain at f/{n}"));
        assert!(reach < last, "the shadow shrinks when stopping down");
        last = reach;
    }
}

#[test]
fn particle_shadows_match_the_frozen_gains_at_every_stop() {
    let fx = fixture();
    for stop in fx["stops"].as_array().unwrap() {
        let n = f(&stop["fNumber"]);
        let rig = rig_at(&fx, n, json!({}));
        let g = sensor_dust_geometry(&rig).expect("geometry");
        let p = &stop["particle"];
        // The fixture's particle was stored as float32, as the particle table holds it.
        let particle = [f(&p[0]) as f32 as f64, f(&p[1]) as f32 as f64, f(&p[2]) as f32 as f64];
        near(shadow_radius_mm(&rig, f(&p[2])).unwrap(), f(&stop["shadowRadiusMm"]), 1e-12, &format!("shadow radius at f/{n}"));
        let mut shadowed = 0;
        for s in stop["gains"].as_array().unwrap() {
            let got = particle_gain(&g, rig.sensor.dust.gain, particle, f(&s["x"]), f(&s["y"]));
            near(got, f(&s["gain"]), 1e-10, &format!("gain at f/{n}, ({}, {})", s["x"], s["y"]));
            shadowed += (got < 1.0) as usize;
        }
        assert!(shadowed >= 5, "the points at f/{n} cover the shadow");
    }
}

#[test]
fn the_particles_and_the_gain_map_match_the_frozen_model() {
    let fx = fixture();
    let want = &fx["model"];
    let rig = rig_at(&fx, f(&want["fNumber"]), json!({}));
    let m = sensor_dust_model(&rig).expect("model");
    assert_eq!(m.count as u64, want["count"].as_u64().unwrap(), "particle count");
    assert_geometry(&m.geometry, &want["geometry"], "model");
    let floats = |v: &Value| v.as_array().unwrap().iter().map(|x| f(x) as f32).collect::<Vec<f32>>();
    let first = floats(&want["first"]);
    assert_eq!(&m.particles[..first.len()], &first[..], "the first particles");
    let last = floats(&want["last"]);
    assert_eq!(&m.particles[(m.count - 2) * 4..m.count * 4], &last[..], "the last particles");
    let column = |c: usize| (0..m.count).map(|i| m.particles[i * 4 + c] as f64).collect::<Vec<f64>>();
    let radii = column(2);
    near(column(0).iter().sum::<f64>(), f(&want["sumX"]), 1e-9, "sum of x");
    near(column(1).iter().sum::<f64>(), f(&want["sumY"]), 1e-9, "sum of y");
    near(radii.iter().sum::<f64>(), f(&want["sumRadius"]), 1e-12, "sum of radii");
    near(radii.iter().cloned().fold(0.0, f64::max), f(&want["maxRadius"]), 0.0, "largest radius");
    near(radii.iter().cloned().fold(f64::INFINITY, f64::min), f(&want["minRadius"]), 0.0, "smallest radius");
    // No particle is smaller than sensor.dust.minSizeUm, a diameter in micrometers.
    assert!(radii.iter().all(|&a| a * 2000.0 >= rig.sensor.dust.min_size_um * (1.0 - 1e-6)));
    assert!(m.particles.iter().skip(3).step_by(4).all(|&w| w == 0.0));

    let mut shadowed = 0;
    for s in want["gainAt"].as_array().unwrap() {
        let got = m.gain_at(f(&s["x"]), f(&s["y"]));
        near(got, f(&s["gain"]), 1e-10, &format!("gain at ({}, {})", s["x"], s["y"]));
        assert!((0.0..=1.0).contains(&got));
        shadowed += (got < 1.0) as usize;
    }
    assert!(shadowed >= 24, "the points cover shadows: {shadowed}");

    let (cols, rows) = (want["map"]["cols"].as_u64().unwrap() as usize, want["map"]["rows"].as_u64().unwrap() as usize);
    let map = m.gain_map([rig.sensor.width, rig.sensor.height], cols, rows);
    let values = floats(&want["map"]["values"]);
    assert_eq!(map.len(), values.len());
    for (i, (a, b)) in map.iter().zip(&values).enumerate() {
        near(*a as f64, *b as f64, 1e-6, &format!("gain map value {i}"));
    }
}

#[test]
fn the_particles_follow_the_seed_the_level_and_the_smallest_size() {
    let fx = fixture();
    let want = &fx["model"];
    let n = f(&want["fNumber"]);
    let a = sensor_dust_model(&rig_at(&fx, n, json!({}))).expect("model");
    let b = sensor_dust_model(&rig_at(&fx, n, json!({}))).expect("model");
    assert!(a.count > 10);
    assert_eq!(a.particles, b.particles, "the same seed gives the same particles");
    let seed5 = sensor_dust_model(&rig_at(&fx, n, json!({"seed": 5}))).expect("model");
    assert_ne!(&seed5.particles[..4], &a.particles[..4]);
    let first: Vec<f32> = want["seed5First"].as_array().unwrap().iter().map(|x| f(x) as f32).collect();
    assert_eq!(&seed5.particles[..first.len()], &first[..], "the first particles of seed 5");
    let dirtier = sensor_dust_model(&rig_at(&fx, n, json!({"level": 500}))).expect("model");
    assert_eq!(dirtier.count as u64, want["level500Count"].as_u64().unwrap());
    assert!(dirtier.count > a.count, "a higher level has more particles");
    let coarser = sensor_dust_model(&rig_at(&fx, n, json!({"minSizeUm": 20}))).expect("model");
    assert_eq!(coarser.count as u64, want["minSize20Count"].as_u64().unwrap());
    assert!(coarser.count < a.count, "a larger smallest size has fewer particles");
}

#[test]
fn the_texture_shadow_is_the_mean_over_the_cone_taps() {
    let fx = fixture();
    let t = &fx["texture"];
    assert_eq!(t["taps"].as_u64().unwrap(), SENSOR_DUST_TAPS as u64);
    let data: Vec<f32> = t["data"].as_array().unwrap().iter().map(|x| f(x) as f32).collect();
    let img = DustImage { width: t["width"].as_u64().unwrap() as usize, height: t["height"].as_u64().unwrap() as usize, data: &data };
    for case in t["cases"].as_array().unwrap() {
        let n = f(&case["fNumber"]);
        let rig = rig_at(&fx, n, json!({"texture": "dust.png", "gain": case["gain"]}));
        let g = sensor_dust_geometry(&rig).expect("geometry");
        assert_geometry(&g, &case["geometry"], &format!("texture at f/{n}"));
        let sensor = [rig.sensor.width, rig.sensor.height];
        for s in case["samples"].as_array().unwrap() {
            let (x, y) = (f(&s["x"]), f(&s["y"]));
            near(sample_dust_image(&img, sensor, x, y), f(&s["sample"]), 1e-12, &format!("texture sample at ({x}, {y})"));
            let got = texture_gain(&g, rig.sensor.dust.gain, &img, sensor, x, y);
            near(got, f(&s["gain"]), 1e-10, &format!("texture gain at f/{n}, ({x}, {y})"));
            // A rig with a texture has no procedural particles, so the map value is the texture gain.
            near(got, f(&s["gainAt"]), 1e-10, &format!("map value at f/{n}, ({x}, {y})"));
        }
    }
    // A uniform transmission T gives the gain 1 - gain * (1 - T) at every point and every stop.
    let flat = vec![0.75f32; 12];
    let img = DustImage { width: 4, height: 3, data: &flat };
    for n in [2.8, 22.0] {
        let rig = rig_at(&fx, n, json!({"texture": "dust.png", "gain": 0.5}));
        let g = sensor_dust_geometry(&rig).unwrap();
        near(texture_gain(&g, 0.5, &img, [rig.sensor.width, rig.sensor.height], 3.0, -2.0), 0.875, 1e-12, "uniform texture");
    }
}

#[test]
fn a_texture_replaces_the_particles_and_a_zero_distance_is_rejected_by_the_rig() {
    let fx = fixture();
    let rig = rig_at(&fx, 8.0, json!({"texture": "dust.png"}));
    let m = sensor_dust_model(&rig).expect("model");
    assert_eq!(m.count, 0, "a texture draws no particles");
    let text = std::fs::read_to_string(repo_dir().join(fx["lens"].as_str().unwrap())).unwrap();
    let mut raw: Value = serde_json::from_str(&text).unwrap();
    raw["sensor"]["dust"] = fx["dust"].clone();
    raw["sensor"]["dust"]["distanceMm"] = json!(0);
    let err = Rig::from_value(&raw).and_then(|r| r.normalize()).expect_err("a zero distance is an error");
    assert!(err.to_string().contains("sensor.dust"), "{err}");
}
