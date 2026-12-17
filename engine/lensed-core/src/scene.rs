//! Scene documents: a rig plus the session state around it, saved and loaded as one file (core/scene.js).
//! Scenes are handled as JSON values; an inline rig is normalized with the rig module.

use serde_json::{json, Value};

use crate::rig::{default_rig_value, normalize_rig_value, unknown_fields, validate_rig, written_by_warning, RigError, Shape, RIG_VERSION};
use crate::util::{as_str, get, is_bool, is_num, is_object, js_num, merge_defaults, num};

/// Scene schema version, shared with the rig document.
pub const SCENE_VERSION: i64 = RIG_VERSION;

/// Values of emitters.mode.
pub const EMITTER_MODES: &[&str] = &["manual", "extracted"];

/// The default manual emitter, a diffuse test source a few degrees off axis, inside the frame of a 135 mm lens on a Super 35 sensor.
pub fn default_manual_emitter() -> Value {
    json!({ "on": true, "xDeg": 4.5, "yDeg": 2.5, "intensity": 200000, "sizeDeg": 0.1 })
}

/// A complete scene with the default rig inline, no input, one default manual emitter, and view defaults.
pub fn default_scene() -> Value {
    json!({
        "lensed": SCENE_VERSION,
        "kind": "scene",
        "name": "",
        "rig": default_rig_value(),
        "inputs": null,
        // emitters.plate: whether sources extracted from the loaded plate, sequence, or stage are emitted; the manual source is added on top when it is on (core/scene.js).
        // emitters.enabled: false emits no source at all (the Sources switch).
        "emitters": { "mode": "manual", "manual": [default_manual_emitter()], "track": null, "plate": false, "enabled": true },
        "frame": null,
        "view": { "exposure": 0, "layers": null },
    })
}

fn is_rig_path(rig: Option<&Value>) -> bool {
    is_object(rig) && matches!(get(rig, "path"), Some(Value::String(_)))
}

fn fill_defaults(scene: &Value) -> Value {
    let mut base = default_scene();
    if let Value::Object(m) = &mut base {
        m.remove("rig");
        m.insert("name".into(), json!(""));
    }
    let mut out = merge_defaults(&base, Some(scene));
    let rig = match scene.get("rig") {
        Some(r) => r.clone(),
        None => default_rig_value(),
    };
    out["rig"] = rig;
    if let Some(Value::Array(manual)) = out.pointer_mut("/emitters/manual") {
        let d = default_manual_emitter();
        for m in manual.iter_mut() {
            *m = merge_defaults(&d, Some(m));
        }
    }
    out
}

fn check_manual_emitter(m: &Value, at: &str, errors: &mut Vec<String>) {
    if !is_object(Some(m)) {
        errors.push(format!("{at}: must be an object"));
        return;
    }
    let m = Some(m);
    if !is_bool(get(m, "on")) {
        errors.push(format!("{at}.on: must be a boolean"));
    }
    if !is_num(get(m, "xDeg")) {
        errors.push(format!("{at}.xDeg: must be a finite number of degrees"));
    }
    if !is_num(get(m, "yDeg")) {
        errors.push(format!("{at}.yDeg: must be a finite number of degrees"));
    }
    if !num(get(m, "intensity")).is_some_and(|x| x > 0.0) {
        errors.push(format!("{at}.intensity: must be a number > 0"));
    }
    if !num(get(m, "sizeDeg")).is_some_and(|x| x > 0.0) {
        errors.push(format!("{at}.sizeDeg: must be a number > 0"));
    }
    if let Some(v) = get(m, "spectrum") {
        if !v.as_str().is_some_and(|s| crate::spectra::SPECTRUM_PRESETS.contains(&s)) {
            errors.push(format!("{at}.spectrum: must be one of {}", crate::spectra::SPECTRUM_PRESETS.join(", ")));
        }
    }
}

fn int_of(v: Option<&Value>) -> Option<f64> {
    crate::util::int(v)
}

/// Values of inputs.depth.depthUnit.
pub const DEPTH_UNITS: &[&str] = &["mm", "cm", "m", "in", "ft"];

/// Values of inputs.depth.depthFrom: auto, the ids of DEPTH_CONVENTIONS in lensed_pack::plate, and custom.
pub const DEPTH_FROM: &[&str] = &["auto", "blender", "arnold", "karma", "redshift", "vray", "unreal", "nuke", "custom"];

// The layered plate of the depth of field stage (docs/SCENE.md, inputs.depth).
fn check_depth(d: &Value, errors: &mut Vec<String>) {
    let d = Some(d);
    if !is_object(d) {
        errors.push("inputs.depth: must be an object".into());
        return;
    }
    match get(d, "layers") {
        Some(Value::Array(a)) if (1..=3).contains(&a.len()) => {
            for (k, l) in a.iter().enumerate() {
                let l = Some(l);
                if !(is_object(l) && as_str(get(l, "path")).is_some_and(|s| !s.is_empty())) {
                    errors.push(format!("inputs.depth.layers[{k}].path: must be a nonempty string"));
                }
                for key in ["layer", "depthChannel"] {
                    if get(l, key).is_some_and(|v| !v.is_string() && !v.is_null()) {
                        errors.push(format!("inputs.depth.layers[{k}].{key}: must be a string or null"));
                    }
                }
                if get(l, "depth").is_some_and(|v| !v.is_null() && !v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0)) {
                    errors.push(format!("inputs.depth.layers[{k}].depth: must be a number > 0 or null"));
                }
            }
        }
        _ => errors.push("inputs.depth.layers: must be an array of 1 to 3 layers".into()),
    }
    let first = get(d, "first").filter(|v| !v.is_null());
    let last = get(d, "last").filter(|v| !v.is_null());
    if first.is_some_and(|v| int_of(Some(v)).is_none()) {
        errors.push("inputs.depth.first: must be an integer frame number or null".into());
    }
    if last.is_some_and(|v| int_of(Some(v)).is_none()) {
        errors.push("inputs.depth.last: must be an integer frame number or null".into());
    }
    if let (Some(f), Some(l)) = (int_of(first), int_of(last)) {
        if l < f {
            errors.push("inputs.depth.last: must be >= inputs.depth.first".into());
        }
    }
    if get(d, "depthUnit").is_some_and(|v| !as_str(Some(v)).is_some_and(|u| DEPTH_UNITS.contains(&u))) {
        errors.push(format!("inputs.depth.depthUnit: must be one of {}", DEPTH_UNITS.join(", ")));
    }
    if get(d, "depthInverse").is_some_and(|v| !v.is_boolean()) {
        errors.push("inputs.depth.depthInverse: must be a boolean".into());
    }
    if get(d, "colorspace").is_some_and(|v| !v.is_string()) {
        errors.push("inputs.depth.colorspace: must be a string".into());
    }
    if get(d, "depthFrom").is_some_and(|v| !as_str(Some(v)).is_some_and(|f| DEPTH_FROM.contains(&f))) {
        errors.push(format!("inputs.depth.depthFrom: must be one of {}", DEPTH_FROM.join(", ")));
    }
    for key in ["depthNormalized", "depthWhiteNear"] {
        if get(d, key).is_some_and(|v| !v.is_boolean()) {
            errors.push(format!("inputs.depth.{key}: must be a boolean"));
        }
    }
    for key in ["depthNear", "depthFar"] {
        if get(d, key).is_some_and(|v| !v.is_null() && !v.as_f64().is_some_and(|x| x.is_finite() && x >= 0.0)) {
            errors.push(format!("inputs.depth.{key}: must be a number >= 0 or null"));
        }
    }
}

// The page's reading settings of a plate or sequence (docs/SCENE.md): the channel preset, the position and color channels, and the camera to world matrix.
fn check_reading(p: Option<&Value>, at: &str, errors: &mut Vec<String>) {
    if get(p, "engine").is_some_and(|v| !v.is_string()) {
        errors.push(format!("{at}.engine: must be a string"));
    }
    for key in ["position", "color"] {
        let ok = |v: &Value| v.is_null() || v.as_array().is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_string));
        if get(p, key).is_some_and(|v| !ok(v)) {
            errors.push(format!("{at}.{key}: must be null or three channel names"));
        }
    }
    if get(p, "cameraToWorld").is_some_and(|v| !v.is_string()) {
        errors.push(format!("{at}.cameraToWorld: must be a string"));
    }
}

/// Values of view.display.
pub const VIEW_DISPLAYS: &[&str] = &["rolloff", "clip"];

// The file table of a saved scene (docs/SCENE.md, files): one entry per path field, with the absolute path and the path from the scene file's folder.
fn check_files(files: Option<&Value>, errors: &mut Vec<String>) {
    let Some(files) = files else { return };
    let Value::Array(a) = files else {
        errors.push("files: must be an array".into());
        return;
    };
    for (k, f) in a.iter().enumerate() {
        let f = Some(f);
        if !is_object(f) {
            errors.push(format!("files[{k}]: must be an object"));
            continue;
        }
        if !as_str(get(f, "field")).is_some_and(|s| s.starts_with('/')) {
            errors.push(format!("files[{k}].field: must be a JSON pointer starting with /"));
        }
        if !as_str(get(f, "path")).is_some_and(|s| !s.is_empty()) {
            errors.push(format!("files[{k}].path: must be a nonempty string"));
        }
        if get(f, "relative").is_some_and(|v| !v.is_null() && !v.is_string()) {
            errors.push(format!("files[{k}].relative: must be a string or null"));
        }
    }
}

fn check_inputs(inputs: Option<&Value>, errors: &mut Vec<String>) {
    let Some(inputs) = inputs else { return };
    if inputs.is_null() {
        return;
    }
    let Value::Object(m) = inputs else {
        errors.push("inputs: must be null or an object".into());
        return;
    };
    let has_plate = m.contains_key("plate");
    let has_sequence = m.contains_key("sequence");
    if let Some(d) = m.get("depth") {
        check_depth(d, errors);
        if has_plate && has_sequence {
            errors.push("inputs: must have at most one of plate or sequence".into());
        }
        if !has_plate && !has_sequence {
            return;
        }
    } else if has_plate == has_sequence {
        errors.push("inputs: must have exactly one of plate or sequence".into());
        return;
    }
    if has_plate {
        let p = m.get("plate");
        if !(is_object(p) && as_str(get(p, "path")).is_some_and(|s| !s.is_empty())) {
            errors.push("inputs.plate.path: must be a nonempty string".into());
        }
        if let Some(cs) = get(p, "colorspace") {
            if !cs.is_string() {
                errors.push("inputs.plate.colorspace: must be a string".into());
            }
        }
        if let Some(space) = get(p, "inputSpace") {
            if !space.is_string() {
                errors.push("inputs.plate.inputSpace: must be a string".into());
            }
        }
        check_reading(p, "inputs.plate", errors);
    } else {
        let s = m.get("sequence");
        if !(is_object(s) && as_str(get(s, "pattern")).is_some_and(|x| !x.is_empty())) {
            errors.push("inputs.sequence.pattern: must be a nonempty string".into());
        }
        let first = int_of(get(s, "first"));
        let last = int_of(get(s, "last"));
        if !is_object(s) || first.is_none() {
            errors.push("inputs.sequence.first: must be an integer frame number".into());
        }
        if !is_object(s) || last.is_none() {
            errors.push("inputs.sequence.last: must be an integer frame number".into());
        }
        if let (Some(f), Some(l)) = (first, last) {
            if l < f {
                errors.push("inputs.sequence.last: must be >= inputs.sequence.first".into());
            }
        }
        if let Some(cs) = get(s, "colorspace") {
            if !cs.is_string() {
                errors.push("inputs.sequence.colorspace: must be a string".into());
            }
        }
        if let Some(space) = get(s, "inputSpace") {
            if !space.is_string() {
                errors.push("inputs.sequence.inputSpace: must be a string".into());
            }
        }
        check_reading(s, "inputs.sequence", errors);
    }
}

fn check_scene(s: &Value) -> Vec<String> {
    let mut errors = vec![];
    let top = Some(s);
    match int_of(get(top, "lensed")) {
        None => errors.push("lensed: must be an integer schema version".into()),
        Some(v) if v > SCENE_VERSION as f64 => {
            errors.push(format!("lensed: schema version {} is newer than this build supports (up to {SCENE_VERSION})", js_num(v)))
        }
        Some(v) if v != SCENE_VERSION as f64 => errors.push(format!("lensed: must be {SCENE_VERSION}")),
        _ => {}
    }
    if as_str(get(top, "kind")) != Some("scene") {
        errors.push("kind: must be \"scene\"".into());
    }
    if !matches!(get(top, "name"), Some(Value::String(_))) {
        errors.push("name: must be a string".into());
    }
    let rig = get(top, "rig");
    if is_rig_path(rig) {
        if as_str(get(rig, "path")).is_some_and(str::is_empty) {
            errors.push("rig.path: must be a nonempty string".into());
        }
    } else if !is_object(rig) {
        errors.push("rig: must be an inline rig object or {path}".into());
    } else if let Some(r) = rig {
        for e in validate_rig(r).errors {
            errors.push(format!("rig.{e}"));
        }
    }
    check_inputs(get(top, "inputs"), &mut errors);
    let em = get(top, "emitters");
    if !is_object(em) {
        errors.push("emitters: must be an object".into());
    } else {
        if !as_str(get(em, "mode")).is_some_and(|m| EMITTER_MODES.contains(&m)) {
            errors.push(format!("emitters.mode: must be one of {}", EMITTER_MODES.join(", ")));
        }
        match get(em, "manual") {
            Some(Value::Array(a)) => {
                for (k, m) in a.iter().enumerate() {
                    check_manual_emitter(m, &format!("emitters.manual[{k}]"), &mut errors);
                }
            }
            _ => errors.push("emitters.manual: must be an array".into()),
        }
        let track = get(em, "track");
        if !matches!(track, Some(Value::Null)) && !is_object(track) {
            errors.push("emitters.track: must be null or an object".into());
        }
        if !matches!(get(em, "plate"), Some(Value::Bool(_))) {
            errors.push("emitters.plate: must be a boolean".into());
        }
        if !matches!(get(em, "enabled"), Some(Value::Bool(_))) {
            errors.push("emitters.enabled: must be a boolean".into());
        }
    }
    let frame = get(top, "frame");
    if !matches!(frame, Some(Value::Null)) && !is_num(frame) {
        errors.push("frame: must be null or a finite number".into());
    }
    let view = get(top, "view");
    if !is_object(view) {
        errors.push("view: must be an object".into());
    } else {
        if !is_num(get(view, "exposure")) {
            errors.push("view.exposure: must be a finite number of stops".into());
        }
        let layers = get(view, "layers");
        if !matches!(layers, Some(Value::Null)) && !is_object(layers) {
            errors.push("view.layers: must be null or an object".into());
        }
        if get(view, "display").is_some_and(|v| !as_str(Some(v)).is_some_and(|d| VIEW_DISPLAYS.contains(&d))) {
            errors.push(format!("view.display: must be one of {}", VIEW_DISPLAYS.join(", ")));
        }
        if get(view, "desqueeze").is_some_and(|v| !v.is_boolean()) {
            errors.push("view.desqueeze: must be a boolean".into());
        }
    }
    let output = get(top, "output");
    if output.is_some_and(|v| !v.is_null() && !v.is_object()) {
        errors.push("output: must be null or an object".into());
    }
    check_files(get(top, "files"), &mut errors);
    errors
}

// The shape of a scene document for the unknown field check (`sceneShape`).
// The rig is checked by validate_rig; meta, link, emitters.track, and view.layers are not inspected.
fn scene_shape() -> Shape {
    let mut shape = Shape::named(&["lensed", "kind", "name", "rig", "frame", "meta", "link", "output"]);
    let mut depth = Shape::named(&["first", "last", "depthUnit", "depthInverse", "colorspace", "depthFrom", "depthNormalized", "depthNear", "depthFar", "depthWhiteNear"]);
    depth.set("layers", Shape::Items(Box::new(Shape::named(&["path", "layer", "depthChannel", "depth"]))));
    shape.set(
        "inputs",
        Shape::Fields(vec![
            ("plate".into(), Shape::named(&["path", "colorspace", "inputSpace", "engine", "position", "color", "cameraToWorld"])),
            ("sequence".into(), Shape::named(&["pattern", "first", "last", "colorspace", "inputSpace", "engine", "position", "color", "cameraToWorld"])),
            ("depth".into(), depth),
        ]),
    );
    shape.set("files", Shape::Items(Box::new(Shape::named(&["field", "path", "relative"]))));
    let mut emitters = Shape::named(&["mode"]);
    emitters.set("manual", Shape::Items(Box::new(Shape::named(&["on", "xDeg", "yDeg", "intensity", "sizeDeg", "spectrum"]))));
    for key in ["track", "plate", "enabled"] {
        emitters.set(key, Shape::Any);
    }
    shape.set("emitters", emitters);
    shape.set("view", Shape::named(&["exposure", "layers", "display", "desqueeze"]));
    shape
}

// The warnings of a scene document: its own unknown fields and its recorded writer, then those of an inline rig prefixed with "rig." (`sceneWarnings`).
fn scene_warnings(scene: &Value) -> Vec<String> {
    let mut warnings = vec![];
    unknown_fields(scene, &scene_shape(), "", &mut warnings);
    if !warnings.is_empty() {
        warnings.extend(written_by_warning(scene));
    }
    let rig = scene.get("rig");
    if is_object(rig) && !is_rig_path(rig) {
        if let Some(r) = rig {
            warnings.extend(validate_rig(r).warnings.into_iter().map(|w| format!("rig.{w}")));
        }
    }
    warnings
}

/// Validates a scene document; an inline rig's errors and warnings are prefixed with "rig." (`validateScene`).
/// A field this build does not know is a warning, not an error.
pub fn validate_scene(scene: &Value) -> crate::rig::Validation {
    if !is_object(Some(scene)) {
        return crate::rig::Validation { ok: false, errors: vec!["scene: must be an object".into()], warnings: vec![] };
    }
    let errors = check_scene(&fill_defaults(scene));
    crate::rig::Validation { ok: errors.is_empty(), errors, warnings: scene_warnings(scene) }
}

/// A scene with defaults filled and an inline rig normalized; a rig given as {path} is left as is (`normalizeScene`).
pub fn normalize_scene(scene: &Value) -> Result<Value, RigError> {
    if !is_object(Some(scene)) {
        return Err(RigError("scene: must be an object".into()));
    }
    let mut out = fill_defaults(scene);
    if !is_rig_path(out.get("rig")) {
        out["rig"] = normalize_rig_value(&out["rig"])?;
    }
    let errors = check_scene(&out);
    if !errors.is_empty() {
        return Err(RigError(errors.join("; ")));
    }
    Ok(out)
}

/// The warnings of a rig or scene document as a host reports them when it opens the file: those of the normalized document, so a field that migration removes is not one.
/// Empty for a document that does not normalize, whose error the host reports.
pub fn document_warnings(doc: &Value) -> Vec<String> {
    if as_str(doc.get("kind")) == Some("scene") {
        normalize_scene(doc).map(|n| validate_scene(&n).warnings).unwrap_or_default()
    } else {
        normalize_rig_value(doc).map(|n| validate_rig(&n).warnings).unwrap_or_default()
    }
}
