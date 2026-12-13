// Focusing of the 2x anamorphic lens files of US 9,341,827 B2 by lens.focus (docs/schema/motion.md).
// The patent's Certificate of Correction, Table 1, moves item 2 (surfaces S4 and S5, our 2 and 3) toward the object: the gap after S3 runs 36.814, 26.599, 16.553 mm and the gap after S5 6.883, 17.097, 27.144 mm at focus positions F1, F2, F3, object separations 999999, 1588, 740 mm.
// Table 2 gives the focal lengths eflY / eflX 42.47 / 21.47, 41.13 / 20.59, 39.94 / 19.81 mm and the squeeze 1.978, 1.998, 2.016 at F1, F2, F3.
// The element moves in front of the cylinders, so the cylinders see the beam they see from infinity and the foci of the x z and y z sections stay together.

use std::path::PathBuf;

use lensed_core::sensor::{paraxial_segment, Section};
use lensed_core::trace::medium_indices;
use lensed_core::{normalize_rig_value, paraxial_trace, Lens};
use serde_json::{json, Value};

const PATENT: &str = "lenses/patents/anamorphic/US9341827_Example01.json";

// The lens files that focus by the patent's element, each checked down to the patent's closest focus position F3, 740 mm from the first vertex (800 mm for the 75mm files, whose element meets its neighbor's edge at 775 mm), with the gap in front of the element (surface 1, or surface 3 for the 25mm and 28mm files, whose front group has one element more) and the least distance in mm the sensor plane alone puts between the section foci there.
const FILES: [(&str, f64, usize, f64); 15] = [
    (PATENT, 740.0, 1, 1.0),
    ("lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.50mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.75mm.json", 800.0, 1, 1.0),
    ("lenses/lookalike/elite-anamorphic-mk4/elite-anamorphic-mk4.40mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/arri-zeiss-master-anamorphic/arri-zeiss-master-anamorphic.35mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/arri-zeiss-master-anamorphic/arri-zeiss-master-anamorphic.75mm.json", 800.0, 1, 1.0),
    ("lenses/lookalike/atlas-lens-co-orion-series-anamorphic/atlas-lens-co-orion-series-anamorphic.65mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/cineovision-anamorphic/cineovision-anamorphic.25mm.json", 740.0, 3, 0.5),
    ("lenses/lookalike/cineovision-anamorphic/cineovision-anamorphic.35mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/cineovision-anamorphic/cineovision-anamorphic.50mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/hawk-v-lite-vintage-74-anamorphic/hawk-v-lite-vintage-74-anamorphic.28mm.json", 740.0, 3, 0.5),
    ("lenses/lookalike/panavision-auto-panatar-anamorphic/panavision-auto-panatar-anamorphic.40mm.json", 740.0, 1, 1.0),
    ("lenses/lookalike/panavision-auto-panatar-anamorphic/panavision-auto-panatar-anamorphic.50mm.json", 740.0, 1, 1.0),
];

// Largest distance in mm between the 550 nm paraxial images of the two sections of an axial point, at any distance checked.
const MAX_SPLIT_MM: f64 = 0.15;

fn lens_doc(rel: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    serde_json::from_str(&std::fs::read_to_string(path).expect("the lens file")).expect("the lens file as JSON")
}

fn lens_of(v: &Value) -> Lens {
    serde_json::from_value(v["lens"].clone()).unwrap()
}

// The rig of a lens file focused at `d` mm with the sensor plane automatic, focused on `plane`, or by the sensor plane alone when `groups` is false.
fn focused(rel: &str, d: f64, plane: &str, groups: bool) -> Value {
    let mut v = lens_doc(rel);
    v["sensor"]["focusDistanceMm"] = json!(d);
    v["sensor"]["z"] = json!("auto");
    v["sensor"]["focusPlane"] = json!(plane);
    if !groups {
        v["lens"].as_object_mut().unwrap().remove("focus");
    }
    normalize_rig_value(&v).unwrap_or_else(|e| panic!("{rel} at {d} mm: {e}"))
}

// The z of the 550 nm paraxial image of an axial point `d` mm in front of the first vertex, in one section.
fn image_z(lens: &Lens, d: f64, section: Section) -> f64 {
    let s = &lens.surfaces;
    let n = medium_indices(lens, 550.0).unwrap();
    let nu0 = if d >= 1e14 { 0.0 } else { n[0] / d };
    let r = paraxial_segment(s, &n, 0, s.len(), 1.0, nu0, section);
    s[s.len() - 1].vz() - r.y * n[s.len()] / r.nu
}

fn split(v: &Value, d: f64) -> f64 {
    let lens = lens_of(v);
    image_z(&lens, d, Section::X) - image_z(&lens, d, Section::Y)
}

#[test]
fn every_file_names_the_patent_element() {
    for (rel, _, gap, _) in FILES {
        let v = lens_doc(rel);
        assert_eq!(v["lens"]["focus"]["gaps"], json!([{ "surface": gap, "rate": -1 }, { "surface": gap + 2, "rate": 1 }]), "{rel}");
        let first_cylinder = v["lens"]["surfaces"].as_array().unwrap().iter().position(|s| s["type"] == "cylinder").unwrap();
        assert!(first_cylinder > gap + 2, "{rel}: the moving element lies in front of the cylinders");
    }
}

#[test]
fn the_section_foci_stay_together_from_infinity_to_close_focus() {
    for (rel, close, _, apart) in FILES {
        let mut far_split = None;
        for d in [1e15, 3000.0, 1588.0, 1000.0, 740.0].into_iter().filter(|&d| d >= close) {
            let best = focused(rel, d, "best", true);
            let s = split(&best, d);
            assert!(s.abs() <= MAX_SPLIT_MM, "{rel} at {d} mm: the section foci lie {s} mm apart");
            // On the paraxial focus plane the y z image lies on the sensor and the cylinders see the beam of infinity, so the split keeps its value at infinity.
            let para = focused(rel, d, "paraxial", true);
            let sp = split(&para, d);
            let at_far = *far_split.get_or_insert(sp);
            assert!((sp - at_far).abs() < 1e-6, "{rel} at {d} mm: paraxial split {sp} mm against {at_far} mm at infinity");
        }
        // The sensor plane alone parts the foci by more than `apart` at the closest distance.
        let sensor = focused(rel, close, "best", false);
        assert!(split(&sensor, close).abs() > apart, "{rel} at {close} mm with the sensor moving: {}", split(&sensor, close));
    }
}

#[test]
fn the_sensor_stays_in_place() {
    for (rel, close, _, _) in FILES {
        let far = focused(rel, 1e15, "best", true);
        assert_eq!(far["lens"]["focus"]["travel"], json!(0.0), "{rel}: no travel at infinity");
        let z_far = far["sensor"]["z"].as_f64().unwrap();
        let length = |v: &Value| v["lens"]["surfaces"].as_array().unwrap().iter().map(|s| s["thickness"].as_f64().unwrap()).sum::<f64>();
        for d in [3000.0, 1000.0, close] {
            let v = focused(rel, d, "best", true);
            let z = v["sensor"]["z"].as_f64().unwrap();
            assert!((z - z_far).abs() < 1e-9, "{rel} at {d} mm: sensor z {z} against {z_far}");
            assert!((length(&v) - length(&far)).abs() < 1e-9, "{rel} at {d} mm: the lens keeps its length");
            assert!(v["lens"]["focus"]["travel"].as_f64().unwrap() > 0.0, "{rel} at {d} mm");
        }
    }
}

#[test]
fn the_patent_rig_reaches_the_tabulated_focus_positions() {
    // Travel of item 2 from F1, and eflY, eflX, at F2 and F3 (Certificate of Correction, Tables 1 and 2).
    for (d, travel, efl_y, efl_x) in [(1588.0, 36.814 - 26.599, 41.13, 20.59), (740.0, 36.814 - 16.553, 39.94, 19.81)] {
        let v = focused(PATENT, d, "best", true);
        let t = v["lens"]["focus"]["travel"].as_f64().unwrap();
        assert!((t / travel - 1.0).abs() < 0.02, "at {d} mm: travel {t} mm against the patent's {travel} mm");
        let p = paraxial_trace(&lens_of(&v), 587.56).unwrap();
        assert!((p.efl.abs() / efl_y - 1.0).abs() < 0.005, "at {d} mm: eflY {} against {efl_y}", p.efl.abs());
        assert!((p.efl_x.abs() / efl_x - 1.0).abs() < 0.005, "at {d} mm: eflX {} against {efl_x}", p.efl_x.abs());
    }
}

#[test]
fn a_focus_closer_than_the_closest_renders_at_the_closest_and_warns() {
    for (rel, close, _, _) in FILES {
        let v = focused(rel, 100.0, "best", true);
        let closest = v["lens"]["focus"]["clamp"]["closestMm"].as_f64().unwrap_or_else(|| panic!("{rel}: no clamp at 100 mm"));
        assert!(closest > 100.0 && closest < close, "{rel}: closest focus {closest} mm");
        assert_eq!(v["sensor"]["focusDistanceMm"], json!(closest), "{rel}");
        let s = split(&v, closest);
        assert!(s.abs() <= MAX_SPLIT_MM, "{rel} at its closest focus {closest} mm: the section foci lie {s} mm apart");
        let warnings = lensed_core::validate_rig(&v).warnings;
        assert!(warnings.len() == 1 && warnings[0].starts_with("sensor.focusDistanceMm: 100 mm is closer than the closest focus; rendered at "), "{rel}: {warnings:?}");
    }
}

#[test]
fn the_files_load_as_stored() {
    for (rel, _, _, _) in FILES {
        normalize_rig_value(&lens_doc(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    }
}
