// The GPU memory model (budget.rs) against a table of rigs with every stage on: output sizes 1280 by 720, 1920 by 1080, and 3840 by 2160 with plates of the same size and a depth layer, each depth of field quality, and 1, 64, and 512 emitters, under the budgets of 2 GB integrated and 4, 6, 8, 12, 16, and 24 GB dedicated adapters.
// No GPU device is made: the scene is packed on the CPU once at 1280 by 720 with one emitter, and the footprint of each row is that scene's at the row's sizes, settings, and emitter count.
// Run with --nocapture to print the table.

use lensed_gpu::budget::{self, AdapterMemory, Budget, BudgetSetting, Cuts, DofSizes, Footprint, Lifetime, TraceLimits, GIB};
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{DepthPlateImage, PackedScene};
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// The SIGMA Cine FF Classic 50mm lookalike.
fn lens() -> (String, serde_json::Value) {
    let path = repo().join("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json");
    let text = std::fs::read_to_string(&path).unwrap();
    (path.file_name().unwrap().to_string_lossy().into_owned(), serde_json::from_str(&text).unwrap())
}

// The everything on scene packed at 1280 by 720 with one emitter: every artifact section, the barrel's walls and the hood, the edge finish, lens blur, and the depth of field stage on a small depth plate.
fn packed(quality: &str) -> PackedScene {
    let (_, mut raw) = lens();
    raw["lens"]["barrel"] = serde_json::json!({ "enabled": true });
    raw["lens"]["hood"] = serde_json::json!({ "enabled": true });
    raw["lens"]["edgeFinish"] = serde_json::json!("inked");
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": quality });
    raw["sensor"]["cols"] = serde_json::json!(1280);
    raw["sensor"]["rows"] = serde_json::json!(720);
    let mut input = gate::scene("emitter", &raw, &STAGE_FLAGS, 1, 3).expect("scene");
    input.rig.lens_blur.enabled = true;
    let (w, h) = (64u32, 36u32);
    let n = (w * h) as usize;
    input.depth_plate = Some(std::sync::Arc::new(DepthPlateImage { width: w, height: h, layers: 1, rgba: vec![0.5; 4 * n], depth_mm: vec![3000.0; n] }));
    lensed_pack::pack_scene(&input).expect("pack")
}

// The footprint of `base` at an output size with a plate of that size, `emitters` emitters, and the depth of field rung of `base`.
fn row(base: &Footprint, size: [u32; 2], emitters: u64) -> Footprint {
    let ghost = [(size[0] as f64 * 0.25).round() as u32, (size[1] as f64 * 0.25).round() as u32];
    let mut f = base.clone();
    f.sensor = size;
    f.pattern = size;
    f.pattern_drawn = size;
    f.ghost = ghost;
    f.ghost_drawn = ghost;
    f.plate_effects = size;
    f.plate = Some(size);
    // Every emitter draws the meshes the one emitter of the packed scene draws, an upper bound since culling only removes meshes.
    f.meshes = base.meshes * emitters;
    f.copy_bytes = base.copy_bytes * emitters;
    f.tables = base.tables + base.meshes * (emitters - 1) * 48;
    f.dof = base.dof.map(|d| DofSizes { out: size, plate: size, lit: (size[0] * size[1]) as usize, ..d });
    f
}

// The budget of a tier: a dedicated adapter of `gb` gigabytes in the desktop app, or the 2 GB integrated adapter.
fn tier(gb: u64, shared: bool) -> Budget {
    let m = AdapterMemory { dedicated: Some(if shared { 8 * GIB } else { gb * GIB }), available: None, shared, source: "tier".into() };
    Budget::choose(&m, 4 * GIB, &BudgetSetting::default())
}

const TIERS: [(&str, u64, bool); 7] = [("2 GB integrated", 2, true), ("4 GB", 4, false), ("6 GB", 6, false), ("8 GB", 8, false), ("12 GB", 12, false), ("16 GB", 16, false), ("24 GB", 24, false)];
const SIZES: [[u32; 2]; 3] = [[1280, 720], [1920, 1080], [3840, 2160]];
const QUALITIES: [&str; 5] = ["preview", "low", "medium", "high", "full"];
const EMITTERS: [u64; 3] = [1, 64, 512];
const LIMITS: TraceLimits = TraceLimits { max_binding: 2 * GIB, max_buffer: 2 * GIB, max_groups: 65535 };

fn gb(b: u64) -> String {
    format!("{:.2}", b as f64 / 1e9)
}

// The cuts in words: the cache, the pool, the trace chunk budget, and the kernel batch.
fn cuts_text(c: &Cuts) -> String {
    format!(
        "{}, pool {} MB, chunk {} MB, batch {}",
        if c.cache { "cache" } else { "no cache" },
        c.pool_bytes >> 20,
        c.grid_bytes >> 20,
        c.kernel_batch
    )
}

#[test]
fn every_stage_on_fits_or_is_refused_with_its_stage_at_every_tier() {
    let (name, _) = lens();
    println!("lens: {name}");
    let mut failing = None;
    for quality in QUALITIES {
        let scene = packed(quality);
        let base = Footprint::of(&scene, 16, LIMITS);
        assert!(base.dof.is_some(), "the depth of field stage is on");
        for size in SIZES {
            for emitters in EMITTERS {
                let f = row(&base, size, emitters);
                let full = budget::predict(&f, &Cuts::NONE);
                let mut cells = Vec::new();
                let mut fitted_before = false;
                for (label, g, shared) in TIERS {
                    let b = tier(g, shared);
                    match budget::plan(&f, &b) {
                        Ok(p) => {
                            assert!(p.peak() <= b.bytes, "{label}: the plan's peak is under the budget");
                            fitted_before = true;
                            cells.push(format!("{} ({})", gb(p.peak()), cuts_text(&p.cuts)));
                        }
                        Err((p, message)) => {
                            assert!(!fitted_before, "{label}: a larger budget refuses what a smaller one took");
                            assert!(p.peak() > b.bytes);
                            assert!(message.starts_with("GPU memory: this frame needs"), "{message}");
                            assert!(message.contains("lower "), "{message}");
                            if quality == "low" && emitters == 64 {
                                println!("  {label}, {}x{}: {message}", size[0], size[1]);
                            }
                            cells.push("refused".into());
                        }
                    }
                }
                println!("| {quality} | {}x{} | {emitters} | {} | {} |", size[0], size[1], gb(full.peak()), cells.join(" | "));
                if quality == "low" && size == [3840, 2160] && emitters == 512 {
                    failing = Some(full.clone());
                }
            }
        }
    }
    // A failing state: a 4K plate with a depth layer, everything on, depth of field at low, many emitters.
    let p = failing.unwrap();
    println!("4K, low, 512 emitters, no cuts: peak {} GB, held {} GB", gb(p.peak()), gb(p.held()));
    for (stage, bytes) in p.by_stage() {
        println!("  {stage}: {} GB", gb(bytes));
    }
}

#[test]
fn the_design_targets_fit() {
    let low = Footprint::of(&packed("low"), 16, LIMITS);
    // 1920 by 1080 with every stage on at the default quality on a 4 GB adapter.
    let f = row(&low, [1920, 1080], 64);
    let b = tier(4, false);
    let p = budget::plan(&f, &b).unwrap_or_else(|(_, m)| panic!("1080p on 4 GB: {m}"));
    assert!(p.peak() <= b.bytes);
    // 3840 by 2160 with every stage on at the default quality on an 8 GB adapter.
    let f = row(&low, [3840, 2160], 64);
    let b = tier(8, false);
    let p = budget::plan(&f, &b).unwrap_or_else(|(_, m)| panic!("4K on 8 GB: {m}"));
    assert!(p.peak() <= b.bytes);
}

#[test]
fn the_cuts_lower_the_peak_in_the_ladder_order() {
    let f = row(&Footprint::of(&packed("low"), 16, LIMITS), [3840, 2160], 512);
    let mut last = u64::MAX;
    for cuts in Cuts::ladder() {
        let p = budget::predict(&f, &cuts);
        assert!(p.peak() <= last, "each rung of the ladder needs no more than the one before");
        last = p.peak();
    }
    // The first cut drops at least what is cached.
    let ladder = Cuts::ladder();
    let a = budget::predict(&f, &ladder[0]);
    let b = budget::predict(&f, &ladder[1]);
    assert!(a.peak() - b.peak() >= a.sum(Lifetime::Cache));
}

#[test]
fn a_refusal_names_the_stage_with_the_most_bytes() {
    let f = row(&Footprint::of(&packed("full"), 16, LIMITS), [3840, 2160], 512);
    let (p, message) = budget::plan(&f, &Budget::fixed(GIB)).unwrap_err();
    let (stage, _) = p.by_stage()[0];
    assert!(message.contains(&format!("the {stage} stage")), "{message}");
    assert!(message.contains(budget::lower_settings(stage)), "{message}");
}

#[test]
fn the_depth_of_field_buffers_are_the_model_sizes() {
    // The kernel batch scales only the kernel and transform buffers.
    let d = DofSizes { out: [1920, 1080], plate: [1920, 1080], layers: 1, lit: 1920 * 1080, lambdas: 10, pupil_samples: 48, dust_bytes: 0, kernel_batch: 32 };
    let half = DofSizes { kernel_batch: 16, ..d };
    let fft = budget::dof_buffer(&d, "dofFftData");
    assert_eq!(fft, 4 * 32 * 512 * 512 * 8);
    assert_eq!(budget::dof_buffer(&half, "dofFftData"), fft / 2);
    assert_eq!(budget::dof_buffer(&d, "dofConvSrc"), budget::dof_buffer(&half, "dofConvSrc"));
    // The kernel buffer and the band geometry buffer hold the kernel extent table at any kernel batch, also for a portrait plate.
    for plate in [[1920u32, 1080u32], [1080, 1920]] {
        let one = DofSizes { kernel_batch: 1, plate, ..d };
        let en = lensed_pack::stages::depth_of_field::dof_extent_nodes(plate[0], plate[1]);
        let table = (budget::DOF_EXT_MAX_BANDS * (en[0] * en[1]) as usize * 4) as u64;
        assert!(budget::dof_buffer(&one, "dofKernelAcc") >= table);
        assert_eq!(budget::dof_buffer(&one, "dofBandGeom"), (budget::DOF_EXT_BASE * 16) as u64 + table);
    }
}

