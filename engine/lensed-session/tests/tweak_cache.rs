// A host that sets every input before each render, as the OpenFX plugin does per cook, gets after each change the picture a new session draws from the same inputs: inputs set again to their values reuse what the engine holds, and every change draws what it reads.
// The session takes the plugin's memory policy (keep the requested layers, release the readback buffers) and reads the composite alone.
// Two draws of one scene differ in their last bits (render_cache.rs), so a frame is compared with independent draws of a new session each: it lies within MARGIN times their spread of the nearest.
// Every test here opens a GPU device.

use std::cell::Cell;

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{PlateImage, SceneInput};
use lensed_session::{MemoryPolicy, RenderCounts, Session, Space, ViewSettings, VIEW_ROWS};
use serde_json::{json, Value};

const DRAWS: usize = 4;
const MARGIN: f64 = 1.25;

// The stages before the finishing stages.
const UPSTREAM: [&str; 9] = ["plate", "depthOfField", "lensBlur", "primary", "ghosts", "starburst", "glare", "dust", "edgeScatter"];

// The depth layer of a host: RGBA, and depth in meters that the host gives in mm at its unit, or inverted.
#[derive(Clone)]
struct Depth {
    width: u32,
    height: u32,
    rgba: Vec<f32>,
    meters: Vec<f32>,
    unit_mm: f64,
    inverse: bool,
}

impl Depth {
    fn mm(&self) -> Vec<f32> {
        self.meters.iter().map(|z| if self.inverse { (self.unit_mm / *z as f64) as f32 } else { (*z as f64 * self.unit_mm) as f32 }).collect()
    }
}

// Everything a host sets before a render.
#[derive(Clone)]
struct State {
    rig: Value,
    // The rig overrides, null for none.
    overrides: Value,
    patch: Value,
    // The view rows, null for none.
    rows: Value,
    plate: PlateImage,
    depth: Option<Depth>,
    frame: u32,
    sensor: [u32; 2],
    view: ViewSettings,
}

// The Double Gauss with every gate stage and the depth of field on a depth plate at 480 by 270, without noise and grain, whose quantized samples would make two draws differ by whole steps.
fn start() -> (State, SceneInput) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = json!(480);
    raw["sensor"]["rows"] = json!(270);
    raw["depthOfField"] = json!({ "enabled": true, "quality": "preview" });
    let mut input = gate::scene("plate", &raw, &STAGE_FLAGS, 24, 3).expect("scene");
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    let (w, h) = (96u32, 54u32);
    let n = (w * h) as usize;
    // Two depths across the plate, so the focus and the depth samples change the blur.
    let meters: Vec<f32> = (0..n).map(|i| if (i % w as usize) < w as usize / 2 { 1.2 } else { 6.0 }).collect();
    let rgba: Vec<f32> = (0..n).flat_map(|i| [0.3 + (i % 7) as f32 * 0.1, 0.5, 0.2 + (i % 5) as f32 * 0.2, 1.0]).collect();
    let state = State {
        rig: serde_json::from_str(&input.rig.to_json()).unwrap(),
        overrides: Value::Null,
        patch: json!({}),
        rows: Value::Null,
        plate: input.plate.clone().unwrap(),
        depth: Some(Depth { width: w, height: h, rgba, meters, unit_mm: 1000.0, inverse: false }),
        frame: input.frame,
        sensor: [480, 270],
        view: ViewSettings { exposure: Some(0.0), layers: Some(vec!["composite".into()]), ..Default::default() },
    };
    (state, input)
}

// Sets every input of `st`, in the order of the plugin's render.
fn apply(s: &mut Session, input: &SceneInput, st: &State) {
    s.set_rig_overrides(&st.overrides.to_string()).unwrap();
    s.set_rig_json(&st.rig.to_string()).unwrap();
    s.patch_rig(&st.patch.to_string()).unwrap();
    s.set_view_rows(&st.rows.to_string()).unwrap();
    s.set_sensor_size(st.sensor[0], st.sensor[1]);
    s.set_frame(st.frame).unwrap();
    s.set_plate(st.plate.width, st.plate.height, 3, Some(&st.plate.data), Space::Rec709).unwrap();
    match &st.depth {
        Some(d) => s.set_depth_plate_from(d.width, d.height, 1, Some((&d.rgba, &d.mm())), Space::Rec709).unwrap(),
        None => s.set_depth_plate_from(0, 0, 0, None, Space::Rec709).unwrap(),
    }
    s.set_emitters(input.emitters.clone());
}

fn composite(s: &mut Session, view: &ViewSettings) -> Vec<f32> {
    s.render(view, &|| false).unwrap();
    s.layer("composite").unwrap().data.clone()
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() {
        return f64::INFINITY;
    }
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max)
}

// Draws of `st` by new sessions, and the tolerance of a comparison with them.
fn references(input: &SceneInput, st: &State) -> (Vec<Vec<f32>>, f64) {
    let draws: Vec<Vec<f32>> = (0..DRAWS)
        .map(|_| {
            let mut s = Session::new(None, false).unwrap();
            apply(&mut s, input, st);
            composite(&mut s, &st.view)
        })
        .collect();
    let mut spread = 0.0f64;
    for i in 0..draws.len() {
        for j in i + 1..draws.len() {
            spread = spread.max(max_diff(&draws[i], &draws[j]));
        }
    }
    let peak = draws[0].iter().map(|v| v.abs() as f64).fold(0.0, f64::max);
    (draws.clone(), (MARGIN * spread).max(1e-6 * peak))
}

fn nearest(candidate: &[f32], draws: &[Vec<f32>]) -> f64 {
    draws.iter().map(|d| max_diff(candidate, d)).fold(f64::INFINITY, f64::min)
}

// The host session: the plugin's memory policy, every input set before each render.
struct Host {
    s: Session,
    last: Vec<f32>,
}

impl Host {
    fn new(input: &SceneInput, st: &State) -> Host {
        let mut s = Session::new(None, false).unwrap();
        s.set_memory_policy(MemoryPolicy { keep_requested_only: true, release_readback: true });
        apply(&mut s, input, st);
        let last = composite(&mut s, &st.view);
        Host { s, last }
    }

    // Renders `st` and checks it against new sessions; `changes` says whether the picture must differ from the last one, so a stale frame cannot pass.
    // Returns the stages that ran and the counts after the render.
    fn cook(&mut self, input: &SceneInput, st: &State, what: &str, changes: bool) -> (Vec<&'static str>, RenderCounts) {
        let before = self.s.stage_runs();
        apply(&mut self.s, input, st);
        let got = composite(&mut self.s, &st.view);
        let after = self.s.stage_runs();
        let ran: Vec<&'static str> = before.iter().zip(&after).filter(|(a, b)| b.1 > a.1).map(|(a, _)| a.0).collect();
        let (draws, tol) = references(input, st);
        let off = nearest(&got, &draws);
        eprintln!("{what}: {off:.3e} from the nearest new draw, tolerance {tol:.3e}, ran {ran:?}, {:?}", self.s.counts());
        assert!(off <= tol, "{what}: {off:.3e} from the nearest new draw, over {tol:.3e}");
        if changes {
            let stale = nearest(&self.last, &draws);
            assert!(stale > tol, "{what}: the change does not show in the picture ({stale:.3e} within {tol:.3e}), so the check cannot tell a stale frame");
        }
        self.last = got;
        (ran, self.s.counts())
    }
}

fn merge(a: &mut Value, b: &Value) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in y {
                merge(x.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (a, b) => *a = b.clone(),
    }
}

#[test]
fn a_depth_plate_set_again_reuses_the_frame_and_each_change_draws_again() {
    let (mut st, input) = start();
    let mut host = Host::new(&input, &st);
    let first = host.s.counts();

    // The depth plate copied again from the host, as the plugin does every cook: no pack, no upload, no draw.
    let (ran, c) = host.cook(&input, &st, "the same depth plate", false);
    assert!(ran.is_empty(), "the same depth plate ran {ran:?}");
    assert_eq!(c, first, "the same depth plate packed or drew");

    // One depth sample moved far: the depth of field draws again.
    let d = st.depth.as_mut().unwrap();
    let k = d.meters.len() / 2 + d.width as usize / 4;
    d.meters[k] = 0.3;
    let (ran, c) = host.cook(&input, &st, "one depth sample", true);
    assert!(ran.contains(&"depthOfField") && c.uploads == first.uploads + 1, "one depth sample: {ran:?}, {c:?}");

    // The unit and the inverse flag change the depths the engine gets.
    st.depth.as_mut().unwrap().unit_mm = 304.8;
    let (ran, _) = host.cook(&input, &st, "the depth unit", true);
    assert!(ran.contains(&"depthOfField"), "the depth unit: {ran:?}");
    // Inverse depth at a unit of 6 m: the near half lands at 5 m and the far half at 1 m.
    let d = st.depth.as_mut().unwrap();
    d.unit_mm = 6000.0;
    d.inverse = true;
    let (ran, _) = host.cook(&input, &st, "the inverse flag", true);
    assert!(ran.contains(&"depthOfField"), "the inverse flag: {ran:?}");
    let d = st.depth.as_mut().unwrap();
    d.unit_mm = 1000.0;
    d.inverse = false;
    host.cook(&input, &st, "the depth back", true);
    let c0 = host.s.counts();
    let (ran, c) = host.cook(&input, &st, "the depth back set again", false);
    assert!(ran.is_empty() && c == c0, "the depth back set again: {ran:?}, {c:?}");

    // One color sample of the depth layer.
    let d = st.depth.as_mut().unwrap();
    for c in 0..3 {
        d.rgba[4 * k + c] = 40.0;
    }
    let (ran, _) = host.cook(&input, &st, "one depth layer color sample", true);
    assert!(ran.contains(&"depthOfField"), "one color sample: {ran:?}");

    // The depth plate removed and given again.
    let held = st.depth.take();
    host.cook(&input, &st, "no depth plate", true);
    st.depth = held;
    host.cook(&input, &st, "the depth plate again", true);
}

#[test]
fn a_view_change_runs_the_finishing_stages_alone() {
    let (mut st, input) = start();
    let mut host = Host::new(&input, &st);
    let first = host.s.counts();
    // A view change: its name and the change to the view settings.
    type ViewChange = (&'static str, fn(&mut ViewSettings));
    let views: [ViewChange; 5] = [
        ("exposure 0 to 1", |v| v.exposure = Some(1.0)),
        ("exposure 1 to 0.5", |v| v.exposure = Some(0.5)),
        ("ghosts gain 0.5", |v| _ = v.gains.insert("ghosts".into(), 0.5)),
        ("glare gain 2", |v| _ = v.gains.insert("glare".into(), 2.0)),
        ("plate gain 0.25", |v| _ = v.gains.insert("plate".into(), 0.25)),
    ];
    for (what, change) in views {
        change(&mut st.view);
        let (ran, c) = host.cook(&input, &st, what, true);
        assert!(ran.iter().all(|x| !UPSTREAM.contains(x)), "{what} ran {ran:?}");
        assert_eq!(c.uploads, first.uploads, "{what} uploaded a scene");
    }
    // A gain set to 0 leaves its layer out of the request, so the export draws again; the next view change keeps the layers.
    st.view.gains.insert("glare".into(), 0.0);
    host.cook(&input, &st, "glare gain 0", true);
    st.view.exposure = Some(0.0);
    let (ran, _) = host.cook(&input, &st, "exposure after a new request", true);
    assert!(ran.iter().all(|x| !UPSTREAM.contains(x)), "exposure after a new request ran {ran:?}");
    st.view.gains.insert("glare".into(), 2.0);
    host.cook(&input, &st, "glare gain back to 2", true);
    // A view change in the cook of a scene change, then a view change alone.
    merge(&mut st.patch, &json!({ "starburst": { "size": 20 } }));
    st.view.exposure = Some(0.75);
    let (ran, _) = host.cook(&input, &st, "starburst size with a new exposure", true);
    assert!(ran.contains(&"starburst"), "the starburst edit did not draw the starburst: {ran:?}");
    st.view.exposure = Some(0.25);
    let (ran, _) = host.cook(&input, &st, "exposure after a scene change", true);
    assert!(ran.iter().all(|x| !UPSTREAM.contains(x)), "exposure after a scene change ran {ran:?}");
    // A view change after a new depth plate.
    st.depth.as_mut().unwrap().meters.iter_mut().for_each(|z| *z *= 0.5);
    host.cook(&input, &st, "a new depth plate", true);
    st.view.gains.insert("ghosts".into(), 1.5);
    let (ran, _) = host.cook(&input, &st, "ghosts gain after a new depth plate", true);
    assert!(ran.iter().all(|x| !UPSTREAM.contains(x)), "ghosts gain after a new depth plate ran {ran:?}");
}

const FINISHING: [&str; 3] = ["sensorDust", "sensorStage", "response"];
const PATTERN: [&str; 4] = ["starburst", "glare", "dust", "edgeScatter"];
const PLATE: [&str; 3] = ["plate", "depthOfField", "lensBlur"];

#[test]
fn an_edit_after_a_view_change_draws_only_what_it_reads() {
    let (mut st, input) = start();
    let mut host = Host::new(&input, &st);
    // Each edit after a view change: the patch, the stages it may run, a stage it must run, and whether the picture must change.
    type Edit = (&'static str, Value, Vec<&'static str>, Option<&'static str>, bool);
    let edits: [Edit; 10] = [
        ("flare tint", json!({ "render": { "flareTint": { "enabled": true, "color": [1.0, 0.7, 0.5] } } }), FINISHING.to_vec(), Some("response"), true),
        ("sensor response", json!({ "sensor": { "olpf": { "spacingPx": 3 }, "highlights": { "shoulder": true, "shoulderStart": 0.5, "shoulderWhite": 2 } } }), FINISHING.to_vec(), Some("response"), true),
        ("bloom", json!({ "sensor": { "bloom": { "gain": 0.05 } } }), FINISHING.to_vec(), Some("sensorStage"), true),
        ("grain", json!({ "sensor": { "grain": { "enabled": true } } }), FINISHING.to_vec(), Some("response"), false),
        ("glare", json!({ "glare": { "exponent": 3.0 } }), [&PATTERN[..], &FINISHING[..]].concat(), Some("glare"), true),
        ("starburst", json!({ "starburst": { "size": 20 } }), [&PATTERN[..], &FINISHING[..]].concat(), Some("starburst"), true),
        ("fill", json!({ "depthOfField": { "fill": true } }), [&PLATE[..], &FINISHING[..]].concat(), Some("depthOfField"), true),
        ("compensate vignetting", json!({ "depthOfField": { "compensateVignetting": true } }), [&PLATE[..], &FINISHING[..]].concat(), Some("depthOfField"), true),
        ("compensate distortion", json!({ "depthOfField": { "compensateDistortion": true } }), [&PLATE[..], &FINISHING[..]].concat(), Some("depthOfField"), true),
        // The focus moves the lens's focusing group, so the trace draws again; the pattern layer is kept.
        ("focus", json!({ "sensor": { "focusDistanceMm": 2000 } }), [&PLATE[..], &["primary", "ghosts"][..], &FINISHING[..]].concat(), Some("depthOfField"), true),
    ];
    let mut exposure = 0.0;
    for (what, patch, may, must, changes) in edits {
        exposure = if exposure == 0.0 { 0.5 } else { 0.0 };
        st.view.exposure = Some(exposure);
        let (ran, _) = host.cook(&input, &st, &format!("exposure before {what}"), true);
        assert!(ran.iter().all(|x| !UPSTREAM.contains(x)), "the exposure before {what} ran {ran:?}");
        merge(&mut st.patch, &patch);
        let (ran, _) = host.cook(&input, &st, what, changes);
        assert!(ran.iter().all(|x| may.contains(x)), "{what} ran {ran:?}");
        assert!(must.is_none_or(|m| ran.contains(&m)), "{what} did not run {must:?}: {ran:?}");
    }
}

#[test]
fn a_plate_size_frame_or_cancel_draws_the_picture_of_a_new_session() {
    let (mut st, input) = start();
    // A starburst gain keyed on the frame: frame 3 at the rig's gain, frame 4 at a third of it.
    let gain = st.rig["starburst"]["gain"].as_f64().unwrap_or(1.0);
    st.rig["animation"] = json!({ "channels": [{ "path": "starburst.gain", "source": "keys", "keys": [{ "frame": 3, "value": gain }, { "frame": 4, "value": gain / 3.0 }] }] });
    let mut host = Host::new(&input, &st);

    // The plate swapped for another of its size.
    let swapped: Vec<f32> = st.plate.data.chunks(3).rev().flatten().map(|v| v * 0.5).collect();
    st.plate.data = swapped;
    host.cook(&input, &st, "a plate swap", true);
    st.view.exposure = Some(0.5);
    host.cook(&input, &st, "exposure after a plate swap", true);

    // Another resolution, then a view change and an edit on it.
    st.sensor = [240, 135];
    host.cook(&input, &st, "half the resolution", false);
    st.view.exposure = Some(0.0);
    host.cook(&input, &st, "exposure at half the resolution", true);
    merge(&mut st.patch, &json!({ "glare": { "exponent": 3.0 } }));
    host.cook(&input, &st, "glare at half the resolution", true);
    st.sensor = [480, 270];
    host.cook(&input, &st, "the resolution back", false);

    // A frame whose animated starburst gain differs, after a view change.
    st.view.exposure = Some(0.25);
    host.cook(&input, &st, "exposure before a new frame", true);
    st.frame = 4;
    let (ran, _) = host.cook(&input, &st, "the next frame with an animated gain", true);
    assert!(ran.contains(&"starburst"), "the animated starburst gain did not draw the starburst: {ran:?}");

    // A frame canceled in the middle, then drawn whole.
    merge(&mut st.patch, &json!({ "starburst": { "size": 20 }, "glare": { "exponent": 4.0 } }));
    apply(&mut host.s, &input, &st);
    let checks = Cell::new(0u32);
    let canceled = host.s.render(&st.view, &|| {
        checks.set(checks.get() + 1);
        checks.get() > 3
    });
    assert!(canceled.is_err(), "the render was not canceled after {} checks", checks.get());
    host.cook(&input, &st, "the canceled edit drawn whole", true);
    st.view.exposure = Some(1.0);
    host.cook(&input, &st, "exposure after the canceled edit", true);
}

// The view rows a plugin sends for a rig, every row as the rig has its effect: a row that can switch its sections on is the rig's switch, one that can only switch off is on.
fn rows_of(rig: &Value) -> Value {
    let mut rows = serde_json::Map::new();
    for (key, paths, can_enable) in VIEW_ROWS {
        let on = !can_enable || paths.iter().all(|p| rig.pointer(&format!("/{}", p.replace('.', "/"))).and_then(Value::as_bool).unwrap_or(false));
        rows.insert(key.to_string(), json!(on));
    }
    Value::Object(rows)
}

#[test]
fn a_row_switched_off_and_on_again_is_served_fresh_and_a_view_change_after_it_runs_the_finishing_stages_alone() {
    let (mut st, input) = start();
    assert_eq!(st.rig["glare"]["enabled"], json!(true), "the start rig has the glare on");
    st.rows = rows_of(&st.rig);
    let mut host = Host::new(&input, &st);
    let first = host.s.counts();
    let (ran, c) = host.cook(&input, &st, "every row sent again", false);
    assert!(ran.is_empty() && c == first, "every row sent again: {ran:?}, {c:?}");

    // The Glare row switched off, as the plugins do: its switch written off in the rig overrides, the row sent off, and its gain 0.
    // A gain of 0 leaves the layer out of the request, so the export draws again (a_view_change_runs_the_finishing_stages_alone).
    st.overrides = json!({ "glare": { "enabled": false } });
    st.rows["glare"] = json!(false);
    st.view.gains.insert("glare".into(), 0.0);
    host.cook(&input, &st, "the glare row off", true);
    let uploads = host.s.counts().uploads;
    st.view.exposure = Some(0.5);
    let (ran, c) = host.cook(&input, &st, "exposure with the glare row off", true);
    assert!(ran.iter().all(|x| !UPSTREAM.contains(x)) && c.uploads == uploads, "exposure with the glare row off ran {ran:?}, {c:?}");

    // The row switched on again: its switch written on, the row sent on, and its gain back; the request takes the layer again and the glare draws.
    st.overrides = json!({ "glare": { "enabled": true } });
    st.rows["glare"] = json!(true);
    st.view.gains.insert("glare".into(), 1.0);
    let (ran, _) = host.cook(&input, &st, "the glare row on again", true);
    assert!(ran.contains(&"glare"), "the glare row on again did not draw the glare: {ran:?}");
    let uploads = host.s.counts().uploads;
    st.view.exposure = Some(0.0);
    let (ran, c) = host.cook(&input, &st, "exposure with the glare row on again", true);
    assert!(ran.iter().all(|x| !UPSTREAM.contains(x)) && c.uploads == uploads, "exposure with the glare row on again ran {ran:?}, {c:?}");
    let c0 = host.s.counts();
    let (ran, c) = host.cook(&input, &st, "the rows sent again", false);
    assert!(ran.is_empty() && c == c0, "the rows sent again: {ran:?}, {c:?}");
}
