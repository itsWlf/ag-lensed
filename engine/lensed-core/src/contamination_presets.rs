//! Presets of rig.contamination (docs/schema/contamination.md, contamination presets): named sets of the front and rear element contamination fields for a host's preset menu (core/contaminationpresets.js).
//! Every value is an assumption chosen to look like a kind of dirty lens, not a measurement of one.
//! A preset sets the fields of CONTAMINATION_PRESET_FIELDS on both elements; the seeds, textures, and indices stay as the rig has them.

use serde_json::{json, Map, Value};

use crate::barrels::same_scalar;
use crate::rig::element_contamination;
use crate::util::truthy;

/// The fields a preset sets, per component of an element.
pub const CONTAMINATION_PRESET_FIELDS: [(&str, &[&str]); 5] = [
    ("dust", &["enabled", "level", "minSizeUm"]),
    ("scratches", &["enabled", "count", "lengthMm", "widthUm", "angle", "angleSpread", "arcRadiusMm", "strength"]),
    ("smudge", &["enabled", "radiusMm", "thicknessNm", "rmsNm", "wipeAngle", "ridgeCount"]),
    ("haze", &["enabled", "rmsNm", "correlationUm"]),
    ("drops", &["enabled", "coverage", "radiusMinMm", "radiusMaxMm", "contactAngle"]),
];

const ELEMENTS: [&str; 2] = ["front", "rear"];

/// One preset: its name, the label and the note a menu shows, and the values {front, rear} of CONTAMINATION_PRESET_FIELDS.
#[derive(Debug, Clone, PartialEq)]
pub struct ContaminationPreset {
    pub name: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub values: Value,
}

fn object(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

// The preset fields of one element, from the element defaults with the given components switched on and changed.
fn element(changes: Value) -> Value {
    let base = element_contamination(1);
    let mut out = Map::new();
    for (kind, fields) in CONTAMINATION_PRESET_FIELDS {
        let mut values = object(base.get(kind));
        let change = changes.get(kind);
        for (k, v) in object(change) {
            values.insert(k, v);
        }
        values.insert("enabled".into(), json!(change.is_some()));
        let picked: Map<String, Value> = fields.iter().map(|f| (f.to_string(), values.get(*f).cloned().unwrap_or(Value::Null))).collect();
        out.insert(kind.to_string(), Value::Object(picked));
    }
    Value::Object(out)
}

fn preset(name: &'static str, label: &'static str, note: &'static str, front: Value, rear: Value) -> ContaminationPreset {
    ContaminationPreset { name, label, note, values: json!({ "front": element(front), "rear": element(rear) }) }
}

/// The presets in the order a menu lists them, built once.
pub fn contamination_presets() -> &'static [ContaminationPreset] {
    static PRESETS: std::sync::OnceLock<Vec<ContaminationPreset>> = std::sync::OnceLock::new();
    PRESETS.get_or_init(build_presets)
}

fn build_presets() -> Vec<ContaminationPreset> {
    vec![
        preset("clean", "clean", "No dust, scratches, smudge, or haze on either element.", json!({}), json!({})),
        preset(
            "lightDust",
            "light dust",
            "A few particles on the front element: faint halos in defocused highlights.",
            json!({ "dust": { "level": 600 } }),
            json!({}),
        ),
        preset(
            "dusty",
            "dusty",
            "Dust on both elements: many halos and a dust shadow in the starburst.",
            json!({ "dust": { "level": 2000 } }),
            json!({ "dust": { "level": 1000 } }),
        ),
        preset(
            "fingerprint",
            "fingerprint smudge",
            "An oil smear on the front element: streaks of light across the wipe and a soft glow.",
            json!({ "smudge": { "radiusMm": 12, "thicknessNm": 400, "rmsNm": 60, "wipeAngle": 30, "ridgeCount": 40 } }),
            json!({}),
        ),
        preset(
            "scratched",
            "scratched",
            "Cleaning marks on the front element: each diffracts a streak across itself.",
            json!({ "scratches": { "count": 60, "lengthMm": 15, "widthUm": 4, "angle": 30, "angleSpread": 8, "arcRadiusMm": 150, "strength": 0.8 } }),
            json!({}),
        ),
        preset(
            "hazy",
            "hazy",
            "A fine film over both elements: a wide, low contrast glow around bright sources.",
            json!({ "haze": { "rmsNm": 10, "correlationUm": 2 } }),
            json!({ "haze": { "rmsNm": 5, "correlationUm": 2 } }),
        ),
        preset(
            "dirty",
            "dirty",
            "A neglected lens: dust, scratches, a smudge, and haze on the front element, and dust on the rear.",
            json!({
                "dust": { "level": 3000 },
                "scratches": { "count": 120, "lengthMm": 12, "widthUm": 5, "angle": 30, "angleSpread": 40, "arcRadiusMm": 150, "strength": 0.8 },
                "smudge": { "radiusMm": 15, "thicknessNm": 400, "rmsNm": 80, "wipeAngle": 60, "ridgeCount": 60 },
                "haze": { "rmsNm": 8, "correlationUm": 2 },
            }),
            json!({ "dust": { "level": 1500 } }),
        ),
        preset(
            "wet",
            "wet",
            "Water drops on the front element: soft disks of light around bright sources.",
            json!({ "drops": { "coverage": 0.05, "radiusMinMm": 0.2, "radiusMaxMm": 1.5, "contactAngle": 40 } }),
            json!({}),
        ),
    ]
}

// The element defaults of a rig: front seeds from 1, rear seeds from 11.
fn defaults(element: &str) -> Value {
    element_contamination(if element == "front" { 1 } else { 11 })
}

// A component of an element of a contamination section, when it is an object.
fn component<'a>(c: Option<&'a Value>, element: &str, kind: &str) -> Option<&'a Value> {
    c.and_then(|c| c.get(element)).and_then(|e| e.get(kind)).filter(|k| k.is_object())
}

/// The name of the preset whose fields a contamination section matches, "clean" when every component is off, or "custom" when none matches (`contaminationPresetOf`).
pub fn contamination_preset_of(contamination: Option<&Value>) -> &'static str {
    let c = contamination;
    let on = |e: &str, k: &str| truthy(component(c, e, k).and_then(|x| x.get("enabled")));
    if ELEMENTS.iter().all(|e| CONTAMINATION_PRESET_FIELDS.iter().all(|(k, _)| !on(e, k))) {
        return "clean";
    }
    for p in contamination_presets() {
        if p.name == "clean" {
            continue;
        }
        let same = ELEMENTS.iter().all(|e| {
            let d = defaults(e);
            CONTAMINATION_PRESET_FIELDS.iter().all(|(k, fields)| {
                let mut have = object(d.get(*k));
                for (key, v) in object(component(c, e, k)) {
                    have.insert(key, v);
                }
                let want = &p.values[*e][*k];
                // A component the preset leaves off matches any values while off.
                if !truthy(want.get("enabled")) {
                    return !truthy(have.get("enabled"));
                }
                fields.iter().all(|f| same_scalar(have.get(*f), want.get(*f)))
            })
        });
        if same {
            return p.name;
        }
    }
    "custom"
}

/// A contamination section with a preset's fields set on both elements and the section switched on; the other fields are kept (`withContaminationPreset`).
pub fn with_contamination_preset(contamination: Option<&Value>, name: &str) -> Result<Value, String> {
    let p = contamination_presets().iter().find(|p| p.name == name).ok_or_else(|| format!("withContaminationPreset: no preset {name}"))?;
    let c = contamination;
    let mut out = object(c);
    out.insert("enabled".into(), json!(true));
    for e in ELEMENTS {
        let mut element = object(c.and_then(|c| c.get(e)));
        let d = defaults(e);
        for (k, _) in CONTAMINATION_PRESET_FIELDS {
            let mut merged = object(d.get(k));
            for (key, v) in object(component(c, e, k)) {
                merged.insert(key, v);
            }
            for (key, v) in object(p.values[e].get(k)) {
                merged.insert(key, v);
            }
            element.insert(k.to_string(), Value::Object(merged));
        }
        out.insert(e.to_string(), Value::Object(element));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_with_a_preset_applied_is_named_by_it() {
        for p in contamination_presets() {
            let c = with_contamination_preset(Some(&json!({ "gain": 2, "front": { "dust": { "seed": 99 } } })), p.name).unwrap();
            assert_eq!(contamination_preset_of(Some(&c)), p.name);
            assert_eq!(c["gain"], json!(2));
            assert_eq!(c["front"]["dust"]["seed"], json!(99));
            assert_eq!(c["enabled"], json!(true));
        }
        assert_eq!(contamination_preset_of(None), "clean");
        assert_eq!(contamination_preset_of(Some(&json!({ "front": { "dust": { "enabled": true, "level": 123 } } }))), "custom");
        assert!(with_contamination_preset(None, "nope").is_err());
    }
}
