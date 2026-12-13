// Sensor dust: the gain map kernels/sensordust.wgsl draws (the "dust" layer) against the CPU reference of lensed_pack::stages::sensor_dust, at every pixel.
// The particles scene is the gate emitter scene with the sensor dust section alone, and the texture scene the textured gate scene with it alone (tests/fixtures/dust/spots.png in sensor.dust.texture), both at 480 by 320 pixels and f/11.
// The gain map is drawn in the layer format, so its values carry float32 rounding of the sensor positions and acos near its ends; the limit is that of the browser check the dust stage had, TOLERANCE of the map's peak.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::gate;
use lensed_pack::stages::sensor_dust::{sensor_dust_geometry, sensor_dust_model, texture_gain, DustImage};

const TOLERANCE: f64 = 2e-3;
const SIZE: [u32; 2] = [480, 320];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// The gate scene `name` with the sensor dust section alone, at SIZE and f/11.
fn scene(name: &str) -> lensed_pack::SceneInput {
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root().join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(SIZE[0]);
    raw["sensor"]["rows"] = serde_json::json!(SIZE[1]);
    // Stopped down, so the particle shadows are small and dark.
    raw["iris"]["fNumber"] = serde_json::json!(11);
    gate::scene_with_images(name, &raw, &["sensorDust"], 512, 3, &root()).expect("gate scene")
}

// The first channel of the dust layer the engine draws for a scene.
fn drawn_gain(input: &lensed_pack::SceneInput) -> Vec<f32> {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    engine.set_scene(lensed_pack::pack_scene(input).expect("pack")).expect("set_scene");
    let mut request = LayerRequest::only(&["dust".to_string()], false);
    request.frame = Some(input.frame);
    let set = engine.read_layers(&request).expect("read_layers");
    let layer = set.layers.iter().find(|l| l.key == "dust").expect("the dust layer");
    assert_eq!((layer.width, layer.height), (SIZE[0], SIZE[1]));
    let v = layer.floats();
    assert_eq!(v.len(), (SIZE[0] * SIZE[1] * 3) as usize, "RGB values");
    v.as_chunks::<3>().0.iter().map(|p| p[0]).collect()
}

// The sensor point of a pixel center: x falls and y grows across the layer (Model::gain_map).
fn point(rig: &lensed_core::Rig, col: u32, row: u32) -> (f64, f64) {
    let x = (0.5 - (col as f64 + 0.5) / SIZE[0] as f64) * rig.sensor.width;
    let y = ((row as f64 + 0.5) / SIZE[1] as f64 - 0.5) * rig.sensor.height;
    (x, y)
}

fn largest_error(got: &[f32], want: &[f64]) -> (f64, f64) {
    let peak = want.iter().fold(0f64, |a, &b| a.max(b));
    let worst = got.iter().zip(want).fold(0f64, |a, (&g, &w)| a.max((g as f64 - w).abs()));
    (worst, peak)
}

#[test]
fn the_particle_gain_map_matches_the_cpu_reference() {
    let input = scene("emitter");
    let rig = &input.rig;
    let model = sensor_dust_model(rig).expect("model");
    assert!(model.count > 10, "the scene has particles ({})", model.count);
    let want: Vec<f64> = model.gain_map([rig.sensor.width, rig.sensor.height], SIZE[0] as usize, SIZE[1] as usize).iter().map(|&v| v as f64).collect();
    let darkest = want.iter().fold(1f64, |a, &b| a.min(b));
    let got = drawn_gain(&input);
    let (worst, peak) = largest_error(&got, &want);
    println!("{} particles, darkest pixel {darkest:.4}, largest error {worst:.3e} over peak {peak:.3e}", model.count);
    assert!(darkest < 0.99, "the particles cast shadows");
    assert!(worst <= TOLERANCE * peak, "largest error {worst:.3e} over peak {peak:.3e}");
}

#[test]
fn the_texture_gain_map_matches_the_cpu_reference() {
    let input = scene("textured");
    let rig = &input.rig;
    let img = input.images.get(&rig.sensor.dust.texture).expect("the texture image");
    let dust = DustImage { width: img.width as usize, height: img.height as usize, data: &img.data };
    let g = sensor_dust_geometry(rig).expect("geometry");
    let sensor = [rig.sensor.width, rig.sensor.height];
    let mut want = Vec::with_capacity((SIZE[0] * SIZE[1]) as usize);
    for row in 0..SIZE[1] {
        for col in 0..SIZE[0] {
            let (x, y) = point(rig, col, row);
            want.push(texture_gain(&g, rig.sensor.dust.gain, &dust, sensor, x, y));
        }
    }
    let darkest = want.iter().fold(1f64, |a, &b| a.min(b));
    let got = drawn_gain(&input);
    let (worst, peak) = largest_error(&got, &want);
    println!("darkest pixel {darkest:.4}, largest error {worst:.3e} over peak {peak:.3e}");
    assert!(darkest < 0.9, "the texture casts shadows");
    assert!(worst <= TOLERANCE * peak, "largest error {worst:.3e} over peak {peak:.3e}");
}
