// Two sessions on one engine slot, as the desktop app holds them: one that packs every frame from nothing and one that keeps the parts of its last pack.
// Each packs the bytes pack_scene gives for its own inputs, whatever the other packed in between; no test makes a GPU device.

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{pack_scene, SceneInput};
use lensed_session::Session;
use serde_json::{json, Value};

fn dgauss() -> Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

fn set(session: &mut Session, input: &SceneInput) {
    session.set_rig(input.rig.clone());
    session.set_plate_image(input.plate.clone());
    session.set_emitters(input.emitters.clone());
    session.set_frame(input.frame).unwrap();
    session.set_source(input.source.clone());
}

fn check(session: &mut Session, input: &SceneInput, label: &str) {
    let want = serde_json::to_string(&pack_scene(input).unwrap()).unwrap();
    let got = serde_json::to_string(&session.pack().unwrap()).unwrap();
    assert!(want == got, "{label}: the session's packed scene differs");
}

#[test]
fn sessions_that_share_an_engine_pack_their_own_scenes() {
    let mut frames = Session::deferred(None, false);
    frames.set_pack_cache(false);
    let mut view = frames.sharing();
    assert!(!frames.has_engine() && !view.has_engine() && !view.has_scene() && view.layer_size().is_none());

    let mut plate = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap();
    plate.source = json!({ "generator": "lensed viewport" });
    let mut emitters = gate::scene("many", &dgauss(), &STAGE_FLAGS, 4, 1).unwrap();
    emitters.source = json!({ "scene": "a", "generator": "Lensed app" });

    set(&mut view, &plate);
    check(&mut view, &plate, "view, first pack");
    set(&mut frames, &emitters);
    check(&mut frames, &emitters, "frames, first pack");

    // The view sets the same plate again and moves an emitter: the kept parts give the bytes of a pack from nothing.
    view.set_plate_image(plate.plate.clone());
    let r = plate.emitters[0].angular_radius.to_degrees();
    plate.emitters[0] = gate::emitter_at(3.0, -2.0, r, plate.emitters[0].radiance[0]);
    view.set_emitters(plate.emitters.clone());
    check(&mut view, &plate, "view, same plate and a moved emitter");

    // The frames session packs another frame of its scene, then the view's scene, from nothing each time.
    emitters.frame = 2;
    frames.set_frame(2).unwrap();
    check(&mut frames, &emitters, "frames, next frame");
    set(&mut frames, &plate);
    check(&mut frames, &plate, "frames, the view's scene");

    // The view drops its plate.
    plate.plate = None;
    view.set_plate_image(None);
    check(&mut view, &plate, "view, no plate");
}
