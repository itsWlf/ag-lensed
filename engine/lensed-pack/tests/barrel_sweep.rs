// Every lens file under lenses/ with the barrel and the hood on, across a set of focus distances and its zoom range: a rig state that normalizes without them must normalize with them, and every stage must accept the rig that normalization accepts.
// A lens folder that is absent or does not read is skipped by the walk.

mod common;

use std::path::{Path, PathBuf};

use lensed_core::{encounter_sequence, Rig};
use lensed_pack::pack::field_setup;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use serde_json::{json, Value};

const FOCUS_MM: [f64; 7] = [1e9, 10000.0, 5000.0, 2000.0, 1000.0, 500.0, 300.0];
const ZOOM: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

fn lens_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut list: Vec<_> = list.flatten().map(|e| e.path()).collect();
    list.sort();
    for p in list {
        if p.is_dir() {
            lens_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

// The rig of a lens file at a focus distance and zoom position, with the barrel and the hood on or off and the depth of field stage on.
fn state(doc: &Value, focus_mm: f64, zoom: Option<f64>, mechanics: bool) -> Value {
    let mut d = doc.clone();
    d["sensor"]["focusDistanceMm"] = json!(focus_mm);
    if let Some(z) = zoom {
        d["lens"]["zoom"]["position"] = json!(z);
    }
    if mechanics {
        let mut barrel = d["lens"].get("barrel").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
        barrel["enabled"] = json!(true);
        d["lens"]["barrel"] = barrel;
        let mut hood = d["lens"].get("hood").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
        hood["enabled"] = json!(true);
        d["lens"]["hood"] = hood;
    }
    d["depthOfField"] = json!({ "enabled": true, "quality": "full" });
    d
}

// The first stage that refuses a normalized rig, with its message, or None when every stage accepts it.
fn stage_refusal(rig: &Rig) -> Option<String> {
    if let Err(e) = rig.normalize() {
        return Some(format!("normalize again: {e}"));
    }
    if let Err(e) = encounter_sequence(&rig.lens, None) {
        return Some(format!("encounters: {e}"));
    }
    if let Err(e) = field_setup(rig) {
        return Some(format!("ghost field setup: {e}"));
    }
    let shot = match dof_shot(rig) {
        Ok(s) => s,
        Err(e) => return Some(format!("depth of field shot: {e}")),
    };
    let g = DofGeometry { out: [96, 64], plate: [96, 64], overscan: 0.0 };
    if let Err(e) = dof_frame(rig, &shot, &g) {
        return Some(format!("depth of field frame: {e}"));
    }
    None
}

// The Canon K35 55mm lookalike at 5.5 m with the barrel and the hood on: the mount throat the barrel derives ends at the sensor of that focus, behind the sensor of infinity focus, and the depth of field stage takes the rig.
#[test]
fn barrel_walls_of_a_near_focus_pass_the_depth_of_field_shot() {
    let path = common::repo_dir().join("lenses/lookalike/canon-k35-rehoused-by-tls/canon-k35-rehoused-by-tls.55mm.json");
    let text = std::fs::read_to_string(path).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    let rig = Rig::from_value(&state(&doc, 5500.0, None, true)).expect("rig");
    let at_infinity = Rig::from_value(&state(&doc, 1e9, None, false)).expect("rig at infinity");
    let walls = rig.lens.wall_list();
    let throat = walls.last().expect("walls");
    assert!(throat.z_end_mm <= rig.sensor.z.mm() && throat.z_end_mm > at_infinity.sensor.z.mm(), "the throat ends at {} between the sensor at infinity {} and at 5 m {}", throat.z_end_mm, at_infinity.sensor.z.mm(), rig.sensor.z.mm());
    eprintln!("throat {} to {} mm, sensor at 5.5 m {} mm, at infinity {} mm", throat.z_start_mm, throat.z_end_mm, rig.sensor.z.mm(), at_infinity.sensor.z.mm());
    assert_eq!(stage_refusal(&rig), None);
    // The shot is that of the lens alone: the same with the barrel and the hood off.
    assert_eq!(dof_shot(&rig).unwrap(), dof_shot(&Rig::from_value(&state(&doc, 5500.0, None, false)).unwrap()).unwrap());
}

#[test]
fn every_lens_with_barrel_and_hood_passes_every_stage() {
    let mut files = vec![];
    lens_files(&common::repo_dir().join("lenses"), &mut files);
    let (mut states, mut accepted, mut unreachable) = (0usize, 0usize, 0usize);
    let mut refused = vec![];
    let mut no_infinity = vec![];
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let Ok(doc) = serde_json::from_str::<Value>(&text) else { continue };
        if !doc.pointer("/lens/surfaces").is_some_and(Value::is_array) {
            continue;
        }
        let zooms: Vec<Option<f64>> = if doc.pointer("/lens/zoom").is_some_and(Value::is_object) { ZOOM.iter().map(|&z| Some(z)).collect() } else { vec![None] };
        let name = path.strip_prefix(common::repo_dir()).unwrap_or(path).display().to_string();
        for &zoom in &zooms {
            for &focus in &FOCUS_MM {
                states += 1;
                let at = format!("{name} focus {focus} mm zoom {zoom:?}");
                // A state the lens cannot reach without the barrel and the hood is left out: focus closer than the lens focuses is not a mechanics refusal.
                let bare = Rig::from_value(&state(&doc, focus, zoom, false));
                if bare.is_err() {
                    unreachable += 1;
                    continue;
                }
                match Rig::from_value(&state(&doc, focus, zoom, true)) {
                    Err(e) => refused.push(format!("{at}: normalization with barrel and hood: {e}")),
                    Ok(rig) => match stage_refusal(&rig) {
                        // The plate camera of the depth of field stage is the lens focused at infinity, which a zoom position whose image of infinity is virtual does not have.
                        Some(e) if e.starts_with("depth of field shot") && Rig::from_value(&state(&doc, 1e9, zoom, false)).is_err() => no_infinity.push(at),
                        Some(e) => refused.push(format!("{at}: {e}")),
                        None => accepted += 1,
                    },
                }
            }
        }
    }
    eprintln!(
        "barrel sweep: {} lens files, {states} states, {accepted} accepted by every stage, {unreachable} out of the lens's reach without mechanics, {} without an image of infinity for the depth of field plate camera, {} refused",
        files.len(),
        no_infinity.len(),
        refused.len()
    );
    for r in &no_infinity {
        eprintln!("  no image of infinity: {r}");
    }
    for r in &refused {
        eprintln!("  {r}");
    }
    assert!(accepted > 0, "the sweep found no lens");
    assert!(refused.is_empty(), "{} rig states refused with the barrel and the hood on:\n{}", refused.len(), refused.join("\n"));
}
