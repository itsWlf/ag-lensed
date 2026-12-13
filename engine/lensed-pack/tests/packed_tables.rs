// Packed table regression check: packs each gate scene of the Double Gauss on the CPU and compares a digest of every table of the packed scene with tests/fixtures/packed_tables.json.
// A table's digest is its length in bytes and an FNV-1a 64 bit checksum of its bytes; a float32 table also records the sum and the largest of its values, and a float16 table those of its values read as float16, so a failure says how far the table moved.
// The scenes are those of lensed_pack::gate: bare, emitter, plate, relensed, lamps, field, edge, many (64 emitters), and textured (with its image read from the repository).
// Regenerate the fixture after a change that is meant to move the tables, and say in the commit why they moved:
//   LENSED_WRITE_PACKED_TABLES=1 cargo test --release -p lensed-pack --test packed_tables
// The packer is deterministic: two packs of one scene give the same bytes, which the test also checks.
// The checksums hold for the operating system the fixture records (`os`): the packer calls the platform's sin, cos, exp, and log, whose last bits differ between C libraries.
// On another system the test compares the lengths exactly and the sums and largest values of the float tables within FOREIGN_TOLERANCE, and prints that it did.

mod common;

use std::collections::BTreeMap;

use common::*;
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::pack_scene;
use serde_json::{json, Map, Value};

const SCENES: &[&str] = &["bare", "emitter", "plate", "relensed", "lamps", "field", "edge", "many", "textured"];

// Emitters of the many scene.
const MANY: usize = 64;

// Largest relative difference of a float table's sum or largest value on an operating system other than the fixture's.
const FOREIGN_TOLERANCE: f64 = 1e-6;

// The tables whose bytes are float16 values: the starburst pattern levels and the lens blur atlas (rgba16float textures).
fn is_half(path: &str) -> bool {
    path.contains(".levels.") || path.ends_with("atlas.data")
}

// The tables whose bytes are float32 values; the halo tables also hold an integer word per halo, which reads as a float32 near 0.
fn is_float(path: &str) -> bool {
    const FLOAT: &[&str] = &[
        "plate.rgba", "discs", "segs", "halos", "kernel.data", "fractions", "waves", "composed.data", "image.data", "particles", "taps", "bloom.core",
        "bloom.tail", "grainTable", "splats",
    ];
    FLOAT.iter().any(|f| path.ends_with(f))
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// Walks the scene's JSON (tables as base64) beside the JSON of to_bytes (tables as indices) and collects every table by its path.
fn tables(plain: &Value, indexed: &Value, path: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    use base64::Engine;
    match (plain, indexed) {
        (Value::String(s), Value::Number(_)) => {
            out.insert(path.to_string(), base64::engine::general_purpose::STANDARD.decode(s).expect("base64 table"));
        }
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in a {
                if let Some(w) = b.get(k) {
                    tables(v, w, &format!("{path}.{k}"), out);
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for (i, (v, w)) in a.iter().zip(b).enumerate() {
                tables(v, w, &format!("{path}.{i}"), out);
            }
        }
        _ => {}
    }
}

// The digest of one table.
fn digest(path: &str, bytes: &[u8]) -> Value {
    let mut d = Map::new();
    d.insert("bytes".into(), json!(bytes.len()));
    d.insert("fnv".into(), json!(format!("{:016x}", fnv(bytes))));
    let values: Option<Vec<f64>> = if is_half(path) {
        Some(bytes.as_chunks::<2>().0.iter().map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f64()).collect())
    } else if is_float(path) {
        Some(bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect())
    } else {
        None
    };
    if let Some(v) = values {
        let sum: f64 = v.iter().filter(|x| x.is_finite()).sum();
        let max = v.iter().copied().filter(|x| x.is_finite()).fold(f64::NEG_INFINITY, f64::max);
        d.insert("sum".into(), json!(sum));
        d.insert("max".into(), if max.is_finite() { json!(max) } else { Value::Null });
    }
    Value::Object(d)
}

// The digests of every table of a gate scene, packed on the CPU.
fn scene_digests(name: &str) -> (Value, Vec<u8>) {
    let (scene, stages): (&str, &[&str]) = if name == "bare" { ("emitter", &[]) } else { (name, &STAGE_FLAGS) };
    // The fixture's tables were packed with the sensor on the paraxial image (sensor.focusPlane "paraxial").
    let mut rig = dgauss();
    rig["sensor"]["focusPlane"] = json!("paraxial");
    let input = gate::scene_with_images(scene, &rig, stages, MANY, 3, &repo_dir()).expect("gate scene");
    let packed = pack_scene(&input).expect("pack");
    let plain = serde_json::to_value(&packed).unwrap();
    let bytes = packed.to_bytes().unwrap();
    let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let indexed: Value = serde_json::from_slice(&bytes[12..12 + n]).unwrap();
    let mut found = BTreeMap::new();
    tables(&plain, &indexed, "", &mut found);
    let map: Map<String, Value> = found.iter().map(|(p, b)| (p.trim_start_matches('.').to_string(), digest(p, b))).collect();
    (Value::Object(map), bytes)
}

fn fixture_path() -> std::path::PathBuf {
    repo_dir().join("engine/lensed-pack/tests/fixtures/packed_tables.json")
}

// Relative difference of two numbers, 0 when equal.
fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        0.0
    } else {
        (a - b).abs() / a.abs().max(b.abs()).max(1e-300)
    }
}

#[test]
fn every_packed_table_matches_its_recorded_digest() {
    let mut got = Map::new();
    for name in SCENES {
        let (d, bytes) = scene_digests(name);
        // A second pack of the same scene gives the same bytes.
        let (_, again) = scene_digests(name);
        assert!(bytes == again, "{name}: two packs of the scene differ");
        got.insert(name.to_string(), d);
    }
    got.insert("os".to_string(), json!(std::env::consts::OS));
    let got = Value::Object(got);
    if std::env::var("LENSED_WRITE_PACKED_TABLES").is_ok_and(|v| !v.is_empty()) {
        std::fs::write(fixture_path(), serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        return;
    }
    let want: Value = serde_json::from_str(&std::fs::read_to_string(fixture_path()).expect("tests/fixtures/packed_tables.json")).unwrap();
    let exact = want["os"] == got["os"];
    if !exact {
        println!("the fixture was written on {}: checksums are not compared on {}, sums and largest values within {FOREIGN_TOLERANCE}", want["os"], got["os"]);
    }
    let mut failures = vec![];
    for name in SCENES {
        let (g, w) = (&got[name], &want[name]);
        let (Some(g), Some(w)) = (g.as_object(), w.as_object()) else {
            failures.push(format!("{name}: missing in the fixture"));
            continue;
        };
        for path in w.keys().filter(|k| !g.contains_key(*k)) {
            failures.push(format!("{name} {path}: in the fixture, not in the packed scene"));
        }
        for (path, d) in g {
            let Some(e) = w.get(path) else {
                failures.push(format!("{name} {path}: in the packed scene, not in the fixture"));
                continue;
            };
            let near = |q: &str| match (d[q].as_f64(), e[q].as_f64()) {
                (Some(a), Some(b)) => relative(a, b) <= FOREIGN_TOLERANCE,
                (a, b) => a.is_none() && b.is_none(),
            };
            let same = d["bytes"] == e["bytes"] && if exact { d["fnv"] == e["fnv"] } else { near("sum") && near("max") };
            if !same {
                let mut line = format!("{name} {path}: {} bytes {} against {} bytes {}", d["bytes"], d["fnv"], e["bytes"], e["fnv"]);
                for q in ["sum", "max"] {
                    if let (Some(a), Some(b)) = (d[q].as_f64(), e[q].as_f64()) {
                        line += &format!(", {q} {a} against {b} (relative {:.2e})", relative(a, b));
                    }
                }
                failures.push(line);
            }
        }
    }
    assert!(failures.is_empty(), "{} tables moved:\n{}", failures.len(), failures.join("\n"));
}
