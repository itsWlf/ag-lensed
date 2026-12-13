// The plate camera of the depth of field stage for an anamorphic lens (docs/schema/depthoffield.md, Plate).
// The plate's horizontal focal length is depthOfField.plateFocalMm, else the x z section efl focused at infinity; its vertical focal length is that times the lens squeeze, so a desqueezed frame's plate has pixels square in angle.
// A spherical lens gives the values of the one focal length formulas bit for bit.

use lensed_core::iris::lens_iris_scale;
use lensed_core::{paraxial_trace, Rig};
use lensed_pack::stages::depth_of_field::{dof_fill_slope, dof_frame, dof_shot, frame_focal, DofGeometry, DOF_CENTER_LAMBDA_NM};
use serde_json::{json, Value};
use std::path::PathBuf;

const COOKE_50: &str = "lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json";

fn lens_doc(rel: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

// A rig document of a lens on a sensor of `sw` by `sh` mm and `cols` by `rows` pixels, focused at `focus_mm` with the sensor plane automatic.
fn doc(rel: &str, sensor: [f64; 2], frame: [u32; 2], focus_mm: f64, f_number: Option<f64>, plate_focal_mm: f64) -> Value {
    let mut d = lens_doc(rel);
    d["sensor"]["width"] = json!(sensor[0]);
    d["sensor"]["height"] = json!(sensor[1]);
    d["sensor"]["cols"] = json!(frame[0]);
    d["sensor"]["rows"] = json!(frame[1]);
    d["sensor"]["focusDistanceMm"] = json!(focus_mm);
    d["sensor"]["z"] = json!("auto");
    if let Some(n) = f_number {
        d["iris"]["fNumber"] = json!(n);
    }
    d["render"]["wavelengths"] = json!(3);
    d["depthOfField"] = json!({ "enabled": true, "quality": "low", "plateFocalMm": plate_focal_mm });
    d
}

// The lens state of the shot as dof_shot takes it: focused at infinity, without the walls, the barrel, and the hood.
fn rest(d: &Value) -> Rig {
    let mut raw = serde_json::to_value(Rig::from_value(d).unwrap()).unwrap();
    raw["sensor"]["focusDistanceMm"] = json!(1e9);
    raw["sensor"]["z"] = json!("auto");
    for k in ["walls", "barrel", "hood"] {
        raw["lens"].as_object_mut().unwrap().remove(k);
    }
    Rig::from_value(&raw).unwrap()
}

// The values the stage gave with one plate focal length (the y z section efl by default) and the y z section's thin lens blur in output pixels across: fx, fy, blur_slope, band_dq, and the fill slope.
fn single_focal(d: &Value, g: &DofGeometry) -> [f64; 5] {
    let rig = Rig::from_value(d).unwrap();
    let r = rest(d);
    let rp = paraxial_trace(&r.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let efl_rest = rp.efl.abs();
    let focal = if rig.depth_of_field.plate_focal_mm > 0.0 { rig.depth_of_field.plate_focal_mm } else { efl_rest };
    let anchor = r.sensor.z.mm() - rp.entrance_pupil_z;
    let band_per_mm = rp.entrance_pupil_radius * efl_rest / 1000.0;
    let para = paraxial_trace(&rig.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let iris_scale = lens_iris_scale(&rig.lens, &para, rig.iris.f_number);
    let efl = para.efl.abs();
    let (sw, sh) = (rig.sensor.width, rig.sensor.height);
    let span = 1.0 + 2.0 * g.overscan;
    let fx = focal * g.plate[0] as f64 / (sw * span);
    let fy = focal * g.plate[1] as f64 / (sh * span);
    let px_per_mm = g.out[0] as f64 / sw;
    let z_cam = rig.sensor.z.mm() - anchor;
    let focus_depth = rig.sensor.focus_distance_mm + z_cam - rig.lens.surfaces[0].vz();
    let aperture = 2.0 * para.entrance_pupil_radius * iris_scale;
    let blur_slope = 0.5 * aperture * efl * focus_depth / ((focus_depth - efl).abs().max(1e-9) * 1000.0) * px_per_mm;
    let band_dq = rig.depth_of_field.band_px / (band_per_mm * px_per_mm);
    let iris_rest = lens_iris_scale(&r.lens, &rp, rig.iris.f_number);
    let plate_per_out = g.plate[0] as f64 / (g.out[0].max(1) as f64 * span);
    let fill = rp.entrance_pupil_radius * iris_rest * efl_rest / 1000.0 * px_per_mm * plate_per_out;
    [fx, fy, blur_slope, band_dq, fill]
}

#[test]
fn a_spherical_lens_keeps_the_single_focal_values_bit_for_bit() {
    // A lens file, its sensor size, the output and plate sizes, the overscan, the focus distance, the f-number, and the plate focal length (depthOfField.plateFocalMm).
    type Case = (&'static str, [f64; 2], [u32; 2], [u32; 2], f64, f64, Option<f64>, f64);
    let cases: [Case; 9] = [
        ("lenses/dgauss.50mm.json", [36.0, 36.0 * 68.0 / 120.0], [120, 68], [120, 68], 0.0, 800.0, Some(2.0), 0.0),
        ("lenses/dgauss.50mm.json", [36.0, 24.0], [96, 64], [96, 64], 0.0, 1000.0, None, 0.0),
        ("lenses/dgauss.50mm.json", [36.0, 24.0], [64, 64], [64, 64], 0.0, 2000.0, None, 0.0),
        ("lenses/dgauss.50mm.json", [36.0, 20.25], [384, 216], [432, 243], 0.0625, 1780.0, Some(1.4), 0.0),
        ("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json", [36.0, 20.25], [192, 108], [192, 108], 0.0, 5000.0, Some(2.8), 0.0),
        ("lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json", [29.2966, 29.2966], [192, 192], [192, 192], 0.0, 323.05, Some(2.8), 97.8651),
        ("lenses/distagon-1973.28mm.json", [20.955, 20.955 * 108.0 / 192.0], [192, 108], [230, 130], 0.1, 10700.0, Some(4.0), 28.0),
        ("lenses/nikkor-s-1964.50mm.json", [36.0, 20.25], [240, 135], [240, 135], 0.0, 3000.0, None, 0.0),
        ("lenses/patents/photo/US20070236805_Example04P.json", [36.0, 24.0], [300, 200], [300, 200], 0.0, 1500.0, None, 0.0),
    ];
    for (rel, sensor, out, plate, overscan, focus, f_number, pf) in cases {
        let d = doc(rel, sensor, out, focus, f_number, pf);
        let rig = Rig::from_value(&d).unwrap();
        let g = DofGeometry { out, plate, overscan };
        let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
        let fill = dof_fill_slope(&rig, &g).unwrap();
        let want = single_focal(&d, &g);
        let got = [s.fx, s.fy, s.blur_slope, s.band_dq, fill];
        for (k, name) in ["fx", "fy", "blur_slope", "band_dq", "fill slope"].iter().enumerate() {
            assert_eq!(got[k].to_bits(), want[k].to_bits(), "{rel} {out:?}: {name} {} against {}", got[k], want[k]);
        }
    }
}

// Where the 550 nm ray from plate point (u, v) at infinity lands, in output pixels, traced without clipping.
// The ray crosses the axis's x z plane at the x z section's entrance pupil and its y z plane at the y z section's, the chief ray of an anamorphic lens whose two pupils lie apart.
// dof_reference::chief_open aims through the y z section's pupil alone, which this lens's rays miss past about 0.6 of the half width.
fn chief(rig: &Rig, s: &lensed_pack::scene::DepthOfField, out: [u32; 2], u: f64, v: f64) -> Option<[f64; 2]> {
    let para = paraxial_trace(&rig.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let media = lensed_core::trace::medium_indices(&rig.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let tt = [-(u - s.cx) / s.fx, (v - s.cy) / s.fy];
    let z0 = -1e4;
    let origin = [tt[0] * (z0 - para.entrance_pupil_z_x), tt[1] * (z0 - para.entrance_pupil_z), z0];
    let r = lensed_core::trace::trace_apertures(&rig.lens, &origin, &[tt[0], tt[1], 1.0], &media)?;
    if r.dir[2] <= 0.0 {
        return None;
    }
    let t = (s.sensor_z - r.pos[2]) / r.dir[2];
    let (x, y) = (r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]);
    Some([(0.5 - x / s.sensor_width_mm) * out[0] as f64, (0.5 + y / s.sensor_height_mm) * out[1] as f64])
}

// The squeeze of the lens (abs(eflY / eflX) at the d line) and the efls of its sections at 550 nm focused at infinity.
fn sections(d: &Value) -> (f64, f64, f64) {
    let r = rest(d);
    let p = paraxial_trace(&r.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    (lensed_core::sensor::lens_squeeze(&r.lens), p.efl_x.abs(), p.efl.abs())
}

#[test]
fn the_plate_focal_length_defaults_to_the_horizontal_efl() {
    let d = doc(COOKE_50, [20.955, 23.57], [1920, 1080], 2000.0, None, 0.0);
    let (squeeze, efl_x, efl_y) = sections(&d);
    assert!(squeeze > 1.9, "the Cooke Anamorphic/i 50 squeezes by {squeeze}");
    let rig = Rig::from_value(&d).unwrap();
    let shot = dof_shot(&rig).unwrap();
    assert_eq!(shot.plate_focal_mm, efl_x, "plate focal {} against eflX {efl_x} (eflY {efl_y})", shot.plate_focal_mm);
    assert_eq!(shot.plate_squeeze, squeeze);
    let f = frame_focal(&d).unwrap();
    assert_eq!((f.efl_mm, f.plate_mm), (efl_x, efl_x), "frame_focal efl and plate");
    let mut set = d.clone();
    set["depthOfField"]["plateFocalMm"] = json!(31.5);
    assert_eq!(dof_shot(&Rig::from_value(&set).unwrap()).unwrap().plate_focal_mm, 31.5, "plateFocalMm is the horizontal focal length");
}

// A desqueezed frame and a squeezed frame of the same sensor: the plate of each is square in angle for the first and squeeze times as wide as tall for the second, and a plate point at the same share of either plate sees the same direction and lands on the same sensor point.
#[test]
fn desqueezed_and_squeezed_plates_map_a_point_to_the_same_frame_position() {
    let sw = 20.955;
    let probe = doc(COOKE_50, [sw, 1.0], [1920, 1080], 1e9, None, 0.0);
    let (squeeze, efl_x, efl_y) = sections(&probe);
    let rows = 1080u32;
    let (cols_d, cols_s) = (1920u32, 960u32);
    // The sensor height a loaded desqueezed plate of 1920 by 1080 sets (plate_sensor_height), and the squeezed plate of the same sensor at 960 columns.
    let sh = lensed_core::sensor::plate_sensor_height(sw, cols_d as f64, rows as f64, squeeze, true);
    for focus in [740.0, 785.0, 6000.0] {
        let mut landings = vec![];
        for (cols, kind) in [(cols_d, "desqueezed"), (cols_s, "squeezed")] {
            let d = doc(COOKE_50, [sw, sh], [cols, rows], focus, None, 0.0);
            let rig = Rig::from_value(&d).unwrap();
            let g = DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 };
            let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
            // Plate pixels per unit slope down over across: 1 for the desqueezed plate's square pixels, the squeeze over the pixel aspect on the sensor for the squeezed one.
            let aspect = s.fy / s.fx;
            let want = squeeze * (rows as f64 / sh) / (cols as f64 / sw);
            assert!((aspect / want - 1.0).abs() < 1e-12, "{kind} at {focus} mm: fy / fx {aspect} against {want}");
            if kind == "desqueezed" {
                assert!((aspect - 1.0).abs() < 1e-12, "desqueezed plate pixels are square in angle, fy / fx {aspect}");
            }
            // The plate's horizontal field is the lens's: the slope across of the plate's edge is the half width over eflX, and down the half height over eflY.
            assert!(((0.5 * cols as f64) / s.fx / (0.5 * sw / efl_x) - 1.0).abs() < 1e-12, "{kind}: horizontal field");
            assert!(((0.5 * rows as f64) / s.fy / (0.5 * sh / efl_y) - 1.0).abs() < 1e-3, "{kind}: vertical field {} against {}", (0.5 * rows as f64) / s.fy, 0.5 * sh / efl_y);
            let mut at = vec![];
            for share in [[0.5, 0.5], [0.9, 0.5], [0.5, 0.1], [0.85, 0.15], [0.2, 0.8]] {
                let (u, v) = (share[0] * cols as f64, share[1] * rows as f64);
                let px = chief(&rig, &s, [cols, rows], u, v).expect("the chief ray lands");
                // The landing in mm on the sensor.
                at.push([(0.5 - px[0] / cols as f64) * sw, (px[1] / rows as f64 - 0.5) * sh]);
            }
            landings.push(at);
        }
        for (k, (a, b)) in landings[0].iter().zip(&landings[1]).enumerate() {
            assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9, "focus {focus} point {k}: desqueezed {a:?} against squeezed {b:?}");
        }
    }
}

// The plate's edges land on the frame's edges up to the lens's distortion at infinity focus: across through eflX and down through eflY.
// With one focal length the plate's edge across landed half way to the frame's edge (eflY), or its edge down twice past it (eflX).
#[test]
fn the_plate_edges_land_near_the_frame_edges() {
    let sw = 20.955;
    let probe = doc(COOKE_50, [sw, 1.0], [1920, 1080], 1e9, None, 0.0);
    let (squeeze, _, _) = sections(&probe);
    let sh = lensed_core::sensor::plate_sensor_height(sw, 1920.0, 1080.0, squeeze, true);
    let d = doc(COOKE_50, [sw, sh], [1920, 1080], 1e9, None, 0.0);
    let rig = Rig::from_value(&d).unwrap();
    let g = DofGeometry { out: [1920, 1080], plate: [1920, 1080], overscan: 0.0 };
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
    // Half way from the center to the right edge, and to the top edge, where the distortion is small.
    let right = chief(&rig, &s, g.out, 0.75 * 1920.0, 540.0).unwrap();
    let top = chief(&rig, &s, g.out, 960.0, 0.25 * 1080.0).unwrap();
    println!("plate point at 0.75 across lands at {:.4} of the width, at 0.25 down at {:.4} of the height", right[0] / 1920.0, top[1] / 1080.0);
    assert!((right[0] / 1920.0 - 0.75).abs() < 0.01, "across: {right:?}");
    assert!((top[1] / 1080.0 - 0.25).abs() < 0.01, "down: {top:?}");
}

// The thin lens blur rate of an anamorphic lens is the larger of its sections' in output pixels across, the y z section's taken through its angle to the x z section's scale.
#[test]
fn the_blur_rate_takes_the_larger_section() {
    let sw = 20.955;
    let probe = doc(COOKE_50, [sw, 1.0], [1920, 1080], 1e9, None, 0.0);
    let (squeeze, _, _) = sections(&probe);
    let sh = lensed_core::sensor::plate_sensor_height(sw, 1920.0, 1080.0, squeeze, true);
    let d = doc(COOKE_50, [sw, sh], [1920, 1080], 2000.0, None, 0.0);
    let rig = Rig::from_value(&d).unwrap();
    let para = paraxial_trace(&rig.lens, DOF_CENTER_LAMBDA_NM).unwrap();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [1920, 1080], plate: [1920, 1080], overscan: 0.0 }).unwrap();
    // The entrance pupil's half widths per unit of inverse depth, as an angle: the blur rates in output pixels across over eflX and the focus term.
    let ratio = (para.entrance_pupil_radius / para.entrance_pupil_radius_x).abs();
    println!("entrance pupil half height over half width {ratio:.4}, blur slope {:.3} px per 1/m, band step {:.5} 1/m", s.blur_slope, s.band_dq);
    let x_only = {
        let iris = lens_iris_scale(&rig.lens, &para, rig.iris.f_number);
        let efl_x = para.efl_x.abs();
        let fd = 1000.0 / s.focus_q;
        para.entrance_pupil_radius_x * iris * efl_x * fd / ((fd - efl_x).abs() * 1000.0) * 1920.0 / sw
    };
    assert!(s.blur_slope >= x_only * (1.0 - 1e-9), "blur slope {} under the x z section's {x_only}", s.blur_slope);
}

// The CPU reference images one bright plate pixel at infinity, focused at infinity, where the anamorphic chief ray of its plate point lands, from a desqueezed plate and from a squeezed one of the same sensor.
#[test]
fn the_reference_images_a_plate_point_where_its_chief_ray_lands() {
    use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
    let sw = 20.955;
    let probe = doc(COOKE_50, [sw, 1.0], [192, 108], 1e9, None, 0.0);
    let (squeeze, _, _) = sections(&probe);
    let rows = 108u32;
    let sh = lensed_core::sensor::plate_sensor_height(sw, 192.0, rows as f64, squeeze, true);
    for (cols, px) in [(192u32, [134usize, 32usize]), (96, [67, 32])] {
        let d = doc(COOKE_50, [sw, sh], [cols, rows], 1e9, None, 0.0);
        let rig = Rig::from_value(&d).unwrap();
        let g = DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 };
        let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &g).unwrap();
        let n = (cols * rows) as usize;
        let mut rgba = vec![0.0f32; 4 * n];
        let i = px[1] * cols as usize + px[0];
        rgba[4 * i..4 * i + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
        let inv_z = vec![0.0f32; n];
        let frame = reference_frame(&rig, &s, &RefPlate { width: cols as usize, height: rows as usize, layers: 1, rgba: &rgba, inv_z: &inv_z }, 32, 4).unwrap();
        let (mut sum, mut cx, mut cy) = (0.0f64, 0.0f64, 0.0f64);
        for y in 0..rows as usize {
            for x in 0..cols as usize {
                let l = frame[3 * (y * cols as usize + x) + 1] as f64;
                sum += l;
                cx += l * (x as f64 + 0.5);
                cy += l * (y as f64 + 0.5);
            }
        }
        assert!(sum > 0.0, "{cols} columns: no light");
        let (cx, cy) = (cx / sum, cy / sum);
        let want = chief(&rig, &s, [cols, rows], px[0] as f64 + 0.5, px[1] as f64 + 0.5).unwrap();
        // Both in mm on the sensor.
        let mm = |p: [f64; 2]| [(0.5 - p[0] / cols as f64) * sw, (p[1] / rows as f64 - 0.5) * sh];
        let (a, b) = (mm([cx, cy]), mm(want));
        let tol = sw / 192.0;
        println!("{cols} columns: centroid {a:?} mm, chief ray {b:?} mm");
        assert!((a[0] - b[0]).abs() < tol && (a[1] - b[1]).abs() < tol, "{cols} columns: centroid {a:?} against the chief ray {b:?}");
    }
}

// The chief ray of the depth of field stage crosses x = 0 at the x z section's entrance pupil and y = 0 at the y z section's (dof_reference::chief_open).
// On the Cooke 50 lookalike (pupils 83.1 and 122.4 mm from the first vertex) it traces from every plate point of the desqueezed frame, out to the corners, and lands within the frame's half width plus a tenth; the frame center lands at the center.
// A spherical lens's chief ray is the ray through the entrance pupil center, bit for bit.
#[test]
fn the_chief_ray_crosses_each_section_at_its_own_entrance_pupil() {
    use lensed_pack::stages::dof_reference::chief_open;
    let squeeze = lensed_core::sensor::lens_squeeze(&Rig::from_value(&lens_doc(COOKE_50)).unwrap().lens);
    let (sw, cols, rows) = (20.95, 1920u32, 1080u32);
    let d = doc(COOKE_50, [sw, sw * rows as f64 / cols as f64 * squeeze], [cols, rows], 1e9, None, 0.0);
    let rig = Rig::from_value(&d).unwrap();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 }).unwrap();
    assert!((s.entrance_pupil_z_x - s.entrance_pupil_z).abs() > 10.0, "the sections' pupils lie apart: {} and {}", s.entrance_pupil_z_x, s.entrance_pupil_z);
    let media = lensed_core::trace::medium_indices(&rig.lens, s.lambdas[s.wave_center as usize]).unwrap();
    let center = chief_open(&rig, &s, &media, [cols, rows], s.cx, s.cy).expect("center");
    assert!((center[0] - cols as f64 / 2.0).abs() < 0.01 && (center[1] - rows as f64 / 2.0).abs() < 0.01, "center lands at {center:?}");
    for (fx, fy) in [(0.98, 0.0), (-0.98, 0.0), (0.0, 0.98), (0.98, 0.98), (-0.98, -0.98), (0.7, -0.98)] {
        let (u, v) = (s.cx * (1.0 + fx), s.cy * (1.0 + fy));
        let p = chief_open(&rig, &s, &media, [cols, rows], u, v).unwrap_or_else(|| panic!("no chief ray from ({fx}, {fy}) of the half width"));
        assert!((p[0] - cols as f64 / 2.0).abs() < 0.6 * cols as f64 && (p[1] - rows as f64 / 2.0).abs() < 0.6 * rows as f64, "({fx}, {fy}) lands at {p:?}");
    }
    let sph = doc("lenses/dgauss.50mm.json", [36.0, 20.25], [cols, rows], 2000.0, None, 0.0);
    let rig = Rig::from_value(&sph).unwrap();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 }).unwrap();
    assert_eq!(s.entrance_pupil_z_x.to_bits(), s.entrance_pupil_z.to_bits(), "a spherical lens has one entrance pupil");
}
