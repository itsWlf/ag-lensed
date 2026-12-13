// The rig warnings of an engine's rig (lensed_scene_rig_warnings): fields this build does not know, a focus clamped to the closest focus, and both cleared when their cause is gone.
// A pooled engine makes no GPU engine until it renders, so this test needs no GPU.

use lensed_ffi::*;
use std::ffi::{c_char, CString};
use std::path::PathBuf;

fn warnings(e: *mut LensedEngine) -> String {
    let mut n = 0usize;
    assert_eq!(unsafe { lensed_scene_rig_warnings(e, std::ptr::null_mut(), 0, &mut n) }, LENSED_OK);
    let mut buf = vec![0u8; n + 1];
    assert_eq!(unsafe { lensed_scene_rig_warnings(e, buf.as_mut_ptr() as *mut c_char, buf.len(), &mut n) }, LENSED_OK);
    buf.truncate(n);
    String::from_utf8(buf).unwrap()
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

#[test]
fn rig_warnings_name_unknown_fields_and_a_clamped_focus() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json");
    let mut rig: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let e = unsafe { lensed_engine_create_pooled(std::ptr::null()) };
    assert!(!e.is_null());
    unsafe {
        assert_eq!(lensed_scene_set_rig_json(e, c(&rig.to_string()).as_ptr()), LENSED_OK);
        assert_eq!(warnings(e), "");
        // An old rig field, as a rig saved with the gather method holds.
        rig["depthOfField"] = serde_json::json!({ "enabled": true, "gatherSamples": 64 });
        assert_eq!(lensed_scene_set_rig_json(e, c(&rig.to_string()).as_ptr()), LENSED_OK);
        assert_eq!(warnings(e), "depthOfField.gatherSamples: unknown field");
        // A focus override closer than the closest focus renders at the closest focus and warns.
        assert_eq!(lensed_scene_set_rig_overrides(e, c(r#"{"sensor":{"focusDistanceMm":300}}"#).as_ptr()), LENSED_OK);
        let w = warnings(e);
        let lines: Vec<&str> = w.lines().collect();
        assert_eq!(lines.len(), 2, "{w}");
        assert!(lines[1].starts_with("sensor.focusDistanceMm: 300 mm is closer than the closest focus; rendered at "), "{w}");
        // A focus in reach and a rig without the old field clear them.
        assert_eq!(lensed_scene_set_rig_overrides(e, c(r#"{"sensor":{"focusDistanceMm":2000}}"#).as_ptr()), LENSED_OK);
        assert_eq!(warnings(e), "depthOfField.gatherSamples: unknown field");
        rig["depthOfField"] = serde_json::json!({ "enabled": true });
        assert_eq!(lensed_scene_set_rig_json(e, c(&rig.to_string()).as_ptr()), LENSED_OK);
        assert_eq!(warnings(e), "");
        lensed_engine_destroy(e);
    }
}

#[test]
fn focus_for_depth_reads_the_engines_rig_under_its_overrides() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json");
    let text = std::fs::read_to_string(path).unwrap();
    let e = unsafe { lensed_engine_create_pooled(std::ptr::null()) };
    unsafe {
        let mut none = 0.0;
        assert_ne!(lensed_scene_focus_for_depth(e, 2000.0, &mut none), LENSED_OK, "no rig yet");
        assert_eq!(lensed_scene_set_rig_json(e, c(&text).as_ptr()), LENSED_OK);
        assert_eq!(lensed_scene_set_rig_overrides(e, c(r#"{"sensor":{"focusDistanceMm":700}}"#).as_ptr()), LENSED_OK);
        let (mut from_engine, mut from_doc) = (0.0, 0.0);
        assert_eq!(lensed_scene_focus_for_depth(e, 2000.0, &mut from_engine), LENSED_OK);
        assert_eq!(lensed_focus_for_depth(c(&text).as_ptr(), 2000.0, &mut from_doc), LENSED_OK);
        assert!((from_engine - from_doc).abs() < 1e-6, "{from_engine} against {from_doc}");
        assert!(from_engine > 1800.0 && from_engine < 2000.0, "{from_engine}");
        let mut far = 0.0;
        assert_eq!(lensed_scene_focus_for_depth(e, f64::INFINITY, &mut far), LENSED_OK);
        assert_eq!(far, 1e9);
        lensed_engine_destroy(e);
    }
}
