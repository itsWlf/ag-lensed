// A depth of field renderer keeps the kernel reaches and pupil windows of its last render (ReachCache in lensed_gpu::dof) and takes them in the next render only while every input of kernelReach is the same.
// The scene is one layer: a textured card 0.5 m away over a textured wall 6 m away, 192 by 108 pixels, through the Double Gauss at f/2 focused at the wall, 3 wavelengths, the rung low as custom fields.
// A second render of the same frame takes every point from the first.
// Each input is then changed in turn on a renderer that holds the base frame's entries, and its frame is compared with that of a fresh renderer: the lens, the focus, the iris, the sensor width, the wavelengths, the band step, the node spacing, the output size, and the pupil samples.
// A change of an input other than the band step and the node spacing takes no entry; those two change only the points, whose entries are kept by their bits.
// The held and the fresh frame differ by float rounding only, at most 1e-4 of the frame's peak (two renders of one frame differ by float atomic adds in varying order).
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_shot};
use lensed_pack::DepthPlateImage;

const W: u32 = 192;
const H: u32 = 108;
// The card's left, top, right, and bottom edges in pixels.
const CARD: [usize; 4] = [50, 30, 110, 80];

fn raw(lens: &str) -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(6000.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({
        "enabled": true, "quality": "custom", "mode": "draft", "bandPx": 2, "nodePx": 384, "pupilSamples": 48,
        "maxConvRadiusPx": 32, "exactThreshold": 4, "exactBlurPx": 1, "extendEdges": true
    });
    raw
}

// A texture of values from 0.1 to 1.1 over 7 pixel stripes in each direction.
fn texture(x: usize, y: usize) -> f32 {
    0.1 + 0.5 * (((x / 7 + y / 7) % 3) as f32) / 2.0 + 0.5 * ((x % 5) as f32) / 4.0
}

fn plate() -> DofPlate {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut depth = vec![0.0f32; n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let t = texture(x, y);
            let card = x >= CARD[0] && x < CARD[2] && y >= CARD[1] && y < CARD[3];
            let (v, d) = if card { ([0.2 * t, t, 0.6 * t, 1.0], 500.0) } else { ([t, 0.8 * t, 0.3 * t, 1.0], 6000.0) };
            rgba[4 * i..4 * i + 4].copy_from_slice(&v);
            depth[i] = d;
        }
    }
    let p = depth_plate(&DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: depth }).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    DofPlate { id: 1, width: p.width, height: p.height, layers: 1, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) }
}

fn render(r: &mut DofRenderer, gpu: &Gpu, raw: &serde_json::Value, plate: &DofPlate) -> Vec<f32> {
    let rig = lensed_core::Rig::from_value(raw).expect("rig");
    let out = [raw["sensor"]["cols"].as_u64().unwrap() as u32, raw["sensor"]["rows"].as_u64().unwrap() as u32];
    r.render_rig(gpu, &rig, &dof_shot(&rig).unwrap(), plate, out).expect("render")
}

// The largest difference of two frames over the peak of the first.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    let peak = a.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    assert!(peak > 0.1, "peak {peak}");
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs())) / peak
}

#[test]
fn held_reaches_give_the_frame_of_a_fresh_renderer() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let kernels = Kernels::load(None).unwrap();
    let mut held = DofRenderer::new(&gpu, &kernels).expect("renderer");
    let plate = plate();
    let base = raw("lenses/dgauss.50mm.json");
    let first = render(&mut held, &gpu, &base, &plate);
    let counts = held.reach_counts();
    assert!(counts[0] > 0 && counts[1] == 0, "first render {counts:?}");
    let again = render(&mut held, &gpu, &base, &plate);
    assert_eq!(held.reach_counts(), [0, counts[0]], "the second render takes every point from the first");
    let d = difference(&first, &again);
    eprintln!("base: points {counts:?}, second render against the first {d:e}");
    assert!(d <= 1e-4, "second render against the first {d}");
    let set = |v: &mut serde_json::Value, path: &[&str], x: serde_json::Value| {
        let mut at = v;
        for k in &path[..path.len() - 1] {
            at = &mut at[*k];
        }
        at[path[path.len() - 1]] = x;
    };
    // Each case: its name, whether it changes an input other than the points, and its rig.
    let mut cases: Vec<(&str, bool, serde_json::Value)> = vec![];
    let mut lens = raw("lenses/distagon-1973.28mm.json");
    set(&mut lens, &["iris", "fNumber"], serde_json::json!(4.0));
    cases.push(("lens", true, lens));
    for (name, path, x) in [
        ("focus", &["sensor", "focusDistanceMm"][..], serde_json::json!(1500.0)),
        ("iris", &["iris", "fNumber"][..], serde_json::json!(4.0)),
        ("sensor width", &["sensor", "width"][..], serde_json::json!(30.0)),
        ("wavelengths", &["render", "wavelengths"][..], serde_json::json!(5)),
        ("band step", &["depthOfField", "bandPx"][..], serde_json::json!(1)),
        ("node spacing", &["depthOfField", "nodePx"][..], serde_json::json!(16)),
        ("pupil samples", &["depthOfField", "pupilSamples"][..], serde_json::json!(64)),
    ] {
        let mut v = base.clone();
        set(&mut v, path, x);
        if name == "sensor width" {
            set(&mut v, &["sensor", "height"], serde_json::json!(30.0 * H as f64 / W as f64));
        }
        cases.push((name, !matches!(name, "band step" | "node spacing"), v));
    }
    let mut out = base.clone();
    set(&mut out, &["sensor", "cols"], serde_json::json!(160));
    set(&mut out, &["sensor", "rows"], serde_json::json!(90));
    cases.push(("output size", true, out));
    for (name, keyed, v) in &cases {
        // The held renderer holds the base frame's entries.
        render(&mut held, &gpu, &base, &plate);
        let a = render(&mut held, &gpu, v, &plate);
        let counts = held.reach_counts();
        let mut fresh = DofRenderer::new(&gpu, &kernels).expect("renderer");
        let b = render(&mut fresh, &gpu, v, &plate);
        let d = difference(&b, &a);
        let moved = if a.len() == first.len() { difference(&first, &a) } else { f32::NAN };
        eprintln!("{name}: points traced and taken {counts:?}, held against fresh {d:e}, against the base frame {moved:e}");
        if *keyed {
            assert_eq!(counts[1], 0, "{name}: a changed input takes no entry");
        }
        assert!(d <= 1e-4, "{name}: held against fresh {d}");
    }
}
