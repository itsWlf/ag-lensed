// The scenes of the engine equivalence gate, as tools/gatescenes.mjs builds them (scene, sceneRig, emitterAt, windowPlate, manyEmitters).
// A test packs them in Rust and compares what the engine draws with the browser's numbers.

use lensed_core::{emitters_from_luminance, Emitter, Rig};
use serde_json::{json, Value};

use crate::input::{PlateImage, SceneInput};
use crate::Error;

// Artifact sections a gate scene can enable, STAGE_FLAGS in tools/gatescenes.mjs.
pub const STAGE_FLAGS: [&str; 8] = ["starburst", "glare", "lensBlur", "contamination", "bloom", "halation", "sensorDust", "response"];

// Emitter at a field angle in degrees, with a uniform radiance and an angular radius in degrees, emitterAt in tools/gatescenes.mjs.
pub fn emitter_at(x_deg: f64, y_deg: f64, radius_deg: f64, radiance: f64) -> Emitter {
    let deg = std::f64::consts::PI / 180.0;
    let tx = (x_deg * deg).tan();
    let ty = (y_deg * deg).tan();
    let l = lensed_core::util::hypot3(tx, ty, 1.0);
    Emitter {
        dir: [tx / l, ty / l, -1.0 / l],
        distance_mm: Some(1e9),
        radiance: [radiance; 3],
        angular_radius: radius_deg * deg,
        pixel: None,
        pixel_count: None,
        bbox: None,
        in_frame: None,
        edge: None,
        hidden_fraction: None,
        ..Default::default()
    }
}

// `count` emitters on a spiral over the field, manyEmitters in tools/gatescenes.mjs.
pub fn many_emitters(count: usize, radius_deg: f64) -> Vec<Emitter> {
    (0..count)
        .map(|k| {
            let r = 18.0 * ((k as f64 + 0.5) / count as f64).sqrt();
            let t = k as f64 * 2.39996;
            emitter_at(r * t.cos(), 0.66 * r * t.sin(), radius_deg, 4.0)
        })
        .collect()
}

// Synthetic plate: black, with a bright window [x0, y0, w, h] of value `l` and a dark cross inside it, windowPlate in tools/gatescenes.mjs.
pub fn window_plate(width: u32, height: u32, rect: [i64; 4], l: f32, cross: bool) -> PlateImage {
    let (bar, margin) = (4.0, 4);
    let [x0, y0, w, h] = rect;
    let mut data = vec![0.0f32; (width * height * 3) as usize];
    let cx = x0 + (w as f64 / 3.0).round() as i64;
    let cy = y0 + (h as f64 / 3.0).round() as i64;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let in_cross = cross
                && ((((x - cx).abs() as f64) < bar / 2.0 && y >= y0 + margin && y < y0 + h - margin)
                    || (((y - cy).abs() as f64) < bar / 2.0 && x >= x0 + margin && x < x0 + w - margin));
            if in_cross {
                continue;
            }
            let o = ((y * width as i64 + x) * 3) as usize;
            data[o..o + 3].fill(l);
        }
    }
    PlateImage { width, height, data }
}

// A normalized rig with the primary and ghost layers on, render.primarySource set, and the artifact sections in `stages` enabled, sceneRig in tools/gatescenes.mjs.
pub fn scene_rig(raw: &Value, primary_source: &str, stages: &[&str]) -> Result<Rig, Error> {
    let on = |s: &str| stages.contains(&s);
    let mut n = Rig::from_value(raw)?;
    n.render.primary = true;
    n.render.ghosts = true;
    n.render.primary_source = primary_source.to_string();
    n.starburst.enabled = on("starburst");
    n.glare.enabled = on("glare");
    n.lens_blur.enabled = on("lensBlur");
    for side in [&mut n.contamination.front, &mut n.contamination.rear] {
        side.dust.enabled = on("contamination");
        side.scratches.enabled = on("contamination");
        side.smudge.enabled = on("contamination");
        side.haze.enabled = on("contamination");
        // The gate scenes fix the dust and scratch parameters (GATE_DUST and GATE_SCRATCHES in tools/gatescenes.mjs), so the comparisons do not move when the defaults are tuned.
        side.dust.level = 500.0;
        side.dust.min_size_um = 25.0;
        side.scratches.count = 4;
        side.scratches.length_mm = 12.0;
        side.scratches.width_um = 10.0;
        side.scratches.angle_spread = 20.0;
        side.scratches.arc_radius_mm = 25.0;
        side.scratches.strength = 0.6;
    }
    n.sensor.bloom.enabled = on("bloom");
    n.sensor.halation.enabled = on("halation");
    n.sensor.dust.enabled = on("sensorDust");
    n.sensor.dust.level = 300.0;
    n.sensor.dust.min_size_um = 8.0;
    n.sensor.dust.distance_mm = 2.0;
    n.sensor.olpf.enabled = on("response");
    n.sensor.mosaic.enabled = on("response");
    n.sensor.noise.enabled = on("response");
    n.sensor.grain.enabled = on("response");
    n.sensor.highlights.enabled = on("response");
    // The engine normalizes the rig it is given again.
    Ok(n.normalize()?)
}

// Fields in degrees (across, down) of the emitters of the field scene, FIELD_EMITTERS in tools/gatescenes.mjs.
pub const FIELD_EMITTERS: [[f64; 2]; 3] = [[6.0, 4.0], [-12.0, 7.0], [15.0, -9.0]];

// Fields in degrees (across, down) of the emitters of the edge scene, EDGE_EMITTERS in tools/gatescenes.mjs.
pub const EDGE_EMITTERS: [[f64; 2]; 2] = [[9.0, 4.0], [-16.0, 10.0]];

// The rig of the edge scene, edgeRig in tools/gatescenes.mjs: the scene rig with the iris front face of EDGE_IRIS, the walls of EDGE_WALLS, and the rim finish EDGE_FINISH.
pub fn edge_rig(raw: &Value, stages: &[&str]) -> Result<Rig, Error> {
    let mut v = raw.clone();
    if let Some(Value::Object(lens)) = v.get_mut("lens") {
        lens.insert(
            "walls".into(),
            json!([
                {"radiusMm": 9.5, "zStartMm": 11.5, "zEndMm": 16.5},
                {"radiusMm": 13, "zStartMm": 33, "zEndMm": 60, "reflectance": 0.08, "roughnessNm": 30, "finish": "anodized"}
            ]),
        );
        lens.insert("edgeFinish".into(), json!("inked"));
    }
    let iris = v.as_object_mut().map(|o| o.entry("iris").or_insert_with(|| json!({})));
    if let Some(Value::Object(i)) = iris {
        i.insert("fNumber".into(), json!(8));
        i.insert("faceReflectance".into(), json!(0.05));
        i.insert("barrelRadius".into(), json!("auto"));
    }
    scene_rig(&v, "emitters", stages)
}

// The texture image of the textured scene, GATE_TEXTURE in tools/gatescenes.mjs: a path from the repository root.
pub const GATE_TEXTURE: &str = "tests/fixtures/dust/spots.png";

// The rig of the textured scene: the emitter scene's rig without the sensor response section, with GATE_TEXTURE in sensor.dust.texture and in four contamination textures (front dust and smudge, rear scratches and haze), texturedRig in tools/gatescenes.mjs.
pub fn textured_rig(raw: &Value, stages: &[&str]) -> Result<Rig, Error> {
    let stages: Vec<&str> = stages.iter().copied().filter(|&s| s != "response").collect();
    let mut rig = scene_rig(raw, "emitters", &stages)?;
    let t = GATE_TEXTURE.to_string();
    rig.contamination.front.dust.texture = t.clone();
    rig.contamination.front.smudge.texture = t.clone();
    rig.contamination.rear.scratches.texture = t.clone();
    rig.contamination.rear.haze.texture = t.clone();
    rig.sensor.dust.texture = t;
    Ok(rig)
}

// The gate scene `name` of a raw rig, scene in tools/gatescenes.mjs: "emitter" (one test emitter), "field" (three test emitters with starburst.fieldDependent on), "edge" (two test emitters with the iris front face, two walls, and the edge scatter on), "many" (`emitters` on a spiral), "plate" and "relensed" (the synthetic window plate with its extracted emitters), "textured" (the test emitter with the texture fields of textured_rig, without the sensor response).
// The scene carries no texture images; scene_with_images reads them.
pub fn scene(name: &str, raw: &Value, stages: &[&str], emitters: usize, frame: u32) -> Result<SceneInput, Error> {
    let base = Rig::from_value(raw)?;
    let pw = (base.sensor.cols as f64 / 2.0).round() as u32;
    let ph = (base.sensor.rows as f64 / 2.0).round() as u32;
    let rect = [(pw as f64 * 0.55).round() as i64, (ph as f64 * 0.3).round() as i64, (pw as f64 * 0.12).round() as i64, (ph as f64 * 0.1).round() as i64];
    let source = json!({ "scene": name, "stages": stages, "generator": "lensed-pack gate" });
    let (rig, list, plate) = match name {
        "emitter" => (scene_rig(raw, "emitters", stages)?, vec![emitter_at(6.0, 4.0, 0.3, 24.0)], None),
        "field" => {
            let mut rig = scene_rig(raw, "emitters", stages)?;
            rig.starburst.field_dependent = true;
            (rig, FIELD_EMITTERS.iter().map(|&[x, y]| emitter_at(x, y, 0.3, 24.0)).collect(), None)
        }
        "lamps" => (
            scene_rig(raw, "emitters", stages)?,
            ["sodium", "led", "fluorescent"]
                .iter()
                .enumerate()
                .map(|(k, s)| Emitter { spectrum: Some(s.to_string()), ..emitter_at(6.0 - 5.0 * k as f64, 4.0, 0.3, 24.0) })
                .collect(),
            None,
        ),
        "edge" => (edge_rig(raw, stages)?, EDGE_EMITTERS.iter().map(|&[x, y]| emitter_at(x, y, 0.3, 24.0)).collect(), None),
        "many" => (scene_rig(raw, "emitters", stages)?, many_emitters(emitters, 0.3), None),
        "textured" => (textured_rig(raw, stages)?, vec![emitter_at(6.0, 4.0, 0.3, 24.0)], None),
        "plate" | "relensed" => {
            let rig = scene_rig(raw, if name == "plate" { "none" } else { "relensed" }, stages)?;
            let p = window_plate(pw, ph, rect, 8.0, true);
            let list = emitters_from_luminance(&p.view(), &rig)?;
            (rig, list, Some(p))
        }
        _ => return Err(Error::new(format!("unknown scene {name}"))),
    };
    Ok(SceneInput { depth_plate: None, rig, emitters: list, plate, frame, source, options: Default::default(), images: Default::default() })
}

// As scene, with the texture images its rig names read from the repository root `root` (crate::textures::read_gray).
#[cfg(feature = "files")]
pub fn scene_with_images(name: &str, raw: &Value, stages: &[&str], emitters: usize, frame: u32, root: &std::path::Path) -> Result<SceneInput, Error> {
    let mut input = scene(name, raw, stages, emitters, frame)?;
    for path in crate::textures::texture_paths(&input.rig) {
        let image = crate::textures::read_gray(&root.join(&path))?;
        input.images.insert(&path, image);
    }
    Ok(input)
}
