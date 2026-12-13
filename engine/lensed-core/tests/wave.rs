// The wave image of a point source (src/wave.rs) on the Double Gauss: its light, its geometrical limit, and the agreement of its two propagation methods.

use std::path::PathBuf;

use lensed_core::wave::{point_image, traced_spots, WaveMethod, WaveOptions};
use lensed_core::Rig;
use serde_json::{json, Value};

fn rig(f_number: f64, focus_mm: f64) -> Rig {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("lenses").join("dgauss.50mm.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["iris"]["fNumber"] = json!(f_number);
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(focus_mm);
    Rig::from_value(&doc).unwrap()
}

fn options(field_y: f64) -> WaveOptions {
    WaveOptions { source_mm: 1e9, field: [0.0, field_y], out: 128, half_mm: None, center: None, grid: 1024, rays: 129, lambdas: vec![550.0], weights: vec![[1.0, 1.0, 1.0]], method: None, reach_mm: None }
}

fn light(image: &lensed_core::wave::WaveImage) -> f64 {
    let px = 2.0 * image.half_mm / image.out as f64;
    image.rgb.chunks(3).map(|p| p[1]).sum::<f64>() * px * px
}

#[test]
fn the_image_holds_the_light_through_the_pupil() {
    for (field, focus) in [(0.0, 1000.0), (0.25, 1000.0), (0.0, 400.0)] {
        let image = point_image(&rig(2.0, focus), &options(field)).unwrap();
        let share = light(&image) / image.pupil_light;
        // The frame is 1.5 times the traced extent, so a little diffracted light falls outside it.
        assert!(share > 0.985 && share < 1.005, "field {field}, focus {focus}: the frame holds {share} of the light");
        assert!(image.closure_waves < 0.01, "field {field}: the traced rays close the wavefront to {} waves", image.closure_waves);
    }
}

#[test]
fn smoothed_over_its_fringes_the_image_is_the_traced_image() {
    for field in [0.0, 0.25] {
        let r = rig(2.0, 1000.0);
        let o = options(field);
        let image = point_image(&r, &o).unwrap();
        let spots = traced_spots(&r, &WaveOptions { rays: 513, ..o.clone() }, 550.0).unwrap();
        let total_rays: f64 = spots.iter().map(|s| s[2]).sum();
        let total_wave: f64 = image.rgb.chunks(3).map(|p| p[1]).sum();
        let px = 2.0 * image.half_mm / image.out as f64;
        let (cx, cy) = (image.center[0], image.center[1]);
        // The share of the light inside discs about the frame center, of the rays and of the wave image; the discs stay inside the image's shorter extent, clear of the edges, where the fringes move light across a fixed radius.
        let reach = 0.5 * (image.extent[1] - image.extent[0]).min(image.extent[3] - image.extent[2]);
        for share in [0.3, 0.5, 0.7] {
            let radius = share * reach;
            let rays: f64 = spots.iter().filter(|s| (s[0] - cx).hypot(s[1] - cy) < radius).map(|s| s[2]).sum::<f64>() / total_rays;
            let mut wave = 0.0;
            for j in 0..image.out {
                for i in 0..image.out {
                    let (x, y) = (cx - image.half_mm + (i as f64 + 0.5) * px, cy + image.half_mm - (j as f64 + 0.5) * px);
                    if (x - cx).hypot(y - cy) < radius {
                        wave += image.rgb[(j * image.out + i) * 3 + 1];
                    }
                }
            }
            wave /= total_wave;
            assert!((wave - rays).abs() < 0.02, "field {field}, radius share {share}: the wave image holds {wave} inside, the rays {rays}");
        }
    }
}

#[test]
fn the_two_propagation_methods_agree_where_both_are_valid() {
    // Focused at 2250 mm the effective distance is about 2600 mm, inside the range of both methods on this grid.
    let r = rig(2.0, 2250.0);
    let transfer = point_image(&r, &WaveOptions { method: Some(WaveMethod::Transfer), ..options(0.0) }).unwrap();
    assert!(transfer.distance.abs() > 2300.0 && transfer.distance.abs() < 2790.0, "effective distance {}", transfer.distance);
    let single = point_image(&r, &WaveOptions { method: Some(WaveMethod::Single), reach_mm: Some(transfer.reach_mm), center: Some(transfer.center), half_mm: Some(transfer.half_mm), ..options(0.0) }).unwrap();
    // Both at the reach the one transform method affords on this grid, so the iris edge is smoothed alike.
    let transfer = point_image(&r, &WaveOptions { method: Some(WaveMethod::Transfer), reach_mm: Some(single.reach_mm), center: Some(transfer.center), half_mm: Some(transfer.half_mm), ..options(0.0) }).unwrap();
    let max = transfer.rgb.chunks(3).map(|p| p[1]).fold(0.0f64, f64::max);
    let (mut n, mut mean, mut sq) = (0.0, 0.0, 0.0);
    for (a, b) in transfer.rgb.chunks(3).zip(single.rgb.chunks(3)) {
        if a[1] > 0.05 * max {
            n += 1.0;
            mean += a[1];
            sq += (a[1] - b[1]).powi(2);
        }
    }
    mean /= n;
    let rms = (sq / n).sqrt() / mean;
    assert!(rms < 0.03, "the methods differ by {rms} of the mean level");
    assert!((light(&transfer) / light(&single) - 1.0).abs() < 0.01);
}

#[test]
fn in_focus_the_image_is_a_spot_of_the_diffraction_scale() {
    // The source at infinity with the lens focused there, stopped to f/8: the image is the one transform method's, and most of its light lies within a few Airy radii, 1.22 lambda N.
    let r = rig(8.0, 1e9);
    let image = point_image(&r, &WaveOptions { half_mm: Some(0.05), center: Some([0.0, 0.0]), out: 256, ..options(0.0) }).unwrap();
    assert_eq!(image.method, WaveMethod::Single);
    let px = 2.0 * image.half_mm / image.out as f64;
    let airy = 1.22 * 550e-6 * 8.0;
    let (mut inside, mut all) = (0.0, 0.0);
    for j in 0..image.out {
        for i in 0..image.out {
            let (x, y) = (-image.half_mm + (i as f64 + 0.5) * px, image.half_mm - (j as f64 + 0.5) * px);
            let v = image.rgb[(j * image.out + i) * 3 + 1];
            all += v;
            if x.hypot(y) < 3.0 * airy {
                inside += v;
            }
        }
    }
    assert!(inside / all > 0.8, "{} of the light within three Airy radii", inside / all);
}
