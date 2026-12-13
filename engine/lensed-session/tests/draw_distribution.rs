// Measures how far two draws of one scene differ, per layer, as the largest difference over the layer's peak: on engines of their own, on one engine drawn again, and on one engine made again between draws.
// Opens GPU devices and makes many engines; it runs only when asked: cargo test -p lensed-session --test draw_distribution -- --ignored --nocapture.

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::SceneInput;
use lensed_session::{Session, Space, ViewSettings};
use std::collections::BTreeMap;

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

// Every layer of a draw by name, drawn again even when the session holds an answer.
fn draw(s: &mut Session) -> BTreeMap<String, Vec<f32>> {
    s.release_layers();
    s.render(&ViewSettings::default(), &|| false).unwrap();
    s.layer_names().iter().map(|n| (n.to_string(), s.layer(n).unwrap().data.clone())).collect()
}

// The largest difference over the larger peak, the share of values that differ, and the bounding box (x0, y0, x1, y1) of the pixels that differ by more than a tenth of the largest difference.
fn compare(a: &[f32], b: &[f32], width: usize) -> (f64, f64, [usize; 4]) {
    let peak = a.iter().chain(b).map(|v| v.abs() as f64).fold(0.0, f64::max).max(1e-30);
    let diffs: Vec<f64> = a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).collect();
    let max = diffs.iter().cloned().fold(0.0, f64::max);
    let differ = diffs.iter().filter(|d| **d > 0.0).count() as f64 / diffs.len().max(1) as f64;
    let mut bbox = [usize::MAX, usize::MAX, 0, 0];
    for (i, d) in diffs.iter().enumerate() {
        if max > 0.0 && *d > 0.1 * max {
            let (x, y) = ((i / 3) % width, (i / 3) / width);
            bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x), bbox[3].max(y)];
        }
    }
    (max / peak, differ, bbox)
}

fn report(label: &str, reference: &BTreeMap<String, Vec<f32>>, draws: &[BTreeMap<String, Vec<f32>>], width: usize) {
    for (name, r) in reference {
        let mut worst = (0.0f64, 0.0f64, [0usize; 4]);
        let mut all = Vec::new();
        for d in draws {
            let c = compare(r, &d[name], width);
            all.push(c.0);
            if c.0 >= worst.0 {
                worst = c;
            }
        }
        all.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if worst.0 > 0.0 || name == "composite" {
            eprintln!(
                "{label:<28} {name:<14} max/peak: median {:.3e} largest {:.3e}; values that differ {:.4}; box of the largest {:?}",
                all[all.len() / 2],
                worst.0,
                worst.1,
                worst.2
            );
        }
    }
}

#[test]
#[ignore]
fn draw_to_draw_differences() {
    let scenes = [
        ("plate frame 3", gate::scene("plate", &dgauss(), &STAGE_FLAGS, 24, 3).unwrap()),
        ("many 24 frame 5", gate::scene("many", &dgauss(), &STAGE_FLAGS, 24, 5).unwrap()),
    ];
    for (label, input) in &scenes {
        let width = input.rig.sensor.cols as usize;
        // Independent draws: a session and an engine of its own for each.
        let own: Vec<_> = (0..9)
            .map(|_| {
                let mut s = Session::new(None, false).unwrap();
                set(&mut s, input);
                draw(&mut s)
            })
            .collect();
        report(&format!("{label}, own engines"), &own[0], &own[1..], width);
        // One engine drawn again: the first draw has no mesh skip record, the later ones do.
        let mut s = Session::new(None, false).unwrap();
        set(&mut s, input);
        let first = draw(&mut s);
        let again: Vec<_> = (0..5).map(|_| draw(&mut s)).collect();
        report(&format!("{label}, first vs again"), &first, &again, width);
        report(&format!("{label}, again vs again"), &again[0], &again[1..], width);
        // One session whose engine is made again between draws.
        let remade: Vec<_> = (0..5)
            .map(|_| {
                s.drop_engine();
                draw(&mut s)
            })
            .collect();
        report(&format!("{label}, remade engine"), &remade[0], &remade[1..], width);
    }
}

#[test]
#[ignore]
fn composite_pairs() {
    // The largest absolute difference of every pair of 24 independent composite draws, sorted, with how many pixels each pair differs in by more than half that largest difference.
    let quiet = |mut i: SceneInput| {
        i.rig.sensor.noise.enabled = false;
        i.rig.sensor.grain.enabled = false;
        i
    };
    for (label, input) in [
        ("plate frame 3", gate::scene("plate", &dgauss(), &STAGE_FLAGS, 24, 3).unwrap()),
        ("many 24 frame 5", gate::scene("many", &dgauss(), &STAGE_FLAGS, 24, 5).unwrap()),
        ("plate frame 3, no noise or grain", quiet(gate::scene("plate", &dgauss(), &STAGE_FLAGS, 24, 3).unwrap())),
        ("many 24 frame 5, no noise or grain", quiet(gate::scene("many", &dgauss(), &STAGE_FLAGS, 24, 5).unwrap())),
    ] {
        let view = ViewSettings { layers: Some(vec!["composite".to_string()]), ..Default::default() };
        let draws: Vec<Vec<f32>> = (0..24)
            .map(|_| {
                let mut s = Session::new(None, false).unwrap();
                set(&mut s, &input);
                s.render(&view, &|| false).unwrap();
                s.layer("composite").unwrap().data.clone()
            })
            .collect();
        let mut pairs = Vec::new();
        for i in 0..draws.len() {
            for j in i + 1..draws.len() {
                let d: Vec<f64> = draws[i].iter().zip(&draws[j]).map(|(a, b)| (*a as f64 - *b as f64).abs()).collect();
                let max = d.iter().cloned().fold(0.0, f64::max);
                pairs.push((max, d.iter().filter(|v| **v > 0.5 * max && max > 0.0).count()));
            }
        }
        pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let q = |f: f64| pairs[((pairs.len() - 1) as f64 * f) as usize];
        eprintln!("{label}: {} pairs, max abs diff quantiles 0 {:?} 0.5 {:?} 0.9 {:?} 0.99 {:?} 1 {:?}", pairs.len(), q(0.0), q(0.5), q(0.9), q(0.99), q(1.0));
        let mut distinct: Vec<String> = pairs.iter().map(|p| format!("{:.3e}", p.0)).collect();
        distinct.dedup();
        eprintln!("{label}: distinct largest differences {distinct:?}");
    }
}

#[test]
#[ignore]
fn pooled_against_own() {
    // Draws of one scene on engines of their own against draws of it on a pool of two engines shared with five other sessions from threads: the distribution of the largest difference of own pairs and of pooled against own pairs.
    use lensed_session::pool::Pool;
    let quiet = |mut i: SceneInput| {
        i.rig.sensor.noise.enabled = false;
        i.rig.sensor.grain.enabled = false;
        i
    };
    let target = quiet(gate::scene("many", &dgauss(), &STAGE_FLAGS, 12, 1).unwrap());
    let view = ViewSettings { layers: Some(vec!["composite".to_string()]), ..Default::default() };
    // Eight engines of their own, each drawing the scene twice: the first draw has no mesh skip record and the second has one, as the draws of a kept or pooled engine do.
    let own: Vec<Vec<f32>> = (0..8)
        .flat_map(|_| {
            let mut s = Session::new(None, false).unwrap();
            set(&mut s, &target);
            (0..2)
                .map(|_| {
                    s.release_layers();
                    s.render(&view, &|| false).unwrap();
                    s.layer("composite").unwrap().data.clone()
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let pool = std::sync::Arc::new(Pool::new(None, false, 2));
    let threads: Vec<_> = (0..6u32)
        .map(|k| {
            let pool = pool.clone();
            let input = if k == 0 {
                target.clone()
            } else {
                quiet(gate::scene(if k % 2 == 0 { "plate" } else { "many" }, &dgauss(), &STAGE_FLAGS, 8 + 4 * k as usize, k).unwrap())
            };
            let view = view.clone();
            std::thread::spawn(move || {
                let mut s = Session::deferred(None, false);
                set(&mut s, &input);
                (0..16)
                    .map(|_| {
                        s.release_layers();
                        let lease = pool.lease(k as u64 + 1);
                        s.use_engine(lease.handle());
                        s.render(&view, &|| false).unwrap();
                        s.layer("composite").unwrap().data.clone()
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut results: Vec<Vec<Vec<f32>>> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let pooled = results.swap_remove(0);
    let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max);
    let quantiles = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let q = |f: f64| v[((v.len() - 1) as f64 * f) as usize];
        format!("n {} min {:.3e} 0.5 {:.3e} 0.9 {:.3e} 0.99 {:.3e} max {:.3e}", v.len(), q(0.0), q(0.5), q(0.9), q(0.99), q(1.0))
    };
    let mut own_pairs = Vec::new();
    for i in 0..own.len() {
        for j in i + 1..own.len() {
            own_pairs.push(diff(&own[i], &own[j]));
        }
    }
    let cross: Vec<f64> = pooled.iter().flat_map(|p| own.iter().map(|o| diff(p, o))).collect();
    let nearest_pooled: Vec<f64> = pooled.iter().map(|p| own.iter().map(|o| diff(p, o)).fold(f64::INFINITY, f64::min)).collect();
    let nearest_own: Vec<f64> =
        (0..own.len()).map(|i| (0..own.len()).filter(|j| *j != i).map(|j| diff(&own[i], &own[j])).fold(f64::INFINITY, f64::min)).collect();
    eprintln!("own against own:        {}", quantiles(own_pairs));
    eprintln!("pooled against own:     {}", quantiles(cross));
    eprintln!("nearest own, of own:    {}", quantiles(nearest_own));
    eprintln!("nearest own, of pooled: {}", quantiles(nearest_pooled));
}

#[test]
#[ignore]
fn pooled_variants() {
    // Which part of a pooled render moves it from draws on engines of their own: the pool alone, another scene on the same engine, or another engine drawing at the same time.
    use lensed_session::pool::Pool;
    let quiet = |mut i: SceneInput| {
        i.rig.sensor.noise.enabled = false;
        i.rig.sensor.grain.enabled = false;
        i
    };
    let target = quiet(gate::scene("many", &dgauss(), &STAGE_FLAGS, 12, 1).unwrap());
    let other = quiet(gate::scene("plate", &dgauss(), &STAGE_FLAGS, 16, 2).unwrap());
    let view = ViewSettings { layers: Some(vec!["composite".to_string()]), ..Default::default() };
    let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max);
    let own: Vec<Vec<f32>> = (0..16)
        .map(|_| {
            let mut s = Session::new(None, false).unwrap();
            set(&mut s, &target);
            s.render(&view, &|| false).unwrap();
            s.layer("composite").unwrap().data.clone()
        })
        .collect();
    let report = |label: &str, draws: &[Vec<f32>]| {
        let mut near: Vec<f64> = draws.iter().map(|p| own.iter().map(|o| diff(p, o)).fold(f64::INFINITY, f64::min)).collect();
        near.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut among = Vec::new();
        for i in 0..draws.len() {
            for j in i + 1..draws.len() {
                among.push(diff(&draws[i], &draws[j]));
            }
        }
        among.sort_by(|a, b| a.partial_cmp(b).unwrap());
        eprintln!(
            "{label:<44} nearest own: min {:.3e} median {:.3e} max {:.3e}; among themselves: median {:.3e} max {:.3e}",
            near[0],
            near[near.len() / 2],
            near[near.len() - 1],
            among[among.len() / 2],
            among[among.len() - 1]
        );
    };
    let draw = |s: &mut Session| {
        s.release_layers();
        s.render(&view, &|| false).unwrap();
        s.layer("composite").unwrap().data.clone()
    };
    // Own engine, drawn again and again.
    let mut s = Session::new(None, false).unwrap();
    set(&mut s, &target);
    let again: Vec<_> = (0..8).map(|_| draw(&mut s)).collect();
    report("own engine, drawn again", &again);
    // A session made deferred, on an engine it alone uses.
    let mut d = Session::deferred(None, false);
    set(&mut d, &target);
    let deferred: Vec<_> = (0..8).map(|_| draw(&mut d)).collect();
    report("deferred session, its own engine", &deferred);
    // A pool of one engine with the target alone.
    let pool = Pool::new(None, false, 1);
    let mut p = Session::deferred(None, false);
    set(&mut p, &target);
    let alone: Vec<_> = (0..8)
        .map(|_| {
            let lease = pool.lease(1);
            p.use_engine(lease.handle());
            draw(&mut p)
        })
        .collect();
    report("pool of one, target alone", &alone);
    // A pool of one engine, the target and another scene in turn on one thread.
    let mut o = Session::deferred(None, false);
    set(&mut o, &other);
    let turns: Vec<_> = (0..8)
        .map(|_| {
            {
                let lease = pool.lease(2);
                o.use_engine(lease.handle());
                draw(&mut o);
            }
            let lease = pool.lease(1);
            p.use_engine(lease.handle());
            draw(&mut p)
        })
        .collect();
    report("pool of one, target after another scene", &turns);
    // Engines of their own, another one drawing at the same time on another thread.
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = busy.clone();
    let other2 = other.clone();
    let view2 = view.clone();
    let t = std::thread::spawn(move || {
        let mut s = Session::new(None, false).unwrap();
        set(&mut s, &other2);
        while flag.load(std::sync::atomic::Ordering::Relaxed) {
            s.release_layers();
            s.render(&view2, &|| false).unwrap();
        }
    });
    let mut c = Session::new(None, false).unwrap();
    set(&mut c, &target);
    let concurrent: Vec<_> = (0..8).map(|_| draw(&mut c)).collect();
    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    t.join().unwrap();
    report("own engine, another engine drawing at once", &concurrent);
}
