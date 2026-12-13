//! Source tracking across frames (`core/track.js`, `docs/TRACKING.md`): matches emitters frame to frame, estimates their angular velocity, and carries a source that leaves the frame along that velocity until the lens no longer puts any of its light on the sensor.
//! Pure module: no I/O. The field table it carries unmatched emitters against is built by the caller (`cutoff`).

use serde::{Deserialize, Serialize};

use crate::cutoff::{field_reach, rig_paths, FieldTable, ReachOptions};
use crate::rig::{Rig, Track};
use crate::sensor::{image_scale, ParaxialError};
use crate::sources::{field_position, Emitter};
use crate::trace::TraceError;
use crate::util::hypot3;

// Cost of an infeasible pair in the assignment, larger than any sum of feasible costs.
const INFEASIBLE: f64 = 1e9;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = hypot3(v[0], v[1], v[2]);
    if l > 0.0 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 0.0, -1.0]
    }
}

fn scaled(w: [f64; 3], k: f64) -> [f64; 3] {
    [w[0] * k, w[1] * k, w[2] * k]
}

/// Angle in radians between two unit vectors, accurate for small angles (`angleBetween`).
pub fn angle_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let c = cross(a, b);
    hypot3(c[0], c[1], c[2]).atan2(dot(a, b))
}

/// Rotates the unit vector `v` by the rotation vector `w` (axis times angle in radians), with the Rodrigues formula.
pub fn rotate(v: [f64; 3], w: [f64; 3]) -> [f64; 3] {
    let angle = hypot3(w[0], w[1], w[2]);
    if !(angle > 0.0) {
        return v;
    }
    let k = [w[0] / angle, w[1] / angle, w[2] / angle];
    let c = angle.cos();
    let s = angle.sin();
    let kv = cross(k, v);
    let kd = dot(k, v) * (1.0 - c);
    unit([v[0] * c + kv[0] * s + k[0] * kd, v[1] * c + kv[1] * s + k[1] * kd, v[2] * c + kv[2] * s + k[2] * kd])
}

/// Angular velocity that turns direction `a` into direction `b` over `dt` frames: the rotation axis `a x b` times the angle over `dt`, in radians per frame (`angularVelocity`).
pub fn angular_velocity(a: [f64; 3], b: [f64; 3], dt: f64) -> [f64; 3] {
    let axis = cross(a, b);
    let s = hypot3(axis[0], axis[1], axis[2]);
    if !(s > 0.0) {
        return [0.0, 0.0, 0.0];
    }
    let rate = s.atan2(dot(a, b)) / (s * dt);
    [axis[0] * rate, axis[1] * rate, axis[2] * rate]
}

/// Radiance and angular radius of a detection, kept by its track as the last whole measurement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Whole {
    pub radiance: [f64; 3],
    pub angular_radius: f64,
}

fn whole_of(e: &Emitter) -> Whole {
    Whole { radiance: e.radiance, angular_radius: e.angular_radius }
}

/// Gain of a carried source's radiance after `carried_frames` frames off the plate (`carryFade`; sources.track.fadeStartFrames and maxCarryFrames).
/// 1 up to fadeStartFrames, then falling linearly so the frame after maxCarryFrames, where the source is dropped, would be 0; 1 throughout when fadeStartFrames is at or past maxCarryFrames.
pub fn carry_fade(carried_frames: f64, track: &Track) -> f64 {
    carry_fade_frames(carried_frames, track.fade_start_frames as f64, track.max_carry_frames as f64)
}

/// As `carry_fade` with fadeStartFrames `start` and maxCarryFrames `max` given as numbers.
pub fn carry_fade_frames(carried_frames: f64, start: f64, max: f64) -> f64 {
    if !(start < max) || carried_frames <= start {
        return 1.0;
    }
    ((max + 1.0 - carried_frames) / (max + 1.0 - start)).clamp(0.0, 1.0)
}

/// An emitter tracked across frames: an `Emitter` with the fields `track_emitters` adds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedEmitter {
    #[serde(flatten)]
    pub emitter: Emitter,
    pub track_id: u64,
    /// Angular velocity in radians per frame as a rotation vector; None for a track seen in one frame only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<[f64; 3]>,
    pub carried: bool,
    pub carried_frames: f64,
    /// Radiance and angular radius of the track's last detection that did not touch the plate edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<Whole>,
    /// Radiance and angular radius a carried emitter is carried at, before the fade; None for an emitter seen this frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_base: Option<Whole>,
    /// Gain of the fade on a carried emitter's radiance (`carry_fade`); 1 for an emitter seen this frame.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub carry_fade: f64,
    /// True for an emitter the backward pass of a sequence carries to a frame before its source was first seen (`backward_extras`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried_backward: bool,
}

/// Offset added to the track id of a source carried backward, so its id never collides with a forward track's (`BACKWARD_TRACK_OFFSET`).
pub const BACKWARD_TRACK_OFFSET: u64 = 1_000_000;

/// The emitters the backward pass adds to a frame of a sequence (`trackSequence`): each emitter of the backward pass's list for the frame that is carried and lies farther than sources.track.matchRadiusDeg from every emitter of the forward list, with its track id offset by `BACKWARD_TRACK_OFFSET`, its velocity reversed, and `carried_backward` set.
pub fn backward_extras(forward: &[TrackedEmitter], backward: &[TrackedEmitter], rig: &Rig) -> Vec<TrackedEmitter> {
    let gate = rig.sources.track.match_radius_deg.to_radians();
    let seen: Vec<[f64; 3]> = forward.iter().map(|e| unit(e.emitter.dir)).collect();
    backward
        .iter()
        .filter(|e| e.carried && !seen.iter().any(|d| angle_between(*d, unit(e.emitter.dir)) <= gate))
        .map(|e| {
            let mut out = e.clone();
            out.track_id = BACKWARD_TRACK_OFFSET + e.track_id;
            out.velocity = e.velocity.map(|v| [-v[0], -v[1], -v[2]]);
            out.carried_backward = true;
            out
        })
        .collect()
}

/// Tracks a whole sequence (`trackSequence`): `frames` are the frame numbers in increasing order and `raws` the extracted emitters of each.
/// The forward pass is `track_emitters` from the first frame to the last; with sources.track.backward the same tracking runs from the last frame to the first, and each frame's list is its forward list followed by `backward_extras`.
pub fn track_sequence(frames: &[f64], raws: &[Vec<Emitter>], rig: &Rig, mut table: Option<&mut FieldTable>) -> Result<Vec<Vec<TrackedEmitter>>, TrackError> {
    let n = frames.len();
    let mut forward = Vec::with_capacity(n);
    let mut state = TrackState::default();
    for k in 0..n {
        let dt = if k == 0 { 1.0 } else { frames[k] - frames[k - 1] };
        state = track_emitters(&state, raws[k].clone(), rig, dt, table.as_deref_mut())?;
        forward.push(state.emitters.clone());
    }
    if !rig.sources.track.backward {
        return Ok(forward);
    }
    let mut out = vec![Vec::new(); n];
    let mut state = TrackState::default();
    for k in (0..n).rev() {
        let dt = if k == n - 1 { 1.0 } else { frames[k + 1] - frames[k] };
        state = track_emitters(&state, raws[k].clone(), rig, dt, table.as_deref_mut())?;
        let mut list = forward[k].clone();
        list.extend(backward_extras(&forward[k], &state.emitters, rig));
        out[k] = list;
    }
    Ok(out)
}

fn one() -> f64 {
    1.0
}

fn is_one(x: &f64) -> bool {
    *x == 1.0
}

/// The tracked emitters of one frame, carried to the next call of `track_emitters`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackState {
    pub emitters: Vec<TrackedEmitter>,
    /// The id the next new track gets; ids of dropped tracks are not reused.
    pub next_track_id: u64,
    /// The angular velocity most tracks shared this step, or None (`sharedMotion`, for diagnostics only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_velocity: Option<[f64; 3]>,
}

/// Errors of `track_emitters`.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackError {
    /// `dt` must be a finite number of frames greater than zero.
    InvalidDt,
    /// `sources.track.enabled` is set but no field table was given to carry emitters against.
    MissingTable,
    Paraxial(ParaxialError),
    Trace(TraceError),
}

impl std::fmt::Display for TrackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrackError::InvalidDt => f.write_str("track_emitters: dt must be a number of frames > 0"),
            TrackError::MissingTable => f.write_str("track_emitters: sources.track.enabled requires a field table"),
            TrackError::Paraxial(e) => write!(f, "{e}"),
            TrackError::Trace(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for TrackError {}

impl From<ParaxialError> for TrackError {
    fn from(e: ParaxialError) -> Self {
        TrackError::Paraxial(e)
    }
}

impl From<TraceError> for TrackError {
    fn from(e: TraceError) -> Self {
        TrackError::Trace(e)
    }
}

/// Paths the renderer draws for a rig, as indices into `rig_paths(rig).0`: the direct path when `render.primary` is set, and each ghost not disabled by an override when `render.ghosts` is set (`drawnPathIndices`).
pub fn drawn_path_indices(rig: &Rig) -> Vec<usize> {
    let (_, ids) = rig_paths(rig);
    ids.iter()
        .enumerate()
        .filter_map(|(i, id)| match id {
            None => rig.render.primary.then_some(i),
            Some(gid) => {
                let enabled = rig.render.ghosts && rig.ghosts.overrides.get(gid).and_then(|o| o.enabled) != Some(false);
                enabled.then_some(i)
            }
        })
        .collect()
}

// Whether the image of an emitter, a disk of its angular radius around its direction at the image scale efl_x across and efl down, lies entirely on the frame.
fn inside_frame(dir: [f64; 3], angular_radius: f64, rig: &Rig, efl: f64, efl_x: f64) -> bool {
    let p = field_position(&dir, rig, efl, efl_x);
    let Some(sensor) = p.sensor else { return false };
    let t = angular_radius.min(0.49 * std::f64::consts::PI).tan();
    sensor[0].abs() + efl_x * t <= 0.5 * rig.sensor.width && sensor[1].abs() + efl * t <= 0.5 * rig.sensor.height
}

/// Minimum cost assignment of an n by n cost matrix (rows of arrays), by the Hungarian method with potentials (Kuhn 1955, Munkres 1957), O(n^3) (`assign`).
/// Returns, per row, the assigned column.
/// Rows are processed in order and columns scanned in order with a strict comparison, so among assignments of equal total cost the result depends only on the order of rows and columns.
pub fn assign(cost: &[Vec<f64>]) -> Vec<usize> {
    let n = cost.len();
    let mut u = vec![0.0f64; n + 1];
    let mut v = vec![0.0f64; n + 1];
    let mut p = vec![0usize; n + 1];
    let mut way = vec![0usize; n + 1];
    for i in 1..=n {
        p[0] = i;
        let mut j0 = 0usize;
        let mut minv = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[j0] = true;
            let i0 = p[j0];
            let mut delta = f64::INFINITY;
            let mut j1 = 0usize;
            for j in 1..=n {
                if used[j] {
                    continue;
                }
                let cur = cost[i0 - 1][j - 1] - u[i0] - v[j];
                if cur < minv[j] {
                    minv[j] = cur;
                    way[j] = j0;
                }
                if minv[j] < delta {
                    delta = minv[j];
                    j1 = j;
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[p[j]] += delta;
                    v[j] -= delta;
                } else {
                    minv[j] -= delta;
                }
            }
            j0 = j1;
            if p[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            p[j0] = p[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }
    let mut row_to_col = vec![0usize; n];
    for j in 1..=n {
        row_to_col[p[j] - 1] = j - 1;
    }
    row_to_col
}

/// Matches predicted track directions to detected directions (`matchDirections`).
/// A pair is feasible when the angle between them is at most `gate` radians.
/// The matching minimizes the sum of matched angles plus `gate` for every track and every detection left unmatched,
/// so a feasible pair is always preferred to leaving both unmatched.
/// Tracks and detections are split into groups connected by feasible pairs, and each group is solved with `assign` on a matrix padded with one unmatched slot per track and per detection.
/// Within a group rows follow the track order and columns the detection order.
/// Returns, per track, the matched detection index or -1.
pub fn match_directions(predicted: &[[f64; 3]], detected: &[[f64; 3]], gate: f64) -> Vec<i64> {
    let nt = predicted.len();
    let nd = detected.len();
    let mut out = vec![-1i64; nt];
    let mut feasible: Vec<Vec<(usize, f64)>> = Vec::with_capacity(nt);
    for p in predicted {
        let mut row = vec![];
        for (j, d) in detected.iter().enumerate() {
            let a = angle_between(*p, *d);
            if a <= gate {
                row.push((j, a));
            }
        }
        feasible.push(row);
    }
    // Connected groups of the bipartite feasibility graph, found by a breadth first search from each track in order.
    let mut track_group = vec![-1i64; nt];
    let mut det_group = vec![-1i64; nd];
    let mut by_det: Vec<Vec<usize>> = vec![vec![]; nd];
    for (i, row) in feasible.iter().enumerate() {
        for &(j, _) in row {
            by_det[j].push(i);
        }
    }
    let mut groups = 0i64;
    for start in 0..nt {
        if track_group[start] >= 0 || feasible[start].is_empty() {
            continue;
        }
        let g = groups;
        groups += 1;
        let mut rows = vec![];
        let mut cols = vec![];
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(start);
        track_group[start] = g;
        while let Some(i) = queue.pop_front() {
            rows.push(i);
            for &(j, _) in &feasible[i] {
                if det_group[j] >= 0 {
                    continue;
                }
                det_group[j] = g;
                cols.push(j);
                for &k in &by_det[j] {
                    if track_group[k] < 0 {
                        track_group[k] = g;
                        queue.push_back(k);
                    }
                }
            }
        }
        rows.sort_unstable();
        cols.sort_unstable();
        if rows.len() == 1 && cols.len() == 1 {
            out[rows[0]] = cols[0] as i64;
            continue;
        }
        let nr = rows.len();
        let nc = cols.len();
        let n = nr + nc;
        let col_index: std::collections::HashMap<usize, usize> = cols.iter().enumerate().map(|(k, &j)| (j, k)).collect();
        let mut cost = vec![vec![INFEASIBLE; n]; n];
        for (a, &i) in rows.iter().enumerate() {
            for &(j, angle) in &feasible[i] {
                cost[a][col_index[&j]] = angle;
            }
            cost[a][nc + a] = gate;
        }
        for b in 0..nc {
            cost[nr + b][b] = gate;
            for k in 0..nr {
                cost[nr + b][nc + k] = 0.0;
            }
        }
        let result = assign(&cost);
        for (a, &row) in rows.iter().enumerate() {
            let k = result[a];
            if k < nc && cost[a][k] < INFEASIBLE {
                out[row] = cols[k] as i64;
            }
        }
    }
    out
}

/// Smallest number of directions that agree on a shared motion before it is used.
pub const SHARED_MOTION_MIN: usize = 2;

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    let m = values.len() / 2;
    if values.len() % 2 == 1 {
        values[m]
    } else {
        0.5 * (values[m - 1] + values[m])
    }
}

/// The angular velocity most tracks share, in radians per frame as a rotation vector, or None (`sharedMotion`).
/// With at least `SHARED_MOTION_MIN` tracks that have a velocity, it is the componentwise median of their step velocities.
/// Otherwise each previous direction is paired with its nearest detection within `search` radians, and the componentwise median of those rotations is taken; it is kept only when it brings at least `SHARED_MOTION_MIN` of those directions, and at least half of them, within `gate` of a detection.
pub fn shared_motion(prev: &[TrackedEmitter], step_velocity: &[Option<[f64; 3]>], detected: &[[f64; 3]], search: f64, gate: f64, dt: f64) -> Option<[f64; 3]> {
    let own: Vec<[f64; 3]> = step_velocity.iter().filter_map(|w| *w).collect();
    if own.len() >= SHARED_MOTION_MIN {
        return Some([0usize, 1, 2].map(|c| {
            let mut vals: Vec<f64> = own.iter().map(|w| w[c]).collect();
            median(&mut vals)
        }));
    }
    if detected.is_empty() {
        return None;
    }
    let dirs: Vec<[f64; 3]> = prev.iter().map(|e| unit(e.emitter.dir)).collect();
    let mut pairs: Vec<[f64; 3]> = vec![];
    for &d in &dirs {
        let mut best: i64 = -1;
        let mut best_angle = search;
        for (j, &q) in detected.iter().enumerate() {
            let a = angle_between(d, q);
            if a <= best_angle {
                best_angle = a;
                best = j as i64;
            }
        }
        if best >= 0 {
            pairs.push(angular_velocity(d, detected[best as usize], dt));
        }
    }
    if pairs.len() < SHARED_MOTION_MIN {
        return None;
    }
    let w: [f64; 3] = [0usize, 1, 2].map(|c| {
        let mut vals: Vec<f64> = pairs.iter().map(|p| p[c]).collect();
        median(&mut vals)
    });
    let mut agree = 0usize;
    for &d in &dirs {
        let p = rotate(d, scaled(w, dt));
        if detected.iter().any(|&q| angle_between(p, q) <= gate) {
            agree += 1;
        }
    }
    if agree >= SHARED_MOTION_MIN && agree * 2 >= pairs.len() {
        Some(w)
    } else {
        None
    }
}

// The carried form of a previous track at its predicted direction, or None when it is dropped (`carry` in the JavaScript).
#[allow(clippy::too_many_arguments)]
fn carry(
    e: &TrackedEmitter,
    predicted_dir: [f64; 3],
    step_velocity: Option<[f64; 3]>,
    dt: f64,
    track: &Track,
    rig: &Rig,
    efl: f64,
    efl_x: f64,
    table: Option<&mut FieldTable>,
    iris_radius: f64,
    path_indices: &[usize],
    sensor: [f64; 2],
) -> Result<Option<TrackedEmitter>, TrackError> {
    let carried_frames = (if e.carried { e.carried_frames } else { 0.0 }) + dt;
    if carried_frames > track.max_carry_frames as f64 {
        return Ok(None);
    }
    // Without a table the field cutoff is not applied here (track_emitters_without_cutoff).
    if let Some(table) = table {
        let reach = field_reach(
            table,
            &predicted_dir,
            &ReachOptions { iris_radius: Some(iris_radius), sensor: Some(sensor), margin_mm: 0.0, path_indices: Some(path_indices.to_vec()) },
        )?;
        if !reach.on_sensor {
            return Ok(None);
        }
    }
    let mut emitter = e.emitter.clone();
    // The center of a component touching the plate edge is an estimate, so a carried emitter keeps the track's own pixel measurement out of the result: pixel and pixelCount no longer mean anything once it is off the plate.
    emitter.pixel = None;
    emitter.pixel_count = None;
    // The radiance and size it is carried at: those it was carried at before, else its track's last whole detection, else its last detection; the fade scales the radiance returned, never this base, so it does not compound.
    let base = match (e.carried, e.carry_base, e.whole) {
        (true, Some(b), _) => b,
        (_, _, Some(w)) => w,
        _ => whole_of(&e.emitter),
    };
    let fade = carry_fade(carried_frames, track);
    emitter.radiance = [base.radiance[0] * fade, base.radiance[1] * fade, base.radiance[2] * fade];
    emitter.angular_radius = base.angular_radius;
    emitter.dir = predicted_dir;
    emitter.in_frame = Some(field_position(&predicted_dir, rig, efl, efl_x).in_frame);
    emitter.edge = Some(false);
    emitter.hidden_fraction = Some(1.0);
    Ok(Some(TrackedEmitter {
        emitter,
        track_id: e.track_id,
        velocity: step_velocity,
        carried: true,
        carried_frames,
        whole: e.whole,
        carry_base: Some(base),
        carry_fade: fade,
        carried_backward: false,
    }))
}

/// Advances the tracked emitters of the previous frame to the current frame (`trackEmitters`).
/// `previous` is the state this function returned for the previous frame, or `TrackState::default()` to start;
/// `current` is the list of emitters extracted for the current frame.
/// `dt` is the number of frames from the previous frame to the current one, > 0.
/// `table`, a field table of `cutoff` for the rig's lens and sensor, is required when `sources.track.enabled` is set, since carrying needs `field_reach` to know when a source's light no longer lands on the sensor.
/// Returns the tracked emitters of the current frame: the current emitters in their order, each with a track id and velocity, followed by the carried emitters of tracks not matched this frame.
/// Matching (`sources.track.matchRadiusDeg`): each previous track predicts its direction by rotating it by velocity times `dt`, and predictions are matched to current directions by `match_directions`.
/// A matched emitter keeps the track's id, and its velocity is the rotation from the track's previous direction to its current one over `dt`.
/// An emitter whose component touches the plate edge keeps the track's velocity instead when the track has one, since its center is an estimate.
/// Every tracked emitter carries `whole`, the radiance and angular radius of its track's last detection that did not touch the plate edge, or None when there is none yet.
/// An unmatched current emitter starts a new track.
/// Carrying (`sources.track.enabled`): an unmatched track with a velocity is carried when its predicted image disk is not entirely on the frame.
/// Merging: when an unmatched track's prediction lies within the match radius of a current emitter matched to another track, and both tracks have a velocity, the two sources overlap on the plate; both tracks are carried at their predictions and the merged emitter is not returned.
/// A carried emitter keeps its radiance and angular radius (from `whole` when its track has one) and its distance, moves to its predicted direction, and has `carried` true and `carried_frames` counting the frames since it was last seen.
/// Its velocity is multiplied by `(1 - damping)` per frame before each step.
/// A carried emitter is dropped when `field_reach` finds no surviving ray of a drawn path landing on the sensor at its predicted direction, or when `carried_frames` would exceed `maxCarryFrames`.
/// A carried emitter that is matched again continues its track with `carried` false and `carried_frames` 0.
pub fn track_emitters(previous: &TrackState, current: Vec<Emitter>, rig: &Rig, dt: f64, table: Option<&mut FieldTable>) -> Result<TrackState, TrackError> {
    track_inner(previous, current, rig, dt, table, true)
}

/// As `track_emitters` without the field cutoff (`options.cutoff` false of trackEmitters): a carried emitter is kept regardless of the lens, bounded only by `maxCarryFrames`, and no field table is read.
pub fn track_emitters_without_cutoff(previous: &TrackState, current: Vec<Emitter>, rig: &Rig, dt: f64) -> Result<TrackState, TrackError> {
    track_inner(previous, current, rig, dt, None, false)
}

fn track_inner(
    previous: &TrackState,
    current: Vec<Emitter>,
    rig: &Rig,
    dt: f64,
    table: Option<&mut FieldTable>,
    cutoff: bool,
) -> Result<TrackState, TrackError> {
    if !(dt > 0.0 && dt.is_finite()) {
        return Err(TrackError::InvalidDt);
    }
    let track = &rig.sources.track;
    let gate = track.match_radius_deg.to_radians();
    let prev = &previous.emitters;
    let cur = current;

    let mut next_track_id = previous.next_track_id;
    for e in prev {
        next_track_id = next_track_id.max(e.track_id + 1);
    }

    let keep = (1.0 - track.damping).powf(dt);
    // Velocity a track moves with over this step: damped when it is already carried, as measured when it was seen in the previous frame.
    let step_velocity: Vec<Option<[f64; 3]>> = prev.iter().map(|e| e.velocity.map(|v| if e.carried { scaled(v, keep) } else { v })).collect();
    let detected: Vec<[f64; 3]> = cur.iter().map(|e| unit(e.dir)).collect();

    // A track without a velocity of its own moves with the shared camera motion, so a fast pan matches at the normal match radius.
    let shared = if track.camera_motion { shared_motion(prev, &step_velocity, &detected, track.motion_search_deg.to_radians(), gate, dt) } else { None };

    let predicted: Vec<[f64; 3]> = (0..prev.len())
        .map(|i| {
            let w = step_velocity[i].or(shared);
            match w {
                Some(w) => rotate(unit(prev[i].emitter.dir), scaled(w, dt)),
                None => unit(prev[i].emitter.dir),
            }
        })
        .collect();

    let matched = match_directions(&predicted, &detected, gate);
    let mut owner = vec![-1i64; cur.len()];
    for (i, &j) in matched.iter().enumerate() {
        if j >= 0 {
            owner[j as usize] = i as i64;
        }
    }

    // Merges: an unmatched track with a velocity whose prediction lies within the match radius of a current emitter matched to another track with a velocity.
    // The two sources overlap on the plate, so the merged component measures neither; both tracks are carried at their predictions instead.
    let mut merged_with = vec![-1i64; prev.len()];
    let mut merged = vec![false; cur.len()];
    if track.enabled {
        for i in 0..prev.len() {
            if matched[i] >= 0 || step_velocity[i].is_none() {
                continue;
            }
            let mut best: i64 = -1;
            let mut best_angle = gate;
            for (j, &d) in detected.iter().enumerate() {
                let own = owner[j];
                if own < 0 || step_velocity[own as usize].is_none() {
                    continue;
                }
                let a = angle_between(predicted[i], d);
                if a <= best_angle {
                    best_angle = a;
                    best = j as i64;
                }
            }
            if best >= 0 {
                merged_with[i] = best;
                merged[best as usize] = true;
            }
        }
    }

    // Carrying needs the lens: the image scale (sensor::image_scale) for the frame test and the field table for field_reach.
    struct CarryCtx<'t> {
        efl: f64,
        efl_x: f64,
        iris_radius: f64,
        path_indices: Vec<usize>,
        sensor: [f64; 2],
        table: Option<&'t mut FieldTable>,
    }
    let mut carry_ctx: Option<CarryCtx> = if track.enabled {
        let scale = image_scale(rig, Some(rig.sources.assumed_distance_mm))?;
        let table = if cutoff { Some(table.ok_or(TrackError::MissingTable)?) } else { None };
        let iris_radius = table.as_ref().map_or(1.0, |t| t.ctx.iris_radius);
        Some(CarryCtx {
            efl: scale[1].abs(),
            efl_x: scale[0].abs(),
            iris_radius,
            path_indices: drawn_path_indices(rig),
            sensor: [rig.sensor.width, rig.sensor.height],
            table,
        })
    } else {
        None
    };

    let mut out: Vec<TrackedEmitter> = Vec::with_capacity(cur.len());
    for (j, e) in cur.into_iter().enumerate() {
        let i = owner[j];
        if i < 0 {
            let whole = if e.edge.unwrap_or(false) { None } else { Some(whole_of(&e)) };
            out.push(TrackedEmitter {
                emitter: e,
                track_id: next_track_id,
                velocity: None,
                carried: false,
                carried_frames: 0.0,
                whole,
                carry_base: None,
                carry_fade: 1.0,
                carried_backward: false,
            });
            next_track_id += 1;
            continue;
        }
        let i = i as usize;
        let coasted = if merged[j] {
            let ctx = carry_ctx.as_mut().expect("merging is only set when sources.track.enabled");
            carry(
                &prev[i],
                predicted[i],
                step_velocity[i],
                dt,
                track,
                rig,
                ctx.efl,
                ctx.efl_x,
                ctx.table.as_deref_mut(),
                ctx.iris_radius,
                &ctx.path_indices,
                ctx.sensor,
            )?
        } else {
            None
        };
        if let Some(c) = coasted {
            out.push(c);
            continue;
        }
        // The center of a component touching the plate edge is an estimate, so it does not replace a velocity already measured.
        let edge = e.edge.unwrap_or(false);
        let velocity = if edge && step_velocity[i].is_some() { step_velocity[i] } else { Some(angular_velocity(unit(prev[i].emitter.dir), detected[j], dt)) };
        // Its radiance and angular size likewise come from the track's last whole detection when there is one.
        let whole = if edge { prev[i].whole } else { Some(whole_of(&e)) };
        let mut emitter = e;
        if edge {
            if let Some(w) = whole {
                emitter.radiance = w.radiance;
                emitter.angular_radius = w.angular_radius;
            }
        }
        out.push(TrackedEmitter {
            emitter,
            track_id: prev[i].track_id,
            velocity,
            carried: false,
            carried_frames: 0.0,
            whole,
            carry_base: None,
            carry_fade: 1.0,
            carried_backward: false,
        });
    }

    if let Some(ctx) = carry_ctx.as_mut() {
        for i in 0..prev.len() {
            if matched[i] >= 0 || step_velocity[i].is_none() {
                continue;
            }
            if merged_with[i] < 0 && inside_frame(predicted[i], prev[i].emitter.angular_radius, rig, ctx.efl, ctx.efl_x) {
                continue;
            }
            if let Some(c) = carry(
                &prev[i],
                predicted[i],
                step_velocity[i],
                dt,
                track,
                rig,
                ctx.efl,
                ctx.efl_x,
                ctx.table.as_deref_mut(),
                ctx.iris_radius,
                &ctx.path_indices,
                ctx.sensor,
            )? {
                out.push(c);
            }
        }
    }

    Ok(TrackState { emitters: out, next_track_id, shared_velocity: shared })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: f64 = std::f64::consts::PI / 180.0;

    fn unit_dir(v: [f64; 3]) -> [f64; 3] {
        unit(v)
    }

    fn dir_xy(x_deg: f64, y_deg: f64) -> [f64; 3] {
        unit_dir([(x_deg * DEG).tan(), (y_deg * DEG).tan(), -1.0])
    }

    #[test]
    fn match_directions_minimizes_total_angle_rather_than_matching_greedily() {
        // Track 0 is nearest to detection 0, but giving it detection 1 lets track 1 match too.
        let p = [dir_xy(0.0, 0.0), dir_xy(0.9, 0.0)];
        let d = [dir_xy(0.5, 0.0), dir_xy(-0.4, 0.0)];
        assert_eq!(match_directions(&p, &d, 1.0 * DEG), vec![1, 0]);
        // Outside the gate nothing matches.
        assert_eq!(match_directions(&[dir_xy(0.0, 0.0)], &[dir_xy(2.0, 0.0)], 1.0 * DEG), vec![-1]);
    }

    #[test]
    fn angle_between_and_rotate_are_inverse_to_angular_velocity() {
        let a = dir_xy(0.0, 0.0);
        let b = dir_xy(3.0, 0.0);
        let w = angular_velocity(a, b, 1.0);
        let back = rotate(a, w);
        assert!(angle_between(back, b) < 1e-12);
    }

    #[test]
    fn rejects_a_non_positive_dt() {
        let rig = Rig::from_json(include_str!("../../../lenses/dgauss.50mm.json")).unwrap();
        let err = track_emitters(&TrackState::default(), vec![], &rig, 0.0, None).unwrap_err();
        assert_eq!(err, TrackError::InvalidDt);
    }
}
