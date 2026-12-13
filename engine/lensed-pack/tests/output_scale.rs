// render.flareOutput and render.plateEffectsOutput in the packed scene: at Full a scene packs as it did before the settings (no new field written), below it the scene carries the sizes the flare layers and the plate effects are drawn at, the ghost meshes take the drawn layer's pixel, the lens blur atlas and the relensing maps are built for the plate effects' size, and the settings reach the packed scene's render section.

mod common;

use common::*;
use lensed_core::resample::{ghost_drawn_size, pattern_drawn_size, plate_effects_size};
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::meshes::MESH_BYTES;
use lensed_pack::{pack_scene, PackedScene, SceneInput};

fn emitters_scene() -> SceneInput {
    let mut input = gate::scene("many", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    input.rig.sensor.cols = 480;
    input.rig.sensor.rows = 320;
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

fn with(input: &SceneInput, flare: f64, plate: f64) -> SceneInput {
    let mut out = input.clone();
    out.rig.render.flare_output = flare;
    out.rig.render.plate_effects_output = plate;
    out.rig = out.rig.normalize().expect("normalized rig");
    out
}

// The footprint word (word 3) of every ghost mesh of a scene, the meshes after the primary ones.
fn ghost_footprints(s: &PackedScene) -> Vec<f32> {
    let ghosts = (s.meshes.count - s.meshes.primary) as usize;
    s.meshes.table.0.chunks(MESH_BYTES).skip(s.meshes.primary as usize).take(ghosts).map(|m| f32::from_le_bytes(m[12..16].try_into().unwrap())).collect()
}

#[test]
fn at_full_the_packed_scene_writes_no_new_field() {
    let s = pack_scene(&emitters_scene()).expect("pack");
    let json = serde_json::to_string(&s).expect("json");
    for key in ["flareDrawn", "plateDrawn", "flareOutput", "plateEffectsOutput", "outputFilter"] {
        assert!(!json.contains(&format!("\"{key}\"")), "a scene at Full writes {key}");
    }
    assert!(s.flare_drawn.is_none() && s.plate_drawn.is_none());
    assert_eq!(s.ghost_drawn_size(), s.ghost_layer_size());
    assert_eq!(s.pattern_drawn_size(), s.pattern_layer_size());
    assert_eq!(s.plate_effects_size(), s.layer_size());
}

#[test]
fn the_flare_output_sets_the_drawn_sizes_and_the_ghost_footprint() {
    let base = emitters_scene();
    let full = pack_scene(&base).expect("pack");
    for f in [0.5, 0.25, 0.125] {
        let input = with(&base, f, 1.0);
        let s = pack_scene(&input).expect("pack");
        // The layers the composite reads keep their sizes; the drawn sizes follow the setting.
        assert_eq!((s.ghost_layer_size(), s.pattern_layer_size(), s.layer_size()), (full.ghost_layer_size(), full.pattern_layer_size(), full.layer_size()));
        assert_eq!(s.ghost_drawn_size(), ghost_drawn_size(&input.rig), "flare output {f}");
        assert_eq!(s.pattern_drawn_size(), pattern_drawn_size(&input.rig), "flare output {f}");
        assert!(s.flare_drawn.is_some() && s.plate_drawn.is_none());
        assert_eq!(s.render.flare_output, f);
        assert_eq!(s.output_filter().expect("filter"), lensed_core::resample::OutputFilter::Hermite);
        // Every ghost mesh takes the area of one pixel of the layer the ghosts are drawn into.
        let [gc, gr] = s.ghost_drawn_size();
        let area = ((input.rig.sensor.width / gc as f64) * (input.rig.sensor.height / gr as f64)) as f32;
        let footprints = ghost_footprints(&s);
        assert!(!footprints.is_empty(), "flare output {f}: no ghost mesh");
        assert!(footprints.iter().all(|&a| a == area), "flare output {f}: footprints {:?} against {area}", &footprints[..footprints.len().min(4)]);
        // The scene reads back from its JSON with the sizes and settings.
        let back = PackedScene::from_json(&serde_json::to_string(&s).expect("json")).expect("read back");
        assert_eq!((back.flare_drawn, back.render.flare_output, back.render.output_filter.as_str()), (s.flare_drawn, f, "hermite"));
    }
}

#[test]
fn the_plate_effects_output_sets_the_atlas_and_the_maps() {
    let base = emitters_scene();
    assert!(base.rig.lens_blur.enabled, "the gate scene has the lens blur on");
    for p in [0.5, 0.25, 0.125] {
        let input = with(&base, 1.0, p);
        let s = pack_scene(&input).expect("pack");
        let size = plate_effects_size(&input.rig);
        assert_eq!(s.plate_effects_size(), size, "plate effects output {p}");
        assert!(s.plate_drawn.is_some() && s.flare_drawn.is_none());
        let lb = s.stages.lens_blur.as_ref().expect("lens blur section");
        assert_eq!([lb.cols, lb.rows], size, "plate effects output {p}: the atlas is built for the plate effects' size");
        assert_eq!(s.render.plate_effects_output, p);
    }
    // Without a plate effect the plate stays at the sensor resolution.
    let mut input = with(&base, 1.0, 0.25);
    input.rig.lens_blur.enabled = false;
    input.rig = input.rig.normalize().expect("normalized rig");
    let s = pack_scene(&input).expect("pack");
    assert!(s.plate_drawn.is_none());
    assert_eq!(s.plate_effects_size(), s.layer_size());
}

#[test]
fn the_relensing_maps_follow_the_plate_effects_output() {
    let mut input = gate::scene("plate", &dgauss(), &[], 6, 3).expect("gate scene");
    input.rig.render.primary_source = "relensed".into();
    input.rig = input.rig.normalize().expect("normalized rig");
    let maps = |s: &PackedScene| {
        let m = s.plate.as_ref().and_then(|p| p.maps.as_ref()).expect("relensing maps");
        [m.cols, m.rows]
    };
    let full = pack_scene(&input).expect("pack");
    let [c, r] = full.layer_size();
    assert_eq!(maps(&full), [c.div_ceil(2), r.div_ceil(2)]);
    let quarter = pack_scene(&with(&input, 1.0, 0.25)).expect("pack");
    let [pc, pr] = quarter.plate_effects_size();
    assert_eq!([pc, pr], [lensed_core::resample::scaled(c, 0.25), lensed_core::resample::scaled(r, 0.25)]);
    assert_eq!(maps(&quarter), [pc.div_ceil(2), pr.div_ceil(2)]);
}
