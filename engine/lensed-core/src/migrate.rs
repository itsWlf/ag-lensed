//! Rig schema migrations: upgrades an older rig document to the current schema version (core/migrate.js).

use serde_json::{json, Value};

use crate::rig::RIG_VERSION;
use crate::util::{get, is_object, js_num};

// Appends one line to meta.migrations, creating meta and the array if either is missing.
fn note(rig: &mut Value, text: &str) {
    if !is_object(get(Some(rig), "meta")) {
        rig["meta"] = json!({});
    }
    if !matches!(get(get(Some(rig), "meta"), "migrations"), Some(Value::Array(_))) {
        rig["meta"]["migrations"] = json!([]);
    }
    if let Some(Value::Array(a)) = rig.pointer_mut("/meta/migrations") {
        a.push(json!(text));
    }
}

// Upgrades a schema version 0 document, or one with no lensed field, to version 1.
fn migrate_v0_to_v1(mut out: Value) -> Value {
    let render = get(Some(&out), "render");
    let ratio_era = !is_object(render) || get(render, "primarySource").is_none();
    let min_energy_is_number = matches!(get(get(Some(&out), "ghosts"), "minEnergy"), Some(Value::Number(_)));
    if is_object(get(Some(&out), "ghosts")) && min_energy_is_number && ratio_era {
        out["ghosts"]["minEnergy"] = json!(1e-5);
        note(
            &mut out,
            "ghosts.minEnergy was an energy ratio before schema version 1; reset to the current default (1e-5) because it now means a minimum rendered value in the ghost layer.",
        );
    }

    if is_object(get(Some(&out), "render")) && get(get(Some(&out), "render"), "primarySource").and_then(Value::as_str) == Some("plate") {
        out["render"]["primarySource"] = json!("none");
        note(&mut out, "render.primarySource: \"plate\" renamed to \"none\" (the loaded plate is now its own layer, drawn independent of this field).");
    }

    if let Some(Value::Object(render)) = out.get_mut("render") {
        if render.remove("sourceSamples").is_some() {
            note(&mut out, "render.sourceSamples removed; it is no longer part of the rig.");
        }
    }

    if is_object(get(Some(&out), "sensor")) && get(get(Some(&out), "sensor"), "rows").and_then(Value::as_f64) == Some(1080.0) {
        out["sensor"]["rows"] = json!(1280);
        note(&mut out, "sensor.rows: old default 1080 updated to the current default 1280.");
    }

    let mut added: Vec<&str> = vec![];
    let r = Some(&out);
    let sources = get(r, "sources");
    if is_object(sources) {
        if get(sources, "overscan").is_none() {
            added.push("sources.overscan");
        }
        if !is_object(get(sources, "track")) {
            added.push("sources.track");
        }
        if !is_object(get(sources, "usd")) {
            added.push("sources.usd");
        }
        if get(sources, "plateSqueeze").is_none() {
            added.push("sources.plateSqueeze");
        }
    }
    if get(r, "glare").is_none() {
        added.push("glare");
    }
    let sensor = get(r, "sensor");
    if is_object(sensor) {
        if get(sensor, "reflectance").is_none() {
            added.push("sensor.reflectance");
        }
        if !is_object(get(sensor, "irCut")) {
            added.push("sensor.irCut");
        }
        if !is_object(get(sensor, "bloom")) {
            added.push("sensor.bloom");
        }
        if !is_object(get(sensor, "halation")) {
            added.push("sensor.halation");
        }
        if !is_object(get(sensor, "photosite")) {
            added.push("sensor response (photosite, olpf, mosaic, noise, grain, highlights)");
        }
        if !is_object(get(sensor, "dust")) {
            added.push("sensor.dust");
        }
    }
    let starburst = get(r, "starburst");
    if is_object(starburst) && get(starburst, "size").is_none() {
        added.push("starburst.size and starburst.falloff");
    }
    let render = get(r, "render");
    if is_object(render) && get(render, "ghostScale").is_none() {
        added.push("render.ghostScale");
    }
    let ghosts = get(r, "ghosts");
    if is_object(ghosts) && get(ghosts, "cullPeakFraction").is_none() {
        added.push("ghosts.cullPeakFraction");
    }
    if get(r, "lensBlur").is_none() {
        added.push("lensBlur");
    }
    if get(r, "contamination").is_none() {
        added.push("contamination");
    }
    if is_object(render) && get(render, "colorspace").is_none() {
        added.push("render.colorspace");
    }
    if !added.is_empty() {
        let text = format!("Fields filled with their current defaults: {}.", added.join(", "));
        note(&mut out, &text);
    }

    out["lensed"] = json!(1);
    out
}

/// Upgrades a rig document to the current schema version (RIG_VERSION), one version step at a time (`migrateRig`).
/// A non object is returned unchanged; a document already at the current version is returned as a copy with no notes.
/// Fails when the version is newer than this build knows or has no migration step.
pub fn migrate_rig(rig: &Value) -> Result<Value, String> {
    if !is_object(Some(rig)) {
        return Ok(rig.clone());
    }
    let mut out = rig.clone();
    let mut version = match out.get("lensed") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    };
    if version > RIG_VERSION as f64 {
        return Err(format!("lensed: schema version {} is newer than this build supports (up to {RIG_VERSION})", js_num(version)));
    }
    while version < RIG_VERSION as f64 {
        if version == 0.0 {
            out = migrate_v0_to_v1(out);
            version = 1.0;
        } else {
            return Err(format!("lensed: no migration from schema version {}", js_num(version)));
        }
    }
    Ok(out)
}
