// The moving groups of lens.zoom and lens.focus (docs/schema/motion.md), on the Zoom-Nikkor of US 4,452,513, first embodiment.
// The patent's Table 1 prints the variable spacings at the two ends of the range: d5 3.034 to 43.150, d11 30.972 to 1.366, d14 16.708 to 6.198, and the focal length 80 to 195.2.

use std::path::PathBuf;

use lensed_core::{focus_z, normalize_rig_value, paraxial_trace, validate_rig, Lens};
use serde_json::{json, Value};

fn rig() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("lenses").join("zoom-nikkor-1981.80mm.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the lens file")).expect("the lens file as JSON")
}

fn thickness(rig: &Value, k: usize) -> f64 {
    rig["lens"]["surfaces"][k]["thickness"].as_f64().unwrap()
}

fn lens_of(rig: &Value) -> Lens {
    serde_json::from_value(rig["lens"].clone()).unwrap()
}

#[test]
fn the_zoom_reaches_the_tele_spacings_and_focal_length_the_patent_prints() {
    // Focused at infinity, where the first group has no travel.
    let mut doc = rig();
    doc["sensor"]["focusDistanceMm"] = json!(1e15);
    let wide = normalize_rig_value(&doc).unwrap();
    assert_eq!(thickness(&wide, 4), 3.034);
    assert_eq!(thickness(&wide, 10), 30.972);
    assert_eq!(thickness(&wide, 13), 14.708);
    assert_eq!(wide["lens"]["zoom"]["shift"], json!(0.0));
    let efl_wide = paraxial_trace(&lens_of(&wide), 550.0).unwrap().efl.abs();
    assert!((efl_wide - 80.0).abs() < 0.2, "wide focal length {efl_wide}");

    doc["lens"]["zoom"]["position"] = json!(1.0);
    let tele = normalize_rig_value(&doc).unwrap();
    assert_eq!(thickness(&tele, 4), 43.15);
    // The compensating pair lands within 0.05 mm of the printed spacings, the difference the catalog glasses make.
    assert!((thickness(&tele, 10) - 1.366).abs() < 0.05, "d11 {}", thickness(&tele, 10));
    assert!((thickness(&tele, 13) + 2.0 - 6.198).abs() < 0.05, "d14 {}", thickness(&tele, 13) + 2.0);
    let efl_tele = paraxial_trace(&lens_of(&tele), 550.0).unwrap().efl.abs();
    assert!((efl_tele - 195.2).abs() < 0.5, "tele focal length {efl_tele}");
    // The first and the fourth group stay in place: the three spacings keep their sum, and the sensor its distance behind the last surface.
    let sum = |r: &Value| thickness(r, 4) + thickness(r, 10) + thickness(r, 13);
    assert!((sum(&tele) - sum(&wide)).abs() < 1e-9);
    let behind = |r: &Value| r["sensor"]["z"].as_f64().unwrap() - r["lens"]["surfaces"].as_array().unwrap().last().unwrap()["vertexZ"].as_f64().unwrap();
    assert!((behind(&tele) - behind(&wide)).abs() < 1e-6, "back focal distance {} against {}", behind(&tele), behind(&wide));

    // A position between the ends keeps the image in place as well.
    doc["lens"]["zoom"]["position"] = json!(0.4);
    let mid = normalize_rig_value(&doc).unwrap();
    assert!((behind(&mid) - behind(&wide)).abs() < 1e-6);
    let efl_mid = paraxial_trace(&lens_of(&mid), 550.0).unwrap().efl.abs();
    assert!(efl_mid > efl_wide && efl_mid < efl_tele);
}

#[test]
fn focusing_moves_the_first_group_and_leaves_the_sensor_in_place() {
    let mut doc = rig();
    doc["sensor"]["focusDistanceMm"] = json!(1e15);
    let far = normalize_rig_value(&doc).unwrap();
    assert_eq!(far["lens"]["focus"]["travel"], json!(0.0));
    // The file's own focus distance, 1e9 mm, takes a travel far below a micrometer.
    let file = normalize_rig_value(&rig()).unwrap();
    assert!(file["lens"]["focus"]["travel"].as_f64().unwrap() < 1e-4);
    doc["sensor"]["focusDistanceMm"] = json!(2000.0);
    let near = normalize_rig_value(&doc).unwrap();
    let travel = near["lens"]["focus"]["travel"].as_f64().unwrap();
    assert!(travel > 1.0 && travel < 20.0, "travel {travel}");
    assert!((thickness(&near, 4) - 3.034 - travel).abs() < 1e-12);
    assert_eq!(thickness(&near, 10), 30.972);
    // The sensor keeps its distance behind the last surface, and the object at 2 m is imaged on it.
    let last = |r: &Value| r["lens"]["surfaces"].as_array().unwrap().last().unwrap()["vertexZ"].as_f64().unwrap();
    let z = |r: &Value| r["sensor"]["z"].as_f64().unwrap();
    assert!((z(&near) - last(&near) - (z(&far) - last(&far))).abs() < 1e-6);
    // The stop keeps its opening: the iris rule takes the wide open f-number of the prescription without travel, though the focal length has changed.
    let scale = |r: &Value| { let l = lens_of(r); lensed_core::lens_iris_scale(&l, &paraxial_trace(&l, 550.0).unwrap(), 5.6) };
    assert_eq!(scale(&near), scale(&far));
    assert_eq!(near["lens"]["focus"]["openFNumber"], far["lens"]["focus"]["openFNumber"]);
    let efl = |r: &Value| paraxial_trace(&lens_of(r), 550.0).unwrap().efl.abs();
    assert!((efl(&near) - efl(&far)).abs() > 1.0);
    // The plane of best focus of the object at 2 m through the rig's iris lies on the sensor (sensor.focusPlane "best").
    let l = lens_of(&near);
    let iris: lensed_core::rig::Iris = serde_json::from_value(near["iris"].clone()).unwrap();
    let open = near["lens"]["focus"]["openFNumber"].as_f64().unwrap();
    let image = lensed_core::best_focus_z(&l, 2000.0, 550.0, Some((&iris, (open / iris.f_number).min(1.0)))).unwrap();
    assert!((image - z(&near)).abs() < 1e-6, "image {image} against sensor {}", z(&near));
    // With sensor.focusPlane "paraxial" the paraxial image of the object lies on the sensor.
    doc["sensor"]["focusPlane"] = json!("paraxial");
    let near = normalize_rig_value(&doc).unwrap();
    let image = focus_z(&lens_of(&near), 2000.0, 550.0).unwrap();
    assert!((image - z(&near)).abs() < 1e-6, "paraxial image {image} against sensor {}", z(&near));
}

#[test]
fn a_moved_rig_normalizes_to_itself() {
    let mut doc = rig();
    doc["lens"]["zoom"]["position"] = json!(0.7);
    doc["sensor"]["focusDistanceMm"] = json!(3000.0);
    let once = normalize_rig_value(&doc).unwrap();
    let twice = normalize_rig_value(&once).unwrap();
    assert_eq!(once, twice);
    // A focus gap that the zoom does not set keeps its thickness without travel in `rest`.
    let mut unit = rig();
    unit["lens"].as_object_mut().unwrap().remove("zoom");
    unit["sensor"]["focusDistanceMm"] = json!(3000.0);
    let once = normalize_rig_value(&unit).unwrap();
    assert_eq!(once["lens"]["focus"]["gaps"][0]["rest"], json!(3.034));
    assert!(thickness(&once, 4) > 3.034);
    assert_eq!(once, normalize_rig_value(&once).unwrap());
}

#[test]
fn a_motion_names_an_air_gap_and_stays_within_reach() {
    let mut doc = rig();
    doc["lens"]["zoom"]["gaps"][0]["surface"] = json!(0);
    assert!(normalize_rig_value(&doc).unwrap_err().0.contains("not followed by air"));
    let mut doc = rig();
    doc["lens"]["zoom"]["position"] = json!(1.5);
    assert!(normalize_rig_value(&doc).unwrap_err().0.contains("lens.zoom.position"));
    // The first focusing alone does not reach an object 300 mm away.
    let mut doc = rig();
    doc["sensor"]["focusDistanceMm"] = json!(300.0);
    let r = normalize_rig_value(&doc);
    assert!(r.is_err() || r.unwrap()["lens"]["focus"]["travel"].as_f64().unwrap() > 20.0);
}

// The focus travel stops where the moving element's edge meets its neighbor's: the Kowa Cine Prominar Anamorphic 40mm lookalike moves its second element toward the first, whose rear surface and the element's front surface meet at their edges before their vertices do.
// A focus distance past that is refused with the error of a closing gap; one short of it loads.
#[test]
fn the_focus_travel_stops_where_the_edges_meet() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let at = |d: f64| {
        let mut v = raw.clone();
        v["sensor"]["focusDistanceMm"] = json!(d);
        normalize_rig_value(&v)
    };
    let near = at(440.0).expect("440 mm lies within reach");
    let s = near["lens"]["surfaces"].as_array().unwrap();
    // The edge gap at the smaller semi diameter: the gap at the vertices plus the sag of the element's front surface less the sag of the rear surface in front of it.
    let sag = |s: &Value, h: f64| {
        let r = s["radius"].as_f64().unwrap();
        r - r.signum() * (r * r - h * h).sqrt()
    };
    let h = s[1]["semiDiameter"].as_f64().unwrap().min(s[2]["semiDiameter"].as_f64().unwrap());
    let edge = s[1]["thickness"].as_f64().unwrap() + sag(&s[2], h) - sag(&s[1], h);
    assert!(edge > 0.0 && edge < 1.0, "edge gap at 440 mm: {edge} mm");
    assert!(s[1]["thickness"].as_f64().unwrap() > 1.0, "the vertex gap at 440 mm stays open: {}", s[1]["thickness"]);
    // A distance past the edges' contact renders at the closest focus, with the full travel, and warns with both distances.
    let clamped = at(420.0).expect("420 mm renders at the closest focus");
    let closest = clamped["lens"]["focus"]["clamp"]["closestMm"].as_f64().unwrap();
    assert_eq!(clamped["lens"]["focus"]["clamp"]["requestedMm"], json!(420.0));
    assert!(closest > 420.0 && closest < 440.0, "closest focus {closest} mm");
    assert_eq!(clamped["sensor"]["focusDistanceMm"], json!(closest));
    let c = clamped["lens"]["surfaces"].as_array().unwrap();
    let edge_c = c[1]["thickness"].as_f64().unwrap() + sag(&c[2], h) - sag(&c[1], h);
    assert!(edge_c.abs() < 1e-6, "the edges meet at the closest focus: {edge_c} mm");
    let warnings = validate_rig(&clamped).warnings;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let shown = warnings[0].strip_prefix("sensor.focusDistanceMm: 420 mm is closer than the closest focus; rendered at ").and_then(|w| w.strip_suffix(" mm"));
    assert!(shown.is_some_and(|v| (v.parse::<f64>().unwrap() - closest).abs() <= 0.05), "{warnings:?}");
    // The clamped rig at the closest focus itself renders the same lens.
    let limit = at(closest).expect("the closest focus lies within reach");
    let l = limit["lens"]["surfaces"].as_array().unwrap();
    for (a, b) in c.iter().zip(l) {
        assert!((a["thickness"].as_f64().unwrap() - b["thickness"].as_f64().unwrap()).abs() < 1e-6);
    }
    assert!(validate_rig(&limit).warnings.is_empty());
    // Normalizing the clamped rig again keeps the clamp and its warning; a distance within reach drops them.
    let again = normalize_rig_value(&clamped).unwrap();
    assert_eq!(again["lens"]["focus"]["clamp"], clamped["lens"]["focus"]["clamp"]);
    let mut back = clamped.clone();
    back["sensor"]["focusDistanceMm"] = json!(1000.0);
    let back = normalize_rig_value(&back).unwrap();
    assert!(back["lens"]["focus"].get("clamp").is_none());
    assert!(validate_rig(&back).warnings.is_empty());
}
