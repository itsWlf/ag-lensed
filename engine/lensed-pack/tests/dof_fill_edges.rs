// The fill of a one layer depth plate (lensed_pack::stages::depth_fill) at the antialiased silhouette of an in focus object over a smooth wall, through the CPU reference of the depth of field stage (lensed_pack::stages::dof_reference).
// The scene is drawn at 4 by 4 samples per pixel and filtered down the way a renderer does, with a box of one pixel or a Gaussian of 0.5 pixel sigma; color is always filtered, and the depth pass is made four ways.
// Depth "center" is the sample nearest the pixel center, "box" the filtered depth in mm (also a depth premultiplied by the object's alpha and merged over the wall), "min" the nearest covered sample, and "inverse" the filtered inverse depth (a 1 / z channel filtered like color).
// Creates no GPU device.
// `cargo test --release -p lensed-pack --test dof_fill_edges -- --ignored --nocapture` prints the radial error tables and writes contact sheets to the folder in DOF_FILL_SHEETS (when set).

#![allow(clippy::needless_range_loop)]

use std::path::PathBuf;

use lensed_pack::stages::depth_fill::depth_fill_with_counts;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_fill_slope, dof_frame, dof_shot, focus_for_depth, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const SS: usize = 4;
const NEAR_MM: f32 = 1000.0;

// The Double Gauss at f/2 on a sensor of w / px_per_mm mm, so the thin lens blur is 12.5 output pixels per unit of inverse depth at 240 pixels wide and 20 pixels per mm.
fn rig_doc(w: u32, h: u32, waves: u32, grid: u32, px_per_mm: f64) -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let sw = w as f64 / px_per_mm;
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

// A scene sample at a point in pixels at 240 by 135: the object's color and coverage, and the wall's color and depth in mm.
type Scene = fn(f32, f32) -> ([f32; 3], bool, [f32; 3], f32);

// The signed distance in pixels at 240 by 135 from the object's silhouette, positive outside the object.
type Distance = fn(f32, f32) -> f32;

const CX: f32 = 120.0;
const CY: f32 = 68.0;
const R_IN: f32 = 24.0;
const R_OUT: f32 = 40.0;

// A white band (a headphone headband seen end on) 1 m away over a smooth gray wall 2.5 m away.
fn scene_band(x: f32, y: f32) -> ([f32; 3], bool, [f32; 3], f32) {
    let r = (x - CX).hypot(y - CY);
    let shade = 0.85 + 0.1 * ((y - CY) / R_OUT).clamp(-1.0, 1.0);
    let wall = 0.16 + 0.04 * x / 240.0;
    ([shade, shade, 0.97 * shade], (R_IN..=R_OUT).contains(&r), [wall, wall, 0.95 * wall], 2500.0)
}

// The same band over a wall that recedes from 1.8 m at the left to 4 m at the right, with a smooth vertical color gradient.
fn scene_graded(x: f32, y: f32) -> ([f32; 3], bool, [f32; 3], f32) {
    let (c, inside, _, _) = scene_band(x, y);
    let g = 0.1 + 0.15 * y / 135.0;
    (c, inside, [g, 1.05 * g, 1.1 * g], 1800.0 + 2200.0 * x / 240.0)
}

fn band_distance(x: f32, y: f32) -> f32 {
    let r = (x - CX).hypot(y - CY);
    if r > 0.5 * (R_IN + R_OUT) {
        r - R_OUT
    } else {
        R_IN - r
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    Box,
    Gauss,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DepthMode {
    Center,
    Box,
    Min,
    Inverse,
    // The box depth with the nearest depth within this many pixels on each axis, an erode of the depth channel.
    BoxEroded(usize),
}

const MODES: [DepthMode; 4] = [DepthMode::Center, DepthMode::Box, DepthMode::Min, DepthMode::Inverse];

// The samples of a scene at `w` by `h` output pixels: object color, coverage, wall color, wall depth.
struct Samples {
    w: usize,
    h: usize,
    obj: Vec<[f32; 3]>,
    cov: Vec<bool>,
    wall: Vec<[f32; 3]>,
    wall_z: Vec<f32>,
}

fn sample(w: usize, h: usize, f: Scene) -> Samples {
    let (sw, sh) = (w * SS, h * SS);
    let k = w as f32 / 240.0;
    let mut s = Samples { w, h, obj: vec![[0.0; 3]; sw * sh], cov: vec![false; sw * sh], wall: vec![[0.0; 3]; sw * sh], wall_z: vec![0.0; sw * sh] };
    for sy in 0..sh {
        for sx in 0..sw {
            let (x, y) = ((sx as f32 + 0.5) / SS as f32 / k, (sy as f32 + 0.5) / SS as f32 / k);
            let (c, inside, wc, wz) = f(x, y);
            let i = sy * sw + sx;
            s.obj[i] = c;
            s.cov[i] = inside;
            s.wall[i] = wc;
            s.wall_z[i] = wz;
        }
    }
    s
}

// The samples of pixel (x, y) under a filter with their weights, normalized to sum 1.
fn taps(s: &Samples, f: Filter, x: usize, y: usize) -> Vec<(usize, f32)> {
    let sw = s.w * SS;
    let sh = s.h * SS;
    let mut v = vec![];
    match f {
        Filter::Box => {
            for j in 0..SS {
                for i in 0..SS {
                    v.push(((y * SS + j) * sw + x * SS + i, 1.0));
                }
            }
        }
        Filter::Gauss => {
            // A Gaussian of 0.5 pixel sigma, cut at 1.5 pixels.
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let r = 1.5f32;
            let (s0, s1) = (((cx - r) * SS as f32).floor().max(0.0) as usize, (((cx + r) * SS as f32).ceil() as usize).min(sw));
            let (t0, t1) = (((cy - r) * SS as f32).floor().max(0.0) as usize, (((cy + r) * SS as f32).ceil() as usize).min(sh));
            for sy in t0..t1 {
                for sx in s0..s1 {
                    let (px, py) = ((sx as f32 + 0.5) / SS as f32, (sy as f32 + 0.5) / SS as f32);
                    let d2 = (px - cx).powi(2) + (py - cy).powi(2);
                    if d2 <= r * r {
                        v.push((sy * sw + sx, (-d2 / (2.0 * 0.25)).exp()));
                    }
                }
            }
        }
    }
    let t: f32 = v.iter().map(|p| p.1).sum();
    v.into_iter().map(|(i, wt)| (i, wt / t)).collect()
}

// The flat plate: the filtered composite with the depth pass made by `mode`.
fn flat_plate(s: &Samples, f: Filter, mode: DepthMode) -> DepthPlateImage {
    let (w, h) = (s.w, s.h);
    let sw = w * SS;
    let mut rgba = vec![0.0f32; 4 * w * h];
    let mut depth = vec![0.0f32; w * h];
    let z_of = |i: usize| if s.cov[i] { NEAR_MM } else { s.wall_z[i] };
    for y in 0..h {
        for x in 0..w {
            let t = taps(s, f, x, y);
            let mut c = [0.0f32; 3];
            let (mut zb, mut qb, mut zmin) = (0.0f32, 0.0f32, f32::INFINITY);
            for &(i, wt) in &t {
                let col = if s.cov[i] { s.obj[i] } else { s.wall[i] };
                for k in 0..3 {
                    c[k] += wt * col[k];
                }
                zb += wt * z_of(i);
                qb += wt / z_of(i);
                zmin = zmin.min(z_of(i));
            }
            let center = (y * SS + SS / 2) * sw + x * SS + SS / 2;
            let o = y * w + x;
            rgba[4 * o..4 * o + 4].copy_from_slice(&[c[0], c[1], c[2], 1.0]);
            depth[o] = match mode {
                DepthMode::Center => z_of(center),
                DepthMode::Box => zb,
                DepthMode::Min => zmin,
                DepthMode::Inverse => 1.0 / qb,
                DepthMode::BoxEroded(_) => zb,
            };
        }
    }
    if let DepthMode::BoxEroded(r) = mode {
        let src = depth.clone();
        for y in 0..h {
            for x in 0..w {
                let mut z = f32::INFINITY;
                for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                    for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                        z = z.min(src[yy * w + xx]);
                    }
                }
                depth[y * w + x] = z;
            }
        }
    }
    DepthPlateImage { width: w as u32, height: h as u32, layers: 1, rgba, depth_mm: depth }
}

// The true layers: the object's filtered premultiplied color and coverage at its depth, over the filtered wall at its filtered depth.
fn true_plate(s: &Samples, f: Filter) -> DepthPlateImage {
    let (w, h) = (s.w, s.h);
    let n = w * h;
    let mut rgba = vec![0.0f32; 8 * n];
    let mut depth = vec![0.0f32; 2 * n];
    for y in 0..h {
        for x in 0..w {
            let t = taps(s, f, x, y);
            let (mut c, mut a, mut wc, mut wz) = ([0.0f32; 3], 0.0f32, [0.0f32; 3], 0.0f32);
            for &(i, wt) in &t {
                if s.cov[i] {
                    a += wt;
                    for k in 0..3 {
                        c[k] += wt * s.obj[i][k];
                    }
                }
                for k in 0..3 {
                    wc[k] += wt * s.wall[i][k];
                }
                wz += wt * s.wall_z[i];
            }
            let o = y * w + x;
            rgba[4 * o..4 * o + 4].copy_from_slice(&[c[0], c[1], c[2], a]);
            depth[o] = if a > 0.0 { NEAR_MM } else { 0.0 };
            rgba[4 * (n + o)..4 * (n + o) + 4].copy_from_slice(&[wc[0], wc[1], wc[2], 1.0]);
            depth[n + o] = wz;
        }
    }
    DepthPlateImage { width: w as u32, height: h as u32, layers: 2, rgba, depth_mm: depth }
}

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

const EXPO: f32 = 1.0;

// The display difference of frame a against frame b at pixel i, channel mean.
fn derr(a: &[f32], b: &[f32], i: usize) -> f32 {
    (0..3).map(|c| (tone(a[3 * i + c], EXPO) - tone(b[3 * i + c], EXPO)).abs()).sum::<f32>() / 3.0
}

// The signed linear luminance difference of frame a against frame b at pixel i.
fn dlum(a: &[f32], b: &[f32], i: usize) -> f32 {
    (0..3).map(|c| a[3 * i + c] - b[3 * i + c]).sum::<f32>() / 3.0
}

// The signed distance of every output pixel from the silhouette, in output pixels.
fn distances(w: usize, h: usize, dist: Distance) -> Vec<f32> {
    let k = w as f32 / 240.0;
    (0..w * h).map(|i| k * dist(((i % w) as f32 + 0.5) / k, ((i / w) as f32 + 0.5) / k)).collect()
}

// The annulus of pixels within `inside` pixels inside and `outside` pixels outside the silhouette.
fn annulus(s: &[f32], inside: f32, outside: f32) -> Vec<bool> {
    s.iter().map(|&v| v >= -inside && v <= outside).collect()
}

fn mean_err(a: &[f32], b: &[f32], mask: &[bool]) -> f64 {
    let v: Vec<f64> = (0..mask.len()).filter(|&i| mask[i]).map(|i| derr(a, b, i) as f64).collect();
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

// Per bin of one output pixel of signed distance from `lo` to `hi`: the mean display error and the mean signed luminance difference of frame a against frame b.
fn profile(a: &[f32], b: &[f32], s: &[f32], lo: i32, hi: i32) -> Vec<(i32, f64, f64)> {
    (lo..hi)
        .map(|bin| {
            let idx: Vec<usize> = (0..s.len()).filter(|&i| s[i] >= bin as f32 && s[i] < bin as f32 + 1.0).collect();
            let m = idx.len().max(1) as f64;
            (bin, idx.iter().map(|&i| derr(a, b, i) as f64).sum::<f64>() / m, idx.iter().map(|&i| dlum(a, b, i) as f64).sum::<f64>() / m)
        })
        .collect()
}

// The local maxima of a profile's error that stand above both neighbors by more than `rise` display levels.
fn peaks(p: &[(i32, f64, f64)], rise: f64) -> Vec<(i32, f64)> {
    (1..p.len().saturating_sub(1)).filter(|&k| p[k].1 > p[k - 1].1 + rise && p[k].1 > p[k + 1].1 + rise).map(|k| (p[k].0, p[k].1)).collect()
}

struct Run {
    filter: Filter,
    mode: DepthMode,
    flat: DepthPlateImage,
    filled: DepthPlateImage,
    frames: [Vec<f32>; 3],
}

fn run_scene(w: usize, h: usize, grid: usize, px_per_mm: f64, scene: Scene, filters: &[Filter], modes: &[DepthMode]) -> (f64, Vec<Run>) {
    let doc = rig_doc(w as u32, h as u32, 1, grid as u32, px_per_mm);
    let rig = rig_at(&doc, NEAR_MM);
    let slope = dof_fill_slope(&rig, &DofGeometry { out: [w as u32, h as u32], plate: [w as u32, h as u32], overscan: 0.0 }).unwrap();
    let s = sample(w, h, scene);
    let mut runs = vec![];
    for &f in filters {
        let truth = render(&rig, &true_plate(&s, f), grid);
        for &m in modes {
            let flat = flat_plate(&s, f, m);
            let filled = depth_fill_with_counts(&flat, slope).plate;
            let b = render(&rig, &flat, grid);
            let c = render(&rig, &filled, grid);
            runs.push(Run { filter: f, mode: m, flat, filled, frames: [truth.clone(), b, c] });
        }
    }
    (slope, runs)
}

// The blur radius in output pixels of the wall 2.5 m away with the focus at 1 m.
fn wall_blur(slope: f64) -> f64 {
    slope * (1.0 - 1000.0 / 2500.0)
}

#[test]
fn the_fill_draws_no_outline_at_the_antialiased_silhouette_of_an_object_in_focus() {
    // A depth pass filtered like color gives the silhouette's mixed pixels depths between the object and the wall.
    // A pupil grid of 32 rays per side of the pupil window: at 16 the light of a source differs by a few percent between depths, which the fill's split pixels turn into a ring.
    let (w, h, grid) = (120usize, 68usize, 32usize);
    let (slope, runs) = run_scene(w, h, grid, 20.0, scene_band, &[Filter::Box, Filter::Gauss], &MODES);
    let s = distances(w, h, band_distance);
    let r = wall_blur(slope) as f32;
    let zone = annulus(&s, 3.0, r + 3.0);
    for run in &runs {
        let [a, b, c] = &run.frames;
        let (flat, fill) = (mean_err(b, a, &zone), mean_err(c, a, &zone));
        let p = profile(c, a, &s, -3, (r + 4.0) as i32);
        let worst = p.iter().map(|v| v.1).fold(0.0, f64::max);
        println!("{:?} {:?}: flat {flat:.2}, fill {fill:.2}, worst ring {worst:.2}, peaks {:?}", run.filter, run.mode, peaks(&p, 0.5));
        assert!(fill < flat, "{:?} {:?}: the fill's error {fill:.2} at the silhouette is under the flat plate's {flat:.2}", run.filter, run.mode);
        assert!(worst < OUTLINE_TOL, "{:?} {:?}: the fill's worst error per pixel of distance from the silhouette {worst:.2} display levels", run.filter, run.mode);
    }
}

// The largest mean display error over one pixel of distance from the silhouette that the fill may leave.
const OUTLINE_TOL: f64 = 1.5;

fn png(path: &std::path::Path, w: usize, h: usize, cols: usize, tiles: &[Vec<[u8; 3]>]) {
    let z = 2;
    let pad = 4;
    let rows = tiles.len().div_ceil(cols);
    let (tw, th) = (w * z, h * z);
    let mut img = image::RgbImage::new((cols * (tw + pad)) as u32, (rows * (th + pad)) as u32);
    for (k, px) in tiles.iter().enumerate() {
        let (ox, oy) = ((k % cols) * (tw + pad), (k / cols) * (th + pad));
        for y in 0..th {
            for x in 0..tw {
                img.put_pixel((ox + x) as u32, (oy + y) as u32, image::Rgb(px[(y / z) * w + x / z]));
            }
        }
    }
    img.save(path).unwrap();
}

fn sheets(dir: &std::path::Path, name: &str, w: usize, h: usize, runs: &[Run]) {
    let t8 = |v: f32| tone(v, EXPO).round().clamp(0.0, 255.0) as u8;
    let frame = |f: &[f32]| -> Vec<[u8; 3]> { (0..w * h).map(|i| [t8(f[3 * i]), t8(f[3 * i + 1]), t8(f[3 * i + 2])]).collect() };
    // Signed difference: red where the frame is brighter than the truth, blue where darker, 8 times the display difference.
    let diff = |f: &[f32], t: &[f32]| -> Vec<[u8; 3]> {
        (0..w * h)
            .map(|i| {
                let e = (8.0 * derr(f, t, i)).clamp(0.0, 255.0) as u8;
                if dlum(f, t, i) >= 0.0 {
                    [e, e / 4, e / 4]
                } else {
                    [e / 4, e / 4, e]
                }
            })
            .collect()
    };
    let depth = |p: &DepthPlateImage, l: usize| -> Vec<[u8; 3]> {
        (0..w * h)
            .map(|i| {
                let z = p.depth_mm[l * w * h + i];
                if p.rgba[4 * (l * w * h + i) + 3] <= 0.0 {
                    return [0, 0, 60];
                }
                let v = (255.0 * (1000.0 / z.max(1.0) - 0.25) / 0.75).clamp(0.0, 255.0) as u8;
                [v, v, v]
            })
            .collect()
    };
    for run in runs {
        let [a, b, c] = &run.frames;
        let tiles = vec![
            frame(&run.flat.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>()),
            depth(&run.flat, 0),
            depth(&run.filled, 0),
            depth(&run.filled, 1),
            frame(a),
            frame(b),
            frame(c),
            vec![[0, 0, 0]; w * h],
            diff(b, a),
            diff(c, a),
        ];
        png(&dir.join(format!("sheet_{name}_{:?}_{:?}.png", run.filter, run.mode).to_lowercase().replace(['(', ')'], "")), w, h, 4, &tiles);
    }
}

#[test]
#[ignore]
fn edge_tables_and_sheets() {
    let (w, h) = (240usize, 135usize);
    let dir = std::env::var("DOF_FILL_SHEETS").ok().map(PathBuf::from);
    // The band scene and the graded scene at a wall blur of 7.5 pixels, and the band scene at 30 pixels with a finer pupil grid.
    let cases = [("band", scene_band as Scene, 20.0, 32usize), ("graded", scene_graded as Scene, 20.0, 32), ("band_wide", scene_band as Scene, 80.0, 48)];
    let only = std::env::var("DOF_FILL_CASE").ok();
    for (name, scene, px_per_mm, grid) in cases {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let modes = [MODES.as_slice(), &[DepthMode::BoxEroded(1), DepthMode::BoxEroded(2)]].concat();
        let (slope, runs) = run_scene(w, h, grid, px_per_mm, scene, &[Filter::Box, Filter::Gauss], &modes);
        let s = distances(w, h, band_distance);
        let r = wall_blur(slope) as f32;
        let zone = annulus(&s, 3.0, r + 3.0);
        println!("## {name}: slope {slope:.2} px per 1 / m, wall blur radius {r:.2} px");
        for run in &runs {
            let [a, b, c] = &run.frames;
            println!("### {:?} filter, {:?} depth: zone error flat {:.2}, fill {:.2}", run.filter, run.mode, mean_err(b, a, &zone), mean_err(c, a, &zone));
            let pb = profile(b, a, &s, -4, (r + 6.0).min(26.0) as i32);
            let pc = profile(c, a, &s, -4, (r + 6.0).min(26.0) as i32);
            println!("| distance | flat error | flat dlum | fill error | fill dlum |");
            for (x, y) in pb.iter().zip(&pc) {
                println!("| {} | {:.2} | {:+.4} | {:.2} | {:+.4} |", x.0, x.1, x.2, y.1, y.2);
            }
            println!("peaks flat {:?} fill {:?}", peaks(&pb, 0.5), peaks(&pc, 0.5));
        }
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir).unwrap();
            sheets(dir, name, w, h, &runs);
        }
    }
}
