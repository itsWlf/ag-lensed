//! The calls of core/animation.js.

use lensed_core::animation;
use serde_json::{json, Map, Value};
use wasm_bindgen::prelude::*;

fn thrown(message: String) -> JsError {
    JsError::new(&message)
}

fn parse(text: &str, what: &str) -> Result<Value, JsError> {
    serde_json::from_str(text).map_err(|e| thrown(format!("{what}: invalid JSON: {e}")))
}

fn inputs(text: &str) -> Result<Map<String, Value>, JsError> {
    match parse(text, "inputs")? {
        Value::Object(m) => Ok(m),
        Value::Null => Ok(Map::new()),
        _ => Err(thrown("inputs: must be a JSON object or null".into())),
    }
}

/// The animated values of a rig document at a frame, as JSON text: a list of [path, value], one per enabled channel that has a value.
#[wasm_bindgen]
pub fn animation_values(rig_json: &str, frame: f64, inputs_json: &str) -> Result<String, JsError> {
    let values = animation::values_at(&parse(rig_json, "rig")?, frame, &inputs(inputs_json)?).map_err(thrown)?;
    Ok(json!(values).to_string())
}

/// The rig document at a frame, as JSON text: the document with the value of every enabled channel written at its path.
#[wasm_bindgen]
pub fn animation_document(rig_json: &str, frame: f64, inputs_json: &str) -> Result<String, JsError> {
    Ok(animation::document_at(&parse(rig_json, "rig")?, frame, &inputs(inputs_json)?).map_err(thrown)?.to_string())
}

/// The names of the inputs the enabled channels of a rig document read, as a JSON array.
#[wasm_bindgen]
pub fn animation_inputs(rig_json: &str) -> Result<String, JsError> {
    Ok(json!(animation::input_names(&parse(rig_json, "rig")?).map_err(thrown)?).to_string())
}
