// Sessions that take turns on the engines of a pool draw what a session with an engine of its own draws.
// Every test here opens a GPU device.

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::SceneInput;
use lensed_session::pool::Pool;
use lensed_session::{Session, Space, ViewSettings};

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

fn set(s: &mut Session, input: &SceneInput) {
    s.set_rig_json(&input.rig.to_json()).unwrap();
    match &input.plate {
        Some(p) => s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Rec709).unwrap(),
        None => s.set_plate(0, 0, 0, None, Space::Rec709).unwrap(),
    }
    s.set_emitters(input.emitters.clone());
    s.set_frame(input.frame).unwrap();
}

fn view() -> ViewSettings {
    ViewSettings { layers: Some(vec!["composite".to_string()]), ..Default::default() }
}

fn composite(s: &Session) -> Vec<f32> {
    s.layer("composite").unwrap().data.clone()
}

// A render on a slot of `pool`, drawn again even when the session holds the answer.
fn pooled_render(pool: &Pool, id: u64, s: &mut Session) -> Vec<f32> {
    s.release_layers();
    let lease = pool.lease(id);
    s.use_engine(lease.handle());
    s.render(&view(), &|| false).unwrap();
    composite(s)
}

// Two draws of `input` on an engine of its own: its first, and a second with the engine's mesh skip record.
fn own_renders(input: &SceneInput) -> [Vec<f32>; 2] {
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, input);
    s.render(&view(), &|| false).unwrap();
    let first = composite(&s);
    s.release_layers();
    s.render(&view(), &|| false).unwrap();
    [first, composite(&s)]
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

// Half the references are second draws on their engine, which carry the engine's record of meshes that drew nothing (the mesh skip of lensed-gpu trace.rs), as every draw of a kept or pooled engine after its first does; the skip moves a draw in the last bits as the blend order does.
// DRAWS draws of `input`, two on each of DRAWS / 2 engines of their own, and the tolerance of a comparison with them (nearest): MARGIN times their spread, and at least 1e-6 of the peak.
fn tolerance(input: &SceneInput) -> (Vec<Vec<f32>>, f64) {
    let draws: Vec<Vec<f32>> = (0..DRAWS / 2).flat_map(|_| own_renders(input)).collect();
    let peak = draws[0].iter().map(|v| v.abs() as f64).fold(0.0, f64::max);
    let d = spread(&draws);
    eprintln!("{DRAWS} draws of one scene differ by at most {d:.3e} ({:.3e} of the peak {peak:.3e})", d / peak);
    let tol = (MARGIN * d).max(1e-6 * peak);
    (draws, tol)
}

#[test]
fn a_b_a_on_one_engine_draws_a_as_alone() {
    let a_in = quiet(gate::scene("plate", &dgauss(), &STAGE_FLAGS, 24, 3).unwrap());
    // A heavier scene of other sizes: many emitters, no plate, its own ghost resolution.
    let mut b_in = quiet(gate::scene("many", &dgauss(), &STAGE_FLAGS, 64, 7).unwrap());
    b_in.rig.render.ghost_scale = 0.5;
    let (a_alone, tol_a) = tolerance(&a_in);
    let (b_alone, tol_b) = tolerance(&b_in);

    let pool = Pool::new(None, false, 1);
    let (mut a, mut b) = (Session::deferred(None, false), Session::deferred(None, false));
    set(&mut a, &a_in);
    set(&mut b, &b_in);
    let a1 = pooled_render(&pool, 1, &mut a);
    let b1 = pooled_render(&pool, 2, &mut b);
    let a2 = pooled_render(&pool, 1, &mut a);
    let b2 = pooled_render(&pool, 2, &mut b);
    assert_eq!(pool.engines(), 1);
    for (name, got, want, tol) in
        [("A first", &a1, &a_alone, tol_a), ("B", &b1, &b_alone, tol_b), ("A after B", &a2, &a_alone, tol_a), ("B after A", &b2, &b_alone, tol_b)]
    {
        let d = nearest(got, want);
        eprintln!("{name}: {d:.3e} from its own engine's draw, tolerance {tol:.3e}");
        assert!(d <= tol, "{name} differs from a draw on an engine of its own by {d:.3e}");
    }
    // Each turn on the one engine uploaded the session's scene again.
    assert_eq!(a.counts().uploads, 2);
    assert_eq!(b.counts().uploads, 2);

    // A session that renders twice in a row on its slot uploads for the first turn alone.
    let a3 = pooled_render(&pool, 1, &mut a);
    assert_eq!(a.counts().uploads, 3, "a turn after B did not upload");
    let a3b = pooled_render(&pool, 1, &mut a);
    assert_eq!(a.counts().uploads, 3, "a second turn in a row uploaded again");
    assert!(nearest(&a3, &a_alone) <= tol_a && nearest(&a3b, &a_alone) <= tol_a);

    // Dropping the engines keeps the sessions' inputs; the next render makes an engine and draws the same.
    pool.trim();
    assert_eq!(pool.engines(), 0);
    let a4 = pooled_render(&pool, 1, &mut a);
    assert!(nearest(&a4, &a_alone) <= tol_a, "a render after the pool dropped its engine differs");
}

#[test]
fn many_sessions_on_two_engines_from_threads() {
    let inputs: Vec<SceneInput> =
        (0..6).map(|k| quiet(gate::scene(if k % 2 == 0 { "plate" } else { "many" }, &dgauss(), &STAGE_FLAGS, 8 + 4 * k, k as u32).unwrap())).collect();
    let alone: Vec<(Vec<Vec<f32>>, f64)> = inputs.iter().map(tolerance).collect();
    let pool = std::sync::Arc::new(Pool::new(None, false, 2));
    let threads: Vec<_> = inputs
        .into_iter()
        .enumerate()
        .map(|(k, input)| {
            let pool = pool.clone();
            std::thread::spawn(move || {
                let mut s = Session::deferred(None, false);
                set(&mut s, &input);
                (0..3).map(|_| pooled_render(&pool, k as u64 + 1, &mut s)).collect::<Vec<_>>()
            })
        })
        .collect();
    for (k, t) in threads.into_iter().enumerate() {
        for (i, out) in t.join().unwrap().iter().enumerate() {
            let d = nearest(out, &alone[k].0);
            assert!(d <= alone[k].1, "session {k} render {i} differs by {d:.3e}");
        }
    }
    assert!(pool.engines() <= 2);
}
