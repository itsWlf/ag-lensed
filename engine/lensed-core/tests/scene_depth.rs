// A scene's inputs.depth (docs/SCENE.md): what validate_scene accepts and refuses.

use lensed_core::scene::validate_scene;
use serde_json::{json, Value};

fn scene(inputs: Value) -> Value {
    json!({ "lensed": 1, "kind": "scene", "inputs": inputs })
}

#[test]
fn depth_layers_stand_alone_or_beside_a_plate() {
    let layers = json!([{ "path": "fg.exr" }, { "path": "bg.%04d.exr", "layer": null, "depthChannel": "Z" }, { "path": "plate.exr", "depth": 30 }]);
    for inputs in [
        json!({ "depth": { "layers": layers } }),
        json!({ "plate": { "path": "p.exr" }, "depth": { "layers": layers, "depthUnit": "cm", "depthInverse": true, "first": 1, "last": 10 } }),
    ] {
        let v = validate_scene(&scene(inputs));
        assert!(v.ok, "{:?}", v.errors);
        assert!(v.warnings.is_empty(), "{:?}", v.warnings);
    }
}

#[test]
fn bad_depth_layers_are_refused() {
    let cases = [
        (json!({ "depth": { "layers": [] } }), "inputs.depth.layers: must be an array of 1 to 3 layers"),
        (json!({ "depth": { "layers": [{ "path": "a" }, { "path": "b" }, { "path": "c" }, { "path": "d" }] } }), "inputs.depth.layers: must be an array of 1 to 3 layers"),
        (json!({ "depth": { "layers": [{ "path": "" }] } }), "inputs.depth.layers[0].path: must be a nonempty string"),
        (json!({ "depth": { "layers": [{ "path": "a", "depthChannel": 3 }] } }), "inputs.depth.layers[0].depthChannel: must be a string or null"),
        (json!({ "depth": { "layers": [{ "path": "a", "depth": 0 }] } }), "inputs.depth.layers[0].depth: must be a number > 0 or null"),
        (json!({ "depth": { "layers": [{ "path": "a", "depth": "far" }] } }), "inputs.depth.layers[0].depth: must be a number > 0 or null"),
        (json!({ "depth": { "layers": [{ "path": "a" }], "depthUnit": "furlong" } }), "inputs.depth.depthUnit: must be one of mm, cm, m, in, ft"),
        (json!({ "depth": { "layers": [{ "path": "a" }], "first": 5, "last": 2 } }), "inputs.depth.last: must be >= inputs.depth.first"),
        (json!({ "depth": { "layers": [{ "path": "a" }] }, "plate": { "path": "p" }, "sequence": { "pattern": "s.%04d.exr", "first": 1, "last": 2 } }), "inputs: must have at most one of plate or sequence"),
        (json!({}), "inputs: must have exactly one of plate or sequence"),
    ];
    for (inputs, want) in cases {
        let v = validate_scene(&scene(inputs.clone()));
        assert!(v.errors.iter().any(|e| e == want), "{inputs}: {:?}", v.errors);
    }
}

#[test]
fn an_unknown_depth_field_is_a_warning() {
    let v = validate_scene(&scene(json!({ "depth": { "layers": [{ "path": "a", "gamma": 2 }], "zoom": 1 } })));
    assert!(v.ok);
    assert!(v.warnings.iter().any(|w| w.contains("inputs.depth.zoom")), "{:?}", v.warnings);
    assert!(v.warnings.iter().any(|w| w.contains("inputs.depth.layers[0].gamma")), "{:?}", v.warnings);
}

#[test]
fn depth_from_and_its_fields_are_checked() {
    let layers = json!([{ "path": "a.exr" }]);
    for from in lensed_core::scene::DEPTH_FROM {
        let v = validate_scene(&scene(json!({ "depth": { "layers": layers, "depthFrom": from, "depthNormalized": true, "depthNear": 0, "depthFar": 12.5, "depthWhiteNear": false } })));
        assert!(v.ok && v.warnings.is_empty(), "{from}: {:?} {:?}", v.errors, v.warnings);
    }
    let cases = [
        (json!({ "depthFrom": "maya" }), "inputs.depth.depthFrom: must be one of auto, blender, arnold, karma, redshift, vray, unreal, nuke, custom"),
        (json!({ "depthNormalized": 1 }), "inputs.depth.depthNormalized: must be a boolean"),
        (json!({ "depthWhiteNear": "yes" }), "inputs.depth.depthWhiteNear: must be a boolean"),
        (json!({ "depthNear": -1 }), "inputs.depth.depthNear: must be a number >= 0 or null"),
        (json!({ "depthFar": "far" }), "inputs.depth.depthFar: must be a number >= 0 or null"),
    ];
    for (fields, want) in cases {
        let mut depth = json!({ "layers": layers });
        for (k, v) in fields.as_object().unwrap() {
            depth[k] = v.clone();
        }
        let v = validate_scene(&scene(json!({ "depth": depth })));
        assert!(v.errors.iter().any(|e| e == want), "{fields}: {:?}", v.errors);
    }
}
