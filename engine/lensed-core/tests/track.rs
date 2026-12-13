//! Pins lensed-core's tracker to the JavaScript one, by replaying the sequences of tests/fixtures/track.json (a frozen fixture written by the JavaScript core/track.js) through lensed_core::track::track_emitters.
//! Every case feeds the same raw per frame detections trackEmitters in the JavaScript was given, so this test isolates track.rs: it does not depend on lensed-core's own source extraction matching the JavaScript's.
//! Checked per frame, per emitter: the track id, direction (within tolerance), radiance, angular radius, carried flag, and carried frame count; equal emitter counts per frame pin the frame a track is dropped.

use std::path::PathBuf;
use std::sync::OnceLock;

use lensed_core::cutoff::FieldTable;
use lensed_core::rig::Rig;
use lensed_core::sources::Emitter;
use lensed_core::track::{angle_between, track_emitters, track_sequence, TrackState, TrackedEmitter};
use serde_json::Value;

fn fixture() -> &'static Value {
    static F: OnceLock<Value> = OnceLock::new();
    F.get_or_init(|| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("track.json");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    })
}

fn case(name: &str) -> &'static Value {
    fixture()["cases"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("fixture case {name} not found"))
}

// The tracked emitters of every frame of a fixture case, replayed through lensed_core::track, alongside the
// JavaScript's expected emitters for the same frames.
fn replay(name: &str) -> (Vec<Vec<TrackedEmitter>>, Vec<Vec<TrackedEmitter>>) {
    let case = case(name);
    let rig = Rig::from_value(&case["rig"]).unwrap_or_else(|e| panic!("{name}: rig: {e}"));
    let mut table = FieldTable::for_rig(&rig).ok();
    let mut state = TrackState::default();
    let frames = case["frames"].as_array().unwrap();
    let expected_frames = case["expected"].as_array().unwrap();
    if case["sequence"].as_bool() == Some(true) {
        let numbers: Vec<f64> = frames.iter().map(|f| f["frame"].as_f64().unwrap()).collect();
        let raws: Vec<Vec<Emitter>> = frames.iter().map(|f| serde_json::from_value(f["raw"].clone()).unwrap()).collect();
        let actual = track_sequence(&numbers, &raws, &rig, table.as_mut()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let expected = expected_frames.iter().map(|l| serde_json::from_value(l.clone()).unwrap()).collect();
        return (actual, expected);
    }
    let mut actual = Vec::with_capacity(frames.len());
    let mut expected = Vec::with_capacity(frames.len());
    for (f, (frame, expected_list)) in frames.iter().zip(expected_frames.iter()).enumerate() {
        let dt = frame["dt"].as_f64().unwrap_or_else(|| panic!("{name} frame {f}: dt is not a number"));
        let raw: Vec<Emitter> = serde_json::from_value(frame["raw"].clone()).unwrap_or_else(|e| panic!("{name} frame {f}: raw: {e}"));
        state = track_emitters(&state, raw, &rig, dt, table.as_mut()).unwrap_or_else(|e| panic!("{name} frame {f}: {e}"));
        actual.push(state.emitters.clone());
        expected.push(serde_json::from_value(expected_list.clone()).unwrap_or_else(|e| panic!("{name} frame {f}: expected: {e}")));
    }
    (actual, expected)
}

/// Largest direction error seen across every case and frame, printed at the end of the test.
#[derive(Default)]
struct MaxErr {
    angle: f64,
    label: String,
}

impl MaxErr {
    fn note(&mut self, angle: f64, label: String) {
        if angle > self.angle {
            self.angle = angle;
            self.label = label;
        }
    }
}

fn check_case(name: &str, max: &mut MaxErr) {
    let (actual, expected) = replay(name);
    assert_eq!(actual.len(), expected.len(), "{name}: frame count");
    for (f, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(a.len(), e.len(), "{name} frame {f}: emitter count (a dropped or carried track differs)");
        for (k, (ae, ee)) in a.iter().zip(e.iter()).enumerate() {
            let label = format!("{name} frame {f} emitter {k}");
            assert_eq!(ae.track_id, ee.track_id, "{label}: trackId");
            assert_eq!(ae.carried, ee.carried, "{label}: carried");
            assert_eq!(ae.carried_backward, ee.carried_backward, "{label}: carriedBackward");
            assert_eq!(ae.carried_frames, ee.carried_frames, "{label}: carriedFrames");
            assert_eq!(ae.emitter.radiance, ee.emitter.radiance, "{label}: radiance");
            assert_eq!(ae.emitter.angular_radius, ee.emitter.angular_radius, "{label}: angularRadius");
            let err = angle_between(ae.emitter.dir, ee.emitter.dir);
            assert!(err < 1e-12, "{label}: direction differs by {err:e} (dir {:?} vs {:?})", ae.emitter.dir, ee.emitter.dir);
            max.note(err, label);
        }
    }
}

#[test]
fn exit_a_source_leaving_the_frame_is_carried_without_a_gap() {
    let mut max = MaxErr::default();
    check_case("exit_basic", &mut max);
}

#[test]
fn exit_with_tracking_disabled_the_source_disappears() {
    let mut max = MaxErr::default();
    check_case("exit_disabled", &mut max);
}

#[test]
fn exit_max_carry_frames_caps_the_carry() {
    let mut max = MaxErr::default();
    check_case("exit_capped", &mut max);
}

#[test]
fn exit_damping_slows_the_carried_velocity() {
    let mut max = MaxErr::default();
    check_case("exit_damped", &mut max);
}

#[test]
fn crossing_two_sources_passing_within_the_match_radius_keep_their_identities() {
    let mut max = MaxErr::default();
    check_case("crossing_separate", &mut max);
}

#[test]
fn crossing_two_sources_that_overlap_on_the_plate_keep_their_identities() {
    let mut max = MaxErr::default();
    check_case("crossing_merge", &mut max);
}

#[test]
fn reentry_a_source_that_comes_back_rejoins_its_track() {
    let mut max = MaxErr::default();
    check_case("reentry", &mut max);
}

#[test]
fn camera_motion_a_pan_faster_than_the_match_radius_keeps_every_track() {
    let mut max = MaxErr::default();
    check_case("camera_motion_on", &mut max);
    check_case("camera_motion_off", &mut max);
}

#[test]
fn replays_every_tracking_fixture_case_and_prints_the_largest_direction_error() {
    let mut max = MaxErr::default();
    for name in
        ["exit_basic", "exit_disabled", "exit_capped", "exit_damped", "crossing_separate", "crossing_merge", "reentry", "camera_motion_on", "camera_motion_off"]
    {
        check_case(name, &mut max);
    }
    println!("track fixtures: largest direction error {:e} at {}", max.angle, max.label);
}

#[test]
fn sequence_a_source_entering_the_frame_is_carried_back_before_it_was_seen() {
    let mut max = MaxErr::default();
    check_case("sequence_entry_backward", &mut max);
    let (actual, _) = replay("sequence_entry_backward");
    assert!(actual.iter().flatten().any(|e| e.carried_backward), "no emitter carried backward");
}

#[test]
fn sequence_without_backward_has_only_the_forward_tracks() {
    let mut max = MaxErr::default();
    check_case("sequence_entry_forward", &mut max);
}

#[test]
fn sequence_entering_and_leaving_sources_fade_both_ways() {
    let mut max = MaxErr::default();
    check_case("sequence_entry_and_exit_faded", &mut max);
}
