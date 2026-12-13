// Shared helpers of the lensed-pack tests: the gate scenes of tools/gatescenes.mjs, built in Rust.

#![allow(dead_code)]

use std::path::PathBuf;

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::SceneInput;

// The repository root: LENSED_REPO, else two folders above this crate.
pub fn repo_dir() -> PathBuf {
    match std::env::var("LENSED_REPO") {
        Ok(d) => PathBuf::from(d),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
    }
}

// The raw Double Gauss rig the gate scenes use.
pub fn dgauss() -> serde_json::Value {
    let text = std::fs::read_to_string(repo_dir().join("lenses/dgauss.50mm.json")).expect("lenses/dgauss.50mm.json");
    serde_json::from_str(&text).unwrap()
}

// The gate scene as tools/gatescenes.mjs builds it, at frame 3.
pub fn gate_input(name: &str) -> SceneInput {
    let (scene, stages): (&str, &[&str]) = if name == "bare" { ("emitter", &[]) } else { (name, &STAGE_FLAGS) };
    gate::scene(scene, &dgauss(), stages, 512, 3).expect("gate scene")
}

// A gate scene of the Double Gauss rig with only the listed artifact sections enabled.
pub fn gate_input_with(scene: &str, stages: &[&str]) -> SceneInput {
    gate::scene(scene, &dgauss(), stages, 512, 3).expect("gate scene")
}
