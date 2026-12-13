// A render with the inputs and the view of the last render returns its layers without drawing, and inputs set again to the values of the uploaded scene do not pack or upload it again.
// Every test here opens a GPU device.

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::draft::DraftSettings;
use lensed_pack::SceneInput;
use lensed_session::{RenderCounts, Session, Space, ViewSettings};

// The scene with the sensor noise and grain off.
// A noise or grain sample is quantized, so the last-bit differences of two draws (DRAWS) move a few samples by a whole quantum; without them two draws differ by those last bits alone.
fn quiet(mut input: SceneInput) -> SceneInput {
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    input
}

fn dgauss() -> serde_json::Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

fn plate_scene() -> SceneInput {
    quiet(gate::scene("plate", &dgauss(), &STAGE_FLAGS, 24, 3).unwrap())
}

// Sets every input of `input` as a host does before each render.
fn set(s: &mut Session, input: &SceneInput, space: Space) {
    s.set_rig_json(&input.rig.to_json()).unwrap();
    let p = input.plate.as_ref().unwrap();
    s.set_plate(p.width, p.height, 3, Some(&p.data), space).unwrap();
    s.set_emitters(input.emitters.clone());
    s.set_frame(input.frame).unwrap();
}

fn view(exposure: f64) -> ViewSettings {
    ViewSettings { exposure: Some(exposure), layers: Some(vec!["composite".to_string()]), ..Default::default() }
}

fn render(s: &mut Session, v: &ViewSettings) -> Vec<f32> {
    s.render(v, &|| false).unwrap();
    s.layer("composite").unwrap().data.clone()
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max)
}

// Two draws of one scene differ: the cell lists of the ghost and primary paths and the bloom tiles are compacted with atomic counters (cullCells in kernels/ghost_quads.wgsl, sensor.wgsl), so the order of the additive blends, and the last bits of their sums, change from draw to draw on one engine as on two.
// A comparison with a draw therefore allows the largest difference of any pair among DRAWS independent draws, times MARGIN.
const DRAWS: usize = 12;
const MARGIN: f64 = 1.25;

// The largest difference of any pair of `draws`.
fn spread(draws: &[Vec<f32>]) -> f64 {
    let mut worst = 0.0f64;
    for i in 0..draws.len() {
        for j in i + 1..draws.len() {
            worst = worst.max(max_diff(&draws[i], &draws[j]));
        }
    }
    worst
}

// The difference of `candidate` from the nearest of `draws`: a draw that only reorders the blends of a reference draw lies within the spread of the references from one of them, and a draw that differs in its content lies away from all of them.
fn nearest(candidate: &[f32], draws: &[Vec<f32>]) -> f64 {
    draws.iter().map(|d| max_diff(candidate, d)).fold(f64::INFINITY, f64::min)
}

fn counts(s: &Session, uploads: u64, draws: u64, what: &str) {
    assert_eq!(s.counts(), RenderCounts { uploads, draws }, "{what}");
}

#[test]
fn an_unchanged_render_draws_nothing() {
    let input = plate_scene();
    // Independent draws of the scene give the tolerance of a comparison with a draw (DRAWS, MARGIN).
    let mut draws = Vec::new();
    // Each other engine draws twice: its first draw and a second with its mesh skip record.
    for _ in 0..DRAWS / 2 {
        let mut other = Session::new(None, false).unwrap();
        set(&mut other, &input, Space::Rec709);
        draws.push(render(&mut other, &view(0.0)));
        other.release_layers();
        draws.push(render(&mut other, &view(0.0)));
    }
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, &input, Space::Rec709);
    let first = render(&mut s, &view(0.0));
    draws.push(first.clone());
    let peak = first.iter().map(|v| v.abs() as f64).fold(0.0, f64::max);
    let tol = (MARGIN * spread(&draws)).max(1e-6 * peak);
    eprintln!("{DRAWS} draws differ by at most {:.3e}, peak {peak:.3e}", spread(&draws));
    counts(&s, 1, 1, "first render");

    // Every input set again to the same value: no upload and no draw, and the same bits.
    set(&mut s, &input, Space::Rec709);
    assert!(s.has_render(&view(0.0)));
    assert_eq!(render(&mut s, &view(0.0)), first);
    counts(&s, 1, 1, "same inputs");

    // A frame set away and back before the render is the same input.
    s.set_frame(input.frame + 4).unwrap();
    s.set_frame(input.frame).unwrap();
    assert_eq!(render(&mut s, &view(0.0)), first);
    counts(&s, 1, 1, "frame away and back");

    // A new view draws again on the scene the engine holds.
    let brighter = render(&mut s, &view(1.0));
    counts(&s, 1, 2, "new exposure");
    assert!(nearest(&brighter, &draws) > tol, "a new exposure changed nothing");
    let again = render(&mut s, &view(0.0));
    counts(&s, 1, 3, "exposure back");
    assert!(nearest(&again, &draws) <= tol, "a draw of the same scene differs by {:.3e}", nearest(&again, &draws));

    // Released layers are drawn again.
    s.release_layers();
    assert!(!s.has_render(&view(0.0)));
    render(&mut s, &view(0.0));
    counts(&s, 1, 4, "after release");
}

#[test]
fn each_input_change_draws_again() {
    let input = plate_scene();
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, &input, Space::Rec709);
    render(&mut s, &view(0.0));
    let mut c = s.counts();
    let mut expect_new = |s: &mut Session, what: &str| {
        render(s, &view(0.0));
        let now = s.counts();
        assert_eq!(now, RenderCounts { uploads: c.uploads + 1, draws: c.draws + 1 }, "{what} reused the last render");
        c = now;
    };

    s.set_frame(input.frame + 1).unwrap();
    expect_new(&mut s, "a new frame");
    s.set_frame(input.frame).unwrap();
    expect_new(&mut s, "the frame back");

    // One plate value changed by one step of its float.
    let mut p = input.plate.clone().unwrap();
    let k = p.data.len() / 2;
    p.data[k] = f32::from_bits(p.data[k].to_bits() + 1);
    s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Rec709).unwrap();
    expect_new(&mut s, "one plate value");

    let mut emitters = input.emitters.clone();
    emitters[0].radiance[0] *= 1.0 + 1e-9;
    s.set_emitters(emitters);
    expect_new(&mut s, "one emitter radiance");

    s.patch_rig(r#"{"render": {"ghostScale": 0.5}}"#).unwrap();
    expect_new(&mut s, "a rig patch");

    // The same plate values in another color space convert to other values.
    s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Acescg).unwrap();
    expect_new(&mut s, "the plate's color space");

    s.set_sensor_size(input.rig.sensor.cols / 2, input.rig.sensor.rows / 2);
    expect_new(&mut s, "the sensor size");
}

#[test]
fn a_draft_and_a_full_render_never_share_a_render() {
    let input = plate_scene();
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, &input, Space::Rec709);
    let full = render(&mut s, &view(0.0));
    let (full_w, full_h) = (s.width, s.height);
    counts(&s, 1, 1, "the first full render");

    // Draft settings at half resolution give a smaller layer, so a reused full render shows in the size as well as the counts.
    let draft = DraftSettings { mode: "always".into(), ..Default::default() };
    assert!(s.set_draft(Some(draft.clone())));
    let drafted = render(&mut s, &view(0.0));
    counts(&s, 2, 2, "a draft of the full render's inputs");
    assert!(s.width < full_w && s.height < full_h, "the draft drew at the full size {}x{}", s.width, s.height);
    assert_ne!(drafted.len(), full.len());

    // The same draft set again and every input set again to its value reuse the draft render.
    assert!(!s.set_draft(Some(draft.clone())));
    set(&mut s, &input, Space::Rec709);
    render(&mut s, &view(0.0));
    counts(&s, 2, 2, "the draft render with its inputs set again");

    // Full quality again packs, uploads, and draws the full scene.
    assert!(s.set_draft(None));
    set(&mut s, &input, Space::Rec709);
    let again = render(&mut s, &view(0.0));
    counts(&s, 3, 3, "full quality after a draft");
    assert_eq!((s.width, s.height), (full_w, full_h));
    assert_eq!(again.len(), full.len());

    // Another draft setting is another scene.
    assert!(s.set_draft(Some(DraftSettings { grid_size: 8, ..draft })));
    render(&mut s, &view(0.0));
    counts(&s, 4, 4, "a second draft setting");
}

#[test]
fn a_zoom_position_draws_again() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let zoom: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/zoom-nikkor-1981.80mm.json")).unwrap()).unwrap();
    let input = quiet(gate::scene("plate", &zoom, &STAGE_FLAGS, 24, 3).unwrap());
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, &input, Space::Rec709);
    render(&mut s, &view(0.0));
    counts(&s, 1, 1, "the first render");

    // The zoom position sets the air gaps of the moving groups, which the packed scene holds.
    s.patch_rig(r#"{"lens": {"zoom": {"position": 0.75}}}"#).unwrap();
    render(&mut s, &view(0.0));
    counts(&s, 2, 2, "a new zoom position");

    // The same position set again reuses the render.
    s.patch_rig(r#"{"lens": {"zoom": {"position": 0.75}}}"#).unwrap();
    render(&mut s, &view(0.0));
    counts(&s, 2, 2, "the zoom position set again");
}
