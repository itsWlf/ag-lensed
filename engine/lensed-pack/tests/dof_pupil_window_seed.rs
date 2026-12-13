// The pupil window of a source (lensed_pack::stages::dof_reference::pupil_window) keeps its size where the axis point lies at the edge of the traceable region.
// The lens is the anamorphic of US 9,341,827 (Table 1) at f/2.4 focused at 3.683 m, a 22.471 mm wide frame of 1920 by 1080 pixels with a desqueezed plate of the same size, 9 wavelengths.
// Sources lie 0.402 m away (inverse depth 2.49) on plate row 549, at plate columns 1294 to 1334, a horizontal field slope of about 0.2 where the axis point's ray traces within 0.25 mm of the edge of the traceable region for some wavelengths.
// Every wavelength's window there has half widths within 5 percent of the window at column 1294.

use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::pupil_window;

mod common;

#[test]
fn the_pupil_window_holds_its_size_where_the_axis_ray_grazes_the_traceable_edge() {
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(common::repo_dir().join("lenses/patents/anamorphic/US9341827_Example01.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(1920);
    raw["sensor"]["rows"] = serde_json::json!(1080);
    raw["sensor"]["width"] = serde_json::json!(22.471094249999997);
    raw["sensor"]["height"] = serde_json::json!(24.99937324180312);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(3683.308488260258);
    raw["iris"]["fNumber"] = serde_json::json!(2.4);
    raw["iris"]["roundness"] = serde_json::json!(0.1);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["sources"]["plateSqueeze"] = serde_json::json!("desqueezed");
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low" });
    let rig = lensed_core::Rig::from_value(&raw).expect("rig");
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [1920, 1080], plate: [1920, 1080], overscan: 0.0 }).unwrap();
    let (v, q) = (549.0, 2.49);
    let z = 1000.0 / q;
    let traced = s.lambdas.len() - 1;
    let window = |u: f64, w: usize| {
        let media = lensed_core::trace::medium_indices(&rig.lens, s.lambdas[w]).unwrap();
        let src = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, s.entrance_pupil_z - (z + s.anchor_dz)];
        pupil_window(&rig, &s, &media, src)
    };
    for (w, lambda) in s.lambdas.iter().enumerate().take(traced) {
        let base = window(1294.0, w);
        assert!(base[2] > 0.0 && base[3] > 0.0, "{} nm: window at column 1294 {base:?}", lambda);
        for u in (1296..=1334).step_by(2) {
            let win = window(u as f64, w);
            let (rx, ry) = (win[2] / base[2], win[3] / base[3]);
            assert!((rx - 1.0).abs() < 0.05 && (ry - 1.0).abs() < 0.05, "{} nm, column {u}: half widths {:.3} {:.3} of those at column 1294", lambda, rx, ry);
        }
    }
}
