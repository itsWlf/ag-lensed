// POST /api/depth/sample: the depth under a point of the plate, for the focus picker (docs/schema/depthoffield.md, Focus picker), as serve.py answers it with lensed_host.depth.
// The depth layers of a scene's inputs.depth and the depth channel of an EXR plate are read with lensed_pack::plate, the reader the depth of field stage renders from; a position pass goes to the sidecar.

use std::path::PathBuf;
use std::sync::Arc;

use lensed_core::WorkingSpace;
use lensed_pack::document::{frame_path, read_depth_input};
use lensed_pack::plate::sample_depth;
use lensed_pack::DepthPlateImage;
use serde_json::{json, Value};

use super::footage::frame_number;
use super::{shown, Api, ApiError, Routed, Stop};

// The layers read last: the files with their modification times and the reading options as text, and the plate read from them.
pub type DepthCache = Option<(String, Arc<DepthPlateImage>)>;

// The fields of inputs.depth that set how a channel is read beside depthUnit and depthInverse (docs/SCENE.md, Depth from).
const DEPTH_READING_FIELDS: [&str; 5] = ["depthFrom", "depthNormalized", "depthNear", "depthFar", "depthWhiteNear"];

// A fraction of the plate from the body, an error when absent or not a number.
fn fraction(body: &Value, key: &str) -> Result<f64, ApiError> {
    body.get(key).and_then(Value::as_f64).ok_or_else(|| ApiError::bad(format!("{key} must be a number")))
}

// The cache key of a set of files and options: each path with its length and modification time, and the options.
fn cache_key(files: &[PathBuf], spec: &Value) -> String {
    let stamps: Vec<Value> = files
        .iter()
        .map(|f| {
            let meta = std::fs::metadata(f).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string());
            json!([shown(f), meta.map(|m| m.len()), modified])
        })
        .collect();
    json!([stamps, spec]).to_string()
}

// Reads a depth spec (the shape of a scene's inputs.depth, with absolute layer paths) through the one entry cache.
fn read_cached(api: &Api, spec: &Value, files: &[PathBuf]) -> Routed<Arc<DepthPlateImage>> {
    let key = cache_key(files, spec);
    if let Some((k, plate)) = api.depth_cache.lock().unwrap().as_ref() {
        if *k == key {
            return Ok(plate.clone());
        }
    }
    let plate = read_depth_input(spec, &api.root, None, WorkingSpace::Rec709).map_err(|e| {
        let message = e.to_string();
        if message.contains("cannot be decoded natively") {
            Stop::Python(message)
        } else {
            Stop::Error(ApiError::bad(message))
        }
    })?;
    let plate = Arc::new(plate);
    *api.depth_cache.lock().unwrap() = Some((key, plate.clone()));
    Ok(plate)
}

// An existing file a layer path names: relative to the root, with the frame filled into its token.
fn layer_file(api: &Api, path: &str, frame: i64) -> Result<PathBuf, ApiError> {
    let text = super::clean_path(path);
    if text.is_empty() {
        return Err(ApiError::bad("every depth layer needs a path"));
    }
    let named = PathBuf::from(frame_path(&text, frame));
    let file = if named.is_absolute() { named } else { api.root.join(named) };
    if !file.is_file() {
        return Err(ApiError::missing(format!("no such file: {}", shown(&file))));
    }
    Ok(super::absolute(&file))
}

pub(crate) fn sample_route(api: &Api, body: &Value) -> Routed<Value> {
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or("");
    let (u, v) = (fraction(body, "u")?, fraction(body, "v")?);
    let frame = frame_number(body.get("frame"))?.map(|f| f as i64);
    let (spec, files, coverage) = match kind {
        "layers" => {
            let depth = body.get("depth").filter(|d| d.is_object()).ok_or_else(|| ApiError::bad("depth must be an object"))?;
            let layers = depth.get("layers").and_then(Value::as_array).filter(|l| (1..=3).contains(&l.len())).ok_or_else(|| ApiError::bad("depth.layers must hold 1 to 3 layers"))?;
            let first = depth.get("first").and_then(Value::as_f64).map(|f| f as i64);
            let last = depth.get("last").and_then(Value::as_f64).map(|f| f as i64);
            let f = frame.or(first).unwrap_or(0);
            if first.is_some_and(|a| f < a) || last.is_some_and(|b| f > b) {
                return Err(ApiError::bad(format!("frame {f} is outside the depth layers' frames")).into());
            }
            let mut files = vec![];
            let mut spec = depth.clone();
            for (k, layer) in layers.iter().enumerate() {
                let file = layer_file(api, layer.get("path").and_then(Value::as_str).unwrap_or(""), f)?;
                spec["layers"][k]["path"] = json!(shown(&file));
                files.push(file);
            }
            (spec, files, true)
        }
        "plate" => {
            let path = api.resolve_input(body.get("path").and_then(Value::as_str).unwrap_or(""), frame.map(|f| f as u64))?;
            let mut spec = json!({
                "layers": [{ "path": shown(&path), "layer": body.get("layer").cloned().unwrap_or(Value::Null), "depthChannel": body.get("depthChannel").cloned().unwrap_or(Value::Null) }],
                "depthUnit": body.get("depthUnit").cloned().unwrap_or(json!("m")),
                "depthInverse": body.get("depthInverse").cloned().unwrap_or(json!(false)),
            });
            // The reading fields of Depth from pass through as given.
            for key in DEPTH_READING_FIELDS {
                if let Some(v) = body.get(key) {
                    spec[key] = v.clone();
                }
            }
            (spec, vec![path], false)
        }
        "position" => return Err(Stop::Python("a position pass is read with numpy".into())),
        other => return Err(ApiError::bad(format!("kind must be layers, plate, or position, got {other:?}")).into()),
    };
    let plate = read_cached(api, &spec, &files)?;
    let s = sample_depth(&plate, u, v, coverage).map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(json!({
        "kind": kind,
        "x": s.x,
        "y": s.y,
        "width": plate.width,
        "height": plate.height,
        "layer": if kind == "layers" { json!(s.layer) } else { Value::Null },
        "covered": s.layer.is_some(),
        "depthMm": if s.depth_mm.is_finite() { json!(s.depth_mm) } else { Value::Null },
        "samples": s.samples,
    }))
}

// POST /api/depth/reading {depth, frame}: the evidence the Depth layers readout resolves each layer's reading from (docs/SCENE.md, Depth from), as serve.py answers it with lensed_host.depth.evidence.
// Each layer answers {attributes, channel, stats} (attributes as name to text, stats {finite, min, max} or null), or {error} when its file does not read.
pub(crate) fn reading_route(api: &Api, body: &Value) -> Routed<Value> {
    let depth = body.get("depth").filter(|d| d.is_object()).ok_or_else(|| ApiError::bad("depth must be an object"))?;
    let frame = frame_number(body.get("frame"))?.map(|f| f as i64);
    let base = api.root.clone();
    let (files, options) = lensed_pack::document::depth_files(depth, &base, frame).map_err(|e| ApiError::bad(e.to_string()))?;
    let layers: Vec<Value> = files
        .iter()
        .map(|f| match lensed_pack::plate::depth_layer_evidence(f, &options) {
            Ok(e) => json!({
                "attributes": e.attributes.iter().map(|(n, v)| (n.clone(), json!(v))).collect::<serde_json::Map<String, Value>>(),
                "channel": e.channel,
                "stats": e.stats.map(|s| json!({ "finite": s.finite, "min": s.min, "max": s.max })),
            }),
            Err(e) => json!({ "error": e.to_string() }),
        })
        .collect();
    Ok(json!({ "layers": layers }))
}
