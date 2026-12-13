//! The calls of core/track.js: one tracking step, with or without the field cutoff of a FieldTableHandle, and the matching and motion helpers.
//! A rig crosses as JSON text, the tracked emitters of the previous frame and the detections of the current one as JSON text, and directions as flat numbers.

use lensed_core::rig::Rig;
use lensed_core::sources::Emitter;
use lensed_core::track::{self, TrackState, TrackedEmitter};
use wasm_bindgen::prelude::*;

use super::cutoff::FieldTableHandle;

fn thrown(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn rig_of(rig_json: &str) -> Result<Rig, JsError> {
    Rig::from_json(rig_json).map_err(thrown)
}

fn dirs(flat: &[f64]) -> Vec<[f64; 3]> {
    flat.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect()
}

fn state_of(previous_json: &str, next_track_id: f64) -> Result<TrackState, JsError> {
    let emitters: Vec<TrackedEmitter> = serde_json::from_str(previous_json).map_err(|e| thrown(format!("trackEmitters: previous: {e}")))?;
    Ok(TrackState { emitters, next_track_id: if next_track_id > 0.0 { next_track_id as u64 } else { 0 }, shared_velocity: None })
}

fn step(
    previous_json: &str,
    next_track_id: f64,
    current_json: &str,
    rig_json: &str,
    dt: f64,
    table: Option<&mut FieldTableHandle>,
    cutoff: bool,
) -> Result<String, JsError> {
    let rig = rig_of(rig_json)?;
    let state = state_of(previous_json, next_track_id)?;
    let current: Vec<Emitter> = serde_json::from_str(current_json).map_err(|e| thrown(format!("trackEmitters: current: {e}")))?;
    let next = if cutoff {
        let table = table.ok_or_else(|| thrown("trackEmitters: no field table"))?;
        track::track_emitters(&state, current, &rig, dt, Some(&mut table.table))
    } else {
        track::track_emitters_without_cutoff(&state, current, &rig, dt)
    }
    .map_err(thrown)?;
    serde_json::to_string(&next).map_err(thrown)
}

/// One tracking step with the field cutoff of `table` (`trackEmitters`): the previous frame's tracked emitters (JSON text) with the id the next new track gets, and the current detections (JSON text); returns the state {emitters, nextTrackId, sharedVelocity} as JSON text.
#[wasm_bindgen]
pub fn track_step(
    previous_json: &str,
    next_track_id: f64,
    current_json: &str,
    rig_json: &str,
    dt: f64,
    table: &mut FieldTableHandle,
) -> Result<String, JsError> {
    step(previous_json, next_track_id, current_json, rig_json, dt, Some(table), true)
}

/// One tracking step without the field cutoff (`trackEmitters` with options.cutoff false), as track_step returns it.
#[wasm_bindgen]
pub fn track_step_without_cutoff(previous_json: &str, next_track_id: f64, current_json: &str, rig_json: &str, dt: f64) -> Result<String, JsError> {
    step(previous_json, next_track_id, current_json, rig_json, dt, None, false)
}

/// The indices of the backward pass's emitters (JSON text) that a frame of a sequence adds to its forward list, given as flat directions (`trackSequence`).
#[wasm_bindgen]
pub fn track_backward_extras(forward_dirs: &[f64], backward_json: &str, rig_json: &str) -> Result<Vec<u32>, JsError> {
    let rig = rig_of(rig_json)?;
    let backward: Vec<TrackedEmitter> = serde_json::from_str(backward_json).map_err(thrown)?;
    let gate = rig.sources.track.match_radius_deg.to_radians();
    let seen = dirs(forward_dirs);
    let unit = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 {
            [v[0] / l, v[1] / l, v[2] / l]
        } else {
            [0.0, 0.0, -1.0]
        }
    };
    Ok(backward
        .iter()
        .enumerate()
        .filter(|(_, e)| e.carried && !seen.iter().any(|d| track::angle_between(unit(*d), unit(e.emitter.dir)) <= gate))
        .map(|(i, _)| i as u32)
        .collect())
}

/// The constants of core/track.js as JSON text.
#[wasm_bindgen]
pub fn track_constants() -> String {
    serde_json::json!({ "SHARED_MOTION_MIN": track::SHARED_MOTION_MIN, "BACKWARD_TRACK_OFFSET": track::BACKWARD_TRACK_OFFSET }).to_string()
}

/// The angle in radians between two unit vectors (`angleBetween`).
#[wasm_bindgen]
pub fn track_angle_between(ax: f64, ay: f64, az: f64, bx: f64, by: f64, bz: f64) -> f64 {
    track::angle_between([ax, ay, az], [bx, by, bz])
}

/// The unit vector v rotated by the rotation vector w (`rotate`).
#[wasm_bindgen]
pub fn track_rotate(vx: f64, vy: f64, vz: f64, wx: f64, wy: f64, wz: f64) -> Vec<f64> {
    track::rotate([vx, vy, vz], [wx, wy, wz]).to_vec()
}

/// The gain of a carried source's radiance after `carried_frames` frames (`carryFade`).
#[wasm_bindgen]
pub fn track_carry_fade(carried_frames: f64, fade_start_frames: f64, max_carry_frames: f64) -> f64 {
    track::carry_fade_frames(carried_frames, fade_start_frames, max_carry_frames)
}

/// The paths the renderer draws for a rig, as indices into its paths (`drawnPathIndices`).
#[wasm_bindgen]
pub fn track_drawn_path_indices(rig_json: &str) -> Result<Vec<u32>, JsError> {
    Ok(track::drawn_path_indices(&rig_of(rig_json)?).into_iter().map(|i| i as u32).collect())
}

/// The minimum cost assignment of an n by n cost matrix given row major (`assign`): per row, the assigned column.
#[wasm_bindgen]
pub fn track_assign(n: usize, cost: &[f64]) -> Vec<i32> {
    let rows: Vec<Vec<f64>> = cost.chunks_exact(n.max(1)).take(n).map(<[f64]>::to_vec).collect();
    track::assign(&rows).into_iter().map(|c| c as i32).collect()
}

/// Matches predicted directions to detected directions, both flat (`matchDirections`): per prediction, the detection index or -1.
#[wasm_bindgen]
pub fn track_match_directions(predicted: &[f64], detected: &[f64], gate: f64) -> Vec<i32> {
    track::match_directions(&dirs(predicted), &dirs(detected), gate).into_iter().map(|j| j as i32).collect()
}

/// The angular velocity most tracks share, or undefined (`sharedMotion`): the previous directions flat, the step velocities flat with NaN for a track without one, and the detections flat.
#[wasm_bindgen]
pub fn track_shared_motion(previous_dirs: &[f64], step_velocity: &[f64], detected: &[f64], search: f64, gate: f64, dt: f64) -> Option<Vec<f64>> {
    let prev: Vec<TrackedEmitter> = dirs(previous_dirs)
        .into_iter()
        .map(|dir| TrackedEmitter {
            emitter: Emitter { dir, ..Default::default() },
            track_id: 0,
            velocity: None,
            carried: false,
            carried_frames: 0.0,
            whole: None,
            carry_base: None,
            carry_fade: 1.0,
            carried_backward: false,
        })
        .collect();
    let velocities: Vec<Option<[f64; 3]>> = dirs(step_velocity).into_iter().map(|v| if v[0].is_nan() { None } else { Some(v) }).collect();
    track::shared_motion(&prev, &velocities, &dirs(detected), search, gate, dt).map(|w| w.to_vec())
}
