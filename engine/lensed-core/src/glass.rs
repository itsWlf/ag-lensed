//! Glass dispersion: catalog Sellmeier glasses and two term Cauchy fits from index and Abbe number (core/glass.js).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::util::{is_num, num};

/// One catalog glass: Sellmeier coefficients [B1, B2, B3, C1, C2, C3] (C in micrometers squared) and the catalog nd and vd.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatalogGlass {
    pub name: &'static str,
    pub sellmeier: [f64; 6],
    pub nd: f64,
    pub vd: f64,
}

const fn g(name: &'static str, sellmeier: [f64; 6], nd: f64, vd: f64) -> CatalogGlass {
    CatalogGlass { name, sellmeier, nd, vd }
}

/// Sellmeier coefficients from the SCHOTT optical glass catalog, Zemax AGF release 2017-01-20b, and the Ohara optical glass catalog.
/// Values transcribed from the copy in the refractiveindex.info database, as in core/glass.js.
/// Formula: n^2 = 1 + B1 L^2 / (L^2 - C1) + B2 L^2 / (L^2 - C2) + B3 L^2 / (L^2 - C3), L in micrometers.
pub const CATALOG: &[CatalogGlass] = &[
    g("N-BK7", [1.03961212, 0.231792344, 1.01046945, 0.00600069867, 0.0200179144, 103.560653], 1.5168, 64.17),
    g("N-BAK4", [1.28834642, 0.132817724, 0.945395373, 0.00779980626, 0.0315631177, 105.965875], 1.56883, 55.98),
    g("N-SK14", [0.936155374, 0.594052018, 1.04374583, 0.00461716525, 0.016885927, 103.736265], 1.60311, 60.6),
    g("N-SK16", [1.34317774, 0.241144399, 0.994317969, 0.00704687339, 0.0229005, 92.7508526], 1.62041, 60.32),
    g("N-SSK5", [1.59222659, 0.103520774, 1.05174016, 0.00920284626, 0.0423530072, 106.927374], 1.65844, 50.88),
    g("N-BAF10", [1.5851495, 0.143559385, 1.08521269, 0.00926681282, 0.0424489805, 105.613573], 1.67003, 47.11),
    g("N-LAK9", [1.46231905, 0.344399589, 1.15508372, 0.00724270156, 0.0243353131, 85.4686868], 1.691, 54.71),
    g("N-LAK8", [1.33183167, 0.546623206, 1.19084015, 0.00620023871, 0.0216465439, 82.5827736], 1.713, 53.83),
    g("N-LAF3", [1.73155854, 0.150874455, 1.06586596, 0.00953833914, 0.0407887211, 98.0758545], 1.717, 47.96),
    g("N-LAF7", [1.74028764, 0.226710554, 1.32525548, 0.010792558, 0.0538626639, 106.268665], 1.7495, 34.82),
    g("N-LAF21", [1.87134529, 0.25078301, 1.22048639, 0.0093332228, 0.0345637762, 83.2404866], 1.788, 47.49),
    g("N-LASF44", [1.78897105, 0.38675867, 1.30506243, 0.00872506277, 0.0308085023, 92.7743824], 1.8042, 46.5),
    g("F2", [1.34533359, 0.209073176, 0.937357162, 0.00997743871, 0.0470450767, 111.886764], 1.62004, 36.37),
    g("F5", [1.3104463, 0.19603426, 0.96612977, 0.00958633048, 0.0457627627, 115.011883], 1.60342, 38.03),
    g("SF1", [1.55912923, 0.284246288, 0.968842926, 0.0121481001, 0.0534549042, 112.174809], 1.71736, 29.51),
    g("SF2", [1.40301821, 0.231767504, 0.939056586, 0.0105795466, 0.0493226978, 112.405955], 1.64769, 33.85),
    g("SF5", [1.46141885, 0.247713019, 0.949995832, 0.0111826126, 0.0508594669, 112.041888], 1.6727, 32.21),
    g("N-SF1", [1.60865158, 0.237725916, 1.51530653, 0.0119654879, 0.0590589722, 135.521676], 1.71736, 29.62),
    g("N-SF5", [1.52481889, 0.187085527, 1.42729015, 0.011254756, 0.0588995392, 129.141675], 1.67271, 32.25),
    g("N-SF6", [1.77931763, 0.338149866, 2.08734474, 0.0133714182, 0.0617533621, 174.01759], 1.80518, 25.36),
    g("N-SF10", [1.62153902, 0.256287842, 1.64447552, 0.0122241457, 0.0595736775, 147.468793], 1.72828, 28.53),
    g("N-SF11", [1.73759695, 0.313747346, 1.89878101, 0.013188707, 0.0623068142, 155.23629], 1.78472, 25.68),
    g("N-SF15", [1.57055634, 0.218987094, 1.50824017, 0.0116507014, 0.0597856897, 132.709339], 1.69892, 30.2),
    // Fluor and phosphate crowns, Schott.
    g("N-FK51A", [0.971247817, 0.216901417, 0.904651666, 0.00472301995, 0.0153575612, 168.68133], 1.48656, 84.47),
    g("N-FK58", [0.738042712, 0.363371967, 0.989296264, 0.00339065607, 0.0117551189, 212.842145], 1.456, 90.9),
    g("N-PK52A", [1.029607, 0.1880506, 0.736488165, 0.00516800155, 0.0166658798, 138.964129], 1.497, 81.61),
    // Ohara.
    g("S-FPL51", [1.17010505, 0.0475710783, 0.763832445, 0.00616203924, 0.0263372876, 141.882642], 1.496999, 81.545888),
    g("S-FPL53", [0.983532327, 0.069568814, 1.11409238, 0.00492234955, 0.0193581091, 264.275294], 1.43875, 94.946025),
    g("S-FPM2", [0.761242785, 0.747033375, 0.938928947, 0.00321174095, 0.0140234423, 139.52353], 1.59522, 67.735723),
];

/// Helium d line used by glass catalogs for nd, in nanometers.
pub const LINE_D: f64 = 587.5618;
/// Hydrogen F line, in nanometers.
pub const LINE_F: f64 = 486.1327;
/// Hydrogen C line, in nanometers.
pub const LINE_C: f64 = 656.2725;

// Anchor wavelengths for the Cauchy fit of `{n, v}` glasses, as given in docs/MODULES.md.
const CAUCHY_D: f64 = 587.6;
const CAUCHY_F: f64 = 486.1;
const CAUCHY_C: f64 = 656.3;

/// Looks up a catalog glass by name.
pub fn catalog(name: &str) -> Option<&'static CatalogGlass> {
    CATALOG.iter().find(|g| g.name == name)
}

/// A `surface.glass` value: "air" or a catalog name, `{n, v}` (v optional), or `{sellmeier}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Glass {
    /// "air" or a catalog name.
    Name(String),
    /// Six Sellmeier coefficients [B1, B2, B3, C1, C2, C3], C in micrometers squared.
    Sellmeier {
        sellmeier: [f64; 6],
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
    /// Index at 587.6 nm and an optional Abbe number.
    Index {
        n: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        v: Option<f64>,
        #[serde(flatten)]
        extra: Map<String, Value>,
    },
}

impl Default for Glass {
    fn default() -> Self {
        Glass::Name("air".into())
    }
}

impl Glass {
    /// Air.
    pub fn air() -> Self {
        Glass::default()
    }

    /// `{n, v}` with no extra fields.
    pub fn index(n: f64, v: Option<f64>) -> Self {
        Glass::Index { n, v, extra: Map::new() }
    }

    /// True when the glass is air.
    pub fn is_air(&self) -> bool {
        matches!(self, Glass::Name(n) if n == "air")
    }
}

/// Error for a glass value the catalog does not know.
#[derive(Debug, Clone, PartialEq)]
pub struct GlassError(pub String);

impl std::fmt::Display for GlassError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GlassError {}

/// Sellmeier index for coefficients [B1, B2, B3, C1, C2, C3] at a wavelength in nanometers.
pub fn sellmeier_index(c: &[f64; 6], lambda_nm: f64) -> f64 {
    let l2 = (lambda_nm / 1000.0) * (lambda_nm / 1000.0);
    let n2 = 1.0 + (c[0] * l2) / (l2 - c[3]) + (c[1] * l2) / (l2 - c[4]) + (c[2] * l2) / (l2 - c[5]);
    n2.sqrt()
}

/// Two Cauchy coefficients [A, B] (B in micrometers squared) for index n at 587.6 nm and Abbe number v.
/// The fit satisfies n(587.6) = n and n(486.1) - n(656.3) = (n - 1) / v.
pub fn cauchy_coefficients(n: f64, v: f64) -> [f64; 2] {
    let i_f = 1.0 / (CAUCHY_F / 1000.0).powi(2);
    let i_c = 1.0 / (CAUCHY_C / 1000.0).powi(2);
    let i_d = 1.0 / (CAUCHY_D / 1000.0).powi(2);
    let b = (n - 1.0) / (v * (i_f - i_c));
    let a = n - b * i_d;
    [a, b]
}

/// Refractive index of a glass at a wavelength in nanometers; air is 1 at every wavelength.
pub fn index_at(glass: &Glass, lambda_nm: f64) -> Result<f64, GlassError> {
    match glass {
        Glass::Name(name) if name == "air" => Ok(1.0),
        Glass::Name(name) => {
            catalog(name).map(|c| sellmeier_index(&c.sellmeier, lambda_nm)).ok_or_else(|| GlassError(format!("glass: unknown catalog name \"{name}\"")))
        }
        Glass::Sellmeier { sellmeier, .. } => Ok(sellmeier_index(sellmeier, lambda_nm)),
        Glass::Index { n, v, .. } => match v {
            None => Ok(*n),
            Some(v) => {
                let [a, b] = cauchy_coefficients(*n, *v);
                let l = lambda_nm / 1000.0;
                Ok(a + b / (l * l))
            }
        },
    }
}

/// (nd, vd) computed from the glass dispersion at the catalog d, F, and C lines.
pub fn nd_vd(glass: &Glass) -> Result<(f64, f64), GlassError> {
    let nd = index_at(glass, LINE_D)?;
    let dn = index_at(glass, LINE_F)? - index_at(glass, LINE_C)?;
    Ok((nd, if dn == 0.0 { f64::INFINITY } else { (nd - 1.0) / dn }))
}

/// Problems with a `surface.glass` JSON value, empty when it is valid (`glassErrors`).
pub fn glass_errors(glass: Option<&Value>) -> Vec<String> {
    let shape = || vec!["must be \"air\", a catalog name, {n, v}, or {sellmeier}".to_string()];
    match glass {
        Some(Value::String(s)) if s == "air" => vec![],
        Some(Value::String(s)) => {
            if catalog(s).is_some() {
                vec![]
            } else {
                vec![format!("unknown catalog glass \"{s}\"")]
            }
        }
        Some(Value::Object(m)) => {
            if let Some(s) = m.get("sellmeier") {
                let ok = matches!(s, Value::Array(a) if a.len() == 6 && a.iter().all(|x| is_num(Some(x))));
                return if ok { vec![] } else { vec!["sellmeier must be six finite numbers".into()] };
            }
            if m.contains_key("n") {
                let mut errs = vec![];
                if !num(m.get("n")).is_some_and(|n| n >= 1.0) {
                    errs.push("n must be a number >= 1".into());
                }
                if m.contains_key("v") && !num(m.get("v")).is_some_and(|v| v > 0.0) {
                    errs.push("v must be a number > 0".into());
                }
                return errs;
            }
            shape()
        }
        _ => shape(),
    }
}
