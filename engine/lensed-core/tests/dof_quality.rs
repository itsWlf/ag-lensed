// depthOfField.quality (docs/schema/depthoffield.md, Quality): each rung sets mode and the sample fields, "custom" keeps them, a section that names no quality draws as before the field existed, and a rig without the section starts at the default rung.
use lensed_core::rig::{depth_of_field_rung, Rig, DEPTH_OF_FIELD_DEFAULT_QUALITY, DEPTH_OF_FIELD_QUALITIES, DEPTH_OF_FIELD_RUNGS};
use serde_json::{json, Value};

fn rig_with(dof: Option<Value>) -> Rig {
    let mut raw = Rig::default_normalized().to_value();
    match dof {
        Some(d) => raw["depthOfField"] = d,
        None => {
            raw.as_object_mut().unwrap().remove("depthOfField");
        }
    }
    Rig::from_value(&raw).expect("rig")
}

// The fields a rung sets, as the normalized rig holds them.
fn fields(r: &Rig) -> (String, f64, u32, u32, u32, f64) {
    let d = &r.depth_of_field;
    (d.mode.clone(), d.band_px, d.node_px, d.pupil_samples, d.max_conv_radius_px, d.exact_threshold)
}

#[test]
fn each_rung_sets_its_fields() {
    assert_eq!(DEPTH_OF_FIELD_QUALITIES.len(), DEPTH_OF_FIELD_RUNGS.len() + 1);
    for (k, rung) in DEPTH_OF_FIELD_RUNGS.iter().enumerate() {
        assert_eq!(DEPTH_OF_FIELD_QUALITIES[k], rung.quality, "the rungs are listed lowest first");
        // Fields given beside a rung are replaced by the rung's.
        let r = rig_with(Some(json!({ "enabled": true, "quality": rung.quality, "mode": "full", "pupilSamples": 300, "nodePx": 17, "bandPx": 0.3, "maxConvRadiusPx": 500, "exactThreshold": 0.5 })));
        assert_eq!(r.depth_of_field.quality, rung.quality);
        assert_eq!(fields(&r), (rung.mode.to_string(), rung.band_px, rung.node_px, rung.pupil_samples, rung.max_conv_radius_px, rung.exact_threshold), "{}", rung.quality);
        assert!(r.depth_of_field.enabled, "the rung leaves enabled as it is");
    }
}

#[test]
fn the_rungs_rise_in_cost() {
    for w in DEPTH_OF_FIELD_RUNGS.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        assert!(b.pupil_samples >= a.pupil_samples && b.node_px <= a.node_px && b.band_px <= a.band_px && b.max_conv_radius_px >= a.max_conv_radius_px, "{} to {}", a.quality, b.quality);
    }
    assert_eq!(DEPTH_OF_FIELD_RUNGS.last().unwrap().mode, "full");
}

#[test]
fn custom_keeps_the_fields_set_by_hand() {
    let r = rig_with(Some(json!({ "enabled": true, "quality": "custom", "mode": "full", "pupilSamples": 300, "nodePx": 17, "bandPx": 0.3, "maxConvRadiusPx": 500, "exactThreshold": 0.5 })));
    assert_eq!(fields(&r), ("full".to_string(), 0.3, 17, 300, 500, 0.5));
    // A rig normalized again keeps them.
    assert_eq!(fields(&r.normalize().unwrap()), fields(&r));
}

#[test]
fn a_section_without_quality_draws_as_before() {
    // The values of a depthOfField section before the field existed: the rung "high", with the mode the section names.
    let high = depth_of_field_rung("high").unwrap();
    for mode in ["draft", "full"] {
        let r = rig_with(Some(json!({ "enabled": true, "mode": mode })));
        assert_eq!(r.depth_of_field.quality, "custom");
        assert_eq!(fields(&r), (mode.to_string(), high.band_px, high.node_px, high.pupil_samples, high.max_conv_radius_px, high.exact_threshold));
    }
    assert_eq!((high.band_px, high.node_px, high.pupil_samples, high.max_conv_radius_px, high.exact_threshold), (1.0, 192, 128, 64, 4.0));
    // A field the section names keeps its value.
    let r = rig_with(Some(json!({ "enabled": true, "pupilSamples": 32 })));
    assert_eq!((r.depth_of_field.pupil_samples, r.depth_of_field.node_px), (32, 192));
}

#[test]
fn a_rig_without_the_section_starts_at_the_default_rung() {
    let r = rig_with(None);
    let rung = depth_of_field_rung(DEPTH_OF_FIELD_DEFAULT_QUALITY).unwrap();
    assert_eq!(r.depth_of_field.quality, DEPTH_OF_FIELD_DEFAULT_QUALITY);
    assert_eq!(r.depth_of_field.pupil_samples, rung.pupil_samples);
    assert!(!r.depth_of_field.enabled);
    assert_eq!(Rig::default_normalized().depth_of_field.quality, DEPTH_OF_FIELD_DEFAULT_QUALITY);
}

#[test]
fn an_unknown_quality_is_refused() {
    let mut raw = Rig::default_normalized().to_value();
    raw["depthOfField"]["quality"] = json!("ultra");
    let e = Rig::from_value(&raw).unwrap_err();
    assert!(e.to_string().contains("depthOfField.quality"), "{e}");
}
