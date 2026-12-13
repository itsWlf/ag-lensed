// The rig field calls of the C ABI against the Nuke node's model (plugins/nuke/lensed_rig.py) and its data file (plugins/nuke/lensed_rig_data.json): field values, override merges, and the lens library.

use lensed_ffi::{lensed_lens_library, lensed_rig_field_values, lensed_rig_overrides_merge, lensed_rig_rows_on, LENSED_INVALID_ARGUMENT, LENSED_OK};
use serde_json::{json, Value};
use std::ffi::{c_char, CString};
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

// Calls a text returning entry point twice, for the length and then the text.
fn text_of(call: impl Fn(*mut c_char, usize, *mut usize) -> i32) -> Result<String, i32> {
    let mut n = 0usize;
    let st = call(std::ptr::null_mut(), 0, &mut n);
    if st != LENSED_OK {
        return Err(st);
    }
    let mut buf = vec![0u8; n + 1];
    let st = call(buf.as_mut_ptr() as *mut c_char, buf.len(), &mut n);
    if st != LENSED_OK {
        return Err(st);
    }
    buf.truncate(n);
    Ok(String::from_utf8(buf).unwrap())
}

fn values(rig: &str, overrides: &str, paths: &[&str]) -> Vec<Value> {
    let (r, o, p) = (c(rig), c(overrides), c(&paths.join("\n")));
    let text = text_of(|d, cap, n| unsafe { lensed_rig_field_values(r.as_ptr(), o.as_ptr(), p.as_ptr(), d, cap, n) }).unwrap();
    text.split('\n').map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn merge(rig: &str, overrides: &str, patch: &str) -> Result<String, i32> {
    let (r, o, p) = (c(rig), c(overrides), c(patch));
    text_of(|d, cap, n| unsafe { lensed_rig_overrides_merge(r.as_ptr(), o.as_ptr(), p.as_ptr(), d, cap, n) })
}

fn data() -> Value {
    serde_json::from_str(&std::fs::read_to_string(repo().join("plugins/nuke/lensed_rig_data.json")).unwrap()).unwrap()
}

// Two JSON values equal as lensed_rig compares them: numbers by value.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        _ => a == b,
    }
}

// Every rig path the Nuke node's tabs and presets read.
fn field_paths(d: &Value) -> Vec<String> {
    let mut out: Vec<String> = d["panel"]["rigFields"].as_array().unwrap().iter().map(|f| f[2].as_str().unwrap().to_string()).collect();
    out.extend(d["panel"]["contaminationFields"].as_array().unwrap().iter().map(|f| f[0].as_str().unwrap().to_string()));
    out.extend(d["barrelPresetFields"].as_array().unwrap().iter().map(|f| format!("lens.barrel.{}", f.as_str().unwrap())));
    for side in ["front", "rear"] {
        for (kind, list) in d["contaminationPresetFields"].as_object().unwrap() {
            out.extend(list.as_array().unwrap().iter().map(|f| format!("contamination.{side}.{kind}.{}", f.as_str().unwrap())));
        }
    }
    out
}

// The default of lensed_rig._default: the section of lensed_rig_data.json defaults whose key is the longest prefix of the path.
fn python_default(d: &Value, path: &str) -> Value {
    let defaults = d["defaults"].as_object().unwrap();
    let Some(key) = defaults.keys().filter(|k| path.starts_with(&format!("{k}."))).max_by_key(|k| k.len()) else { return Value::Null };
    let mut v = &defaults[key];
    for part in path[key.len() + 1..].split('.') {
        match v.get(part) {
            Some(x) => v = x,
            None => return Value::Null,
        }
    }
    v.clone()
}

#[test]
fn defaults_are_those_of_the_panel_data() {
    let d = data();
    let paths = field_paths(&d);
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let got = values("", "", &refs);
    let mut bad = vec![];
    for (path, v) in paths.iter().zip(&got) {
        let want = python_default(&d, path);
        if !same(v, &want) {
            bad.push(format!("{path}: {v} against {want}"));
        }
    }
    assert!(bad.is_empty(), "defaults differ: {bad:?}");
    assert!(paths.len() > 120, "{} paths", paths.len());
}

#[test]
fn field_values_take_the_override_then_the_rig_then_the_default() {
    let rig = r#"{"iris":{"fNumber":4,"blades":6},"sensor":{"halation":{"tint":[1,0.5,0.25]}},"lens":{"walls":null}}"#;
    let ov = r#"{"iris":{"fNumber":2.8,"blades":null}}"#;
    let got = values(rig, ov, &["iris.fNumber", "iris.blades", "iris.roundness", "sensor.halation.tint", "lens.barrel.finish", "lens.edgeFinish", "no.such"]);
    assert!(same(&got[0], &json!(2.8)), "{:?}", got[0]);
    assert!(same(&got[1], &json!(6)), "a null override falls through to the rig: {:?}", got[1]);
    assert!(same(&got[2], &json!(0.1)), "{:?}", got[2]);
    assert!(same(&got[3], &json!([1, 0.5, 0.25])), "{:?}", got[3]);
    assert_eq!(got[4], json!("none"));
    assert_eq!(got[5], Value::Null, "lens.edgeFinish has no section default");
    assert_eq!(got[6], Value::Null);
    let (r, o, p) = (c("{bad"), c(""), c("iris.fNumber"));
    let mut n = 0usize;
    assert_eq!(unsafe { lensed_rig_field_values(r.as_ptr(), o.as_ptr(), p.as_ptr(), std::ptr::null_mut(), 0, &mut n) }, LENSED_INVALID_ARGUMENT);
    // Null documents are empty.
    let p = c("iris.fNumber");
    let text = text_of(|d, cap, n| unsafe { lensed_rig_field_values(std::ptr::null(), std::ptr::null(), p.as_ptr(), d, cap, n) }).unwrap();
    assert!(same(&serde_json::from_str(&text).unwrap(), &json!(2.8)), "{text}");
}

#[test]
fn merge_sets_and_clears_overrides() {
    assert_eq!(merge("", "", r#"{"iris":{"fNumber":4}}"#).unwrap(), r#"{"iris":{"fNumber":4}}"#);
    assert_eq!(
        merge("", r#"{"starburst":{"gain":1},"iris":{"fNumber":4}}"#, r#"{"glare":{"veil":0.002}}"#).unwrap(),
        r#"{"glare":{"veil":0.002},"iris":{"fNumber":4},"starburst":{"gain":1}}"#
    );
    // A null removes the override and prunes the objects it empties.
    assert_eq!(
        merge("", r#"{"iris":{"fNumber":4},"sensor":{"bloom":{"gain":0.1}}}"#, r#"{"sensor":{"bloom":{"gain":null}}}"#).unwrap(),
        r#"{"iris":{"fNumber":4}}"#
    );
    assert_eq!(merge("", r#"{"iris":{"fNumber":4}}"#, r#"{"iris":{"fNumber":null}}"#).unwrap(), "");
    // An array is one field.
    assert_eq!(merge("", "", r#"{"sensor":{"halation":{"tint":[0.5,0.25,0.125]}}}"#).unwrap(), r#"{"sensor":{"halation":{"tint":[0.5,0.25,0.125]}}}"#);
    assert_eq!(merge("", "", "[1]"), Err(LENSED_INVALID_ARGUMENT));
    assert_eq!(merge("", "{", "{}"), Err(LENSED_INVALID_ARGUMENT));
}

#[test]
fn a_barrel_edit_sets_the_rig_files_walls_aside() {
    let walled = r#"{"lens":{"walls":[{"zStartMm":0,"zEndMm":10,"radiusMm":12}]}}"#;
    assert_eq!(merge(walled, "", r#"{"lens":{"barrel":{"reflectance":0.2}}}"#).unwrap(), r#"{"lens":{"barrel":{"reflectance":0.2},"walls":null}}"#);
    assert_eq!(merge("{}", "", r#"{"lens":{"barrel":{"reflectance":0.2}}}"#).unwrap(), r#"{"lens":{"barrel":{"reflectance":0.2}}}"#);
    // Another field leaves the walls as they are.
    assert_eq!(merge(walled, "", r#"{"lens":{"hood":{"lengthMm":20}}}"#).unwrap(), r#"{"lens":{"hood":{"lengthMm":20}}}"#);
}

#[test]
fn a_focus_distance_on_a_fixed_sensor_plane_sets_it_to_auto() {
    let rig = json!({"sensor": {"z": 51.46, "focusDistanceMm": 1e9}}).to_string();
    let out: Value = serde_json::from_str(&merge(&rig, "", r#"{"sensor":{"focusDistanceMm":1750}}"#).unwrap()).unwrap();
    assert_eq!(out["sensor"]["z"], json!("auto"));
    let auto = json!({"sensor": {"z": "auto"}}).to_string();
    let out: Value = serde_json::from_str(&merge(&auto, "", r#"{"sensor":{"focusDistanceMm":1750}}"#).unwrap()).unwrap();
    assert!(out["sensor"].get("z").is_none(), "{out}");
    let out: Value = serde_json::from_str(&merge(&rig, "", r#"{"iris":{"fNumber":2}}"#).unwrap()).unwrap();
    assert!(out.get("sensor").is_none(), "{out}");
}

#[test]
fn turning_the_throat_on_takes_the_barrels_values() {
    let d = data();
    let rig = r#"{"lens":{"barrel":{"reflectance":0.3,"throat":{"roughnessNm":10}}}}"#;
    let ov = r#"{"lens":{"barrel":{"clearanceMm":2}}}"#;
    let out: Value = serde_json::from_str(&merge(rig, ov, r#"{"lens":{"barrel":{"throat":{"enabled":true}}}}"#).unwrap()).unwrap();
    let throat = &out["lens"]["barrel"]["throat"];
    assert_eq!(throat["enabled"], json!(true));
    assert!(same(&throat["clearanceMm"], &json!(2)), "the override's barrel value: {throat}");
    assert!(same(&throat["reflectance"], &json!(0.3)), "the rig file's barrel value: {throat}");
    assert!(throat.get("roughnessNm").is_none(), "a field the rig file's throat sets stays the rig's: {throat}");
    for field in d["throatFields"].as_array().unwrap() {
        let f = field.as_str().unwrap();
        if f != "roughnessNm" {
            assert!(throat.get(f).is_some(), "throat field {f} set: {throat}");
        }
    }
    assert!(same(&throat["grooveOrders"], &python_default(&d, "lens.barrel.grooveOrders")), "{throat}");
    // Off takes nothing.
    assert_eq!(merge("", "", r#"{"lens":{"barrel":{"throat":{"enabled":false}}}}"#).unwrap(), r#"{"lens":{"barrel":{"throat":{"enabled":false}}}}"#);
}

// The fields a rung of depthOfField.quality sets, as rig paths.
fn rung_paths() -> Vec<String> {
    lensed_ffi::rigfields::rung_fields().iter().map(|f| format!("depthOfField.{f}")).collect()
}

// The rung's values of the fields it sets, in the order of rung_paths.
fn rung_values(quality: &str) -> Vec<Value> {
    let fields = lensed_core::rig::depth_of_field_rung(quality).unwrap().fields();
    lensed_ffi::rigfields::rung_fields().iter().map(|f| fields[f].clone()).collect()
}

fn shown(rig: &str, overrides: &str) -> (Value, Vec<Value>) {
    let paths = rung_paths();
    let mut all: Vec<&str> = vec!["depthOfField.quality"];
    all.extend(paths.iter().map(String::as_str));
    let got = values(rig, overrides, &all);
    (got[0].clone(), got[1..].to_vec())
}

fn same_list(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
}

#[test]
fn the_panel_data_holds_the_rungs_of_lensed_core() {
    let d = data();
    let rungs = d["depthOfFieldRungs"].as_array().unwrap();
    assert_eq!(rungs.len(), lensed_core::rig::DEPTH_OF_FIELD_RUNGS.len());
    for (got, want) in rungs.iter().zip(lensed_core::rig::DEPTH_OF_FIELD_RUNGS) {
        assert_eq!(got["quality"], json!(want.quality));
        let fields = want.fields();
        let names: Vec<&String> = got.as_object().unwrap().keys().filter(|k| *k != "quality").collect();
        assert_eq!(names.len(), fields.as_object().unwrap().len(), "{got}");
        for (k, v) in fields.as_object().unwrap() {
            assert!(same(&got[k], v), "{}.{k}: {} against {v}", want.quality, got[k]);
        }
    }
    assert_eq!(d["depthOfFieldLegacy"]["quality"], json!(lensed_core::rig::DEPTH_OF_FIELD_LEGACY_QUALITY));
    let legacy = lensed_core::rig::depth_of_field_rung(lensed_ffi::rigfields::DEPTH_OF_FIELD_LEGACY_RUNG).unwrap().fields();
    for (k, v) in legacy.as_object().unwrap() {
        assert!(same(&d["depthOfFieldLegacy"]["fields"][k], v), "legacy {k}");
    }
    // Every field a rung sets is a field of the Nuke node, and so a parameter of the plugins.
    let fields = field_paths(&d);
    for p in rung_paths() {
        assert!(fields.contains(&p), "{p} is not a field of the panel");
    }
}

#[test]
fn a_quality_that_names_a_rung_shows_the_rungs_values() {
    // No section: the default rig's quality and its rung.
    let (q, v) = shown("{}", "");
    assert_eq!(q, json!(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY));
    assert!(same_list(&v, &rung_values(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY)), "{v:?}");
    // A rig file's rung wins over its own fields.
    let rig = r#"{"depthOfField":{"quality":"medium","bandPx":3,"nodePx":32}}"#;
    let (q, v) = shown(rig, "");
    assert_eq!(q, json!("medium"));
    assert!(same_list(&v, &rung_values("medium")), "{v:?}");
    // An override's rung wins over the rig file's fields and over field overrides.
    let (q, v) = shown(r#"{"depthOfField":{"quality":"custom","bandPx":3}}"#, r#"{"depthOfField":{"quality":"full","bandPx":5}}"#);
    assert_eq!(q, json!("full"));
    assert!(same_list(&v, &rung_values("full")), "{v:?}");
    // Custom shows the fields as set, the default rig's for those left out.
    let (q, v) = shown("{}", r#"{"depthOfField":{"quality":"custom","bandPx":3}}"#);
    assert_eq!(q, json!("custom"));
    let mut want = rung_values(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY);
    want[rung_paths().iter().position(|p| p == "depthOfField.bandPx").unwrap()] = json!(3);
    assert!(same_list(&v, &want), "{v:?}");
    // A section that names no quality is custom, with the values of the legacy rung for the fields it leaves out.
    let (q, v) = shown(r#"{"depthOfField":{"enabled":true,"bandPx":3}}"#, "");
    assert_eq!(q, json!("custom"));
    let mut want = rung_values(lensed_ffi::rigfields::DEPTH_OF_FIELD_LEGACY_RUNG);
    want[rung_paths().iter().position(|p| p == "depthOfField.bandPx").unwrap()] = json!(3);
    assert!(same_list(&v, &want), "{v:?}");
}

#[test]
fn shown_depth_of_field_values_are_those_a_render_normalizes_to() {
    let lens: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let cases: [(Value, Value); 8] = [
        (json!({}), json!({})),
        (json!({"depthOfField": {"quality": "high"}}), json!({})),
        (json!({"depthOfField": {"enabled": true, "bandPx": 3, "nodePx": 64}}), json!({})),
        (json!({"depthOfField": {"enabled": true, "bandPx": 3}}), json!({"depthOfField": {"quality": "preview"}})),
        (json!({}), json!({"depthOfField": {"bandPx": 3}})),
        (json!({}), json!({"depthOfField": {"quality": "custom", "exactBlurPx": 0}})),
        (json!({"depthOfField": {"quality": "custom", "maxConvRadiusPx": 128}}), json!({"depthOfField": {"pupilSamples": 96}})),
        (json!({"depthOfField": {"quality": "medium", "bandPx": 3}}), json!({"depthOfField": {"quality": null}})),
    ];
    let paths = rung_paths();
    for (part, ov) in cases {
        let mut rig = lens.clone();
        rig.as_object_mut().unwrap().remove("depthOfField");
        if let Some(s) = part.get("depthOfField") {
            rig["depthOfField"] = s.clone();
        }
        let mut merged = rig.clone();
        merge_patch(&mut merged, &ov);
        let normalized = lensed_core::rig::normalize_rig_value(&merged).unwrap();
        let (q, v) = shown(&rig.to_string(), &ov.to_string());
        assert_eq!(q, normalized["depthOfField"]["quality"], "{part} under {ov}");
        for (p, got) in paths.iter().zip(&v) {
            let want = &normalized["depthOfField"][p.strip_prefix("depthOfField.").unwrap()];
            assert!(same(got, want), "{p} of {part} under {ov}: {got} against {want}");
        }
    }
}

// Applies a JSON merge patch (RFC 7386), as a render merges the overrides into the rig file.
fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(p) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    for (k, v) in p {
        if v.is_null() {
            target.as_object_mut().unwrap().remove(k);
        } else {
            merge_patch(target.as_object_mut().unwrap().entry(k.clone()).or_insert(Value::Null), v);
        }
    }
}

#[test]
fn choosing_a_quality_sets_the_fields_it_shows() {
    // A rung removes the field overrides, so the rung's values render and show.
    let out = merge("{}", r#"{"depthOfField":{"bandPx":3,"quality":"custom"}}"#, r#"{"depthOfField":{"quality":"medium"}}"#).unwrap();
    assert_eq!(out, r#"{"depthOfField":{"quality":"medium"}}"#);
    let (q, v) = shown("{}", &out);
    assert_eq!(q, json!("medium"));
    assert!(same_list(&v, &rung_values("medium")), "{v:?}");
    // Custom keeps the values the fields showed.
    let out = merge("{}", r#"{"depthOfField":{"quality":"high"}}"#, r#"{"depthOfField":{"quality":"custom"}}"#).unwrap();
    let (q, v) = shown("{}", &out);
    assert_eq!(q, json!("custom"));
    assert!(same_list(&v, &rung_values("high")), "{out}: {v:?}");
    // Custom over a rig file that names a rung keeps that rung's values too.
    let rig = r#"{"depthOfField":{"quality":"preview","bandPx":9}}"#;
    let out = merge(rig, "", r#"{"depthOfField":{"quality":"custom"}}"#).unwrap();
    let (q, v) = shown(rig, &out);
    assert_eq!(q, json!("custom"));
    assert!(same_list(&v, &rung_values("preview")), "{out}: {v:?}");
}

#[test]
fn a_field_edited_by_hand_makes_the_quality_custom() {
    let band = rung_paths().iter().position(|p| p == "depthOfField.bandPx").unwrap();
    // From the default rung: the other fields keep the rung's values, and the edit renders.
    let out = merge("{}", "", r#"{"depthOfField":{"bandPx":3}}"#).unwrap();
    let (q, v) = shown("{}", &out);
    assert_eq!(q, json!("custom"), "{out}");
    let mut want = rung_values(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY);
    want[band] = json!(3);
    assert!(same_list(&v, &want), "{out}: {v:?}");
    // From a rung of the rig file, and with mode, a choice.
    let rig = r#"{"depthOfField":{"quality":"medium"}}"#;
    let out = merge(rig, "", r#"{"depthOfField":{"mode":"full"}}"#).unwrap();
    let (q, v) = shown(rig, &out);
    assert_eq!(q, json!("custom"));
    let mode = rung_paths().iter().position(|p| p == "depthOfField.mode").unwrap();
    let mut want = rung_values("medium");
    want[mode] = json!("full");
    assert!(same_list(&v, &want), "{out}: {v:?}");
    // While custom, an edit sets that field alone.
    let out = merge("{}", r#"{"depthOfField":{"quality":"custom"}}"#, r#"{"depthOfField":{"exactBlurPx":0}}"#).unwrap();
    assert_eq!(out, r#"{"depthOfField":{"exactBlurPx":0,"quality":"custom"}}"#);
    // A field the rungs do not set leaves the quality; on a rig file without the section the override names the quality shown, since a section without one renders as custom.
    let out = merge("{}", "", r#"{"depthOfField":{"plateOverscan":0.1}}"#).unwrap();
    assert_eq!(out, format!(r#"{{"depthOfField":{{"plateOverscan":0.1,"quality":"{}"}}}}"#, lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY));
    let (q, v) = shown("{}", &out);
    assert_eq!(q, json!(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY));
    assert!(same_list(&v, &rung_values(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY)), "{out}: {v:?}");
    let out = merge("{}", "", r#"{"depthOfField":{"enabled":true}}"#).unwrap();
    assert_eq!(shown("{}", &out).0, json!(lensed_core::rig::DEPTH_OF_FIELD_DEFAULT_QUALITY), "{out}");
    // A rig file's section without a quality stays custom with its values.
    let legacy = r#"{"depthOfField":{"bandPx":3}}"#;
    let out = merge(legacy, "", r#"{"depthOfField":{"enabled":true}}"#).unwrap();
    assert_eq!(out, r#"{"depthOfField":{"enabled":true}}"#);
    assert_eq!(shown(legacy, &out).0, json!("custom"));
}

#[test]
fn the_lens_library_lists_rigs_in_menu_order() {
    let dir = std::env::temp_dir().join(format!("lensed-library-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::create_dir_all(dir.join("anamorphic-patents")).unwrap();
    let write = |rel: &str, text: &str| std::fs::write(dir.join(rel), text).unwrap();
    write("b.85mm.json", r#"{"name":"Tele [b]","lens":{}}"#);
    write("a.35.5mm.json", r#"{"name":"Wide","lens":{},"meta":{"source":"S"}}"#);
    // A rig of a collection folder is left out when a rig elsewhere has the same source and name.
    write("anamorphic-patents/a.35.5mm.json", r#"{"name":"Wide","lens":{},"meta":{"source":"S"}}"#);
    write("anamorphic-patents/only.json", r#"{"name":"Only","lens":{},"meta":{"source":"T"}}"#);
    write("z.json", r#"{"name":"Zoom one","lens":{},"meta":{"nominalEflMm":24}}"#);
    write("ana.50mm.json", r#"{"name":"An Anamorphic","lens":{}}"#);
    // A rig in a subfolder is listed by its category, as one at the top is.
    write("sub/set.40mm.json", r#"{"name":"Set","lens":{}}"#);
    write("notarig.json", r#"{"name":"no lens"}"#);
    write("broken.json", "{");
    let d = c(dir.to_str().unwrap());
    let text = text_of(|p, cap, n| unsafe { lensed_lens_library(d.as_ptr(), p, cap, n) }).unwrap();
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(
        lines,
        vec![
            "anamorphic-patents/only.json\tSpherical  |  Only",
            "a.35.5mm.json\tSpherical  |  Wide",
            "sub/set.40mm.json\tSpherical  |  Set",
            "b.85mm.json\tSpherical  |  Tele b",
            "z.json\tZoom  |  Zoom one",
            "ana.50mm.json\tAnamorphic  |  An Anamorphic",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
    // The repository's library holds the default rig.
    let lenses = c(repo().join("lenses").to_str().unwrap());
    let text = text_of(|p, cap, n| unsafe { lensed_lens_library(lenses.as_ptr(), p, cap, n) }).unwrap();
    assert!(text.lines().any(|l| l.starts_with("dgauss.50mm.json\t")), "{text}");
}

#[test]
fn the_lens_library_leaves_out_a_collection_rig_with_a_public_copy_of_the_same_file_name() {
    let dir = std::env::temp_dir().join(format!("lensed-library-public-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["anamorphic-patents", "p2p", "patents/anamorphic", "patents/photo", "other"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let write = |rel: &str, text: &str| std::fs::write(dir.join(rel), text).unwrap();
    // The public copies carry other names than their originals.
    write("anamorphic-patents/US1_Example01.json", r#"{"name":"Long patent name","lens":{},"meta":{"source":"US1, Example01"}}"#);
    write("patents/anamorphic/US1_Example01.json", r#"{"name":"Maker anamorphic lens","lens":{},"meta":{"source":"US 1, Example 1"}}"#);
    write("p2p/US2_Example01P.json", r#"{"name":"P2P name","lens":{},"meta":{"source":"P"}}"#);
    write("patents/photo/US2_Example01P.json", r#"{"name":"Picked name","lens":{},"meta":{"source":"Q"}}"#);
    write("anamorphic-patents/US3_Example01.json", r#"{"name":"Kept","lens":{},"meta":{"source":"R"}}"#);
    // A file of the same name outside the public patent folders hides nothing.
    write("other/US3_Example01.json", r#"{"name":"Other","lens":{},"meta":{"source":"S"}}"#);
    let d = c(dir.to_str().unwrap());
    let text = text_of(|p, cap, n| unsafe { lensed_lens_library(d.as_ptr(), p, cap, n) }).unwrap();
    let mut rels: Vec<&str> = text.lines().map(|l| l.split('\t').next().unwrap()).collect();
    rels.sort();
    assert_eq!(rels, vec!["anamorphic-patents/US3_Example01.json", "other/US3_Example01.json", "patents/anamorphic/US1_Example01.json", "patents/photo/US2_Example01P.json"]);
    let _ = std::fs::remove_dir_all(&dir);
}

// Whether each row of a rows spec is on, for the rig file under the overrides.
fn rows_on(rig: &str, overrides: &str, rows: &str) -> Result<Vec<bool>, i32> {
    let (r, o, q) = (c(rig), c(overrides), c(rows));
    text_of(|dst, cap, len| unsafe { lensed_rig_rows_on(r.as_ptr(), o.as_ptr(), q.as_ptr(), dst, cap, len) }).map(|t| t.split('\n').map(|l| l == "true").collect())
}

#[test]
fn rows_on_follow_the_rig_under_the_overrides() {
    let rig = std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap();
    let components = "contamination.front.dust.enabled contamination.rear.dust.enabled";
    let rows = [
        "primary\tany\trender.primary\t",
        "barrel\twalls\tlens.barrel.enabled\t",
        "edgeScatter\tedgeScatter\tedgeScatter.enabled\t",
        &format!("contamination\tcomponents\tcontamination.enabled\t{components}"),
        "sensorResponse\tany\tsensor.olpf.enabled sensor.mosaic.enabled sensor.highlights.enabled\t",
        "edgeFinish\tfinish\t\t",
    ]
    .join("\n");
    // The Double Gauss draws its primary and has no barrel, no edge finish, no contamination component, and no sensor response.
    assert_eq!(rows_on(&rig, "", &rows).unwrap(), vec![true, false, false, false, false, false]);
    let on = r#"{"render":{"primary":false},"lens":{"barrel":{"enabled":true},"edgeFinish":"inked"},"edgeScatter":{"enabled":true},"contamination":{"enabled":true,"front":{"dust":{"enabled":true}}},"sensor":{"highlights":{"enabled":true}}}"#;
    assert_eq!(rows_on(&rig, on, &rows).unwrap(), vec![false, true, true, true, true, true]);
    // The contamination master off hides its components.
    let off = r#"{"contamination":{"enabled":false,"front":{"dust":{"enabled":true}}}}"#;
    assert!(!rows_on(&rig, off, &rows).unwrap()[3]);
    assert_eq!(rows_on(&rig, "", "primary\tnone\t\t"), Err(LENSED_INVALID_ARGUMENT));
}
