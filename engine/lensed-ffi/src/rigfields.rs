//! The rig a host panel edits as rig overrides, the model of the Nuke node (plugins/nuke/lensed_rig.py): the value a field renders with, an edit merged into the overrides, and the lens library of a bundle.

use lensed_core::rig::{
    barrel_defaults, default_rig_value, depth_of_field_rung, hood_defaults, DEPTH_OF_FIELD_LEGACY_QUALITY, DEPTH_OF_FIELD_QUALITIES, DEPTH_OF_FIELD_RUNGS,
    THROAT_FIELDS,
};
use serde_json::{Map, Value};
use std::path::Path;

/// The section defaults a field falls back to, as the defaults of plugins/nuke/lensed_rig_data.json: the section whose key is the longest prefix of the path gives the field.
pub fn section_defaults() -> Vec<(&'static str, Value)> {
    let rig = default_rig_value();
    let barrel = barrel_defaults();
    let throat = barrel.get("throat").cloned().unwrap_or(Value::Null);
    let mut out = vec![("lens.barrel", barrel), ("lens.barrel.throat", throat), ("lens.hood", hood_defaults())];
    for key in ["iris", "ghosts", "starburst", "glare", "edgeScatter", "contamination", "sources", "sensor", "lensBlur", "depthOfField", "render"] {
        out.push((key, rig.get(key).cloned().unwrap_or(Value::Null)));
    }
    out
}

// The value at a dotted path of a document, or None; a JSON null counts as none.
fn get<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    let mut v = doc;
    for part in path.split('.') {
        v = v.as_object()?.get(part)?;
    }
    (!v.is_null()).then_some(v)
}

/// The default of a rig field: the section default whose key is the longest prefix of the path (lensed_rig._default).
pub fn default_of(defaults: &[(&'static str, Value)], path: &str) -> Option<Value> {
    let (key, section) = defaults.iter().filter(|(k, _)| path.starts_with(&format!("{k}."))).max_by_key(|(k, _)| k.len())?;
    get(section, &path[key.len() + 1..]).cloned()
}

/// The value a rig field renders with: the override, else the rig file's, else the default (lensed_rig.value).
/// depthOfField.quality and the fields its rungs set take the value normalization gives them (depth_of_field_value).
pub fn field_value(rig: &Value, overrides: &Value, defaults: &[(&'static str, Value)], path: &str) -> Option<Value> {
    if let Some(field) = path.strip_prefix("depthOfField.") {
        if field == "quality" || rung_fields().iter().any(|f| f == field) {
            return depth_of_field_value(rig, overrides, defaults, field);
        }
    }
    get(overrides, path).or_else(|| get(rig, path)).cloned().or_else(|| default_of(defaults, path))
}

/// The fields of the depthOfField section a rung of depthOfField.quality sets (DepthOfFieldRung::fields of lensed-core).
pub fn rung_fields() -> Vec<String> {
    match DEPTH_OF_FIELD_RUNGS.first().map(|r| r.fields()) {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        _ => vec![],
    }
}

// Applies a JSON merge patch (RFC 7386), as a render merges the rig overrides into the rig file (merge_rig of lensed-session).
fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(p) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let t = target.as_object_mut().unwrap();
    for (k, v) in p {
        if v.is_null() {
            t.remove(k);
        } else {
            merge_patch(t.entry(k.clone()).or_insert(Value::Null), v);
        }
    }
}

/// The value depthOfField.quality or a field its rungs set renders with, as normalization of the rig file under the overrides gives it (fill_defaults of lensed-core):
/// a merged rig without a depthOfField section takes the default section; a section that names no quality is "custom", and the rung fields it leaves out take the values of "high"; a quality that names a rung sets that rung's values.
pub fn depth_of_field_value(rig: &Value, overrides: &Value, defaults: &[(&'static str, Value)], field: &str) -> Option<Value> {
    let mut doc = Value::Object(Map::new());
    if let Some(s) = rig.get("depthOfField").filter(|s| !s.is_null()) {
        doc["depthOfField"] = s.clone();
    }
    if let Some(p) = overrides.get("depthOfField") {
        let mut patch = Map::new();
        patch.insert("depthOfField".into(), p.clone());
        merge_patch(&mut doc, &Value::Object(patch));
    }
    let default = |f: &str| default_of(defaults, &format!("depthOfField.{f}"));
    let section = doc.get("depthOfField").and_then(Value::as_object);
    let quality = match section {
        None => default("quality"),
        Some(s) => Some(s.get("quality").filter(|q| !q.is_null()).cloned().unwrap_or_else(|| Value::String(DEPTH_OF_FIELD_LEGACY_QUALITY.into()))),
    };
    if field == "quality" {
        return quality;
    }
    if let Some(rung) = quality.as_ref().and_then(Value::as_str).and_then(depth_of_field_rung) {
        return rung.fields().get(field).cloned();
    }
    let Some(s) = section else { return default(field) };
    if let Some(v) = s.get(field).filter(|v| !v.is_null()) {
        return Some(v.clone());
    }
    if !s.get("quality").is_some_and(|q| !q.is_null()) {
        if let Some(v) = depth_of_field_rung(DEPTH_OF_FIELD_LEGACY_RUNG).and_then(|r| r.fields().get(field).cloned()) {
            return Some(v);
        }
    }
    default(field)
}

/// The value of depthOfField.quality that names no rung, the last of DEPTH_OF_FIELD_QUALITIES.
pub const CUSTOM_QUALITY: &str = DEPTH_OF_FIELD_QUALITIES[DEPTH_OF_FIELD_QUALITIES.len() - 1];

/// The rung whose values a depthOfField section that names no quality takes for the fields it leaves out (depth_of_field_given of lensed-core, docs/schema/depthoffield.md).
pub const DEPTH_OF_FIELD_LEGACY_RUNG: &str = "high";

/// A JSON document from host text: empty text is an empty object.
pub fn parse(text: &str, what: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(text).map_err(|e| format!("{what}: {e}"))
}

// Sets a dotted path of an object, making the objects on the way.
fn set_path(doc: &mut Map<String, Value>, path: &str, v: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut node = doc;
    for part in &parts[..parts.len() - 1] {
        if !node.get(*part).is_some_and(Value::is_object) {
            node.insert((*part).to_string(), Value::Object(Map::new()));
        }
        node = node.get_mut(*part).and_then(Value::as_object_mut).unwrap();
    }
    node.insert(parts[parts.len() - 1].to_string(), v);
}

// Removes a dotted path of an object and every object it leaves empty (lensed_rig.clear_value).
fn clear_path(doc: &mut Map<String, Value>, parts: &[&str]) {
    if parts.len() == 1 {
        doc.remove(parts[0]);
        return;
    }
    if let Some(Value::Object(child)) = doc.get_mut(parts[0]) {
        clear_path(child, &parts[1..]);
        if child.is_empty() {
            doc.remove(parts[0]);
        }
    }
}

// The leaves of a merge patch as (path, value), a null leaf included; an array is a leaf.
fn leaves(patch: &Map<String, Value>, prefix: &str, out: &mut Vec<(String, Value)>) {
    for (k, v) in patch {
        let path = format!("{prefix}{k}");
        match v {
            Value::Object(o) if !o.is_empty() => leaves(o, &format!("{path}."), out),
            _ => out.push((path, v.clone())),
        }
    }
}

// The object with its keys sorted at every level, as the Nuke node writes the overrides.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&o[k]))).collect())
        }
        _ => v.clone(),
    }
}

/// The overrides with a merge patch of fields merged in, by the rules of lensed_rig.set_value and clear_value.
/// A null leaf removes that override and the objects it leaves empty.
/// A field set under lens.barrel sets the rig file's own wall list aside (lens.walls null) when it has one.
/// lens.barrel.throat.enabled set to true gives each throat field that neither the overrides nor the rig file set the barrel's value.
/// sensor.focusDistanceMm set while sensor.z is a number sets sensor.z to "auto".
/// depthOfField.quality set to a rung removes the overrides of the fields the rung sets; set to "custom" it sets them to the values they rendered with.
/// A field a rung sets, set while the quality names a rung, sets the quality to "custom" and the other fields the rung sets to the values they rendered with.
/// A depthOfField override on a rig file without a depthOfField section also sets the quality it rendered with, unless the overrides name one.
/// Returns the overrides as compact JSON with sorted keys, or "" when there are none.
pub fn merge_overrides(rig: &Value, overrides: &Value, patch: &Value) -> Result<String, String> {
    let mut data = match overrides {
        Value::Object(o) => o.clone(),
        _ => Map::new(),
    };
    let Value::Object(patch) = patch else { return Err("patch: must be a JSON object".into()) };
    let mut fields = vec![];
    leaves(patch, "", &mut fields);
    // The depthOfField fields a rung sets, with the values they render with before the patch, for the rules of depthOfField.quality below.
    let defaults = section_defaults();
    let rung = rung_fields();
    let shown: Vec<(String, Option<Value>)> = rung.iter().map(|f| (f.clone(), depth_of_field_value(rig, overrides, &defaults, f))).collect();
    let shown_quality = depth_of_field_value(rig, overrides, &defaults, "quality");
    let patched: Vec<String> = fields.iter().filter(|(_, v)| !v.is_null()).map(|(p, _)| p.clone()).collect();
    let set_by_patch = |field: &str| patched.iter().any(|p| p == &format!("depthOfField.{field}"));
    let quality_set = fields.iter().find(|(p, v)| p == "depthOfField.quality" && !v.is_null()).map(|(_, v)| v.clone());
    let hand_edit = rung.iter().any(|f| set_by_patch(f));
    let mut barrel = false;
    let mut throat_on = false;
    let mut focus = false;
    for (path, v) in fields {
        if v.is_null() {
            clear_path(&mut data, &path.split('.').collect::<Vec<_>>());
            continue;
        }
        focus |= path == "sensor.focusDistanceMm";
        barrel |= path.starts_with("lens.barrel.");
        throat_on |= path == "lens.barrel.throat.enabled" && v == Value::Bool(true);
        set_path(&mut data, &path, v);
    }
    // A quality that names a rung shows and renders the rung's values, so the overrides of the fields it sets are removed; "custom" keeps the values the fields showed, as overrides.
    // A field a rung sets edited while the quality names a rung makes the quality "custom" and keeps the other fields at the rung's values, as the app's rig panel does.
    let rung_named = |q: &Option<Value>| q.as_ref().and_then(Value::as_str).and_then(depth_of_field_rung).is_some();
    if let Some(q) = &quality_set {
        let to_rung = rung_named(&Some(q.clone()));
        for (field, v) in &shown {
            if set_by_patch(field) {
                continue;
            }
            let path = format!("depthOfField.{field}");
            match v {
                Some(v) if !to_rung => set_path(&mut data, &path, v.clone()),
                _ => clear_path(&mut data, &path.split('.').collect::<Vec<_>>()),
            }
        }
    } else if hand_edit && rung_named(&shown_quality) {
        set_path(&mut data, "depthOfField.quality", Value::String(CUSTOM_QUALITY.into()));
        for (field, v) in &shown {
            if let (false, Some(v)) = (set_by_patch(field), v) {
                set_path(&mut data, &format!("depthOfField.{field}"), v.clone());
            }
        }
    }
    // A depthOfField override on a rig file without the section also names the quality shown: a section that names none renders as "custom" with the values of DEPTH_OF_FIELD_LEGACY_RUNG.
    let section = data.get("depthOfField").and_then(Value::as_object);
    if rig.get("depthOfField").is_none_or(Value::is_null) && section.is_some_and(|s| s.get("quality").is_none_or(Value::is_null)) {
        if let Some(q) = shown_quality {
            set_path(&mut data, "depthOfField.quality", q);
        }
    }
    if barrel && get(rig, "lens.walls").is_some_and(Value::is_array) {
        set_path(&mut data, "lens.walls", Value::Null);
    }
    // A focus distance set while sensor.z is a number also sets sensor.z to "auto", since only an automatic sensor plane focuses at sensor.focusDistanceMm (docs/schema/sensor.md).
    if focus {
        let current = Value::Object(data.clone());
        if field_value(rig, &current, &section_defaults(), "sensor.z").is_some_and(|z| z != Value::String("auto".into())) {
            set_path(&mut data, "sensor.z", Value::String("auto".into()));
        }
    }
    if throat_on {
        let defaults = section_defaults();
        let current = Value::Object(data.clone());
        for field in THROAT_FIELDS {
            let path = format!("lens.barrel.throat.{field}");
            if get(&current, &path).is_some() || get(rig, &path).is_some() {
                continue;
            }
            if let Some(v) = field_value(rig, &current, &defaults, &format!("lens.barrel.{field}")) {
                set_path(&mut data, &path, v);
            }
        }
    }
    if data.is_empty() {
        return Ok(String::new());
    }
    Ok(serde_json::to_string(&sorted(&Value::Object(data))).unwrap())
}

/// One rig of a lens library: its path under the library, with forward slashes, and its menu label.
pub struct LibraryEntry {
    pub rel: String,
    pub label: String,
}

// The menu category of a rig (lensed_nuke._category).
fn category(data: &Value) -> &'static str {
    let name = data.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
    if name.contains("anamorphic") {
        return "Anamorphic";
    }
    if name.contains("fisheye") {
        return "Fisheye";
    }
    let kind = data.pointer("/meta/tags/kind").and_then(Value::as_str);
    if kind == Some("zoom") || name.contains("zoom") {
        return "Zoom";
    }
    "Spherical"
}

// A truthy number of a document: a nonzero number, or a string that reads as one.
fn truthy_number(v: Option<&Value>) -> Option<f64> {
    let x = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    (x != 0.0).then_some(x)
}

// The focal length the menu sorts by (lensed_nuke._focal): the tags' focal length, else the nominal efl, else the number before mm.json in the file name, else 0.
fn focal(rel: &str, data: &Value) -> f64 {
    if let Some(f) = truthy_number(data.pointer("/meta/tags/focalMm")).or_else(|| truthy_number(data.pointer("/meta/nominalEflMm"))) {
        return f;
    }
    // The pattern of lensed_nuke._focal, \.(\d+(?:\.\d+)?)mm\.json$, whose leftmost match takes a decimal such as .35.5mm.json whole.
    let Some(stem) = rel.strip_suffix("mm.json") else { return 0.0 };
    let digits = stem.rsplit('.').next().unwrap_or("");
    let start = stem.len() - digits.len();
    let whole = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if start == 0 || !whole(digits) {
        return 0.0;
    }
    let before = &stem[..start - 1];
    if let Some(dot) = before.rfind('.') {
        let int = &before[dot + 1..];
        if whole(int) {
            return format!("{int}.{digits}").parse().unwrap_or(0.0);
        }
    }
    digits.parse().unwrap_or(0.0)
}

/// Whether each effect row of a rig is on (rowOn of core/switches.js), one per line of `rows`: "key\tkind\tswitches\tcomponents", the paths separated by spaces.
/// The rig file under the overrides is normalized first, except for the finish kind, which reads the document as it is.
/// Kinds: any (a switch is true), walls (the rig draws walls), edgeScatter (a rim or wall scatters), components (no switch is false and a component is true), finish (the lens, a surface, the barrel, or a wall names an edge finish other than none).
pub fn rows_on(rig: &Value, overrides: &Value, rows: &str) -> Result<Vec<bool>, String> {
    let merged = lensed_session::session::merged_rig(&rig.to_string(), &overrides.to_string(), "null", "null")?;
    let doc: Value = serde_json::from_str(&merged).map_err(|e| format!("rig: {e}"))?;
    let normalized = lensed_core::rig::normalize_rig_value(&doc).map_err(|e| e.0)?;
    let typed = lensed_core::rig::Rig::from_normalized_value(&normalized).map_err(|e| e.0)?;
    let is_true = |v: &Value, path: &str| get(v, path).and_then(Value::as_bool) == Some(true);
    let named = |f: Option<&Value>| f.and_then(Value::as_str).is_some_and(|s| s != "none");
    let mut out = Vec::new();
    for line in rows.split('\n').map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty()) {
        let cols: Vec<&str> = line.split('\t').collect();
        let kind = cols.get(1).copied().unwrap_or("any");
        let paths = |k: usize| cols.get(k).map(|c| c.split(' ').filter(|p| !p.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
        let on = match kind {
            "walls" => normalized.pointer("/lens/walls").and_then(Value::as_array).is_some_and(|w| !w.is_empty()),
            "edgeScatter" => lensed_core::edgescatter::edge_scatter_active(&typed),
            "components" => {
                paths(2).iter().all(|p| get(&normalized, p).and_then(Value::as_bool) != Some(false)) && paths(3).iter().any(|p| is_true(&normalized, p))
            }
            "finish" => {
                let lens = doc.get("lens").cloned().unwrap_or(Value::Null);
                let list = |key: &str, field: &str| lens.get(key).and_then(Value::as_array).is_some_and(|a| a.iter().any(|s| named(s.get(field))));
                named(lens.get("edgeFinish")) || named(lens.pointer("/barrel/finish")) || list("surfaces", "edgeFinish") || list("walls", "finish")
            }
            "any" => paths(2).iter().any(|p| is_true(&normalized, p)),
            other => return Err(format!("rows: no kind {other}")),
        };
        out.push(on);
    }
    Ok(out)
}

/// The rigs of a lens library in menu order (lensed_nuke.library): every JSON file under `dir` that parses as an object with a lens, sorted by category (Spherical, Zoom, Fisheye, Anamorphic), focal length, and name.
/// Each label is "<category>  |  <name>" with brackets, braces, and backslashes removed.
/// A rig under a collection folder (COLLECTION_FOLDERS) is left out when a file of the same name is in a public patent folder (PUBLIC_PATENT_FOLDERS).
/// A rig under a collection folder is also left out when a rig elsewhere has the same meta.source and name.
pub fn library(dir: &Path) -> Vec<LibraryEntry> {
    const ORDER: [&str; 4] = ["Spherical", "Zoom", "Fisheye", "Anamorphic"];
    let mut files = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&d) else { continue };
        for e in read.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                files.push(p);
            }
        }
    }
    let mut entries = vec![];
    for p in files {
        let Ok(rel) = p.strip_prefix(dir) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(data) = serde_json::from_str::<Value>(&text) else { continue };
        if !data.as_object().is_some_and(|o| o.contains_key("lens")) {
            continue;
        }
        let cat = category(&data);
        let name = data.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(&rel).to_string();
        let rank = ORDER.iter().position(|c| *c == cat).unwrap_or(99);
        let label: String = format!("{cat}  |  {name}").chars().filter(|c| !matches!(c, '[' | ']' | '{' | '}' | '\\')).collect();
        entries.push((rank, focal(&rel, &data), name, rel, label, same_lens_key(&data)));
    }
    // A rig of a collection folder is left out when a file of the same name is in a public patent folder.
    // A rig of a collection folder is also left out when a rig elsewhere has the same meta.source and name.
    let collected = |rel: &str| COLLECTION_FOLDERS.iter().any(|f| rel.starts_with(f));
    let file_name = |rel: &str| rel.rsplit('/').next().unwrap_or(rel).to_string();
    let public: std::collections::HashSet<String> = entries.iter().filter(|e| PUBLIC_PATENT_FOLDERS.iter().any(|f| e.3.strip_prefix(f).is_some_and(|rest| !rest.contains('/')))).map(|e| file_name(&e.3)).collect();
    let stored: std::collections::HashSet<(String, String)> = entries.iter().filter(|e| !collected(&e.3)).filter_map(|e| e.5.clone()).collect();
    entries.retain(|e| !(collected(&e.3) && (public.contains(&file_name(&e.3)) || e.5.as_ref().is_some_and(|k| stored.contains(k)))));
    entries.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then_with(|| a.2.cmp(&b.2)).then_with(|| a.3.cmp(&b.3)));
    entries.into_iter().map(|(_, _, _, rel, label, _)| LibraryEntry { rel, label }).collect()
}

/// Folders of a lens library that hold a local collection (lensed_nuke.COLLECTION_FOLDERS).
pub const COLLECTION_FOLDERS: [&str; 2] = ["p2p/", "anamorphic-patents/"];

/// Folders of a lens library that hold the public copies of collection rigs, each under the file name of its original.
pub const PUBLIC_PATENT_FOLDERS: [&str; 2] = ["patents/anamorphic/", "patents/photo/"];

// The key two rigs share when they hold the same lens: meta.source and name, both nonempty strings.
fn same_lens_key(data: &Value) -> Option<(String, String)> {
    let source = data.pointer("/meta/source").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let name = data.get("name").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    Some((source.to_string(), name.to_string()))
}
