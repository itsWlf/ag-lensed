// Which tables of the lens contamination and lens blur sections a new scene uploads (stages::dust::changed_tables, stages::lens_blur::changed_tables), on scenes packed on the CPU; no GPU.
// The scenes are gate scenes of the Double Gauss with the lens contamination or the lens blur on.

use std::path::PathBuf;

use lensed_gpu::stages::{dust, lens_blur};
use lensed_pack::{gate, pack_incremental, PackCache, SceneInput};

fn raw() -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

fn dust_of(cache: &mut PackCache, input: &SceneInput) -> lensed_pack::scene::Dust {
    pack_incremental(cache, input).expect("pack").stages.dust.expect("a lens contamination section")
}

#[test]
fn an_emitter_move_uploads_the_lens_patterns_and_not_the_screen() {
    let mut input = gate::scene("many", &raw(), &["contamination", "starburst"], 3, 3).expect("gate scene");
    let mut cache = PackCache::default();
    let first = dust_of(&mut cache, &input);
    let all = dust::changed_tables(None, &first);
    assert_eq!(all.len(), 12, "a first section uploads every table: {all:?}");
    assert!(dust::changed_tables(Some(&first), &first).is_empty(), "the same section uploads nothing");
    input.emitters[1] = gate::emitter_at(7.0, -3.0, 0.3, 4.0);
    let moved = dust_of(&mut cache, &input);
    let changed = dust::changed_tables(Some(&first), &moved);
    assert!(changed.contains(&"lens.halos") && changed.contains(&"lens.scatter"), "the patterns move: {changed:?}");
    assert!(!changed.iter().any(|t| t.starts_with("screen.")), "the screen stays: {changed:?}");
    assert!(!changed.contains(&"lens.waves") && !changed.contains(&"lens.haloParams") && !changed.contains(&"lens.scatterParams"), "{changed:?}");
    // More dust changes the screen as well.
    input.rig.contamination.front.dust.level *= 1.5;
    input.rig = input.rig.normalize().expect("normalized rig");
    let dirtier = dust_of(&mut cache, &input);
    let changed = dust::changed_tables(Some(&moved), &dirtier);
    assert!(changed.contains(&"screen.discs") && changed.contains(&"screen.cells"), "{changed:?}");
    assert!(!changed.contains(&"screen.composed"), "no texture image, no composed screen change: {changed:?}");
}

#[test]
fn a_lens_blur_mix_change_uploads_neither_the_atlas_nor_the_taps() {
    let mut input = gate::scene("plate", &raw(), &["lensBlur"], 512, 3).expect("gate scene");
    let mut cache = PackCache::default();
    let first = pack_incremental(&mut cache, &input).expect("pack").stages.lens_blur.expect("a lens blur section");
    assert_eq!(lens_blur::changed_tables(None, &first), vec!["atlas", "taps"]);
    input.rig.lens_blur.mix = 0.5;
    let mixed = pack_incremental(&mut cache, &input).expect("pack").stages.lens_blur.expect("a lens blur section");
    assert!(mixed != first, "the section changes");
    assert!(lens_blur::changed_tables(Some(&first), &mixed).is_empty());
    input.rig.lens_blur.max_radius_px = (input.rig.lens_blur.max_radius_px / 2).max(2);
    let smaller = pack_incremental(&mut cache, &input).expect("pack").stages.lens_blur.expect("a lens blur section");
    assert!(lens_blur::changed_tables(Some(&mixed), &smaller).contains(&"atlas"));
}
