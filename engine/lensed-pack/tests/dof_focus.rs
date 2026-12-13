// focus_for_depth: the focus distance it gives puts the depth of field stage's focus (dof_frame focus_q) on the depth it was given, for a sensor plane that moves with the focus and for a fixed one.
// frame_focal: at infinity its focus focal length is the efl, and for a lens that focuses by moving as a whole it grows by about the sensor's extension at distances where the lens is thin against them (a thin lens's image distance).

use lensed_core::Rig;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, focus_for_depth, frame_focal, DofGeometry};
use serde_json::Value;
use std::path::PathBuf;

fn lens_doc(rel: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

// The depth the stage focuses on, in mm, for a rig document focused at focus_mm.
fn stage_focus_depth(doc: &Value, focus_mm: f64) -> f64 {
    let mut at = doc.clone();
    at["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    let rig = Rig::from_value(&at).unwrap();
    let shot = dof_shot(&rig).unwrap();
    let frame = dof_frame(&rig, &shot, &DofGeometry { out: [64, 64], plate: [64, 64], overscan: 0.0 }).unwrap();
    1000.0 / frame.focus_q
}

#[test]
fn the_focus_lands_on_the_depth() {
    for rel in ["lenses/dgauss.50mm.json", "lenses/patents/photo/US20070236805_Example04P.json"] {
        let mut doc = lens_doc(rel);
        doc["sensor"]["z"] = serde_json::json!("auto");
        for depth in [500.0, 1657.3, 3100.0, 20000.0] {
            let focus = focus_for_depth(&doc, depth).unwrap();
            let got = stage_focus_depth(&doc, focus);
            assert!((got - depth).abs() < 1e-6 * depth, "{rel}: depth {depth} gave focus {focus}, which the stage focuses at {got}");
            assert!(focus < depth, "{rel}: the focus {focus} is not nearer than the depth {depth}");
        }
    }
}

#[test]
fn infinity_and_bad_depths_give_infinity() {
    let doc = lens_doc("lenses/dgauss.50mm.json");
    for depth in [0.0, -1.0, f64::INFINITY, f64::NAN, 2e9] {
        assert_eq!(focus_for_depth(&doc, depth).unwrap(), 1e9, "{depth}");
    }
}

#[test]
fn the_frame_focal_length_follows_the_focus() {
    for rel in ["lenses/dgauss.50mm.json", "lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json"] {
        let mut doc = lens_doc(rel);
        doc["sensor"]["z"] = serde_json::json!("auto");
        doc["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
        let far = frame_focal(&doc).unwrap();
        assert!((far.focus_mm - far.efl_mm).abs() < 1e-6 * far.efl_mm, "{rel}: at infinity {} against efl {}", far.focus_mm, far.efl_mm);
        assert_eq!(far.plate_mm, far.efl_mm, "{rel}: the plate focal length without plateFocalMm");
        let sensor_far = Rig::from_value(&doc).unwrap().sensor.z.mm();
        for focus in [1500.0, 3000.0, 10000.0] {
            doc["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
            let near = frame_focal(&doc).unwrap();
            let extension = Rig::from_value(&doc).unwrap().sensor.z.mm() - sensor_far;
            let want = far.efl_mm + extension;
            assert!(near.focus_mm > far.efl_mm, "{rel} at {focus}: {} not longer than the efl {}", near.focus_mm, far.efl_mm);
            assert!((near.focus_mm - want).abs() < 0.03 * want, "{rel} at {focus}: {} against efl plus extension {want}", near.focus_mm);
        }
        doc["depthOfField"] = serde_json::json!({ "plateFocalMm": 123.0 });
        assert_eq!(frame_focal(&doc).unwrap().plate_mm, 123.0, "{rel}: plateFocalMm");
    }
}

// The image height over the slope from the plate camera center of a paraxial chief ray from a point on the plane in focus, aimed at the entrance pupil of the lens at that focus and carried to the sensor plane.
fn chief_focal(doc: &Value) -> f64 {
    let rig = Rig::from_value(doc).unwrap();
    let shot = dof_shot(&rig).unwrap();
    let lens = &rig.lens;
    let n = lensed_core::trace::medium_indices(lens, 550.0).unwrap();
    let para = lensed_core::paraxial_trace(lens, 550.0).unwrap();
    let sensor_z = rig.sensor.z.mm();
    let z_cam = sensor_z - shot.anchor_mm;
    let first = lens.surfaces[0].vz();
    let z_obj = first - rig.sensor.focus_distance_mm;
    let height = 1e-3;
    let slope = -height / (para.entrance_pupil_z_x - z_obj);
    let y0 = height + (first - z_obj) * slope;
    let count = lens.surfaces.len();
    let out = lensed_core::sensor::paraxial_segment(&lens.surfaces, &n, 0, count, y0, slope, lensed_core::sensor::Section::X);
    let image = out.y + (sensor_z - lens.surfaces[count - 1].vz()) * out.nu / n[count];
    (image / (height / (z_cam - z_obj))).abs()
}

#[test]
fn the_frame_focal_length_is_the_chief_ray_image_of_the_plane_in_focus() {
    for rel in ["lenses/dgauss.50mm.json", "lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json"] {
        let mut doc = lens_doc(rel);
        doc["sensor"]["z"] = serde_json::json!("auto");
        for focus in [300.0, 600.0, 2000.0, 10000.0] {
            doc["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
            let got = frame_focal(&doc).unwrap().focus_mm;
            let want = chief_focal(&doc);
            assert!((got - want).abs() < 2e-3 * want, "{rel} at {focus}: frame focal {got} against the chief ray's {want}");
        }
    }
}
