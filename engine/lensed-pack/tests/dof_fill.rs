// The fill of a one layer depth plate (lensed_pack::stages::depth_fill) against the true layers, through the CPU reference of the depth of field stage (lensed_pack::stages::dof_reference).
// Each scene is drawn as true layers at 4 by 4 samples per pixel, then flattened to one layer whose pixels average the composite and carry the depth of the nearest layer that covers any of their samples.
// The true layers, the flat layer, and the flat layer through the fill are rendered with the foreground and with the background in focus.
// Creates no GPU device.
// `cargo test --release -p lensed-pack --test dof_fill -- --ignored` also writes contact sheets to the folder in DOF_FILL_SHEETS (when set), prints the table at 240 by 135 pixels, and times the fill at 1920 by 1080 and 3840 by 2160.

#![allow(clippy::needless_range_loop)]

use std::path::PathBuf;

use lensed_pack::stages::depth_fill::depth_fill_with_counts;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_fill_slope, dof_frame, dof_shot, focus_for_depth, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const SS: usize = 4;
const NEAR_MM: f32 = 1000.0;
const FAR_MM: f32 = 10000.0;

// The Double Gauss at f/2 on a sensor of w / 20 mm, so the thin lens blur is 12.5 output pixels per unit of inverse depth at any size.
fn rig_doc(w: u32, h: u32, waves: u32, grid: u32) -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let sw = w as f64 / 20.0;
    raw["sensor"]["cols"] = serde_json::json!(w);
    raw["sensor"]["rows"] = serde_json::json!(h);
    raw["sensor"]["width"] = serde_json::json!(sw);
    raw["sensor"]["height"] = serde_json::json!(sw * h as f64 / w as f64);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(waves);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "full", "pupilSamples": grid, "exactThreshold": 1e-6, "exactBlurPx": 0 });
    raw
}

fn rig_at(doc: &serde_json::Value, depth_mm: f32) -> lensed_core::Rig {
    let mut d = doc.clone();
    d["sensor"]["focusDistanceMm"] = serde_json::json!(focus_for_depth(doc, depth_mm as f64).unwrap());
    lensed_core::Rig::from_value(&d).unwrap()
}

// One true layer at the sample resolution: premultiplied RGB, coverage, and depth in mm per sample.
struct Layer {
    rgb: Vec<[f32; 3]>,
    cov: Vec<f32>,
    depth: Vec<f32>,
}

// A scene at `w` by `h` output pixels drawn at SS by SS samples per pixel: its layers, nearest first, from a function of the sample center in output pixels.
type Draw = fn(f32, f32, f32) -> Vec<([f32; 3], f32, f32)>;

fn draw(w: usize, h: usize, f: Draw) -> Vec<Layer> {
    let (sw, sh) = (w * SS, h * SS);
    let k = w as f32 / 240.0;
    let mut layers: Vec<Layer> = vec![];
    for sy in 0..sh {
        for sx in 0..sw {
            let (x, y) = ((sx as f32 + 0.5) / SS as f32, (sy as f32 + 0.5) / SS as f32);
            let v = f(x / k, y / k, k);
            if layers.is_empty() {
                layers = (0..v.len()).map(|_| Layer { rgb: vec![[0.0; 3]; sw * sh], cov: vec![0.0; sw * sh], depth: vec![0.0; sw * sh] }).collect();
            }
            for (l, (c, a, z)) in v.into_iter().enumerate() {
                let i = sy * sw + sx;
                layers[l].rgb[i] = [c[0] * a, c[1] * a, c[2] * a];
                layers[l].cov[i] = a;
                layers[l].depth[i] = z;
            }
        }
    }
    layers
}

// The true layers as a plate: each pixel averages its samples, with the nearest depth of its covered samples.
fn true_plate(w: usize, h: usize, layers: &[Layer]) -> DepthPlateImage {
    let n = w * h;
    let sw = w * SS;
    let mut rgba = vec![0.0f32; 4 * n * layers.len()];
    let mut depth = vec![0.0f32; n * layers.len()];
    for (l, layer) in layers.iter().enumerate() {
        for y in 0..h {
            for x in 0..w {
                let (mut c, mut a, mut z) = ([0.0f32; 3], 0.0f32, f32::INFINITY);
                for j in 0..SS {
                    for i in 0..SS {
                        let s = (y * SS + j) * sw + x * SS + i;
                        for k in 0..3 {
                            c[k] += layer.rgb[s][k];
                        }
                        a += layer.cov[s];
                        if layer.cov[s] > 0.0 {
                            z = z.min(layer.depth[s]);
                        }
                    }
                }
                let m = (SS * SS) as f32;
                let o = l * n + y * w + x;
                rgba[4 * o..4 * o + 4].copy_from_slice(&[c[0] / m, c[1] / m, c[2] / m, a / m]);
                depth[o] = if z.is_finite() { z } else { 0.0 };
            }
        }
    }
    DepthPlateImage { width: w as u32, height: h as u32, layers: layers.len() as u32, rgba, depth_mm: depth }
}

// The layers composited per sample and averaged per pixel, with the nearest depth of any covered sample.
fn flat_plate(w: usize, h: usize, layers: &[Layer]) -> DepthPlateImage {
    let n = w * h;
    let sw = w * SS;
    let mut rgba = vec![0.0f32; 4 * n];
    let mut depth = vec![0.0f32; n];
    for y in 0..h {
        for x in 0..w {
            let (mut c, mut z) = ([0.0f32; 3], f32::INFINITY);
            for j in 0..SS {
                for i in 0..SS {
                    let s = (y * SS + j) * sw + x * SS + i;
                    let mut t = 1.0f32;
                    for layer in layers {
                        for k in 0..3 {
                            c[k] += t * layer.rgb[s][k];
                        }
                        if layer.cov[s] > 0.0 {
                            z = z.min(layer.depth[s]);
                        }
                        t *= 1.0 - layer.cov[s];
                    }
                }
            }
            let m = (SS * SS) as f32;
            rgba[4 * (y * w + x)..4 * (y * w + x) + 4].copy_from_slice(&[c[0] / m, c[1] / m, c[2] / m, 1.0]);
            depth[y * w + x] = z;
        }
    }
    DepthPlateImage { width: w as u32, height: h as u32, layers: 1, rgba, depth_mm: depth }
}

fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    (x - cx).hypot(y - cy) <= r
}

fn stripes(x: f32, y: f32) -> [f32; 3] {
    let v = 0.05 + 0.15 * ((x / 4.0).floor().rem_euclid(2.0)) + 0.08 * ((y / 9.0).floor().rem_euclid(2.0));
    [0.8 * v, 0.9 * v, v]
}

// Lights of the scenes: center in pixels at 240 by 135, radius, value, color.
fn lights(x: f32, y: f32, list: &[(f32, f32, f32, f32, [f32; 3])], base: [f32; 3]) -> [f32; 3] {
    let mut c = base;
    for &(cx, cy, r, v, col) in list {
        if disc(x, y, cx, cy, r) {
            for k in 0..3 {
                c[k] += v * col[k];
            }
        }
    }
    c
}

// A textured disc and a slanted bar 1 m away over a striped wall with lights 10 m away.
fn scene_object(x: f32, y: f32, _k: f32) -> Vec<([f32; 3], f32, f32)> {
    let far = lights(x, y, &[(60.0, 40.0, 1.5, 40.0, [1.0, 0.8, 0.5]), (150.0, 90.0, 1.5, 30.0, [0.6, 0.8, 1.0]), (205.0, 30.0, 1.5, 60.0, [1.0, 1.0, 0.9])], stripes(x, y));
    let in_disc = disc(x, y, 90.0, 68.0, 36.0);
    let in_bar = ((x - 160.0) - 0.35 * (y - 68.0)).abs() < 9.0 && (10.0..125.0).contains(&y);
    let ring = 0.5 + 0.5 * (x - 90.0).hypot(y - 68.0).sin();
    let near = if in_disc { [0.1 + 0.2 * ring, 0.3 * ring + 0.1, 0.05] } else { [0.3, 0.2, 0.1] };
    vec![(near, if in_disc || in_bar { 1.0 } else { 0.0 }, NEAR_MM), (far, 1.0, FAR_MM)]
}

// A dark post 1 m away with far lights 10 m away cut by its edges or clear of them by 1, 3, and 8 pixels.
fn scene_light(x: f32, y: f32, _k: f32) -> Vec<([f32; 3], f32, f32)> {
    let list = [
        (111.0, 20.0, 2.0, 100.0, [1.0, 0.85, 0.6]),
        (107.0, 50.0, 2.0, 100.0, [1.0, 0.85, 0.6]),
        (105.0, 80.0, 2.0, 100.0, [1.0, 0.85, 0.6]),
        (100.0, 110.0, 2.0, 100.0, [1.0, 0.85, 0.6]),
        (139.0, 30.0, 2.0, 100.0, [0.7, 0.9, 1.0]),
        (145.0, 70.0, 2.0, 100.0, [0.7, 0.9, 1.0]),
    ];
    let far = lights(x, y, &list, [0.02, 0.022, 0.025]);
    let post = (110.0..140.0).contains(&x);
    vec![([0.06, 0.05, 0.04], if post { 1.0 } else { 0.0 }, NEAR_MM), (far, 1.0, FAR_MM)]
}

// A slanted wire 1.5 pixels wide 1 m away over stripes 10 m away, with a light centered behind it and one 3 pixels off it.
fn scene_wire(x: f32, y: f32, _k: f32) -> Vec<([f32; 3], f32, f32)> {
    let cx = |y: f32| 120.0 + 0.1 * (y - 68.0);
    let far = lights(x, y, &[(cx(40.0), 40.0, 1.5, 100.0, [1.0, 1.0, 0.9]), (cx(95.0) + 3.0, 95.0, 1.5, 100.0, [1.0, 0.7, 0.4])], stripes(x, y));
    let wire = (x - cx(y)).abs() < 0.75;
    vec![([0.03, 0.03, 0.03], if wire { 1.0 } else { 0.0 }, NEAR_MM), (far, 1.0, FAR_MM)]
}

// A floor receding from 2 m to a wall 20 m away, a box 4 m away standing on it, and a ball 1 m away.
fn scene_floor(x: f32, y: f32, _k: f32) -> Vec<([f32; 3], f32, f32)> {
    let horizon = 40.0;
    let zf = if y > horizon + 0.5 { (2000.0 * 95.0 / (y - horizon)).min(20000.0) } else { 20000.0 };
    let wall = zf >= 20000.0;
    let xw = (x - 120.0) * zf / 1000.0;
    let check = ((xw / 400.0).floor() + (zf / 400.0).floor()).rem_euclid(2.0);
    let floor = if check > 0.0 { [0.4, 0.25, 0.13] } else { [0.13, 0.09, 0.05] };
    let wallc = lights(x, y, &[(70.0, 20.0, 1.5, 80.0, [1.0, 0.8, 0.5]), (175.0, 28.0, 1.5, 50.0, [0.7, 0.8, 1.0])], [0.3 * stripes(x, y)[0] + 0.1, 0.12, 0.08]);
    let bg = if wall { wallc } else { floor };
    let in_box = (130.0..190.0).contains(&x) && (35.0..95.0).contains(&y);
    let boxc = [0.15 + 0.2 * ((x / 6.0).floor().rem_euclid(2.0)), 0.2, 0.3];
    let in_ball = disc(x, y, 95.0, 85.0, 28.0);
    let ballc = [0.5, 0.06, 0.04];
    vec![(ballc, if in_ball { 1.0 } else { 0.0 }, NEAR_MM), (boxc, if in_box { 1.0 } else { 0.0 }, 4000.0), (bg, 1.0, zf)]
}

const SCENES: [(&str, Draw); 4] = [("object", scene_object), ("light", scene_light), ("wire", scene_wire), ("floor", scene_floor)];

fn render(rig: &lensed_core::Rig, p: &DepthPlateImage, grid: usize) -> Vec<f32> {
    let g = DofGeometry { out: [p.width, p.height], plate: [p.width, p.height], overscan: 0.0 };
    let s = dof_frame(rig, &dof_shot(rig).unwrap(), &g).unwrap();
    let packed = depth_plate(p).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&packed.rgba.0), f32s(&packed.inv_z.0));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    reference_frame(rig, &s, &RefPlate { width: p.width as usize, height: p.height as usize, layers: p.layers as usize, rgba: &rgba, inv_z: &inv_z }, grid, threads).unwrap()
}

// A linear value as an 8 bit display value: exposure, x / (1 + x), and the sRGB curve.
fn tone(v: f32, expo: f32) -> f32 {
    let y = (v * expo).max(0.0);
    let t = y / (1.0 + y);
    255.0 * if t <= 0.0031308 { 12.92 * t } else { 1.055 * t.powf(1.0 / 2.4) - 0.055 }
}

// The pixels within `r` pixels of a depth edge of the flat plate (a 4 neighbor pair whose blur offsets differ by more than 1 pixel at `slope`).
fn edge_zone(p: &DepthPlateImage, slope: f64, r: i64) -> Vec<bool> {
    let (w, h) = (p.width as usize, p.height as usize);
    let d: Vec<f64> = p.depth_mm.iter().map(|&z| if z.is_finite() && z > 0.0 { slope * 1000.0 / z as f64 } else { 0.0 }).collect();
    let mut edge = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x + 1 < w && (d[i] - d[i + 1]).abs() > 1.0 {
                edge[i] = true;
                edge[i + 1] = true;
            }
            if y + 1 < h && (d[i] - d[i + w]).abs() > 1.0 {
                edge[i] = true;
                edge[i + w] = true;
            }
        }
    }
    let mut zone = vec![false; w * h];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if !edge[(y * w as i64 + x) as usize] {
                continue;
            }
            for yy in (y - r).max(0)..(y + r + 1).min(h as i64) {
                for xx in (x - r).max(0)..(x + r + 1).min(w as i64) {
                    zone[(yy * w as i64 + xx) as usize] = true;
                }
            }
        }
    }
    zone
}

// The mean and 99th percentile of the display difference of frame a against frame b over the masked pixels, channel mean per pixel.
fn err(a: &[f32], b: &[f32], mask: &[bool], expo: f32) -> (f64, f64) {
    let mut e: Vec<f64> = mask
        .iter()
        .enumerate()
        .filter(|(_, &m)| m)
        .map(|(i, _)| (0..3).map(|c| (tone(a[3 * i + c], expo) - tone(b[3 * i + c], expo)).abs() as f64).sum::<f64>() / 3.0)
        .collect();
    if e.is_empty() {
        return (0.0, 0.0);
    }
    e.sort_by(|x, y| x.total_cmp(y));
    let mean = e.iter().sum::<f64>() / e.len() as f64;
    (mean, e[((e.len() - 1) as f64 * 0.99).round() as usize])
}

fn light(a: &[f32]) -> f64 {
    a.iter().map(|&v| v as f64).sum()
}

struct Row {
    scene: &'static str,
    focus: &'static str,
    flat_zone: (f64, f64),
    fill_zone: (f64, f64),
    flat_frame: (f64, f64),
    fill_frame: (f64, f64),
    flat_light: f64,
    fill_light: f64,
    fill_zone_light: f64,
    ring: usize,
    band: usize,
}

struct Case {
    rows: Vec<Row>,
    // Per scene and focus: the flat plate, the fill layer, and the three frames, for the contact sheets.
    images: Vec<(String, DepthPlateImage, DepthPlateImage, [Vec<f32>; 3])>,
}

fn run(w: usize, h: usize, waves: u32, grid: usize, scenes: &[(&'static str, Draw)]) -> Case {
    let doc = rig_doc(w as u32, h as u32, waves, grid as u32);
    let mut rows = vec![];
    let mut images = vec![];
    for &(name, f) in scenes {
        let layers = draw(w, h, f);
        let truth = true_plate(w, h, &layers);
        let flat = flat_plate(w, h, &layers);
        let probe = rig_at(&doc, NEAR_MM);
        let g = DofGeometry { out: [w as u32, h as u32], plate: [w as u32, h as u32], overscan: 0.0 };
        let slope = dof_fill_slope(&probe, &g).unwrap();
        let filled = depth_fill_with_counts(&flat, slope);
        let zone = edge_zone(&flat, slope, 12);
        let all = vec![true; w * h];
        let lum: Vec<f32> = (0..w * h).map(|i| (flat.rgba[4 * i] + flat.rgba[4 * i + 1] + flat.rgba[4 * i + 2]) / 3.0).collect();
        let mut sorted = lum.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let expo = 0.5 / sorted[(sorted.len() as f64 * 0.9) as usize].max(1e-6);
        for (focus, depth) in [("near", NEAR_MM), ("far", FAR_MM)] {
            let rig = rig_at(&doc, depth);
            let a = render(&rig, &truth, grid);
            let b = render(&rig, &flat, grid);
            let c = render(&rig, &filled.plate, grid);
            let zl = |v: &[f32]| (0..w * h).filter(|&i| zone[i]).map(|i| (0..3).map(|k| v[3 * i + k] as f64).sum::<f64>()).sum::<f64>();
            rows.push(Row {
                scene: name,
                focus,
                flat_zone: err(&b, &a, &zone, expo),
                fill_zone: err(&c, &a, &zone, expo),
                flat_frame: err(&b, &a, &all, expo),
                fill_frame: err(&c, &a, &all, expo),
                flat_light: light(&b) / light(&a),
                fill_light: light(&c) / light(&a),
                fill_zone_light: zl(&c) / zl(&a),
                ring: filled.ring,
                band: filled.band,
            });
            images.push((format!("{name}_{focus}"), flat.clone(), filled.plate.clone(), [a, b, c]));
        }
    }
    Case { rows, images }
}

fn print_rows(rows: &[Row]) {
    println!("| scene | focus | ring | band | flat zone mean / p99 | fill zone mean / p99 | flat frame mean / p99 | fill frame mean / p99 | flat light | fill light | fill zone light |");
    for r in rows {
        println!(
            "| {} | {} | {} | {} | {:.2} / {:.1} | {:.2} / {:.1} | {:.3} / {:.1} | {:.3} / {:.1} | {:.4} | {:.4} | {:.4} |",
            r.scene, r.focus, r.ring, r.band, r.flat_zone.0, r.flat_zone.1, r.fill_zone.0, r.fill_zone.1, r.flat_frame.0, r.flat_frame.1, r.fill_frame.0, r.fill_frame.1, r.flat_light, r.fill_light, r.fill_zone_light
        );
    }
}

#[test]
fn the_fill_brings_a_flat_plate_closer_to_its_true_layers_without_adding_light() {
    let case = run(120, 68, 1, 16, &SCENES);
    print_rows(&case.rows);
    let (mut flat, mut fill) = (0.0, 0.0);
    for r in &case.rows {
        flat += r.flat_zone.0;
        fill += r.fill_zone.0;
        assert!(r.fill_zone.0 < r.flat_zone.0, "{} {}: the fill's edge error {:.3} under the flat plate's {:.3}", r.scene, r.focus, r.fill_zone.0, r.flat_zone.0);
        assert!(r.fill_light < LIGHT_TOL, "{} {}: the fill adds no light: {:.4} of the true layers' light", r.scene, r.focus, r.fill_light);
        assert!(r.fill_zone_light < ZONE_LIGHT_TOL, "{} {}: the fill adds no light near the edges: {:.4}", r.scene, r.focus, r.fill_zone_light);
    }
    assert!(fill < 0.6 * flat, "the fill's mean edge error {fill:.3} is under 0.6 of the flat plate's {flat:.3}");
}

// The light of the frame over the true layers' light may exceed 1 by this much: a pixel's flux falls with its inverse depth by about 0.5 percent from 10 m to 1 m at these focus distances, and the flat plate puts the background share of its edge pixels at the near depth.
const LIGHT_TOL: f64 = 1.01;
// The same over the pixels near the edges.
const ZONE_LIGHT_TOL: f64 = 1.02;

#[test]
fn a_fill_at_the_depth_of_the_plate_in_front_of_it_doubles_the_light() {
    // The control of the light check: the fill of the object scene moved to the depth of the plate pixel in front of it is not blocked, so its light adds to the plate's.
    let (w, h) = (120usize, 68usize);
    let doc = rig_doc(w as u32, h as u32, 1, 16);
    let layers = draw(w, h, scene_object);
    let truth = true_plate(w, h, &layers);
    let flat = flat_plate(w, h, &layers);
    let rig = rig_at(&doc, NEAR_MM);
    let slope = dof_fill_slope(&rig, &DofGeometry { out: [w as u32, h as u32], plate: [w as u32, h as u32], overscan: 0.0 }).unwrap();
    let mut wrong = depth_fill_with_counts(&flat, slope).plate;
    let n = w * h;
    for i in 0..n {
        if wrong.rgba[4 * (n + i) + 3] > 0.0 && wrong.rgba[4 * i + 3] >= 1.0 {
            wrong.depth_mm[n + i] = wrong.depth_mm[i];
        }
    }
    let ratio = light(&render(&rig, &wrong, 16)) / light(&render(&rig, &truth, 16));
    println!("fill at the plate's depth: {ratio:.4} of the true layers' light");
    assert!(ratio > LIGHT_TOL, "the light check catches a doubled fill: {ratio:.4}");
}

fn png(path: &std::path::Path, w: usize, h: usize, tiles: &[(String, Vec<[u8; 3]>)]) {
    let z = 2;
    let pad = 4;
    let cols = 4;
    let rows = tiles.len().div_ceil(cols);
    let (tw, th) = (w * z, h * z);
    let mut img = image::RgbImage::new((cols * (tw + pad)) as u32, (rows * (th + pad)) as u32);
    for (k, (_, px)) in tiles.iter().enumerate() {
        let (ox, oy) = ((k % cols) * (tw + pad), (k / cols) * (th + pad));
        for y in 0..th {
            for x in 0..tw {
                img.put_pixel((ox + x) as u32, (oy + y) as u32, image::Rgb(px[(y / z) * w + x / z]));
            }
        }
    }
    img.save(path).unwrap();
}

#[test]
#[ignore]
fn sheets_and_timings() {
    use std::time::Instant;
    // The fill's time on a plate of a disc and bars over stripes at 1920 by 1080 and 3840 by 2160, best of 3.
    for (w, h) in [(1920usize, 1080usize), (3840, 2160)] {
        let n = w * h;
        let mut rgba = vec![0.0f32; 4 * n];
        let mut depth = vec![0.0f32; n];
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 * 240.0 / w as f32, y as f32 * 240.0 / w as f32);
                let near = disc(u, v, 90.0, 68.0, 36.0) || ((u - 160.0) - 0.35 * (v - 68.0)).abs() < 9.0 || (u / 11.0).fract() < 0.05;
                let c = if near { [0.2, 0.15, 0.1] } else { stripes(u, v) };
                rgba[4 * (y * w + x)..4 * (y * w + x) + 4].copy_from_slice(&[c[0], c[1], c[2], 1.0]);
                depth[y * w + x] = if near { 1000.0 } else { 10000.0 };
            }
        }
        let p = DepthPlateImage { width: w as u32, height: h as u32, layers: 1, rgba, depth_mm: depth };
        // 12.5 output pixels per unit of inverse depth at 240 pixels wide, scaled to the plate.
        let slope = 12.5 * w as f64 / 240.0;
        let mut best = f64::INFINITY;
        let mut counts = (0, 0);
        for _ in 0..3 {
            let t = Instant::now();
            let f = depth_fill_with_counts(&p, slope);
            best = best.min(t.elapsed().as_secs_f64());
            counts = (f.ring, f.band);
        }
        println!("fill at {w} by {h}: {best:.3} s (ring {} pixels, band {} pixels, slope {slope:.1} pixels per 1 / m)", counts.0, counts.1);
    }
    let case = run(240, 135, 3, 24, &SCENES);
    print_rows(&case.rows);
    let Ok(dir) = std::env::var("DOF_FILL_SHEETS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (240usize, 135usize);
    for (name, flat, filled, frames) in &case.images {
        let lum: Vec<f32> = (0..w * h).map(|i| (flat.rgba[4 * i] + flat.rgba[4 * i + 1] + flat.rgba[4 * i + 2]) / 3.0).collect();
        let mut sorted = lum.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let expo = 0.5 / sorted[(sorted.len() as f64 * 0.9) as usize].max(1e-6);
        let t8 = |v: f32| tone(v, expo).round().clamp(0.0, 255.0) as u8;
        let layer = |p: &DepthPlateImage, l: usize, dim: bool| -> Vec<[u8; 3]> {
            (0..w * h)
                .map(|i| {
                    let o = 4 * (l * w * h + i);
                    if p.rgba[o + 3] <= 0.0 && dim {
                        let g = t8(lum[i]) / 4;
                        return [g, g, g / 2 + 40];
                    }
                    [t8(p.rgba[o]), t8(p.rgba[o + 1]), t8(p.rgba[o + 2])]
                })
                .collect()
        };
        let frame = |f: &[f32]| -> Vec<[u8; 3]> { (0..w * h).map(|i| [t8(f[3 * i]), t8(f[3 * i + 1]), t8(f[3 * i + 2])]).collect() };
        let diff = |f: &[f32]| -> Vec<[u8; 3]> {
            (0..w * h)
                .map(|i| {
                    let e = (0..3).map(|c| (tone(f[3 * i + c], expo) - tone(frames[0][3 * i + c], expo)).abs()).sum::<f32>() / 3.0;
                    let v = (4.0 * e).clamp(0.0, 255.0) as u8;
                    [v, v, v]
                })
                .collect()
        };
        let tiles = vec![
            ("flat plate".to_string(), layer(flat, 0, false)),
            ("fill layer 1".to_string(), layer(filled, 0, false)),
            ("fill layer 2 (blue: empty)".to_string(), layer(filled, 1, true)),
            ("true layers".to_string(), frame(&frames[0])),
            ("flat".to_string(), frame(&frames[1])),
            ("fill".to_string(), frame(&frames[2])),
            ("flat error x4".to_string(), diff(&frames[1])),
            ("fill error x4".to_string(), diff(&frames[2])),
        ];
        png(&dir.join(format!("sheet_{name}.png")), w, h, &tiles);
    }
}
