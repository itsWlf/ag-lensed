//! Thin film coatings: layer materials, presets, and resolution of a surface coating (core/coatings.js).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::util::{as_str, get, is_num, is_object, num};

/// Largest number of layers in a `{type: "stack"}` coating; kernels/trace.wgsl declares the same COATING_MAX_LAYERS.
pub const MAX_COATING_LAYERS: usize = 16;

/// Dispersion of a layer material, wavelengths in micrometers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaterialFormula {
    /// n^2 = 1 + constant + sum of B lambda^2 / (lambda^2 - C^2) over terms [B, C], C in micrometers (refractiveindex.info formula 1).
    Sellmeier { constant: f64, terms: &'static [[f64; 2]] },
    /// n = sum of A lambda^p over terms [A, p] (refractiveindex.info formula 5).
    Cauchy { terms: &'static [[f64; 2]] },
}

/// One layer material with its source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub name: &'static str,
    pub formula: MaterialFormula,
    pub source: &'static str,
}

/// Layer materials, as `MATERIALS` in core/coatings.js; absorption is not modeled.
pub const MATERIALS: &[Material] = &[
    Material {
        name: "MgF2",
        formula: MaterialFormula::Sellmeier { constant: 0.0, terms: &[[0.48755108, 0.04338408], [0.39875031, 0.09461442], [2.3120353, 23.793604]] },
        source: "M. J. Dodge, Refractive properties of magnesium fluoride, Appl. Opt. 23, 1980 (1984), ordinary ray",
    },
    Material {
        name: "SiO2",
        formula: MaterialFormula::Sellmeier { constant: 0.0, terms: &[[0.6961663, 0.0684043], [0.4079426, 0.1162414], [0.8974794, 9.896161]] },
        source: "I. H. Malitson, J. Opt. Soc. Am. 55, 1205 (1965)",
    },
    Material {
        name: "Al2O3",
        formula: MaterialFormula::Sellmeier { constant: -0.723309, terms: &[[2.48375, 0.0911]] },
        source: "R. Boidin et al., Ceramics International 42, 1177 (2016), fit",
    },
    Material {
        name: "ZrO2",
        formula: MaterialFormula::Sellmeier { constant: 0.885798, terms: &[[2.52359, 0.16024]] },
        source: "R. A. Synowicki and T. E. Tiwald, Thin Solid Films 455, 248 (2004), fit",
    },
    Material {
        name: "TiO2",
        formula: MaterialFormula::Sellmeier { constant: 2.25051, terms: &[[1.96594, 0.28336]] },
        source: "T. Siefke et al., Adv. Opt. Mater. 4, 1780 (2016), fit",
    },
    Material {
        name: "Ta2O5",
        formula: MaterialFormula::Sellmeier { constant: 0.776843, terms: &[[2.53369, 0.18998]] },
        source: "L. Gao, F. Lemarchand, M. Lequime, Opt. Express 20, 15734 (2012), fit",
    },
    Material {
        name: "HfO2",
        formula: MaterialFormula::Cauchy { terms: &[[1.875, 0.0], [6.28e-3, -2.0], [5.8e-4, -4.0]] },
        source: "M. F. Al-Kuhaili, Opt. Mat. 27, 383 (2004)",
    },
];

/// Looks up a material by name.
pub fn material(name: &str) -> Option<&'static Material> {
    MATERIALS.iter().find(|m| m.name == name)
}

/// Index of a material at a wavelength in nanometers, None for an unknown name.
pub fn material_index(name: &str, lambda_nm: f64) -> Option<f64> {
    let m = material(name)?;
    let l = lambda_nm / 1000.0;
    Some(match m.formula {
        MaterialFormula::Cauchy { terms } => terms.iter().fold(0.0, |n, [a, p]| n + a * l.powf(*p)),
        MaterialFormula::Sellmeier { constant, terms } => {
            let l2 = l * l;
            let mut n2 = 1.0 + constant;
            for [b, c] in terms {
                n2 += (b * l2) / (l2 - c * c);
            }
            n2.sqrt()
        }
    })
}

/// One layer of a stack coating: exactly one of `material` or `n`, and its physical thickness in nanometers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoatingLayer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<f64>,
    #[serde(rename = "thicknessNm")]
    pub thickness_nm: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CoatingLayer {
    /// Index of the layer at a wavelength in nanometers (`layerIndex`).
    pub fn index_at(&self, lambda_nm: f64) -> f64 {
        match &self.material {
            Some(m) => material_index(m, lambda_nm).unwrap_or(f64::NAN),
            None => self.n.unwrap_or(f64::NAN),
        }
    }
}

fn default_lambda() -> f64 {
    550.0
}

/// A `surface.coating` value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Coating {
    /// Bare Fresnel reflection.
    #[default]
    None,
    /// One layer of index `n` with optical thickness of a quarter wave at `lambda` nanometers (Hullin 2011 section 4.2).
    Quarterwave {
        n: f64,
        #[serde(default = "default_lambda")]
        lambda: f64,
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
    /// A lossless multilayer listed from the outer medium to the substrate.
    Stack {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
        layers: Vec<CoatingLayer>,
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
    /// A preset name; normalization resolves it to its stack.
    Preset {
        name: String,
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
    /// A measured reflectance curve in air against wavelength, traced as its equivalent quarter wave layer (equivalent_layer).
    Table {
        #[serde(rename = "wavelengthsNm")]
        wavelengths_nm: Vec<f64>,
        reflectance: Vec<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
}

/// Largest reflectance a `{type: "table"}` coating may hold.
pub const MAX_TABLE_REFLECTANCE: f64 = 0.99;

/// Reflectance of a table at a wavelength: piecewise linear between the measured points, the end values held outside them.
/// The wavelengths are strictly increasing and the two lists have the same length of one or more, as coating_errors checks.
pub fn table_reflectance(wavelengths_nm: &[f64], reflectance: &[f64], lambda_nm: f64) -> f64 {
    let count = wavelengths_nm.len().min(reflectance.len());
    if count == 0 {
        return 0.0;
    }
    if lambda_nm <= wavelengths_nm[0] {
        return reflectance[0];
    }
    if lambda_nm >= wavelengths_nm[count - 1] {
        return reflectance[count - 1];
    }
    let hi = wavelengths_nm[..count].partition_point(|&w| w <= lambda_nm);
    let (w0, w1) = (wavelengths_nm[hi - 1], wavelengths_nm[hi]);
    let t = (lambda_nm - w0) / (w1 - w0);
    reflectance[hi - 1] + t * (reflectance[hi] - reflectance[hi - 1])
}

/// The single quarter wave layer at `lambda_nm` whose normal incidence reflectance from air onto a substrate of index `ns` is `r` (Macleod, Thin-Film Optical Filters, 4th ed., chapter 2).
/// A quarter wave layer of index n_e gives R = ((ns - n_e^2) / (ns + n_e^2))^2 from air, so n_e^2 = ns (1 + sqrt R) / (1 - sqrt R), the root at or above sqrt(ns).
/// Its physical thickness is lambda / (4 n_e).
pub fn equivalent_layer(r: f64, ns: f64, lambda_nm: f64) -> CoatingLayer {
    let rho = r.sqrt();
    let n = (ns * (1.0 + rho) / (1.0 - rho)).sqrt();
    CoatingLayer { material: None, n: Some(n), thickness_nm: lambda_nm / (4.0 * n), extra: Map::new() }
}

/// Physical thickness in nanometers of `qwot` quarter waves of optical thickness at `lambda_nm` in a material.
pub fn quarter_wave_nm_material(name: &str, lambda_nm: f64, qwot: f64) -> f64 {
    let n = material_index(name, lambda_nm).unwrap_or(f64::NAN);
    (qwot * lambda_nm) / (4.0 * n)
}

/// Physical thickness in nanometers of `qwot` quarter waves at `lambda_nm` in a layer of index n.
pub fn quarter_wave_nm(n: f64, lambda_nm: f64, qwot: f64) -> f64 {
    (qwot * lambda_nm) / (4.0 * n)
}

// JavaScript Math.round for the positive values the presets round.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn qw(material: &str, lambda_nm: f64, qwot: f64) -> Value {
    json!({ "material": material, "thicknessNm": js_round(quarter_wave_nm_material(material, lambda_nm, qwot) * 100.0) / 100.0 })
}

fn graded_layers(n0: f64, ns: f64, count: usize, total_nm: f64) -> Vec<Value> {
    (0..count)
        .map(|i| {
            let t = (i as f64 + 0.5) / count as f64;
            let n = n0 + (ns - n0) * (10.0 * t.powi(3) - 15.0 * t.powi(4) + 6.0 * t.powi(5));
            json!({ "n": js_round(n * 10000.0) / 10000.0, "thicknessNm": js_round((total_nm / count as f64) * 100.0) / 100.0 })
        })
        .collect()
}

/// Names of the coating presets in the order the rig panel lists them.
pub const COATING_PRESET_NAMES: &[&str] = &[
    "uncoated",
    "single-mgf2",
    "v-coat",
    "qhq-broadband",
    "multicoat-1970s",
    "broadband-modern",
    "vintage-amber-single",
    "vintage-amber-double",
    "vintage-magenta-single",
    "vintage-magenta-double",
    "nanostructure-graded",
];

/// The layers of a coating preset as JSON layer objects, air side first, or None for an unknown name.
pub fn preset_layers(name: &str) -> Option<Vec<Value>> {
    Some(match name {
        "uncoated" => vec![],
        "single-mgf2" => vec![qw("MgF2", 550.0, 1.0)],
        "v-coat" => vec![qw("MgF2", 550.0, 1.0), qw("Al2O3", 550.0, 1.0)],
        "qhq-broadband" => vec![qw("MgF2", 550.0, 1.0), qw("ZrO2", 550.0, 2.0), qw("Al2O3", 550.0, 1.0)],
        "multicoat-1970s" => vec![
            qw("MgF2", 510.0, 1.0),
            qw("ZrO2", 510.0, 2.0),
            qw("Al2O3", 510.0, 0.5),
            qw("ZrO2", 510.0, 0.25),
            qw("Al2O3", 510.0, 0.5),
            qw("ZrO2", 510.0, 2.0),
            qw("Al2O3", 510.0, 1.0),
        ],
        "broadband-modern" => {
            [("MgF2", 88.39), ("Ta2O5", 109.62), ("SiO2", 160.54), ("Ta2O5", 107.81), ("SiO2", 166.7), ("Ta2O5", 120.68), ("SiO2", 35.55), ("Ta2O5", 12.04)]
                .iter()
                .map(|(m, t)| json!({ "material": m, "thicknessNm": t }))
                .collect()
        }
        "vintage-amber-single" => vec![qw("MgF2", 450.0, 1.0)],
        "vintage-amber-double" => vec![qw("MgF2", 460.0, 1.0), qw("Al2O3", 460.0, 1.0)],
        "vintage-magenta-single" => vec![qw("MgF2", 515.0, 1.0)],
        "vintage-magenta-double" => vec![qw("MgF2", 515.0, 1.0), qw("Al2O3", 515.0, 1.0)],
        "nanostructure-graded" => graded_layers(1.02, 1.52, 12, 450.0),
        _ => return None,
    })
}

/// Resolves a `{type: "preset", name}` coating JSON value to `{type: "stack", preset: name, layers}`; any other value is returned unchanged (`resolveCoating`).
pub fn resolve_coating(coating: &Value) -> Value {
    if !is_object(Some(coating)) || as_str(get(Some(coating), "type")) != Some("preset") {
        return coating.clone();
    }
    let Some(name) = as_str(get(Some(coating), "name")) else { return coating.clone() };
    match preset_layers(name) {
        Some(layers) => json!({ "type": "stack", "preset": name, "layers": layers }),
        None => coating.clone(),
    }
}

/// Resolves a typed preset coating to its stack; other coatings are returned unchanged.
pub fn resolve_coating_typed(coating: &Coating) -> Coating {
    if let Coating::Preset { name, .. } = coating {
        if let Some(layers) = preset_layers(name) {
            let layers = layers.into_iter().filter_map(|l| serde_json::from_value(l).ok()).collect();
            return Coating::Stack { preset: Some(name.clone()), layers, extra: Map::new() };
        }
    }
    coating.clone()
}

/// Problems with a `surface.coating` JSON value, empty when it is valid (`coatingErrors`).
pub fn coating_errors(c: Option<&Value>) -> Vec<String> {
    let Some(Value::Object(m)) = c else { return vec!["must be an object".into()] };
    let ty = as_str(m.get("type"));
    match ty {
        Some("none") => vec![],
        Some("quarterwave") => {
            let mut errs = vec![];
            if !num(m.get("n")).is_some_and(|n| n >= 1.0) {
                errs.push("n: must be a number >= 1".into());
            }
            if !num(m.get("lambda")).is_some_and(|l| l > 0.0) {
                errs.push("lambda: must be a number > 0".into());
            }
            errs
        }
        Some("preset") => {
            if as_str(m.get("name")).is_some_and(|n| COATING_PRESET_NAMES.contains(&n)) {
                vec![]
            } else {
                vec![format!("name: must be one of {}", COATING_PRESET_NAMES.join(", "))]
            }
        }
        Some("stack") => {
            let mut errs = vec![];
            if m.contains_key("preset") && !matches!(m.get("preset"), Some(Value::String(_))) {
                errs.push("preset: must be a string".into());
            }
            let layers = match m.get("layers") {
                Some(Value::Array(a)) if a.len() <= MAX_COATING_LAYERS => a,
                _ => {
                    errs.push(format!("layers: must be an array of at most {MAX_COATING_LAYERS} layers"));
                    return errs;
                }
            };
            let names: Vec<&str> = MATERIALS.iter().map(|m| m.name).collect();
            for (i, layer) in layers.iter().enumerate() {
                let at = format!("layers[{i}]");
                let Value::Object(l) = layer else {
                    errs.push(format!("{at}: must be an object"));
                    continue;
                };
                let has_material = l.contains_key("material");
                let has_n = l.contains_key("n");
                if has_material == has_n {
                    errs.push(format!("{at}: needs exactly one of material or n"));
                } else if has_material && !as_str(l.get("material")).is_some_and(|n| material(n).is_some()) {
                    errs.push(format!("{at}.material: must be one of {}", names.join(", ")));
                } else if has_n && !num(l.get("n")).is_some_and(|n| n >= 1.0) {
                    errs.push(format!("{at}.n: must be a number >= 1"));
                }
                if !(is_num(l.get("thicknessNm")) && num(l.get("thicknessNm")).unwrap_or(-1.0) >= 0.0) {
                    errs.push(format!("{at}.thicknessNm: must be a number >= 0"));
                }
            }
            errs
        }
        Some("table") => table_errors(m),
        _ => vec!["type: must be none, quarterwave, preset, stack, or table".into()],
    }
}

// Problems with a `{type: "table"}` coating object.
fn table_errors(m: &Map<String, Value>) -> Vec<String> {
    let mut errs = vec![];
    if m.contains_key("anglesDeg") {
        errs.push("anglesDeg: angle columns are not supported yet".into());
    }
    if m.contains_key("source") && !matches!(m.get("source"), Some(Value::String(_))) {
        errs.push("source: must be a string".into());
    }
    let list = |key: &str| match m.get(key) {
        Some(Value::Array(a)) if !a.is_empty() => Some(a),
        _ => None,
    };
    let wavelengths = list("wavelengthsNm");
    let reflectance = list("reflectance");
    match wavelengths {
        None => errs.push("wavelengthsNm: must be an array of one or more numbers".into()),
        Some(a) => {
            let mut last = 0.0;
            for (i, v) in a.iter().enumerate() {
                match num(Some(v)) {
                    Some(w) if w > last => last = w,
                    Some(_) if i > 0 => {
                        errs.push(format!("wavelengthsNm[{i}]: must be greater than the one before"));
                        break;
                    }
                    _ => {
                        errs.push(format!("wavelengthsNm[{i}]: must be a number > 0"));
                        break;
                    }
                }
            }
        }
    }
    match reflectance {
        None => errs.push("reflectance: must be an array of one or more numbers".into()),
        Some(a) => {
            if let Some(i) = a.iter().position(|v| !num(Some(v)).is_some_and(|r| (0.0..=MAX_TABLE_REFLECTANCE).contains(&r))) {
                errs.push(format!("reflectance[{i}]: must be a number from 0 to {MAX_TABLE_REFLECTANCE}"));
            }
        }
    }
    if let (Some(w), Some(r)) = (wavelengths, reflectance) {
        if w.len() != r.len() {
            errs.push("reflectance: must have one value per wavelength".into());
        }
    }
    errs
}
