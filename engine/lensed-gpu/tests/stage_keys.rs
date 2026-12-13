// The layer cache's keys (Engine::same_upstream, Engine::kept_groups): an edit that only the finishing stages or the composite read keeps the layers before the finishing stages, an edit of any earlier stage draws them again, and it draws again only the layers of the groups whose stages read it.
// No GPU device is made: the scenes are packed on the CPU at 320 by 180 with one emitter.

use lensed_gpu::engine::{kept_groups, same_upstream};
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{DepthPlateImage, PackedScene, SceneInput};
use std::path::PathBuf;

fn input() -> SceneInput {
    let text = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json")).unwrap();
    let mut raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(320);
    raw["sensor"]["rows"] = serde_json::json!(180);
    raw["lens"]["barrel"] = serde_json::json!({ "enabled": true });
    raw["lens"]["hood"] = serde_json::json!({ "enabled": true });
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low" });
    let mut input = gate::scene("emitter", &raw, &STAGE_FLAGS, 1, 3).expect("scene");
    let (w, h) = (32u32, 18u32);
    let n = (w * h) as usize;
    input.depth_plate = Some(std::sync::Arc::new(DepthPlateImage { width: w, height: h, layers: 1, rgba: vec![0.5; 4 * n], depth_mm: vec![3000.0; n] }));
    input
}

fn pack(input: &SceneInput) -> PackedScene {
    lensed_pack::pack_scene(input).expect("pack")
}

// Whether the edit keeps the layers before the finishing stages.
fn keeps(edit: impl FnOnce(&mut SceneInput)) -> bool {
    let a = input();
    let mut b = a.clone();
    edit(&mut b);
    same_upstream(&pack(&a), &pack(&b))
}

#[test]
fn the_same_scene_keeps_the_layers() {
    assert!(keeps(|_| {}));
}

#[test]
fn finishing_edits_keep_the_layers() {
    assert!(keeps(|i| i.rig.sensor.grain.gain = 2.0), "grain");
    assert!(keeps(|i| i.rig.sensor.noise.read_electrons = 9.0), "noise");
    assert!(keeps(|i| i.rig.sensor.bloom.gain = 0.05), "bloom");
    assert!(keeps(|i| i.rig.sensor.halation.gain = 0.03), "halation");
    assert!(keeps(|i| i.rig.sensor.dust.level = 400.0), "sensor dust");
    assert!(keeps(|i| i.frame = 4), "frame");
    assert!(keeps(|i| i.rig.render.flare_tint.enabled = true), "flare tint");
}

#[test]
fn earlier_edits_draw_the_layers_again() {
    assert!(!keeps(|i| i.rig.starburst.gain = 0.3), "starburst");
    assert!(!keeps(|i| i.rig.glare.exponent = 3.0), "glare");
    assert!(!keeps(|i| i.rig.contamination.gain = 2.0), "contamination");
    assert!(!keeps(|i| i.rig.lens_blur.mix = 0.5), "lens blur");
    assert!(!keeps(|i| i.rig.depth_of_field.max_conv_radius_px = 48), "depth of field");
    assert!(
        !keeps(|i| {
            i.rig.depth_of_field.use_depth = false;
            i.rig.depth_of_field.flat_depth_mm = 1200.0;
        }),
        "use depth off"
    );
    assert!(!keeps(|i| i.rig.iris.f_number = 5.6), "iris");
    assert!(!keeps(|i| i.rig.ghosts.grid_size = 64), "ghost grid");
    assert!(!keeps(|i| i.emitters[0].radiance = [50.0, 50.0, 50.0]), "emitter");
    assert!(!keeps(|i| i.rig.sensor.focus_distance_mm = 2000.0), "focus");
}

// The groups an edit keeps: the plate group, the primary stage, the ghost stage, and the stages of the pattern layer.
fn kept(edit: impl FnOnce(&mut SceneInput)) -> [bool; 4] {
    let a = input();
    let mut b = a.clone();
    edit(&mut b);
    kept_groups(&pack(&a), &pack(&b))
}

#[test]
fn an_edit_draws_again_only_the_groups_that_read_it() {
    const PLATE: [bool; 4] = [false, true, true, true];
    const GHOSTS: [bool; 4] = [true, true, false, true];
    const TRACE: [bool; 4] = [true, false, false, true];
    const PATTERN: [bool; 4] = [true, true, true, false];
    const PRIMARY_AND_PATTERN: [bool; 4] = [true, false, true, false];
    const TRACE_AND_PATTERN: [bool; 4] = [true, false, false, false];
    const ALL: [bool; 4] = [false; 4];
    assert_eq!(kept(|_| {}), [true; 4], "the same scene");
    assert_eq!(kept(|i| i.rig.sensor.grain.gain = 2.0), [true; 4], "grain");
    assert_eq!(kept(|i| i.rig.starburst.size = 20.0), PATTERN, "starburst size");
    assert_eq!(kept(|i| i.rig.glare.exponent = 3.0), PATTERN, "glare");
    assert_eq!(kept(|i| i.rig.contamination.gain = 2.0), PATTERN, "contamination gain");
    assert_eq!(kept(|i| i.rig.lens_blur.mix = 0.5), PLATE, "lens blur");
    assert_eq!(kept(|i| i.rig.depth_of_field.max_conv_radius_px = 48), PLATE, "depth of field");
    assert_eq!(kept(|i| i.rig.depth_of_field.compensate_vignetting = true), PLATE, "vignetting compensation");
    // The plate is uniform, so its packed form through the direction map of distortion compensation is the same and every group is kept.
    assert_eq!(kept(|i| i.rig.depth_of_field.compensate_distortion = true), [true; 4], "distortion compensation");
    // The plate lies at 3000 mm, so useDepth off at another flat depth draws the plate group again, and a flat depth edit with useDepth on keeps every group.
    assert_eq!(
        kept(|i| {
            i.rig.depth_of_field.use_depth = false;
            i.rig.depth_of_field.flat_depth_mm = 1200.0;
        }),
        PLATE,
        "use depth off"
    );
    assert_eq!(kept(|i| i.rig.depth_of_field.flat_depth_mm = 1200.0), [true; 4], "flat depth with use depth on");
    // The point emitter of this scene keeps every group across an assumed distance edit.
    assert_eq!(kept(|i| i.rig.sources.assumed_distance_mm = 600.0), [true; 4], "assumed distance");
    assert_eq!(kept(|i| i.rig.ghosts.grid_size = 64), TRACE, "ghost grid");
    assert_eq!(kept(|i| i.rig.render.ghosts = false), GHOSTS, "ghost layer switch");
    let id = lensed_core::enumerate_ghosts(&input().rig.lens, input().rig.ghosts.max_reflections)[3].id.clone();
    assert_eq!(
        kept(move |i| i.rig.ghosts.overrides.entry(id).or_insert_with(|| serde_json::from_value(serde_json::json!({})).unwrap()).gain = Some(0.5)),
        GHOSTS,
        "ghost override gain"
    );
    // The starburst's gain moves light out of the direct path's disk (drawn_primary_gain), so the primary stage reads it too.
    assert_eq!(kept(|i| i.rig.starburst.gain = 0.3), PRIMARY_AND_PATTERN, "starburst gain");
    assert_eq!(kept(|i| i.emitters[0].radiance = [50.0, 50.0, 50.0]), TRACE_AND_PATTERN, "emitter");
    // The rig is normalized before the edit, so its sensor plane stays where the normalization put it, and the focus distance reaches the depth of field stage alone.
    assert_eq!(kept(|i| i.rig.sensor.focus_distance_mm = 2000.0), PLATE, "focus");
    assert_eq!(kept(|i| i.rig.sensor.cols = 160), ALL, "sensor resolution");
    assert_eq!(kept(|i| i.rig.sensor.bloom.enabled = false), ALL, "bloom switch");
}
