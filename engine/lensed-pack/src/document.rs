// Scene documents (docs/SCENE.md) read into a SceneInput: the rig, the plate input, the emitters, and the frame.
// Paths in a scene (rig {path}, inputs.plate.path, inputs.sequence.pattern) are taken relative to the scene file's folder unless absolute.
// A rig {path} may instead be a lens reference, pack:<id>/<file> or user:<file>, resolved through the lens library of this process (lensed-library Library::from_env); a pack that is not installed is an error naming it.
// Emitters follow the app's sources pane (host/web/panes/sourcesPane.js emitTest): the plate's sources when emitters.plate is on, then the manual sources that are on.
// emitters.enabled false gives no emitters at all, as the sources pane's Sources switch.
// emitters.mode "extracted" gives the plate's sources alone and needs a plate.
// The plate's sources are extracted with lensed-core::sources in the rig's working space (sources.mode "luminance"); a scene that asks for position or USD sources is refused, as they need the sidecar.

use std::path::{Path, PathBuf};

use lensed_core::scene::normalize_scene;
use lensed_core::util::hypot3;
use lensed_core::{emitters_from_luminance, Emitter, Rig};
use serde_json::{json, Value};

use std::sync::Arc;

use crate::input::{DepthPlateImage, SceneInput};
use crate::plate::{depth_unit_mm, flatten_depth_plate, read_depth_plate, read_plate, DepthLayerFile, DepthPlateOptions, PlateOptions};
use crate::Error;

// A manual test emitter at a field angle in degrees with a gray radiance and an angular radius in degrees, as emitTest in host/web/panes/sourcesPane.js.
pub fn manual_emitter(x_deg: f64, y_deg: f64, intensity: f64, size_deg: f64, distance_mm: f64) -> Emitter {
    let deg = std::f64::consts::PI / 180.0;
    let tx = (x_deg * deg).tan();
    let ty = (y_deg * deg).tan();
    let l = hypot3(tx, ty, 1.0);
    Emitter {
        dir: [tx / l, ty / l, -1.0 / l],
        distance_mm: Some(distance_mm),
        radiance: [intensity; 3],
        angular_radius: size_deg * deg,
        pixel: None,
        pixel_count: None,
        bbox: None,
        in_frame: None,
        edge: None,
        hidden_fraction: None,
        ..Default::default()
    }
}

// The path of one frame of a sequence pattern with %0Nd, %d, or one # per digit in place of the digits, framePath in host/web/io/sequence.js.
// A pattern without a token is returned unchanged.
pub fn frame_path(pattern: &str, frame: i64) -> String {
    let cut = pattern.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (dir, name) = pattern.split_at(cut);
    let Some(dot) = name.rfind('.') else { return pattern.into() };
    let (middle, ext) = name.split_at(dot);
    if ext.len() < 2 || ext[1..].contains('_') {
        return pattern.into();
    }
    let format = |prefix: &str, padding: usize| {
        let digits = if padding > 0 { format!("{:0width$}", frame, width = padding) } else { frame.to_string() };
        format!("{dir}{prefix}{digits}{ext}")
    };
    let separated = |prefix: &str| prefix.ends_with(['.', '_']);
    let hashes = middle.len() - middle.trim_end_matches('#').len();
    if hashes > 0 {
        let prefix = &middle[..middle.len() - hashes];
        return if separated(prefix) { format(prefix, hashes) } else { pattern.into() };
    }
    if let Some(stripped) = middle.strip_suffix('d') {
        if let Some(pct) = stripped.rfind('%') {
            let (prefix, spec) = (&stripped[..pct], &stripped[pct + 1..]);
            let padding = if spec.is_empty() {
                Some(0)
            } else if spec.len() >= 2 && spec.starts_with('0') && spec.chars().all(|c| c.is_ascii_digit()) {
                spec.parse().ok()
            } else {
                None
            };
            if let (Some(p), true) = (padding, separated(prefix)) {
                return format(prefix, p);
            }
        }
    }
    pattern.into()
}

fn resolve(base: &Path, p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

// The layer files of a scene's inputs.depth (docs/SCENE.md) at a frame, paths taken from `base`, and the options they are read with.
// A layer path with a frame token takes `frame`, else inputs.depth.first, else 0; a frame outside first to last, where given, is an error.
pub fn depth_files(depth: &Value, base: &Path, frame: Option<i64>) -> Result<(Vec<DepthLayerFile>, DepthPlateOptions), Error> {
    let first = depth["first"].as_f64().map(|f| f as i64);
    let last = depth["last"].as_f64().map(|f| f as i64);
    let f = frame.or(first).unwrap_or(0);
    if first.is_some_and(|a| f < a) || last.is_some_and(|b| f > b) {
        return Err(Error::new(format!("frame {f} is outside the depth layers' frames {} to {}", first.map_or("-".into(), |v| v.to_string()), last.map_or("-".into(), |v| v.to_string()))));
    }
    let files = depth["layers"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|l| DepthLayerFile {
                    path: resolve(base, &frame_path(l["path"].as_str().unwrap_or_default(), f)),
                    layer: l["layer"].as_str().map(String::from),
                    depth_channel: l["depthChannel"].as_str().map(String::from),
                    depth: l["depth"].as_f64(),
                })
                .collect()
        })
        .unwrap_or_default();
    let unit = depth["depthUnit"].as_str().unwrap_or("m");
    let options = DepthPlateOptions {
        colorspace: depth["colorspace"].as_str().map(String::from),
        unit_mm: depth_unit_mm(unit).ok_or_else(|| Error::new(format!("inputs.depth.depthUnit: unknown unit {unit}")))?,
        inverse: depth["depthInverse"].as_bool().unwrap_or(false),
        from: depth_from(depth),
        normalized: depth["depthNormalized"].as_bool().unwrap_or(false),
        near: depth["depthNear"].as_f64(),
        far: depth["depthFar"].as_f64(),
        white_near: depth["depthWhiteNear"].as_bool().unwrap_or(false),
    };
    Ok((files, options))
}

// The depth convention of a scene's inputs.depth (docs/SCENE.md, Depth from): depthFrom when set; without it "custom" when depthUnit is set to another unit than m, depthInverse or depthNormalized is true, or a layer names a depthChannel, else "auto".
pub fn depth_from(depth: &Value) -> String {
    if let Some(from) = depth["depthFrom"].as_str() {
        return from.to_string();
    }
    let unit = depth["depthUnit"].as_str().is_some_and(|u| u != "m");
    let switched = depth["depthInverse"].as_bool() == Some(true) || depth["depthNormalized"].as_bool() == Some(true);
    let named = depth["layers"].as_array().is_some_and(|a| a.iter().any(|l| l["depthChannel"].as_str().is_some_and(|c| !c.is_empty())));
    if unit || switched || named { "custom" } else { "auto" }.to_string()
}

// Reads a scene's inputs.depth at a frame into the working space (depth_files, crate::plate::read_depth_plate).
pub fn read_depth_input(depth: &Value, base: &Path, frame: Option<i64>, working: lensed_core::WorkingSpace) -> Result<DepthPlateImage, Error> {
    let (files, options) = depth_files(depth, base, frame)?;
    read_depth_plate(&files, &options, working)
}

// The emitters of a scene's manual sources that are on (emitters.manual), at the rig's sources.assumedDistanceMm, in the order of the list.
// The index in emitters.manual keys the source's flicker (lensed_core::flicker::flicker_source_key).
// A spectrum other than smooth (lensed_core::spectra) rides on the emitter.
pub fn scene_manual_emitters(emitters: &Value, rig: &Rig) -> Vec<Emitter> {
    emitters["manual"]
        .as_array()
        .map(|list| {
            list.iter()
                .enumerate()
                .filter(|(_, m)| m["on"].as_bool() == Some(true))
                .map(|(k, m)| {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
                    let spectrum = m["spectrum"].as_str().filter(|s| *s != "smooth").map(String::from);
                    Emitter {
                        manual_index: Some(k),
                        spectrum,
                        ..manual_emitter(n("xDeg"), n("yDeg"), n("intensity"), n("sizeDeg"), rig.sources.assumed_distance_mm)
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

// Reads a scene document file into the input of one frame; `frame` overrides the scene's frame.
pub fn load_scene_document(path: &Path, frame: Option<i64>) -> Result<SceneInput, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| Error::new(format!("{}: invalid JSON: {e}", path.display())))?;
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    scene_input(&doc, &base, frame).map_err(|e| Error::new(format!("{}: {e}", path.display())))
}

// The input of one frame of a scene document value; relative paths are taken from `base`.
pub fn scene_input(doc: &Value, base: &Path, frame: Option<i64>) -> Result<SceneInput, Error> {
    if doc.get("kind").and_then(Value::as_str) != Some("scene") {
        return Err(Error::new("not a scene document (kind must be \"scene\"); give a rig with --rig"));
    }
    let scene = normalize_scene(doc)?;
    let rig = match scene["rig"].get("path").and_then(Value::as_str) {
        Some(p) => {
            let rig_path = if lensed_library::is_reference(p) {
                lensed_library::Library::from_env(None).resolve(p).map_err(|e| Error::new(e.to_string()))?.path
            } else {
                resolve(base, p)
            };
            let text = std::fs::read_to_string(&rig_path).map_err(|e| Error::new(format!("rig {}: {e}", rig_path.display())))?;
            Rig::from_json(&text).map_err(|e| Error::new(format!("rig {}: {e}", rig_path.display())))?
        }
        None => Rig::from_value(&scene["rig"])?,
    };
    let frame = frame.or_else(|| scene["frame"].as_f64().map(|f| f.round() as i64));

    // The plate: inputs.plate, or the frame of inputs.sequence (its first frame when the scene has none).
    let inputs = &scene["inputs"];
    let (plate_path, colorspace, layer) = if let Some(p) = inputs.get("plate") {
        (Some(resolve(base, p["path"].as_str().unwrap_or_default())), p.get("colorspace"), p.get("layer"))
    } else if let Some(s) = inputs.get("sequence") {
        let first = s["first"].as_f64().unwrap_or(0.0) as i64;
        let last = s["last"].as_f64().unwrap_or(first as f64) as i64;
        let f = frame.unwrap_or(first);
        if f < first || f > last {
            return Err(Error::new(format!("frame {f} is outside the sequence {first} to {last}")));
        }
        (Some(resolve(base, &frame_path(s["pattern"].as_str().unwrap_or_default(), f))), s.get("colorspace"), s.get("layer"))
    } else {
        (None, None, None)
    };
    let options = PlateOptions { layer: layer.and_then(Value::as_str).map(String::from), colorspace: colorspace.and_then(Value::as_str).map(String::from) };
    let plate = match &plate_path {
        Some(p) => Some(read_plate(p, &options, rig.working_space())?),
        None => None,
    };
    // The layered plate of the depth of field stage; without a plate, its layers composited front over back stand in for one, for source extraction and the plate layer.
    let depth_plate = match inputs.get("depth") {
        Some(d) => Some(Arc::new(read_depth_input(d, base, frame, rig.working_space())?)),
        None => None,
    };
    let plate = match (plate, &depth_plate) {
        (None, Some(d)) => Some(crate::plate::PlateFile { image: flatten_depth_plate(d), colorspace: String::new(), layer: String::new() }),
        (p, _) => p,
    };

    let em = &scene["emitters"];
    // The plate's sources need a luminance extraction; position and USD sources are the sidecar's.
    let luminance_only = || -> Result<(), Error> {
        if rig.sources.mode != "luminance" {
            return Err(Error::new(format!(
                "sources.mode \"{}\" needs the sidecar (host/py, python serve.py); the native renderer extracts luminance sources",
                rig.sources.mode
            )));
        }
        Ok(())
    };
    let emitters = if em["enabled"].as_bool() == Some(false) {
        vec![]
    } else if em["mode"].as_str() == Some("extracted") {
        let Some(p) = &plate else {
            return Err(Error::new("emitters.mode \"extracted\" needs a plate in inputs"));
        };
        luminance_only()?;
        emitters_from_luminance(&p.image.view(), &rig)?
    } else {
        // The rule of the app's sources pane (host/web/panes/hostSources.js emittedSources): the sources of the Sources choice when emitters.plate is on, then every manual source that is on.
        let mut list = Vec::new();
        if em["plate"].as_bool() == Some(true) {
            luminance_only()?;
            // Without a plate or depth layers the plate gives no sources, as in the app.
            if let Some(p) = &plate {
                list.extend(emitters_from_luminance(&p.image.view(), &rig)?);
            }
        }
        list.extend(scene_manual_emitters(em, &rig));
        list
    };
    let source = json!({
        "scene": scene["name"],
        "plate": plate_path.as_ref().map(|p| p.display().to_string()),
        "plateColorspace": plate.as_ref().map(|p| p.colorspace.clone()),
        "depthLayers": depth_plate.as_ref().map(|d| d.layers),
        "generator": "lensed-pack",
    });
    Ok(SceneInput {
        depth_plate,
        rig,
        emitters,
        plate: plate.map(|p| p.image),
        frame: frame.unwrap_or(0).max(0) as u32,
        source,
        options: Default::default(),
        images: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::frame_path;

    #[test]
    fn frame_paths_follow_the_browser_rules() {
        assert_eq!(frame_path("shots/plate.####.exr", 7), "shots/plate.0007.exr");
        assert_eq!(frame_path("plate_%04d.exr", 1001), "plate_1001.exr");
        assert_eq!(frame_path("plate.%d.exr", 12), "plate.12.exr");
        assert_eq!(frame_path("C:\\shots\\plate.###.png", 3), "C:\\shots\\plate.003.png");
        assert_eq!(frame_path("plate.exr", 3), "plate.exr");
        assert_eq!(frame_path("plate####.exr", 3), "plate####.exr");
    }
}
