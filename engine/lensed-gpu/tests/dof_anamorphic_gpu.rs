// The depth of field stage through an anamorphic lens (docs/schema/depthoffield.md, Plate): the Cooke Anamorphic/i Special Flare 50mm lookalike on a desqueezed 1920 by 1080 frame 20.955 mm wide.
// A focus rack from 490 mm (the closest focus its moving element reaches is 488 mm) to 6 m over a plate with a near foreground and a far background renders at every focus, with the plate focal length at its default (eflX) and at eflY, where each band's conv scale follows the farther of its thin lens margin and its kernels' traced reach.
// A bright plate pixel near the frame's right edge and one near its top edge, in focus, land where the CPU reference (dof_reference) images them, from a desqueezed and from a squeezed plate.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};

const LENS: &str = "lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json";
const SENSOR_WIDTH_MM: f64 = 20.955;

// The rig on a frame of `cols` by `rows` pixels of the sensor of a desqueezed 1920 by 1080 plate (plate_sensor_height), focused at `focus_mm`, quality low.
fn rig(cols: u32, rows: u32, focus_mm: f64, plate_focal_mm: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(LENS)).unwrap()).unwrap();
    let squeeze = lensed_core::sensor::lens_squeeze(&Rig::from_value(&raw).unwrap().lens);
    raw["sensor"]["cols"] = serde_json::json!(cols);
    raw["sensor"]["rows"] = serde_json::json!(rows);
    raw["sensor"]["width"] = serde_json::json!(SENSOR_WIDTH_MM);
    raw["sensor"]["height"] = serde_json::json!(lensed_core::sensor::plate_sensor_height(SENSOR_WIDTH_MM, 1920.0, 1080.0, squeeze, true));
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "plateFocalMm": plate_focal_mm });
    Rig::from_value(&raw).expect("rig")
}

fn gpu() -> Gpu {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu")
}

// A plate of a textured disc 425 mm away over a striped wall 6 m away, with bright points on both.
fn rack_plate(w: u32, h: u32) -> DofPlate {
    let n = (w * h) as usize;
    let mut rgba = vec![0.0f32; 4 * n];
    let mut inv_z = vec![0.0f32; n];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = y * w as usize + x;
            let (fx, fy) = (x as f64 / w as f64, y as f64 / h as f64);
            let near = (fx - 0.35).hypot((fy - 0.55) * h as f64 / w as f64) < 0.15;
            let v = if near { 0.3 + 0.2 * ((x / 8 + y / 8) % 2) as f32 } else { 0.1 + 0.1 * ((x / 24) % 2) as f32 };
            let bright = (x % 97 == 13 && y % 89 == 7) as u32 as f32 * 40.0;
            rgba[4 * i..4 * i + 4].copy_from_slice(&[v + bright, v + bright, v + bright, 1.0]);
            inv_z[i] = if near { 1.0 / 0.425 } else { 1.0 / 6.0 };
        }
    }
    DofPlate { id: 1, width: w, height: h, layers: 1, rgba, inv_z }
}

#[test]
fn an_anamorphic_focus_rack_fits_its_kernel_margins() {
    let gpu = gpu();
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (w, h) = (1920u32, 1080u32);
    let plate = rack_plate(w, h);
    let efl_y = lensed_core::paraxial_trace(&rig(w, h, 1e9, 0.0).lens, 550.0).unwrap().efl.abs();
    let mut failed = vec![];
    for plate_focal in [0.0, efl_y] {
        for focus in [490.0, 551.4, 785.0, 1388.4, 6000.0] {
            let rg = rig(w, h, focus, plate_focal);
            let shot = dof_shot(&rg).unwrap();
            let t = std::time::Instant::now();
            match r.render_rig(&gpu, &rg, &shot, &plate, [w, h]) {
                Ok(frame) => {
                    let mean = frame.iter().map(|&v| v as f64).sum::<f64>() / frame.len() as f64;
                    println!("plate focal {plate_focal:.3} mm, focus {focus} mm: {:.2} s, mean {mean:.4}", t.elapsed().as_secs_f64());
                    if !mean.is_finite() || mean <= 0.0 {
                        failed.push(format!("plate focal {plate_focal}, focus {focus}: mean {mean}"));
                    }
                }
                Err(e) => failed.push(format!("plate focal {plate_focal}, focus {focus}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

// The luminance weighted centroid of a frame in output pixels.
fn centroid(img: &[f32], w: u32, h: u32) -> [f64; 2] {
    let (mut s, mut x, mut y) = (0.0f64, 0.0f64, 0.0f64);
    for j in 0..h as usize {
        for i in 0..w as usize {
            let o = 3 * (j * w as usize + i);
            let l = 0.2126 * img[o] as f64 + 0.7152 * img[o + 1] as f64 + 0.0722 * img[o + 2] as f64;
            s += l;
            x += l * (i as f64 + 0.5);
            y += l * (j as f64 + 0.5);
        }
    }
    [x / s, y / s]
}

#[test]
fn a_point_near_the_frame_edge_lands_where_the_reference_images_it() {
    let gpu = gpu();
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut failed = vec![];
    // Each plate has its own id, as the renderer keeps the plate of an id it was given before.
    let mut id = 2u64;
    // A desqueezed 480 by 270 frame and a squeezed 240 by 270 frame of the same sensor; the points at the same shares of either plate.
    for (w, h) in [(480u32, 270u32), (240, 270)] {
        for share in [[0.92, 0.5], [0.5, 0.08], [0.88, 0.12]] {
            let rg = rig(w, h, 6000.0, 0.0);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [w, h], plate: [w, h], overscan: 0.0 }).unwrap();
            let n = (w * h) as usize;
            let (px, py) = ((share[0] * w as f64) as usize, (share[1] * h as f64) as usize);
            let mut rgba = vec![0.0f32; 4 * n];
            let i = py * w as usize + px;
            rgba[4 * i..4 * i + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
            let mut inv_z_point = vec![-1.0f32; n];
            inv_z_point[i] = 1.0 / 6.0;
            let plate = DofPlate { id, width: w, height: h, layers: 1, rgba: rgba.clone(), inv_z: inv_z_point.clone() };
            id += 1;
            let frame = r.render(&gpu, &s, &plate, [w, h]).expect("render");
            let reference = reference_frame(&rg, &s, &RefPlate { width: w as usize, height: h as usize, layers: 1, rgba: &rgba, inv_z: &inv_z_point }, 48, threads).expect("reference");
            let (a, b) = (centroid(&frame, w, h), centroid(&reference, w, h));
            // The tolerance is half a pixel of the desqueezed frame, in each frame's own pixels across.
            let tol = [0.5 * w as f64 / 480.0, 0.5];
            println!("{w} by {h}, plate point {share:?}: GPU {a:?}, reference {b:?}");
            if !((a[0] - b[0]).abs() <= tol[0] && (a[1] - b[1]).abs() <= tol[1]) {
                failed.push(format!("{w} by {h}, plate point {share:?}: GPU {a:?} against the reference {b:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
