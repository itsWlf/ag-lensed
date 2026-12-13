// The kernel extent of the depth of field stage's full mode selection on the CPU (lensed_pack::stages::dof_reference::kernel_extent, docs/schema/depthoffield.md, Full mode).
// The SIGMA Cine FF Classic 50mm lookalike focused at 5 m, 1920 by 1080 output, 9 wavelengths: the in focus kernel at f/8 is under a pixel, the radius grows with the defocus as the thin lens blur does, and the share ramps continuously across exactBlurPx.

mod common;

use lensed_core::Rig;
use lensed_pack::stages::depth_of_field::{dof_exact_share, dof_frame, dof_shot, DofExtents, DofGeometry};
use lensed_pack::stages::dof_reference::{extent_table, kernel_extent};

const OUT: [u32; 2] = [1920, 1080];

fn rig(f_number: f64) -> Rig {
    let text = std::fs::read_to_string(common::repo_dir().join("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json")).unwrap();
    let mut raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(OUT[0]);
    raw["sensor"]["rows"] = serde_json::json!(OUT[1]);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * OUT[1] as f64 / OUT[0] as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(5000.0);
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "full" });
    Rig::from_value(&raw).expect("rig")
}

#[test]
fn the_kernel_radius_follows_the_defocus() {
    let g = DofGeometry { out: OUT, plate: OUT, overscan: 0.0 };
    for f_number in [2.8, 8.0] {
        let r = rig(f_number);
        assert_eq!(r.depth_of_field.exact_blur_px, 1.0, "the full rung sets exactBlurPx 1");
        let s = dof_frame(&r, &dof_shot(&r).unwrap(), &g).unwrap();
        let (cx, cy) = (s.cx, s.cy);
        let at = |q: f64| kernel_extent(&r, &s, OUT, cx, cy, q).unwrap();
        let focus = at(s.focus_q);
        println!("f/{f_number}: in focus radius {focus:.3} px, thin lens slope {:.3} px per 1/m", s.blur_slope);
        for (fu, fv) in [(0.75, 0.5), (1.0, 0.5), (1.0, 1.0)] {
            let r_edge = kernel_extent(&r, &s, OUT, fu * OUT[0] as f64, fv * OUT[1] as f64, s.focus_q).unwrap();
            let r_inf = kernel_extent(&r, &s, OUT, fu * OUT[0] as f64, fv * OUT[1] as f64, 0.0).unwrap();
            println!("f/{f_number}: in focus radius at ({fu}, {fv}) of the frame {r_edge:.3} px, at infinity {r_inf:.3} px");
        }
        if f_number == 8.0 {
            assert!(focus < 1.0, "f/8: the in focus kernel radius {focus} is under a pixel");
        }
        // Away from focus the radius approaches the thin lens blur radius, within the aberrations.
        for dq in [0.5, 1.0, 2.0] {
            let r_far = at(s.focus_q + dq);
            let thin = s.blur_slope * dq;
            println!("f/{f_number}: {dq} 1/m nearer: radius {r_far:.3} px, thin lens {thin:.3} px");
            assert!((r_far / thin - 1.0).abs() < 0.25, "f/{f_number}: radius {r_far} against the thin lens {thin}");
        }
        // The radius changes continuously with the inverse depth through focus: no step between neighbors 1/1000 of a band apart is larger than their slope allows.
        let step = s.band_dq / 1000.0;
        let mut last = at(s.focus_q - 0.05);
        let mut q = s.focus_q - 0.05 + step * 50.0;
        while q < s.focus_q + 0.05 {
            let now = at(q);
            assert!((now - last).abs() < 0.05, "f/{f_number}: the radius jumps from {last} to {now} at {q}");
            last = now;
            q += step * 50.0;
        }
    }
}

#[test]
fn the_exact_share_ramps_with_the_radius_and_the_table_interpolates_its_nodes() {
    assert_eq!(dof_exact_share(8.0, 4.0, 1.0, || 0.5), 0.0);
    assert_eq!(dof_exact_share(8.0, 4.0, 1.0, || 1.5), 0.5);
    assert_eq!(dof_exact_share(8.0, 4.0, 1.0, || 3.0), 1.0);
    assert_eq!(dof_exact_share(6.0, 4.0, 1.0, || 3.0), 0.5);
    assert_eq!(dof_exact_share(8.0, 4.0, 0.0, || 0.0), 1.0, "exactBlurPx 0 takes every pixel over the threshold");
    let r = rig(2.8);
    let plate = [192u32, 108];
    let out = [192u32, 108];
    let mut raw = r.to_value();
    raw["sensor"]["cols"] = serde_json::json!(out[0]);
    raw["sensor"]["rows"] = serde_json::json!(out[1]);
    let r = Rig::from_value(&raw).unwrap();
    let s = dof_frame(&r, &dof_shot(&r).unwrap(), &DofGeometry { out, plate, overscan: 0.0 }).unwrap();
    let t: DofExtents = extent_table(&r, &s, out, plate, s.focus_q - s.band_dq, s.band_dq, 3).unwrap();
    let [nx, ny] = [t.nodes[0] as usize, t.nodes[1] as usize];
    assert_eq!(t.radius.len(), 3 * nx * ny);
    // At a node and a band the lookup returns the node's value; the frame center lies between nodes.
    let at_node = t.radius_at(2.0 / (nx - 1) as f64, 1.0 / (ny - 1) as f64, s.focus_q);
    assert!((at_node - t.radius[nx * ny + nx + 2] as f64).abs() < 1e-6, "{at_node} against {}", t.radius[nx * ny + nx + 2]);
    let mid = t.radius_at(0.5, 0.5, s.focus_q);
    let direct = kernel_extent(&r, &s, out, 0.5 * plate[0] as f64, 0.5 * plate[1] as f64, s.focus_q).unwrap();
    println!("192 by 108, f/2.8: center radius {direct:.3} px, interpolated {mid:.3} px");
    assert!((mid - direct).abs() < 0.1, "the interpolated center radius {mid} against {direct}");
}
