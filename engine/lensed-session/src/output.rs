// What the desktop app and lensed render make of a read back layer set: the layers of a file, the header attributes, the layer statistics, and the file name stem.
// BlackLayers holds the rule on which the two differ; the files are written by crate::exr_out.

use std::path::Path;

use lensed_gpu::{ghost_layer_name, LayerSet};
use serde_json::{json, Map, Value};

use crate::exr_out::{write_layers, LayerFile, Meta, OutLayer, Upsample};

// Layers an export drops when they come out black (dropWhenBlack in host/web/gpu/artifacts/registry.js).
pub const DROP_WHEN_BLACK: &[&str] =
    &["barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "response", "noise", "grain", "ghost"];

// What an export does with layers that drew nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlackLayers {
    // Every requested layer is written, a black or missing one as zeros, and every requested ghost is listed (the Render dialog).
    Zeros,
    // A layer without data and a black layer of DROP_WHEN_BLACK are left out, and only the ghosts written are listed (lensed render).
    Drop,
}

// The layers of a set as a file takes them, in the set's order, named as Layer::exr_name names them ("" for the beauty frame); a black layer that is kept carries no data and is written as zeros.
pub fn out_layers(set: &LayerSet, black: BlackLayers) -> Vec<OutLayer> {
    set.layers
        .iter()
        .filter(|l| black == BlackLayers::Zeros || (l.data.is_some() && !(l.empty && DROP_WHEN_BLACK.contains(&l.key.as_str()))))
        .map(|l| OutLayer {
            name: l.exr_name(),
            width: l.width as usize,
            height: l.height as usize,
            data: if l.empty || l.data.is_none() { None } else { Some(l.floats()) },
        })
        .collect()
}

// The values of the lensed:ghostLayers and lensed:emptyGhosts attributes of a set: a JSON object of layer name to ghost id, and the ids of the black ghosts separated by commas, or "none".
// With BlackLayers::Zeros the object lists every ghost of the set and a ghost without data counts as black; with BlackLayers::Drop it lists the ghosts that drew something and a ghost without data is not named.
pub fn ghost_attributes(set: &LayerSet, black: BlackLayers) -> (String, String) {
    let ghosts = || set.layers.iter().filter(|l| l.key == "ghost");
    let listed: Map<String, Value> = ghosts()
        .filter(|l| black == BlackLayers::Zeros || (l.data.is_some() && !l.empty))
        .filter_map(|l| l.id.as_deref())
        .map(|id| (ghost_layer_name(id), Value::String(id.to_string())))
        .collect();
    let empty: Vec<String> = ghosts()
        .filter(|l| match black {
            BlackLayers::Zeros => l.empty || l.data.is_none(),
            BlackLayers::Drop => l.data.is_some() && l.empty,
        })
        .filter_map(|l| l.id.clone())
        .collect();
    (Value::Object(listed).to_string(), if empty.is_empty() { "none".to_string() } else { empty.join(",") })
}

// The two files lensed render writes for a frame.
// The layered EXR of exportGhostLayers in host/web/export/jobs.js: every requested layer but the beauty frame, black ghosts and black optional layers left out (BlackLayers::Drop); returns the number of layers written.
// The beauty EXR of exportBeauty follows it: the beauty frame as bare R, G, B.
pub fn write_export_pair(layered: &Path, beauty: &Path, set: &LayerSet, emitters: u32) -> std::result::Result<usize, String> {
    let (w, h) = (set.width as usize, set.height as usize);
    let file = LayerFile { half: set.half, upsample: Upsample::All };
    let (kept, frame): (Vec<OutLayer>, Vec<OutLayer>) = out_layers(set, BlackLayers::Drop).into_iter().partition(|l| !l.name.is_empty());
    if kept.is_empty() {
        return Err("no layer to write".into());
    }
    let (ghost_layers, empty_ghosts) = ghost_attributes(set, BlackLayers::Drop);
    let text = |k: &str, v: &str| (k.to_string(), Meta::text(v));
    let metadata = [
        text("lensed:colorSpace", "linear Rec. 709, before exposure"),
        text("lensed:ghostLayers", &ghost_layers),
        text("lensed:emptyGhosts", &empty_ghosts),
        text("lensed:emitters", &emitters.to_string()),
        text("lensed:engine", "lensed-gpu"),
    ];
    write_layers(layered, w, h, &kept, &file, &metadata)?;
    if frame.is_empty() {
        return Err("no beauty layer".into());
    }
    let metadata = [text("lensed:colorSpace", "linear Rec. 709, before exposure"), text("lensed:engine", "lensed-gpu")];
    write_layers(beauty, w, h, &frame, &file, &metadata)?;
    Ok(kept.len())
}

// Header attributes of every export of the desktop app, rigMetadata in host/web/export/exr.js: the rig's name and the rig document as JSON text.
pub fn rig_attributes(doc: &Value) -> Vec<(String, Meta)> {
    let name = doc.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("untitled");
    vec![("lensed:rigName".into(), Meta::text(name)), ("lensed:rig".into(), Meta::text(doc.to_string()))]
}

// What the header of a frame of the Render dialog records besides its layers.
pub struct FrameAttributes<'a> {
    // The rig document as the page sent it.
    pub rig: &'a Value,
    pub frame: i64,
    pub sequence_name: &'a str,
    pub emitters: usize,
    pub ghost_scale: f64,
    // The adapter, backend, and layer format of the engine (Session::info).
    pub engine: &'a str,
}

// The header attributes of a frame of the Render dialog (runRender in host/web/export/jobs.js) for the layers of `set`, every requested one written (BlackLayers::Zeros).
pub fn frame_attributes(a: &FrameAttributes, set: &LayerSet) -> Vec<(String, Meta)> {
    let names: Vec<String> = set.layers.iter().map(|l| l.exr_name()).collect();
    let (ghost_layers, empty_ghosts) = ghost_attributes(set, BlackLayers::Zeros);
    let mut metadata = rig_attributes(a.rig);
    metadata.extend([
        ("lensed:colorSpace".to_string(), Meta::text("linear Rec. 709, before exposure")),
        ("lensed:frame".to_string(), Meta::number(a.frame as f64)),
        ("lensed:sequenceName".to_string(), Meta::text(a.sequence_name)),
        ("lensed:emitters".to_string(), Meta::number(a.emitters as f64)),
        ("lensed:layers".to_string(), Meta::text(names.iter().map(|n| if n.is_empty() { "rgb" } else { n.as_str() }).collect::<Vec<_>>().join(","))),
        ("lensed:ghostLayers".to_string(), Meta::text(ghost_layers)),
        ("lensed:emptyGhosts".to_string(), Meta::text(empty_ghosts)),
        ("lensed:ghostScale".to_string(), Meta::number(a.ghost_scale)),
        ("lensed:engine".to_string(), Meta::text(format!("lensed-gpu, {}", a.engine))),
    ]);
    metadata
}

// Sum and peak of every layer at its own resolution, keyed as referenceStats in tools/gatescenes.mjs keys them (beauty, primary, ..., ghost:<id>), null for a layer that draws nothing; `emitters`, when given, is recorded as the emitter count.
pub fn layer_stats(set: &LayerSet, emitters: Option<u32>) -> Value {
    let mut layers = Map::new();
    for l in &set.layers {
        let key = match &l.id {
            Some(id) => format!("ghost:{id}"),
            None => l.key.clone(),
        };
        let value = if l.data.is_some() {
            let (mut sum, mut peak) = (0.0f64, 0.0f64);
            for v in l.floats() {
                sum += v as f64;
                peak = peak.max(v as f64);
            }
            json!({ "sum": sum, "peak": peak, "width": l.width, "height": l.height })
        } else {
            Value::Null
        };
        layers.insert(key, value);
    }
    let mut out = Map::new();
    out.insert("width".into(), json!(set.width));
    out.insert("height".into(), json!(set.height));
    out.insert("ghostWidth".into(), json!(set.ghost_width));
    out.insert("ghostHeight".into(), json!(set.ghost_height));
    if let Some(n) = emitters {
        out.insert("emitters".into(), json!(n));
    }
    out.insert("layers".into(), Value::Object(layers));
    Value::Object(out)
}

// File name stem from a rig name, slug in host/web/export/jobs.js: runs of characters other than letters, digits, underscore, period, and hyphen become one underscore, and an empty name is "rig".
pub fn slug(name: &str) -> String {
    let name = if name.is_empty() { "rig" } else { name };
    let mut out = String::new();
    let mut run = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
            out.push(c);
            run = false;
        } else if !run {
            out.push('_');
            run = true;
        }
    }
    if out.is_empty() {
        "rig".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_match_the_browser() {
        assert_eq!(slug("  Zeiss f/2 (test)  "), "Zeiss_f_2_test_");
        assert_eq!(slug(""), "rig");
        assert_eq!(slug("   "), "rig");
    }
}
