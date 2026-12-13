//! Animated rig values: the `animation` section of a rig document, evaluated at a frame into the document before it is normalized (docs/schema/animation.md).
//!
//! A channel names one numeric field of the rig by its path and gives its value per frame from its own keys or from a named input of the host.
//! The values are written into the document, and the document is normalized as any other, so a prescription that moves with a value (lens.zoom, lens.focus, sensor.z "auto", the iris) is solved from it at every frame it changes.

use serde_json::{Map, Value};

/// How a key's value reaches the next key's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    /// The key's value until the next key.
    Hold,
    /// A straight line to the next key.
    Linear,
    /// A cubic Hermite segment with Catmull-Rom tangents over the keys' frames, flat at the first and the last key.
    Smooth,
}

/// One key of a channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub frame: f64,
    pub value: f64,
    pub interpolation: Interpolation,
}

/// Where a channel's value comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The channel's own keys, in frame order.
    Keys(Vec<Key>),
    /// The host's input of this name, times `scale` plus `offset`.
    Input { name: String, scale: f64, offset: f64 },
}

/// One channel of the animation section.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// The field's path in the rig document, such as "sensor.focusDistanceMm" or "lens.surfaces[3].thickness".
    pub path: String,
    pub enabled: bool,
    pub source: Source,
    /// True for a channel of lens.zoom.position whose value is a focal length in mm: the field takes the zoom position at which the lens has that effective focal length.
    pub focal_length: bool,
}

/// The steps of a path: field names and array indices.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Field(String),
    Index(usize),
}

// The steps of a path such as "lens.surfaces[3].thickness", or None for a path that is not one.
fn steps(path: &str) -> Option<Vec<Step>> {
    let mut out = vec![];
    for part in path.split('.') {
        let (name, mut rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if name.is_empty() {
            return None;
        }
        out.push(Step::Field(name.to_string()));
        while !rest.is_empty() {
            let end = rest.find(']')?;
            out.push(Step::Index(rest.get(1..end)?.parse().ok()?));
            rest = &rest[end + 1..];
            if !(rest.is_empty() || rest.starts_with('[')) {
                return None;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

// The channels of a rig document, or the first fault of its animation section.
// A document without the section has no channels.
pub fn channels(doc: &Value) -> Result<Vec<Channel>, String> {
    let Some(section) = doc.get("animation") else { return Ok(vec![]) };
    if section.is_null() {
        return Ok(vec![]);
    }
    let list = match section.get("channels") {
        Some(Value::Array(list)) if section.is_object() => list,
        None if section.is_object() => return Ok(vec![]),
        _ => return Err("animation: needs channels (an array)".into()),
    };
    let mut out: Vec<Channel> = vec![];
    for (k, c) in list.iter().enumerate() {
        let at = format!("animation.channels[{k}]");
        let path = c.get("path").and_then(Value::as_str).filter(|p| steps(p).is_some()).ok_or(format!("{at}: needs path (a field of the rig, such as \"sensor.focusDistanceMm\")"))?;
        if path == "animation" || path.starts_with("animation.") || path == "lensed" {
            return Err(format!("{at}: path names a field that does not animate"));
        }
        if out.iter().any(|o| o.path == path) {
            return Err(format!("{at}: path {path} has a channel already"));
        }
        let enabled = match c.get("enabled") {
            None => true,
            Some(Value::Bool(b)) => *b,
            _ => return Err(format!("{at}: enabled must be a boolean")),
        };
        let number = |name: &str, default: f64| match c.get(name) {
            None => Ok(default),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or(format!("{at}: {name} must be a number")),
        };
        let source = match c.get("source").and_then(Value::as_str) {
            Some("keys") => {
                let Some(Value::Array(keys)) = c.get("keys") else { return Err(format!("{at}: needs keys (an array)")) };
                let mut list = vec![];
                for (i, key) in keys.iter().enumerate() {
                    let fault = || format!("{at}.keys[{i}]: needs frame and value (numbers) and interpolation (\"hold\", \"linear\", or \"smooth\")");
                    let frame = key.get("frame").and_then(Value::as_f64).filter(|x| x.is_finite()).ok_or_else(fault)?;
                    let value = key.get("value").and_then(Value::as_f64).filter(|x| x.is_finite()).ok_or_else(fault)?;
                    let interpolation = match key.get("interpolation").map(|v| v.as_str()) {
                        None | Some(Some("linear")) => Interpolation::Linear,
                        Some(Some("hold")) => Interpolation::Hold,
                        Some(Some("smooth")) => Interpolation::Smooth,
                        _ => return Err(fault()),
                    };
                    if list.last().is_some_and(|last: &Key| frame <= last.frame) {
                        return Err(format!("{at}.keys[{i}]: frames must rise from key to key"));
                    }
                    list.push(Key { frame, value, interpolation });
                }
                Source::Keys(list)
            }
            Some("input") => {
                let name = c.get("input").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or(format!("{at}: needs input (the name of a host input)"))?;
                Source::Input { name: name.to_string(), scale: number("scale", 1.0)?, offset: number("offset", 0.0)? }
            }
            _ => return Err(format!("{at}: source must be \"keys\" or \"input\"")),
        };
        let focal_length = match c.get("solve") {
            None => false,
            Some(Value::String(s)) if s == "focalLength" && path == "lens.zoom.position" => true,
            _ => return Err(format!("{at}: solve must be \"focalLength\", on the path lens.zoom.position")),
        };
        out.push(Channel { path: path.to_string(), enabled, source, focal_length });
    }
    Ok(out)
}

/// The value of a list of keys at a frame, or None for no keys: the first key's value before it and the last key's after it.
pub fn key_value(keys: &[Key], frame: f64) -> Option<f64> {
    let (first, last) = (keys.first()?, keys.last()?);
    if frame <= first.frame {
        return Some(first.value);
    }
    if frame >= last.frame {
        return Some(last.value);
    }
    let i = keys.partition_point(|k| k.frame <= frame) - 1;
    let (a, b) = (keys[i], keys[i + 1]);
    let span = b.frame - a.frame;
    let t = (frame - a.frame) / span;
    Some(match a.interpolation {
        Interpolation::Hold => a.value,
        Interpolation::Linear => a.value + (b.value - a.value) * t,
        Interpolation::Smooth => {
            // The tangent at a key is the slope between its neighbors, and 0 at the first and the last key.
            let slope = |k: usize| if k == 0 || k + 1 == keys.len() { 0.0 } else { (keys[k + 1].value - keys[k - 1].value) / (keys[k + 1].frame - keys[k - 1].frame) };
            let (m0, m1) = (slope(i) * span, slope(i + 1) * span);
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * a.value + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * b.value + (t3 - t2) * m1
        }
    })
}

/// The path and value of every enabled channel that has a value at `frame`, in channel order.
/// A keys channel without keys and an input channel whose input the host does not give have none, and leave the field as the document has it.
pub fn values_at(doc: &Value, frame: f64, inputs: &Map<String, Value>) -> Result<Vec<(String, f64)>, String> {
    let mut out = vec![];
    let mut solves = vec![];
    for c in channels(doc)?.into_iter().filter(|c| c.enabled) {
        let value = match &c.source {
            Source::Keys(keys) => key_value(keys, frame),
            Source::Input { name, scale, offset } => inputs.get(name).and_then(Value::as_f64).filter(|x| x.is_finite()).map(|x| x * scale + offset),
        };
        if let Some(v) = value {
            if c.focal_length {
                solves.push((out.len(), c.path, v));
            } else {
                out.push((c.path, v));
            }
        }
    }
    // A focal length solve sees the lens with the frame's other values in place, so a lens that changes its focal length as it focuses meets the focal length at the frame's focus.
    if !solves.is_empty() {
        let mut posed = doc.clone();
        write_values(&mut posed, &out)?;
        for (at, path, focal) in solves.into_iter().rev() {
            out.insert(at, (path, zoom_for_focal_length(&posed, focal)?));
        }
    }
    Ok(out)
}

/// Most steps of the search for the zoom position that gives a focal length.
const ZOOM_STEPS: usize = 60;

/// Distance in mm from the asked focal length within which the search stops.
const ZOOM_TOLERANCE_MM: f64 = 1e-9;

/// Width of the bracket of zoom positions within which the search stops.
const ZOOM_BRACKET: f64 = 1e-12;

thread_local! {
    /// The zoom positions solved last, by the document's text and the focal length, the latest last.
    static SOLVED: std::cell::RefCell<Vec<(u64, u64, f64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Zoom positions kept.
const SOLVED_KEPT: usize = 64;

/// The zoom position of a document's lens at which its effective focal length at 550 nm is `focal_mm`, from the prescription as lens.zoom moves it, by false position over [0, 1] with the Illinois step (Dowell and Jarratt, "A modified regula falsi method for computing the root of an equation", BIT 11, 1971); a focal length beyond the range's ends gives the nearer end.
pub fn zoom_for_focal_length(doc: &Value, focal_mm: f64) -> Result<f64, String> {
    use std::hash::{Hash, Hasher};
    let mut base = doc.clone();
    if let Some(m) = base.as_object_mut() {
        m.remove("animation");
    }
    let text = base.to_string();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = (h.finish(), focal_mm.to_bits());
    if let Some(p) = SOLVED.with(|s| s.borrow().iter().find(|e| (e.0, e.1) == key).map(|e| e.2)) {
        return Ok(p);
    }
    if base.pointer("/lens/zoom").is_none() {
        return Err("animation: solve focalLength needs a lens with lens.zoom".into());
    }
    // The document is migrated, filled, and checked once; each step moves the groups and lays out the lens, the part of normalization the focal length depends on.
    // The sensor stack plates normalization adds behind the lens are flat and have no power, and are left out.
    // Each step starts the searches for the compensator's shift and the focus travel from the ones the step before solved, as a normalization starts from the document's own.
    let mut prepared = crate::rig::motion_base(&base).map_err(|e| e.to_string())?;
    let mut efl = |p: f64| -> Result<f64, String> {
        prepared["lens"]["zoom"]["position"] = serde_json::json!(p);
        let (lens, moved) = crate::rig::moved_lens(&prepared).map_err(|e| e.to_string())?;
        if let Some(shift) = moved.pointer("/zoom/shift") {
            prepared["lens"]["zoom"]["shift"] = shift.clone();
        }
        if let Some(travel) = moved.pointer("/focus/travel") {
            prepared["lens"]["focus"]["travel"] = travel.clone();
        }
        Ok(crate::sensor::paraxial_trace(&lens, crate::rig::AUTO_FOCUS_LAMBDA_NM).map_err(|e| e.to_string())?.efl.abs())
    };
    let (e0, e1) = (efl(0.0)?, efl(1.0)?);
    let rising = e1 >= e0;
    let p = if focal_mm <= e0.min(e1) {
        if rising { 0.0 } else { 1.0 }
    } else if focal_mm >= e0.max(e1) {
        if rising { 1.0 } else { 0.0 }
    } else {
        // The bracket [a, b] holds the root of g = efl - focal_mm, which changes sign across it; the end kept twice in a row has its value halved.
        let (mut a, mut b) = (0.0f64, 1.0f64);
        let (mut ga, mut gb) = (e0 - focal_mm, e1 - focal_mm);
        let mut side = 0;
        let mut x = 0.5;
        for _ in 0..ZOOM_STEPS {
            x = (a * gb - b * ga) / (gb - ga);
            if !(x > a && x < b) {
                x = 0.5 * (a + b);
            }
            let gx = efl(x)? - focal_mm;
            if gx.abs() <= ZOOM_TOLERANCE_MM {
                break;
            }
            if (gx < 0.0) == (ga < 0.0) {
                a = x;
                ga = gx;
                if side == -1 {
                    gb *= 0.5;
                }
                side = -1;
            } else {
                b = x;
                gb = gx;
                if side == 1 {
                    ga *= 0.5;
                }
                side = 1;
            }
            if b - a <= ZOOM_BRACKET {
                break;
            }
        }
        x
    };
    SOLVED.with(|s| {
        let mut s = s.borrow_mut();
        s.push((key.0, key.1, p));
        if s.len() > SOLVED_KEPT {
            s.remove(0);
        }
    });
    Ok(p)
}

/// The inputs a scene lights document's camera gives: focalLength in mm, focusDistance in mm (the camera's focus distance in stage units times the stage's millimeters per unit), and fNumber; a value the camera does not author, or authors as 0, is left out.
pub fn camera_inputs(scene: &crate::scene_lights::SceneLights, rig: &crate::rig::Rig) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some(c) = &scene.camera {
        if let Some(f) = c.focal_length_mm.filter(|v| *v > 0.0 && v.is_finite()) {
            m.insert("focalLength".into(), serde_json::json!(f));
        }
        if let Some(d) = c.focus_distance.filter(|v| *v > 0.0 && v.is_finite()) {
            m.insert("focusDistance".into(), serde_json::json!(d * crate::scene_lights::stage_unit_to_mm(scene, rig)));
        }
        if let Some(n) = c.f_number.filter(|v| *v > 0.0 && v.is_finite()) {
            m.insert("fNumber".into(), serde_json::json!(n));
        }
    }
    m
}

/// Writes each value at its path of the document, making the objects on the way that the document does not have.
/// A path through an array needs the array and the item.
pub fn write_values(doc: &mut Value, values: &[(String, f64)]) -> Result<(), String> {
    for (path, value) in values {
        let list = steps(path).ok_or(format!("animation: {path} is not a path"))?;
        let mut at = &mut *doc;
        for (k, step) in list.iter().enumerate() {
            let last = k + 1 == list.len();
            at = match step {
                Step::Field(name) => {
                    let Value::Object(m) = at else { return Err(format!("animation: {path} does not name a field of the rig")) };
                    let next = list.get(k + 1);
                    m.entry(name.clone()).or_insert_with(|| if last || matches!(next, Some(Step::Index(_))) { Value::Null } else { Value::Object(Map::new()) })
                }
                Step::Index(i) => {
                    let Value::Array(a) = at else { return Err(format!("animation: {path} does not name a field of the rig")) };
                    a.get_mut(*i).ok_or(format!("animation: {path} does not name a field of the rig"))?
                }
            };
            if last {
                if !(at.is_null() || at.is_number()) {
                    return Err(format!("animation: {path} is not a number"));
                }
                *at = serde_json::json!(value);
            }
        }
    }
    Ok(())
}

/// The rig document at a frame: `doc` with the value of every enabled channel written at its path.
pub fn document_at(doc: &Value, frame: f64, inputs: &Map<String, Value>) -> Result<Value, String> {
    let values = values_at(doc, frame, inputs)?;
    let mut out = doc.clone();
    write_values(&mut out, &values)?;
    Ok(out)
}

/// The names of the inputs the enabled channels of a document read, without repeats, in channel order.
pub fn input_names(doc: &Value) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for c in channels(doc)?.into_iter().filter(|c| c.enabled) {
        if let Source::Input { name, .. } = c.source {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    Ok(out)
}
