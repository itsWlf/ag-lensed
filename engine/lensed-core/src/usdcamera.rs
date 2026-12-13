//! Compares a USD camera's authored lens values with the rig's lens, per time sample (core/usdcamera.js).
//! USD stores focalLength and the apertures in millimeters as authored, and focusDistance in scene units (docs/INPUTS.md).

use serde_json::{json, Value};

/// Relative difference between the camera's focal length and the lens efl above which a sample is reported as a mismatch.
pub const FOCAL_MISMATCH_TOLERANCE: f64 = 0.02;

/// Relative spread of a value over the samples below which it counts as constant.
pub const CONSTANT_TOLERANCE: f64 = 1e-4;

// {min, max, animated} of the finite values, or null when there is none.
fn range(values: impl Iterator<Item = f64>) -> Value {
    let finite: Vec<f64> = values.filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return Value::Null;
    }
    let min = finite.iter().copied().fold(f64::INFINITY, f64::min);
    let max = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let scale = min.abs().max(max.abs()).max(1e-12);
    json!({ "min": min, "max": max, "animated": (max - min) / scale > CONSTANT_TOLERANCE })
}

fn field(sample: &Value, key: &str) -> f64 {
    sample.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN)
}

/// Returns {focalMm, focusMm, fNumber, mismatches, verdict} for a camera's samples, each {time, focalLengthMm, focusDistance, fNumber} (`cameraLensReport`).
/// focalMm and fNumber are {min, max, animated} or null; focusMm is the same in millimeters (focusDistance times scene_unit_to_mm), null when no sample authors a focus distance above 0.
/// mismatches lists the samples whose focal length differs from lens_efl_mm by more than FOCAL_MISMATCH_TOLERANCE, as {time, focalLengthMm, ratio}.
/// verdict is "match" (constant focal length within tolerance of the lens), "mismatch" (constant but different), or "animated" (the focal length changes over the samples).
pub fn camera_lens_report(samples: &Value, lens_efl_mm: f64, scene_unit_to_mm: f64) -> Value {
    let empty = vec![];
    let list = samples.as_array().unwrap_or(&empty);
    let focal_mm = range(list.iter().map(|s| field(s, "focalLengthMm")));
    let focus_mm = range(list.iter().map(|s| {
        let d = field(s, "focusDistance");
        if d > 0.0 {
            d * scene_unit_to_mm
        } else {
            f64::NAN
        }
    }));
    let f_number = range(list.iter().map(|s| field(s, "fNumber")).map(|f| if f > 0.0 { f } else { f64::NAN }));
    let mut mismatches = vec![];
    for s in list {
        let focal = field(s, "focalLengthMm");
        if !(focal > 0.0) || !(lens_efl_mm > 0.0) {
            continue;
        }
        let ratio = focal / lens_efl_mm;
        if (ratio - 1.0).abs() > FOCAL_MISMATCH_TOLERANCE {
            mismatches.push(json!({ "time": s.get("time").cloned().unwrap_or(Value::Null), "focalLengthMm": s.get("focalLengthMm").cloned().unwrap_or(Value::Null), "ratio": ratio }));
        }
    }
    let animated = focal_mm.get("animated").and_then(Value::as_bool).unwrap_or(false);
    let verdict = if animated {
        "animated"
    } else if !mismatches.is_empty() {
        "mismatch"
    } else {
        "match"
    };
    json!({ "focalMm": focal_mm, "focusMm": focus_mm, "fNumber": f_number, "mismatches": mismatches, "verdict": verdict })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_match_a_mismatch_and_an_animated_focal_length() {
        let constant = json!([{ "time": 1, "focalLengthMm": 50.0, "focusDistance": 200.0, "fNumber": 2.8 }, { "time": 2, "focalLengthMm": 50.0 }]);
        let r = camera_lens_report(&constant, 50.4, 10.0);
        assert_eq!(r["verdict"], "match");
        assert_eq!(r["focusMm"]["min"], json!(2000.0));
        assert_eq!(camera_lens_report(&constant, 35.0, 10.0)["verdict"], "mismatch");
        let zoom = json!([{ "time": 1, "focalLengthMm": 35.0 }, { "time": 2, "focalLengthMm": 70.0 }]);
        assert_eq!(camera_lens_report(&zoom, 35.0, 10.0)["verdict"], "animated");
        assert_eq!(camera_lens_report(&json!(null), 35.0, 10.0)["focalMm"], Value::Null);
    }
}
