// The lens contamination model with texture images, against frozen values of the JavaScript model (tests/fixtures/contamination_textures.json).
// The fixture is frozen: this file reads it and nothing writes it.
// It holds the rig's contamination section, three gray images by path, and the JavaScript values: the model's parts, the composed screen, the complex screen and the transmission at 60 points, the scattered fractions, and a 128 texel starburst texture.

mod common;

use common::*;
use lensed_core::Rig;
use lensed_pack::stages::contamination::{self, scatter_fractions, screen_at, transmission_at, TEXTURE_SCREEN_SIZE};
use lensed_pack::stages::starburst::starburst_texture;
use lensed_pack::{GrayImage, TextureImages};
use serde_json::Value;

fn fixture() -> Value {
    let text = std::fs::read_to_string(repo_dir().join("engine/lensed-pack/tests/fixtures/contamination_textures.json")).expect("contamination_textures.json");
    serde_json::from_str(&text).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn near(got: f64, want: f64, tol: f64, what: &str) {
    let scale = want.abs().max(1e-12);
    assert!((got - want).abs() <= tol * scale, "{what}: {got} against {want}");
}

// The fixture's rig and its images.
fn setup(fx: &Value) -> (Rig, TextureImages) {
    let text = std::fs::read_to_string(repo_dir().join(fx["lens"].as_str().unwrap())).expect("the fixture's lens");
    let mut raw: Value = serde_json::from_str(&text).unwrap();
    raw["contamination"] = fx["contamination"].clone();
    raw["iris"]["fNumber"] = fx["fNumber"].clone();
    // The fixture's values were recorded with the sensor on the paraxial image (sensor.focusPlane "paraxial").
    raw["sensor"]["focusPlane"] = Value::String("paraxial".into());
    let rig = Rig::from_value(&raw).and_then(|r| r.normalize()).expect("rig");
    let mut images = TextureImages::default();
    for (path, img) in fx["images"].as_object().unwrap() {
        let data: Vec<f32> = img["data"].as_array().unwrap().iter().map(|v| f(v) as f32).collect();
        images.insert(path, GrayImage::new(img["width"].as_u64().unwrap() as u32, img["height"].as_u64().unwrap() as u32, data).unwrap());
    }
    (rig, images)
}

#[test]
fn a_textured_component_waits_for_its_image() {
    let fx = fixture();
    let (rig, _) = setup(&fx);
    let m = contamination::model(&rig, &TextureImages::default()).unwrap().expect("model");
    let w = &fx["withoutImages"];
    assert_eq!(m.disc_count as u64, w["discCount"].as_u64().unwrap());
    assert_eq!(m.seg_count as u64, w["segCount"].as_u64().unwrap());
    assert_eq!(m.textures.len() as u64, w["textures"].as_u64().unwrap());
    assert_eq!(m.smudges.len() as u64, w["smudges"].as_u64().unwrap());
    assert_eq!(m.hazes.len() as u64, w["hazes"].as_u64().unwrap());
    assert_eq!(m.composed.is_some(), w["composed"].as_bool().unwrap());
}

#[test]
fn the_model_with_textures_matches_the_javascript_model() {
    let fx = fixture();
    let (rig, images) = setup(&fx);
    let m = contamination::model(&rig, &images).unwrap().expect("model");
    let want = &fx["model"];
    assert_eq!(m.disc_count as u64, want["discCount"].as_u64().unwrap());
    assert_eq!(m.seg_count as u64, want["segCount"].as_u64().unwrap());
    let kinds: Vec<(u64, String)> = want["textures"].as_array().unwrap().iter().map(|t| (t[0].as_u64().unwrap(), t[1].as_str().unwrap().to_string())).collect();
    assert_eq!(m.textures.iter().map(|t| (t.element as u64, t.kind.to_string())).collect::<Vec<_>>(), kinds);
    let smudges = want["smudges"].as_array().unwrap();
    assert_eq!(m.smudges.len(), smudges.len());
    for (s, w) in m.smudges.iter().zip(smudges) {
        assert_eq!(s.element as u64, w["element"].as_u64().unwrap());
        assert_eq!(s.image.is_some(), w["textured"].as_bool().unwrap());
        near(s.cx, f(&w["cx"]), 1e-12, "smudge cx");
        near(s.cy, f(&w["cy"]), 1e-12, "smudge cy");
        near(s.radius, f(&w["radius"]), 1e-12, "smudge radius");
    }
    let hazes = want["hazes"].as_array().unwrap();
    assert_eq!(m.hazes.len(), hazes.len());
    for (z, w) in m.hazes.iter().zip(hazes) {
        assert_eq!(z.image.is_some(), w["textured"].as_bool().unwrap());
    }
    assert_eq!(m.ridges.len() as u64, want["ridgeCount"].as_u64().unwrap());
    let ridges = want["ridges"].as_array().unwrap();
    assert!(!ridges.is_empty(), "the textured smudge has ridges");
    for r in ridges {
        let i = r[0].as_u64().unwrap() as usize;
        let got = &m.ridges[i];
        for (k, g) in [got.u0, got.v0, got.u1, got.v1, got.hw, got.thickness_nm].into_iter().enumerate() {
            near(g, f(&r[k + 1]), 1e-9, &format!("ridge {i} value {k}"));
        }
    }
}

#[test]
fn the_composed_screen_matches_the_javascript_screen() {
    let fx = fixture();
    let (rig, images) = setup(&fx);
    let m = contamination::model(&rig, &images).unwrap().expect("model");
    let c = m.composed.as_ref().expect("composed screen");
    let want = &fx["composed"];
    assert_eq!(c.width as usize, TEXTURE_SCREEN_SIZE);
    assert_eq!(c.width as u64, want["width"].as_u64().unwrap());
    // The texels are float32 of the same double expression: equal, or one float32 step apart.
    for s in want["samples"].as_array().unwrap() {
        let i = s[0].as_u64().unwrap() as usize;
        near(c.data[i] as f64, f(&s[1]), 2e-7, &format!("composed texel {i}"));
    }
    let sum: f64 = c.data.iter().map(|&v| v as f64).sum();
    near(sum, f(&want["sum"]), 1e-9, "composed sum");
    near(c.data.iter().fold(f32::MIN, |a, &b| a.max(b)) as f64, f(&want["max"]), 2e-7, "composed max");
}

#[test]
fn the_screen_and_the_transmission_match_the_javascript_values() {
    let fx = fixture();
    let (rig, images) = setup(&fx);
    let m = contamination::model(&rig, &images).unwrap().expect("model");
    let texel = 2.0 / 512.0;
    for s in fx["screen"].as_array().unwrap() {
        let (amp, phase) = screen_at(&m, f(&s["u"]), f(&s["v"]), texel, f(&s["lambda"]));
        near(amp, f(&s["amp"]), 1e-9, &format!("amp at {s}"));
        near(phase, f(&s["phase"]), 1e-9, &format!("phase at {s}"));
    }
    for t in fx["transmission"].as_array().unwrap() {
        near(transmission_at(&m, f(&t["u"]), f(&t["v"]), texel), f(&t["value"]), 1e-9, &format!("transmission at {t}"));
    }
}

#[test]
fn the_scattered_fractions_read_the_smudge_and_haze_textures() {
    let fx = fixture();
    let (rig, images) = setup(&fx);
    let m = contamination::model(&rig, &images).unwrap().expect("model");
    let want = &fx["fractions"];
    let lambdas: Vec<f64> = want["lambdas"].as_array().unwrap().iter().map(f).collect();
    let fr = scatter_fractions(&rig, &m, &lambdas);
    near(fr.iris_area_uv, f(&want["irisAreaUv"]), 1e-12, "iris area");
    for e in 0..2 {
        near(fr.dust[e], f(&want["dust"][e]), 1e-9, "dust fraction");
    }
    for (k, row) in want["smudge"].as_array().unwrap().iter().enumerate() {
        for (w, v) in row.as_array().unwrap().iter().enumerate() {
            near(fr.smudge[k][w], f(v), 1e-9, &format!("smudge {k} at wavelength {w}"));
        }
    }
    for (k, row) in want["haze"].as_array().unwrap().iter().enumerate() {
        for (w, v) in row.as_array().unwrap().iter().enumerate() {
            near(fr.haze[k][w], f(v), 1e-9, &format!("haze {k} at wavelength {w}"));
        }
    }
}

#[test]
fn the_starburst_texture_carries_the_textured_screen() {
    let fx = fixture();
    let (rig, images) = setup(&fx);
    let want = &fx["starburst"];
    let lambdas: Vec<f64> = want["lambdas"].as_array().unwrap().iter().map(f).collect();
    let size = want["size"].as_u64().unwrap() as usize;
    let tex = starburst_texture(&rig, &images, &lambdas, size, None, None).expect("starburst texture");
    let sum: f64 = tex.data.iter().map(|&v| v as f64).sum();
    // The frozen JavaScript texture took the procedural dust and scratches with their local amplitude, which put their scatter into the texture as well as into the halos and streaks.
    // The starburst screen now takes them as their uniform mean amplitude (starburst_screen_at), so the texture is that of the rig without them times their specular share, and holds less light than the frozen one.
    let mut bare = rig.clone();
    bare.contamination.front.scratches.enabled = false;
    bare.contamination.rear.dust.enabled = false;
    let amplitude = |r: &Rig| {
        let m = contamination::model(r, &images).unwrap().expect("model");
        contamination::scatter_fractions(r, &m, &[]).shares.specular_amplitude(&m)
    };
    let share = (amplitude(&rig) / amplitude(&bare)).powi(2);
    assert!(share < 1.0, "the procedural dust and scratches keep {share} of the light");
    let without = starburst_texture(&bare, &images, &lambdas, size, None, None).expect("starburst texture");
    let peak = without.data.iter().fold(0f32, |a, &b| a.max(b)) as f64;
    for (i, (&got, &w)) in tex.data.iter().zip(&without.data).enumerate() {
        let d = (got as f64 - share * w as f64).abs();
        assert!(d <= 1e-6 * peak, "texel {i}: {got} against {} times {w}", share);
    }
    assert!(sum < f(&want["sum"]), "the texture holds {sum}, the frozen one {}", f(&want["sum"]));
    // Without the images the textured components are left out, and the texture differs.
    let bare = starburst_texture(&rig, &TextureImages::default(), &lambdas, size, None, None).expect("starburst texture");
    let bare_sum: f64 = bare.data.iter().map(|&v| v as f64).sum();
    assert!((bare_sum - sum).abs() > 1e-3 * sum, "the textures change the starburst energy: {bare_sum} against {sum}");
}
