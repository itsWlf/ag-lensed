// render.waveImage draws the emitters' direct images as wave images: the emitter gate scene packs a wave section with it on and none with it off, and the fast draft quality packs none, its rig and options turned back to the direct path's meshes, while the real quality keeps it.

use std::path::PathBuf;

use lensed_pack::draft::{drafted, DraftSettings};
use lensed_pack::{gate, pack_scene, PackOptions, SceneInput};

fn scene(wave_image: bool) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(240);
    raw["sensor"]["rows"] = serde_json::json!(160);
    raw["render"]["waveImage"] = serde_json::json!(wave_image);
    gate::scene("emitter", &raw, &[], 1, 1).expect("gate scene")
}

#[test]
fn the_rig_setting_draws_wave_images_and_a_draft_draws_meshes() {
    let off = scene(false);
    let on = scene(true);
    assert!(!off.rig.render.wave_image && on.rig.render.wave_image);
    assert!(pack_scene(&off).expect("pack").stages.wave.is_none(), "wave image off packs a wave section");
    assert!(pack_scene(&on).expect("pack").stages.wave.is_some(), "render.waveImage packs no wave section");
    for (quality, kept) in [("fast", false), ("real", true)] {
        let settings = DraftSettings::from_value(&serde_json::json!({ "quality": quality }));
        let (rig, options) = drafted(&on.rig, Some(&settings), PackOptions { wave: true, ..on.options }).expect("drafted");
        assert_eq!(rig.render.wave_image, kept, "{quality}: render.waveImage");
        assert_eq!(options.wave, kept, "{quality}: PackOptions::wave");
        let drafted_scene = SceneInput { rig, options, ..on.clone() };
        assert_eq!(pack_scene(&drafted_scene).expect("pack").stages.wave.is_some(), kept, "{quality}: wave section");
    }
}
