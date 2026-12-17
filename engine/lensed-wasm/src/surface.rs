//! Surfaces, coatings, and walls built from the loosely shaped objects the JavaScript side passes to the functions of core/trace.js.
//! A field a JavaScript function reads as `value || 0` is 0 when it is missing here.

use lensed_core::coatings::Coating;
use lensed_core::glass::Glass;
use lensed_core::lens::{Surface, SurfaceType, Wall};
use lensed_core::wallsurface as ws;
use serde_json::Value;

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn list(v: Option<&Value>) -> Option<Vec<f64>> {
    v.and_then(Value::as_array).map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())
}

/// A glass from a `surface.glass` value: air for a missing value, and a name the catalog does not hold for a value of no known shape, so the index lookup reports it.
pub fn glass_from_value(v: Option<&Value>) -> Glass {
    match v {
        None | Some(Value::Null) => Glass::air(),
        Some(Value::String(s)) => Glass::Name(s.clone()),
        Some(other) => serde_json::from_value(other.clone()).unwrap_or_else(|_| Glass::Name(other.to_string())),
    }
}

/// A coating from a `surface.coating` value; a value of no known shape is no coating.
pub fn coating_from_value(v: Option<&Value>) -> Coating {
    v.filter(|c| c.is_object()).and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or(Coating::None)
}

/// A surface from a JavaScript surface object.
/// A type the tracer has no surface for (the sensor plane and a wall of encounterSurface in core/trace.js) is a flat at its vertexZ, and a missing semi diameter is infinite.
pub fn surface_from_value(v: &Value) -> Surface {
    if let Ok(s) = serde_json::from_value::<Surface>(v.clone()) {
        return s;
    }
    let kind = match v.get("type").and_then(Value::as_str) {
        Some("sphere") => SurfaceType::Sphere,
        Some("stop") => SurfaceType::Stop,
        Some("asphere") => SurfaceType::Asphere,
        Some("cylinder") => SurfaceType::Cylinder,
        Some("biconic") => SurfaceType::Biconic,
        _ => SurfaceType::Flat,
    };
    let mut s = Surface::new(
        kind,
        num(v.get("radius")).unwrap_or(0.0),
        num(v.get("thickness")).unwrap_or(0.0),
        glass_from_value(v.get("glass")),
        num(v.get("semiDiameter")).unwrap_or(f64::INFINITY),
    );
    s.coating = coating_from_value(v.get("coating"));
    s.conic = num(v.get("conic"));
    s.coefficients = list(v.get("coefficients"));
    s.odd_coefficients = list(v.get("oddCoefficients"));
    s.a2 = num(v.get("a2"));
    s.axis = num(v.get("axis"));
    s.radius_x = num(v.get("radiusX"));
    s.radius_y = num(v.get("radiusY"));
    s.conic_x = num(v.get("conicX"));
    s.conic_y = num(v.get("conicY"));
    s.vertex_z = num(v.get("vertexZ"));
    s
}

/// A wall from the fields the wall functions of core/trace.js read: its radius, z range, reflectance, and roughness, with the smooth cylinder's surface.
pub fn wall_of(radius_mm: f64, z_start_mm: f64, z_end_mm: f64, reflectance: f64, roughness_nm: f64) -> Wall {
    Wall {
        radius_mm,
        z_start_mm,
        z_end_mm,
        reflectance,
        roughness_nm,
        waviness_rad: ws::WAVINESS_RAD_DEFAULT,
        waviness_mm: ws::WAVINESS_MM_DEFAULT,
        groove_mm: ws::GROOVE_MM_DEFAULT,
        groove_depth_um: ws::GROOVE_DEPTH_UM_DEFAULT,
        groove_orders: ws::GROOVE_ORDERS_DEFAULT,
        seed: ws::SEED_DEFAULT,
        extra: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_loose_surface_reads_missing_fields_as_the_javascript_does() {
        let s = surface_from_value(&json!({ "type": "sensor", "vertexZ": 42.5 }));
        assert_eq!(s.kind, SurfaceType::Flat);
        assert_eq!(s.vz(), 42.5);
        assert!(s.semi_diameter.is_infinite());
        let a = surface_from_value(&json!({ "type": "asphere", "radius": 30, "coefficients": [1e-6, null], "glass": { "n": 1.5 } }));
        assert_eq!(a.coefficients, Some(vec![1e-6, 0.0]));
        assert_eq!(a.glass, Glass::index(1.5, None));
        assert_eq!(coating_from_value(Some(&json!("none"))), Coating::None);
    }

    #[test]
    fn a_table_coating_reads_as_a_table() {
        let c = coating_from_value(Some(&json!({ "type": "table", "wavelengthsNm": [400, 700], "reflectance": [0.01, 0.02], "source": "measured" })));
        assert!(matches!(c, Coating::Table { ref wavelengths_nm, .. } if wavelengths_nm == &[400.0, 700.0]), "{c:?}");
        let s = surface_from_value(&json!({ "type": "sphere", "radius": 30, "thickness": 2, "glass": "N-BK7", "semiDiameter": 10, "coating": { "type": "table", "wavelengthsNm": [550], "reflectance": [0.01] } }));
        assert!(matches!(s.coating, Coating::Table { .. }), "{:?}", s.coating);
    }
}
