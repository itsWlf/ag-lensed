//! Presets of lens.barrel (docs/schema/barrel.md, lens.barrel presets): named sets of the barrel's fields for a host's preset menu (core/barrels.js).
//! Every value is an assumption chosen to look like a kind of barrel, not a measurement of one; the clearance and the surface fields carry the look (wallsurface.rs), and the reflectance and roughness set the strength.
//! No preset sets a diffuse finish (lens.barrel.finish), which turns on the edge scatter and its cost; the finish stays as the rig has it.

use serde_json::{json, Map, Value};

use crate::rig::barrel_defaults;
use crate::util::truthy;

/// The fields a preset sets; the seed and the finish are left as the rig has them.
pub const BARREL_PRESET_FIELDS: [&str; 9] =
    ["enabled", "clearanceMm", "reflectance", "roughnessNm", "wavinessRad", "wavinessMm", "grooveMm", "grooveDepthUm", "grooveOrders"];

/// One preset: its name, the label and the note a menu shows, and the values of BARREL_PRESET_FIELDS.
#[derive(Debug, Clone, PartialEq)]
pub struct BarrelPreset {
    pub name: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub values: Value,
}

// BARREL_DEFAULTS of core/rig.js: the defaults of lens.barrel without the throat.
fn defaults() -> Map<String, Value> {
    let mut d = match barrel_defaults() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    d.remove("throat");
    d
}

#[allow(clippy::too_many_arguments)]
fn values(clearance: f64, reflectance: f64, roughness: f64, waviness_rad: f64, waviness_mm: f64, groove_mm: f64, groove_depth: f64, orders: u32) -> Value {
    json!({ "enabled": true, "clearanceMm": clearance, "reflectance": reflectance, "roughnessNm": roughness, "wavinessRad": waviness_rad, "wavinessMm": waviness_mm, "grooveMm": groove_mm, "grooveDepthUm": groove_depth, "grooveOrders": orders })
}

/// The presets in the order a menu lists them.
pub fn barrel_presets() -> Vec<BarrelPreset> {
    let d = defaults();
    let mut off = Map::new();
    for k in BARREL_PRESET_FIELDS {
        off.insert(k.to_string(), d.get(k).cloned().unwrap_or(Value::Null));
    }
    off.insert("enabled".into(), json!(false));
    vec![
        BarrelPreset { name: "off", label: "off", note: "No barrel: the light past the rims leaves the trace.", values: Value::Object(off) },
        BarrelPreset {
            name: "blackened",
            label: "blackened modern",
            note: "A modern cine barrel: flocked or matte black, 1 mm clear of the rims, so its reflections are dim and rarely reach the frame.",
            values: values(1.0, 0.02, 80.0, 0.0, 2.0, 0.1, 0.0, 6),
        },
        BarrelPreset {
            name: "anodized",
            label: "machined, anodized",
            note: "Turned aluminum, black anodized: a faint waviness breaks its rings into strands, and shallow turning marks color them.",
            values: values(0.5, 0.053, 55.0, 0.004, 2.0, 0.1, 0.3, 6),
        },
        BarrelPreset {
            name: "bare",
            label: "bare turned bore",
            note: "Unfinished turned metal close to the rims: bright rings with strong rainbow orders from the turning marks.",
            values: values(0.3, 0.3, 20.0, 0.002, 3.0, 0.1, 0.8, 8),
        },
        BarrelPreset {
            name: "vintage",
            label: "vintage, worn",
            note: "An old barrel with worn black paint: broken, colored arcs and streaks.",
            values: values(0.3, 0.1, 40.0, 0.02, 1.0, 0.1, 0.4, 6),
        },
        BarrelPreset {
            name: "rough",
            label: "rough cast",
            note: "A rough, uneven bore: its reflections spray into a fan of streaks.",
            values: values(0.3, 0.08, 40.0, 0.08, 0.8, 0.1, 0.0, 6),
        },
        BarrelPreset {
            name: "sweetSpot",
            label: "sweet spot",
            note: "Bright metal close to the rims, with fine, faint waviness and coarse turning marks: clean, evenly colored rings.",
            values: values(0.1, 0.3, 40.0, 0.01, 0.1, 1.0, 0.6, 15),
        },
    ]
}

/// Whether two JSON values are the same value as JavaScript's === compares numbers, strings, and booleans.
pub(crate) fn same_scalar(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        (Some(Value::Null), Some(Value::Null)) | (None, None) => true,
        _ => false,
    }
}

/// The name of the preset whose fields a barrel matches, "custom" when none does, or "off" for no barrel (`barrelPresetOf`).
pub fn barrel_preset_of(barrel: Option<&Value>) -> &'static str {
    let Some(barrel) = barrel.filter(|b| truthy(b.get("enabled"))) else { return "off" };
    let mut b = defaults();
    if let Value::Object(given) = barrel {
        for (k, v) in given {
            b.insert(k.clone(), v.clone());
        }
    }
    for p in barrel_presets() {
        if p.name != "off" && BARREL_PRESET_FIELDS.iter().all(|k| same_scalar(b.get(*k), p.values.get(*k))) {
            return p.name;
        }
    }
    "custom"
}

/// The barrel with a preset's fields applied over it; its seed and finish stay (`withBarrelPreset`).
pub fn with_barrel_preset(barrel: Option<&Value>, name: &str) -> Result<Value, String> {
    let preset = barrel_presets().into_iter().find(|p| p.name == name).ok_or_else(|| format!("withBarrelPreset: no preset {name}"))?;
    let mut out = defaults();
    if let Some(Value::Object(given)) = barrel {
        for (k, v) in given {
            out.insert(k.clone(), v.clone());
        }
    }
    if let Value::Object(v) = preset.values {
        for (k, v) in v {
            out.insert(k, v);
        }
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_barrel_with_a_preset_applied_is_named_by_it() {
        for p in barrel_presets() {
            let b = with_barrel_preset(Some(&json!({ "seed": 7, "finish": "ground" })), p.name).unwrap();
            assert_eq!(barrel_preset_of(Some(&b)), p.name);
            assert_eq!(b["seed"], json!(7));
            assert_eq!(b["finish"], json!("ground"));
        }
        assert_eq!(barrel_preset_of(None), "off");
        assert_eq!(barrel_preset_of(Some(&json!({ "enabled": true, "clearanceMm": 0.123 }))), "custom");
        assert!(with_barrel_preset(None, "nope").is_err());
    }
}
