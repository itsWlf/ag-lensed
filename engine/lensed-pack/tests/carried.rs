// A carried emitter (lensed_core::track, `carried` in core/track.js) draws no direct path disk of its own over a plate.

mod common;

use lensed_core::Emitter;
use lensed_pack::gate::emitter_at;
use lensed_pack::pack_scene;

// The number of primary meshes of the plate gate scene with `extra` added to its extracted emitters.
fn primary_meshes(extra: Option<Emitter>) -> u32 {
    let mut input = common::gate_input_with("plate", &[]);
    assert!(input.plate.is_some(), "the plate scene has a plate");
    input.emitters.extend(extra);
    pack_scene(&input).expect("pack").meshes.primary
}

#[test]
fn a_carried_emitter_draws_no_primary_disk_over_a_plate() {
    let base = primary_meshes(None);
    let off_plate = primary_meshes(Some(emitter_at(6.0, 4.0, 0.3, 24.0)));
    let carried = primary_meshes(Some(Emitter { carried: true, ..emitter_at(6.0, 4.0, 0.3, 24.0) }));
    assert!(off_plate > base, "an emitter not from the plate draws a disk: {off_plate} primary meshes, {base} without it");
    assert_eq!(carried, base, "a carried emitter draws no disk of its own");
}

#[test]
fn carried_is_serialized_only_when_set() {
    let plain = serde_json::to_value(emitter_at(6.0, 4.0, 0.3, 24.0)).unwrap();
    assert!(plain.get("carried").is_none());
    let carried = serde_json::to_value(Emitter { carried: true, ..emitter_at(6.0, 4.0, 0.3, 24.0) }).unwrap();
    assert_eq!(carried["carried"], serde_json::json!(true));
    let back: Emitter = serde_json::from_value(carried).unwrap();
    assert!(back.carried);
}
