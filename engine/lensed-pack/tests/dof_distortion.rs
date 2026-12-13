// The direction map of depthOfField.compensateDistortion (docs/schema/depthoffield.md, Distortion compensation): a plate point placed by the map at the focus distance lands on its own frame position.
// For each lens the test reads every setting from a rig and checks, over a lattice of packed plate points inside the frame, the map's interpolation against its solve (dof_plate_direction) and the centroid of the 550 nm light of the pinhole point at the focus distance against the frame position of its source point.
// The centroid is held to its bound stopped down; wide open it also carries the coma of the lens, and the test prints it.

use lensed_core::trace::medium_indices;
use lensed_core::Rig;
use lensed_pack::stages::depth_of_field::{distort_plate, dof_distortion, dof_frame, dof_plate_direction, dof_shot, DofGeometry, DOF_CENTER_LAMBDA_NM};
use lensed_pack::stages::dof_reference::pupil_window;
use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, trace_sequence};
use lensed_pack::stmap::{stmap_setup, STMAP_LAMBDA_NM};
use lensed_pack::DepthPlateImage;
use serde_json::{json, Value};
use std::path::PathBuf;

// The 20 mm f/1.4 of JP2019-117419, which distorts barrel.
const WIDE: &str = "lenses/patents/photo/JP2019-117419_Example01P.json";
// The 42 mm 2x anamorphic of US 9,341,827 B2.
const ANAMORPHIC: &str = "lenses/patents/anamorphic/US9341827_Example01.json";

// The pixels the packed plate extends past each edge in the test.
const EXTEND: u32 = 16;

// A rig document of a lens on a sensor of `sensor` mm and `frame` pixels, focused at `focus_mm` at `f_number`, with the switch on and the plate's overscan.
fn doc(rel: &str, sensor: [f64; 2], frame: [u32; 2], focus_mm: f64, overscan: f64, f_number: f64) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    let mut d: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    d["sensor"]["width"] = json!(sensor[0]);
    d["sensor"]["height"] = json!(sensor[1]);
    d["sensor"]["cols"] = json!(frame[0]);
    d["sensor"]["rows"] = json!(frame[1]);
    d["sensor"]["focusDistanceMm"] = json!(focus_mm);
    d["sensor"]["z"] = json!("auto");
    d["render"]["wavelengths"] = json!(3);
    d["iris"]["fNumber"] = json!(f_number);
    d["depthOfField"] = json!({ "enabled": true, "quality": "low", "plateOverscan": overscan, "compensateDistortion": true });
    d
}

// The centroid in output pixels of the 550 nm light of plate point (u, v) at the focus distance: a 128 by 128 grid over its pupil window, each ray that passes the rims and the iris weighted by cos^3 of its slope, as the stage weights a kernel's rays.
fn centroid(rig: &Rig, s: &lensed_pack::scene::DepthOfField, out: [u32; 2], u: f64, v: f64) -> [f64; 2] {
    let media = medium_indices(&rig.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let seq = encounter_sequence(&rig.lens, None).unwrap();
    let z = 1000.0 / s.focus_q;
    let sp = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, z + s.anchor_dz];
    let src = [sp[0], sp[1], s.entrance_pupil_z - sp[2]];
    let win = pupil_window(rig, s, &media, src);
    let n = 128;
    let mut m = [0.0f64; 3];
    for j in 0..n {
        for i in 0..n {
            let e = [win[0] + ((2 * i + 1) as f64 / n as f64 - 1.0) * win[2], win[1] + ((2 * j + 1) as f64 / n as f64 - 1.0) * win[3]];
            let d = [e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]];
            let r = trace_sequence(&rig.lens, &src, &d, DOF_CENTER_LAMBDA_NM, &media, &seq, false);
            let Some(st) = r.stop_uv.filter(|_| r.alive && r.dir[2] > 0.0) else { continue };
            if st[0].hypot(st[1]) > polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, st[1].atan2(st[0])) {
                continue;
            }
            let t = (s.sensor_z - r.pos[2]) / r.dir[2];
            let (x, y) = (r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]);
            let tt = [d[0] / d[2], d[1] / d[2]];
            let w = (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5);
            m = [m[0] + w, m[1] + w * (0.5 - x / s.sensor_width_mm) * out[0] as f64, m[2] + w * (0.5 + y / s.sensor_height_mm) * out[1] as f64];
        }
    }
    [m[1] / m[0], m[2] / m[0]]
}

// The largest map error, the largest landing error with the map, and the largest landing error of the pinhole plate, in output pixels, over a 17 by 9 lattice of points inside the frame.
fn errors(d: &Value) -> (f64, f64, f64) {
    let rig = Rig::from_value(d).unwrap();
    assert!(rig.depth_of_field.compensate_distortion);
    let out = [rig.sensor.cols, rig.sensor.rows];
    let o = rig.depth_of_field.plate_overscan;
    let span = 1.0 + 2.0 * o;
    let plate = [(out[0] as f64 * span).round() as u32, (out[1] as f64 * span).round() as u32];
    let g = DofGeometry { out, plate, overscan: o };
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
    let t = std::time::Instant::now();
    let m = dof_distortion(&rig, &s, &g, EXTEND).unwrap();
    println!("  direction map of {} by {} nodes over {} by {} plate pixels: {:.3} s", m.nodes[0], m.nodes[1], m.size[0], m.size[1], t.elapsed().as_secs_f64());
    let setup = stmap_setup(&rig).unwrap();
    let media = medium_indices(&rig.lens, STMAP_LAMBDA_NM).unwrap();
    let e = EXTEND as f64;
    let (pw, ph) = (plate[0] as f64, plate[1] as f64);
    let per_x = out[0] as f64 / (pw / span);
    let per_y = out[1] as f64 / (ph / span);
    // Output pixels of a source plate point.
    let frame_px = |q: [f64; 2]| [(q[0] / pw * span - o) * out[0] as f64, (q[1] / ph * span - o) * out[1] as f64];
    let (mut map, mut with, mut without) = (0.0f64, 0.0f64, 0.0f64);
    for j in 0..9 {
        for i in 0..17 {
            // A frame point a share of the way across the frame, 2 percent in from its edges, off the node lattice.
            let fx = 0.02 + 0.96 * (i as f64 + 0.37) / 17.0;
            let fy = 0.02 + 0.96 * (j as f64 + 0.61) / 9.0;
            let p = [(fx + o) / span * pw, (fy + o) / span * ph];
            let q = m.source_at(p[0] + e, p[1] + e);
            let back = dof_plate_direction(&rig.lens, &setup, &media, &s, &g, q[0], q[1]).expect("direction");
            map = map.max(((back[0] - p[0]) * per_x).hypot((back[1] - p[1]) * per_y));
            // The pinhole point at the focus distance lands where the chief map gives its point at infinity, moved toward the plate center by 1 / (1 + dz q).
            let land = centroid(&rig, &s, out, p[0], p[1]);
            assert!(land[0].is_finite() && land[1].is_finite(), "no light of {p:?} reaches the sensor");
            let own = frame_px(q);
            with = with.max((land[0] - own[0]).hypot(land[1] - own[1]));
            let pin = frame_px(p);
            without = without.max((land[0] - pin[0]).hypot(land[1] - pin[1]));
        }
    }
    (map, with, without)
}

#[test]
fn a_barrel_distorting_wide_lens_lands_each_plate_point_on_its_own_pixel() {
    for (focus, overscan, f_number) in [(2000.0, 0.0, 8.0), (600.0, 0.1, 8.0), (1e9, 0.0, 8.0), (2000.0, 0.0, 1.46)] {
        let (map, with, without) = errors(&doc(WIDE, [36.0, 20.25], [1920, 1080], focus, overscan, f_number));
        println!("wide, focus {focus} mm, overscan {overscan}, f/{f_number}: map {map:.4} px, landing with the map {with:.4} px, pinhole plate {without:.2} px");
        assert!(map < 0.01, "map error {map}");
        assert!(without > 10.0, "the lens moves the pinhole plate by {without} px");
        if f_number >= 8.0 {
            assert!(with < 0.06, "landing error {with}");
        }
    }
}

#[test]
fn an_anamorphic_lands_each_plate_point_on_its_own_pixel() {
    for (focus, f_number) in [(1500.0, 5.6), (10000.0, 5.6), (1500.0, 2.4)] {
        let (map, with, without) = errors(&doc(ANAMORPHIC, [24.0, 18.0], [1440, 1080], focus, 0.05, f_number));
        println!("anamorphic, focus {focus} mm, f/{f_number}: map {map:.4} px, landing with the map {with:.4} px, pinhole plate {without:.2} px");
        assert!(map < 0.01, "map error {map}");
        assert!(without > 10.0, "the lens moves the pinhole plate by {without} px");
        if f_number >= 5.6 {
            assert!(with < 0.06, "landing error {with}");
        }
    }
}

#[test]
fn the_warped_plate_keeps_a_uniform_plate_and_extends_by_the_map() {
    let rig = Rig::from_value(&doc(WIDE, [36.0, 20.25], [96, 54], 2000.0, 0.0, 1.46)).unwrap();
    let g = DofGeometry { out: [96, 54], plate: [96, 54], overscan: 0.0 };
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
    let n = 96 * 54;
    let p = DepthPlateImage { width: 96, height: 54, layers: 1, rgba: [0.18, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![2000.0; n] };
    // Extended, every pixel holds the plate's value, a source point past the plate's edge taking the nearest edge pixel.
    let m = dof_distortion(&rig, &s, &g, 8).unwrap();
    let w = distort_plate(&p, &m);
    assert_eq!([w.width, w.height], [112, 70]);
    assert!(w.rgba.chunks(4).all(|c| (c[0] - 0.18).abs() < 1e-6 && (c[3] - 1.0).abs() < 1e-6));
    assert!(w.depth_mm.iter().all(|&z| z == 2000.0));
    let m0 = dof_distortion(&rig, &s, &g, 0).unwrap();
    let w0 = distort_plate(&p, &m0);
    assert_eq!([w0.width, w0.height], [96, 54]);
    // A barrel distorting lens images each pinhole direction of the plate inside the frame, so the plate without extension is covered to its corners.
    assert!(w0.rgba.chunks(4).all(|c| (c[0] - 0.18).abs() < 1e-6 && (c[3] - 1.0).abs() < 1e-6));
}
