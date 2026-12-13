// The fields a saved scene file carries beyond the session state (docs/SCENE.md): the file table, the reading settings of a plate, the viewer settings, and the Render dialog's settings.

use lensed_core::scene::{normalize_scene, validate_scene};
use serde_json::{json, Value};

fn scene(extra: Value) -> Value {
    let mut s = json!({ "lensed": 1, "kind": "scene" });
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

#[test]
fn a_saved_scene_file_validates_without_warnings() {
    let s = scene(json!({
        "inputs": {
            "plate": { "path": "D:/shots/a.exr", "engine": "generic", "position": ["P.X", "P.Y", "P.Z"], "color": null, "cameraToWorld": "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1" },
            "depth": { "layers": [{ "path": "D:/shots/a.exr" }] }
        },
        "view": { "exposure": 1.5, "layers": null, "display": "clip", "desqueeze": false },
        "output": { "outputDir": "out/", "pattern": "{rig}.%04d.exr" },
        "files": [
            { "field": "/inputs/plate/path", "path": "D:/shots/a.exr", "relative": "a.exr" },
            { "field": "/inputs/depth/layers/0/path", "path": "D:/shots/a.exr", "relative": null }
        ]
    }));
    let v = validate_scene(&s);
    assert!(v.ok, "{:?}", v.errors);
    assert!(v.warnings.is_empty(), "{:?}", v.warnings);
    let n = normalize_scene(&s).unwrap();
    assert_eq!(n["files"], s["files"]);
    assert_eq!(n["output"], s["output"]);
    assert_eq!(n["view"]["display"], "clip");
    assert_eq!(n["inputs"]["plate"]["position"], json!(["P.X", "P.Y", "P.Z"]));
}

#[test]
fn a_scene_without_the_new_fields_keeps_them_absent() {
    let n = normalize_scene(&scene(json!({}))).unwrap();
    assert!(n.get("files").is_none());
    assert!(n.get("output").is_none());
    assert!(n["view"].get("display").is_none());
    assert!(n["view"].get("desqueeze").is_none());
}

#[test]
fn bad_file_fields_are_refused() {
    let cases = [
        (json!({ "files": {} }), "files: must be an array"),
        (json!({ "files": [3] }), "files[0]: must be an object"),
        (json!({ "files": [{ "field": "inputs/plate/path", "path": "a" }] }), "files[0].field: must be a JSON pointer starting with /"),
        (json!({ "files": [{ "field": "/inputs/plate/path", "path": "" }] }), "files[0].path: must be a nonempty string"),
        (json!({ "files": [{ "field": "/inputs/plate/path", "path": "a", "relative": 1 }] }), "files[0].relative: must be a string or null"),
        (json!({ "view": { "exposure": 0, "layers": null, "display": "gamma" } }), "view.display: must be one of rolloff, clip"),
        (json!({ "view": { "exposure": 0, "layers": null, "desqueeze": 1 } }), "view.desqueeze: must be a boolean"),
        (json!({ "output": 3 }), "output: must be null or an object"),
        (json!({ "inputs": { "plate": { "path": "a", "engine": 2 } } }), "inputs.plate.engine: must be a string"),
        (json!({ "inputs": { "plate": { "path": "a", "color": ["R", "G"] } } }), "inputs.plate.color: must be null or three channel names"),
        (
            json!({ "inputs": { "sequence": { "pattern": "s.%04d.exr", "first": 1, "last": 2, "position": [1, 2, 3] } } }),
            "inputs.sequence.position: must be null or three channel names",
        ),
        (
            json!({ "inputs": { "sequence": { "pattern": "s.%04d.exr", "first": 1, "last": 2, "cameraToWorld": [1] } } }),
            "inputs.sequence.cameraToWorld: must be a string",
        ),
    ];
    for (extra, want) in cases {
        let v = validate_scene(&scene(extra.clone()));
        assert!(v.errors.iter().any(|e| e == want), "{extra}: {:?}", v.errors);
    }
}

#[test]
fn a_newer_scene_is_refused_with_its_version() {
    let err = normalize_scene(&json!({ "lensed": 99, "kind": "scene" })).unwrap_err();
    assert!(err.to_string().contains("schema version 99 is newer than this build supports"), "{err}");
}
