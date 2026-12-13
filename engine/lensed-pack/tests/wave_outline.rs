// The traced pupil's outline (lensed_core::wave::WavePlan::outline) holds the pupil the plan traced: its area is within 6 percent of the area of the plan's triangles inside every aperture, on the Double Gauss at f/2.8 at 15 degrees with and without the hood of tests/wave_apertures.rs, and the hood takes at least a fifth of it.
// Its edges (stages::wave::far_edges) are those of the iris polygon on axis: one straight edge per blade with no turn, normals pointing out, and the area of the polygon.

use std::path::PathBuf;

use lensed_core::wave::{wave_plan, WaveOptions, WavePlan};
use lensed_pack::gate;
use lensed_pack::stages::wave::far_edges;

fn plan(hood: bool, degrees: f64, blades: u32, roundness: f64) -> WavePlan {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
    raw["iris"]["fNumber"] = serde_json::json!(2.8);
    raw["iris"]["blades"] = serde_json::json!(blades);
    raw["iris"]["roundness"] = serde_json::json!(roundness);
    if hood {
        let rim = raw["lens"]["surfaces"][0]["semiDiameter"].as_f64().unwrap();
        raw["lens"]["hood"] = serde_json::json!({ "enabled": true, "lengthMm": 60.0, "openingRadiusMm": rim + 60.0 * 10f64.to_radians().tan() });
        raw["lens"]["barrel"] = serde_json::json!({ "enabled": true });
    }
    let input = gate::scene("emitter", &raw, &[], 1, 1).expect("gate scene");
    let rig = input.rig.normalize().expect("rig");
    let t = degrees.to_radians().tan();
    let o = WaveOptions { source_mm: 1e9, field: [t * 0.8, t * 0.6], out: 64, half_mm: Some(0.5), center: None, grid: 4096, rays: 161, lambdas: vec![550.0], weights: vec![[1.0; 3]], method: None, reach_mm: None };
    wave_plan(&rig, &o).expect("plan")
}

fn area(o: &[[f64; 2]]) -> f64 {
    0.5 * (0..o.len()).map(|k| { let (a, b) = (o[k], o[(k + 1) % o.len()]); a[0] * b[1] - b[0] * a[1] }).sum::<f64>()
}

// The area of the plan's triangles inside every aperture, tested at their vertices.
fn inside_triangles(p: &WavePlan) -> f64 {
    let mut sum = 0.0;
    for t in p.passes[0].vertices.chunks(3) {
        let inside = t.iter().all(|v| v[6] >= 0.0 && lensed_core::iris::polygon_edge_radius(p.iris[0] as u32, p.iris[1], p.iris[2], p.iris[3], v[4].atan2(v[3])) * p.stop_sd >= v[3].hypot(v[4]));
        if inside {
            sum += 0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs();
        }
    }
    sum
}

#[test]
fn the_outline_holds_the_traced_pupil() {
    let open = plan(false, 15.0, 8, 0.1);
    let hooded = plan(true, 15.0, 8, 0.1);
    let (a0, a1) = (area(&open.outline), area(&hooded.outline));
    let (t0, t1) = (inside_triangles(&open), inside_triangles(&hooded));
    println!("outline {a0:.3} and {a1:.3} mm^2, inside triangles {t0:.3} and {t1:.3} mm^2");
    assert_eq!(open.outline.len(), open.outline_corners.len());
    for (a, t) in [(a0, t0), (a1, t1)] {
        assert!((a / t - 1.0).abs() < 0.06, "outline area {a} against inside triangles {t}");
    }
    assert!(a1 < 0.8 * a0, "the hood keeps {} of the outline", a1 / a0);
}

#[test]
fn a_straight_bladed_iris_has_straight_edges() {
    let p = plan(false, 0.0, 6, 0.0);
    let (edges, a) = far_edges(&p.outline, &p.outline_corners);
    println!("{} edges, area {a:.3} mm^2", edges.len());
    assert_eq!(edges.len(), 6);
    assert!((a / area(&p.outline) - 1.0).abs() < 1e-9);
    let center = p.outline.iter().fold([0.0, 0.0], |c, v| [c[0] + v[0] / 6.0, c[1] + v[1] / 6.0]);
    for (k, e) in edges.iter().enumerate() {
        assert!(e[3].abs() < 1e-9, "edge {k} turns {}", e[3]);
        let (u, v) = (p.outline[k], p.outline[(k + 1) % 6]);
        let mid = [(u[0] + v[0]) / 2.0 - center[0], (u[1] + v[1]) / 2.0 - center[1]];
        assert!(mid[0] * e[0] + mid[1] * e[1] > 0.0, "edge {k}'s normal points in");
        assert!((e[2] - (v[0] - u[0]).hypot(v[1] - u[1])).abs() < 1e-9);
    }
}
