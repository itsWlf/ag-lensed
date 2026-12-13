//! The call of core/migrate.js.

use lensed_core::migrate;
use wasm_bindgen::prelude::*;

/// Upgrades a rig document given as JSON text to the current schema version and returns it as JSON text.
#[wasm_bindgen]
pub fn migrate_rig(rig_json: &str) -> Result<String, JsError> {
    let rig: serde_json::Value = serde_json::from_str(rig_json).map_err(|e| JsError::new(&format!("rig: invalid JSON: {e}")))?;
    migrate::migrate_rig(&rig).map(|v| v.to_string()).map_err(|e| JsError::new(&e))
}
