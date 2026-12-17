// The composite of a session render with the sensor response on is the response of the light at the view's exposure: it equals the beauty frame of the same render and the viewport's readback at every exposure, and a source past the full well never makes it negative.
// Every test here opens a GPU device.

use lensed_gpu::View;
use lensed_pack::gate;
use lensed_pack::SceneInput;
use lensed_session::{Session, Space, ViewSettings};

// Full draws of the viewport's readback that give the tolerance of the comparison with it (render_cache.rs: the cell lists are compacted with atomic counters, so the last bits of the sums change from draw to draw).
const DRAWS: usize = 3;
const MARGIN: f64 = 1.25;

// Tolerance, relative to the peak, of the comparison of the composite with the beauty frame of the same render, which differ by the order of their float sums and the bilinear upsampling of the ghost layer.
const SAME_RENDER: f64 = 1e-4;

// The window plate scene of the Double Gauss at 240 by 135 with the sensor response alone, without noise and grain, at a full well of 0.5 (1000 electrons at 2000 per unit), which the plate and the emitters pass.
fn scene() -> SceneInput {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(240);
    raw["sensor"]["rows"] = serde_json::json!(135);
    let mut input = gate::scene("plate", &raw, &["response"], 24, 3).expect("scene");
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    input.rig.sensor.photosite.full_well_electrons = 1000.0;
    input.rig.sensor.photosite.electrons_per_unit = 2000.0;
    input
}

fn session(input: &SceneInput) -> Session {
    let mut s = Session::new(None, false).unwrap();
    s.set_rig_json(&input.rig.to_json()).unwrap();
    let p = input.plate.as_ref().unwrap();
    s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Rec709).unwrap();
    s.set_emitters(input.emitters.clone());
    s.set_frame(input.frame).unwrap();
    s
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max)
}

fn peak(a: &[f32]) -> f64 {
    a.iter().map(|v| v.abs() as f64).fold(0.0, f64::max)
}

#[test]
fn the_composite_is_the_response_at_every_exposure() {
    let input = scene();
    let mut s = session(&input);
    for step in -4..=4 {
        let exposure = step as f64;
        let settings = ViewSettings { exposure: Some(exposure), layers: Some(vec!["composite".into(), "beauty".into(), "response".into()]), ..Default::default() };
        s.render(&settings, &|| false).unwrap();
        let composite = s.layer("composite").unwrap().data.clone();
        let beauty = s.layer("beauty").unwrap().data.clone();
        assert!(!s.layer("response").unwrap().empty, "exposure {exposure}: the response layer is empty");

        // The composite takes nothing away below 0: the response of a clipped source removes the light past the full well and no more.
        let sum: f64 = composite.iter().map(|v| *v as f64).sum();
        let lowest = composite.iter().copied().fold(f32::INFINITY, f32::min);
        let p = peak(&beauty).max(1.0);
        eprintln!("exposure {exposure}: composite sum {sum:.6e}, lowest {lowest:.3e}, beauty peak {p:.3e}");
        assert!(sum >= 0.0, "exposure {exposure}: composite sum {sum}");
        assert!(lowest as f64 >= -SAME_RENDER * p, "exposure {exposure}: lowest composite value {lowest}");

        // The composite equals the response image of the same render.
        let d = max_diff(&composite, &beauty);
        assert!(d <= SAME_RENDER * p, "exposure {exposure}: composite differs from the beauty frame by {d:.3e}, over {:.3e}", SAME_RENDER * p);

        // The composite equals the viewport's readback of the same exposure, within the spread of its draws.
        let view = View { exposure: Some(exposure), ..Default::default() };
        let draws: Vec<Vec<f32>> = (0..DRAWS).map(|_| s.readback(&view, exposure).unwrap().data).collect();
        let mut spread = 0.0f64;
        for i in 0..draws.len() {
            for j in i + 1..draws.len() {
                spread = spread.max(max_diff(&draws[i], &draws[j]));
            }
        }
        let tol = (MARGIN * spread).max(SAME_RENDER * p);
        let nearest = draws.iter().map(|r| max_diff(&composite, r)).fold(f64::INFINITY, f64::min);
        eprintln!("exposure {exposure}: {nearest:.3e} from the nearest viewport readback, tolerance {tol:.3e}");
        assert!(nearest <= tol, "exposure {exposure}: composite differs from the viewport readback by {nearest:.3e}, over {tol:.3e}");
    }
}
