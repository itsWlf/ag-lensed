// sensor.z "auto" on the plane of sensor.focusPlane: the least RMS spot of the axial point through the rig's iris ("best"), or the paraxial image ("paraxial").
// The spot here is traced independently of best_focus_z: a polar grid over the entrance pupil, the iris applied at the stop crossing, and the RMS radius on planes around the sensor.

use std::path::PathBuf;

use lensed_core::iris::iris_edge_radius;
use lensed_core::rig::{normalize_rig_value, Rig};
use lensed_core::sensor::{best_focus_z, focus_z, paraxial_trace};
use lensed_core::trace::{trace_ray, TraceOptions};
use serde_json::{json, Value};

fn read(path: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
}

fn rig_at(path: &str, focus_mm: f64, f_number: f64, plane: &str) -> Rig {
    let mut doc = read(path);
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(focus_mm);
    doc["sensor"]["focusPlane"] = json!(plane);
    doc["iris"]["fNumber"] = json!(f_number);
    Rig::from_value(&doc).unwrap()
}

// The rays of the axial point at the rig's focus distance that pass the lens and the iris: their position and direction at the last surface, and their weight.
fn bundle(rig: &Rig) -> Vec<([f64; 3], [f64; 3], f64)> {
    let lens = &rig.lens;
    let para = paraxial_trace(lens, 550.0).unwrap();
    let scale = lensed_core::lens_iris_scale(lens, &para, rig.iris.f_number);
    let object_z = lens.surfaces[0].vz() - rig.sensor.focus_distance_mm;
    let reach = 2.0 * para.entrance_pupil_radius;
    let mut out = vec![];
    // Rings of equal area over a disc twice the entrance pupil, 360 rays per ring.
    for ring in 0..200 {
        let rho = reach * ((ring as f64 + 0.5) / 200.0).sqrt();
        for k in 0..360 {
            let phi = (k as f64 + 0.25 * (ring % 4) as f64) * std::f64::consts::TAU / 360.0;
            let aim = [rho * phi.cos(), rho * phi.sin(), para.entrance_pupil_z];
            let d = [aim[0], aim[1], aim[2] - object_z];
            let r = trace_ray(lens, &[0.0, 0.0, object_z], &d, 550.0, None, TraceOptions { geometry_only: true, ..Default::default() }).unwrap();
            let Some([u, v]) = r.stop_uv else { continue };
            if !r.alive || (u * u + v * v).sqrt() > iris_edge_radius(&rig.iris, scale, v.atan2(u)) {
                continue;
            }
            // The solid angle of the cell: the aim area over the squared distance, times the cosine at the aim plane.
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            out.push((r.pos, r.dir, d[2] / len.powi(3)));
        }
    }
    out
}

fn rms_at(rays: &[([f64; 3], [f64; 3], f64)], z: f64) -> f64 {
    let (mut sw, mut sx, mut sy, mut sxx) = (0.0, 0.0, 0.0, 0.0);
    for (p, d, w) in rays {
        let t = (z - p[2]) / d[2];
        let (x, y) = (p[0] + t * d[0], p[1] + t * d[1]);
        sw += w;
        sx += w * x;
        sy += w * y;
        sxx += w * (x * x + y * y);
    }
    (sxx / sw - (sx / sw).powi(2) - (sy / sw).powi(2)).max(0.0).sqrt()
}

const MASTER_PRIME: &str = "lenses/masterprime-2004.50mm.json";
const XEEN_50: &str = "lenses/lookalike/rokinon-xeen/rokinon-xeen.50mm.json";

#[test]
fn the_auto_focused_sensor_lies_on_the_least_rms_spot_of_the_focus_distance() {
    for (path, focus, f_number) in [
        (MASTER_PRIME, 355.0, 1.3),
        (MASTER_PRIME, 355.0, 4.0),
        (MASTER_PRIME, 5936.0, 1.3),
        (XEEN_50, 389.0, 1.415),
        ("lenses/dgauss.50mm.json", 1000.0, 2.0),
    ] {
        let rig = rig_at(path, focus, f_number, "best");
        let rays = bundle(&rig);
        let z = rig.sensor.z.mm();
        let at = rms_at(&rays, z);
        // The least spot of the independent rays, from three planes 0.01 mm apart (the variance is quadratic in z), lies within 3 micrometers of the sensor.
        let v = [-0.01, 0.0, 0.01].map(|dz| rms_at(&rays, z + dz).powi(2));
        let least = z - 0.01 * (v[2] - v[0]) / (2.0 * (v[2] - 2.0 * v[1] + v[0]));
        assert!((least - z).abs() < 0.003, "{path} at {focus} mm, f/{f_number}: least spot at {least}, sensor at {z}");
        let wider = [-0.02, 0.02].map(|dz| rms_at(&rays, z + dz));
        assert!(wider.iter().all(|&w| w > at), "{path} at {focus} mm, f/{f_number}: spot {at} on the sensor, {wider:?} 0.02 mm away");
    }
}

#[test]
fn best_focus_is_sharper_than_the_paraxial_image_where_the_lens_has_spherical_aberration() {
    // Kernel radii (sqrt(2) RMS) in pixels of a 20.955 mm frame 1920 pixels wide: 8.9 and 3.4 px for the Master Prime at 355 mm and T1.3, 16.0 and 3.0 px for the Rokinon Xeen 50 lookalike at 389 mm.
    let px = 1920.0 / 20.955 * std::f64::consts::SQRT_2;
    for (path, focus, f_number, shift, paraxial_px, best_px) in [(MASTER_PRIME, 355.0, 1.3, -0.25, 8.9, 3.4), (XEEN_50, 389.0, 1.415, -0.52, 16.0, 3.0)] {
        let best = rig_at(path, focus, f_number, "best");
        let paraxial = rig_at(path, focus, f_number, "paraxial");
        assert_eq!(paraxial.sensor.z.mm(), focus_z(&paraxial.lens, focus, 550.0).unwrap(), "{path}: paraxial plane");
        let dz = best.sensor.z.mm() - paraxial.sensor.z.mm();
        assert!((dz - shift).abs() < 0.02, "{path}: best minus paraxial {dz} mm against {shift}");
        let rays = bundle(&best);
        let on_best = rms_at(&rays, best.sensor.z.mm()) * px;
        let on_paraxial = rms_at(&rays, paraxial.sensor.z.mm()) * px;
        assert!((on_best - best_px).abs() < 0.3 && (on_paraxial - paraxial_px).abs() < 0.5, "{path}: {on_best} px best, {on_paraxial} px paraxial");
    }
}

#[test]
fn the_iris_moves_the_plane_of_best_focus_and_not_the_paraxial_image() {
    let open = rig_at(MASTER_PRIME, 355.0, 1.3, "best");
    let stopped = rig_at(MASTER_PRIME, 355.0, 4.0, "best");
    assert!(stopped.sensor.z.mm() - open.sensor.z.mm() > 0.2, "f/4 {} against f/1.3 {}", stopped.sensor.z.mm(), open.sensor.z.mm());
    assert_eq!(rig_at(MASTER_PRIME, 355.0, 1.3, "paraxial").sensor.z.mm(), rig_at(MASTER_PRIME, 355.0, 4.0, "paraxial").sensor.z.mm());
    // A stop wide open (an f-number below the lens's, a circular iris) is best_focus_z without an iris.
    let mut doc = read(MASTER_PRIME);
    doc["sensor"]["focusDistanceMm"] = json!(355.0);
    doc["iris"]["fNumber"] = json!(0.5);
    doc["iris"]["blades"] = json!(0);
    let wide = Rig::from_value(&doc).unwrap();
    assert!((wide.sensor.z.mm() - best_focus_z(&wide.lens, 355.0, 550.0, None).unwrap()).abs() < 1e-9);
}

#[test]
fn best_focus_at_infinity_and_a_bad_focus_plane() {
    let rig = rig_at(MASTER_PRIME, 1e15, 1.3, "best");
    let z = rig.sensor.z.mm();
    assert!(z.is_finite() && (z - focus_z(&rig.lens, f64::INFINITY, 550.0).unwrap()).abs() < 0.05);
    let mut doc = read(MASTER_PRIME);
    doc["sensor"]["focusPlane"] = json!("marginal");
    let err = normalize_rig_value(&doc).unwrap_err().0;
    assert!(err.contains("sensor.focusPlane"), "{err}");
}

#[test]
fn the_sensor_stack_is_laid_out_in_front_of_the_plane_of_best_focus() {
    let mut doc = read("lenses/dgauss.50mm.json");
    doc["sensor"]["focusDistanceMm"] = json!(1000.0);
    doc["sensor"]["stack"] = json!([{ "thicknessMm": 2.0, "glass": "N-BK7", "gapMm": 0.5 }]);
    let rig = Rig::from_value(&doc).unwrap();
    let rays = bundle(&rig);
    let z = rig.sensor.z.mm();
    let at = rms_at(&rays, z);
    assert!([-0.02, 0.02].iter().all(|dz| rms_at(&rays, z + dz) > at), "spot {at} on the sensor behind the plate");
}
