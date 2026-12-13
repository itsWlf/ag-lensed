// The image routes of serve.py for EXR, PNG, and JPEG files: /api/exr/info, /api/exr/preview, /api/exr/emitters in luminance mode, and /api/exr/write.
// Each answers what the sidecar's route answers for the same file (host/py/lensed_host/exr.py), and sends to the sidecar what it does not cover:
// a video, another image format, a file image.rs refuses, position mode, a focal length that is not the lens's own, and an ACEScg working space for extraction.

use std::path::Path;

use lensed_core::{emitters_from_luminance, paraxial_trace, ImageView, Rig, WorkingSpace};
use lensed_pack::plate::conversion_matrix;
use serde_json::{json, Map, Value};

use super::image::{describe, read_channels, Described};
use super::{channels, shown, Api, ApiError, Request, Routed, Stop};
use crate::exr_out::{self, LayerFile, Meta, OutLayer, Upsample};

// Candidate header names for each camera field, in priority order, matched without case after removing an `exr/` prefix.
const FOCAL_LENGTH_KEYS: [&str; 6] = ["cameraFocalLength", "focalLength", "camera:focalLength", "camera:focal", "cameraFocal", "focal"];
const HORIZONTAL_APERTURE_KEYS: [&str; 6] =
    ["cameraAperture", "horizontalAperture", "camera:horizontalAperture", "camera:aperture", "cameraFilmWidth", "haperture"];
const FOV_DEGREES_KEYS: [&str; 3] = ["cameraFov", "camera:fov", "fov"];
const WORLD_TO_CAMERA_KEYS: [&str; 2] = ["worldToCamera", "camera:worldToCamera"];
const CAMERA_TO_WORLD_KEYS: [&str; 3] = ["cameraTransform", "cameraToWorld", "camera:cameraToWorld"];
const PIXEL_ASPECT_KEYS: [&str; 3] = ["PixelAspectRatio", "pixelAspectRatio", "pixelAspect"];
const FNUMBER_KEYS: [&str; 4] = ["cameraFNumber", "FNumber", "aperture", "fStop"];
const FOCUS_DISTANCE_KEYS: [&str; 3] = ["cameraTargetDistance", "focus", "focusDistance"];

// Chromaticities of the primaries and white of each color space the routes convert, PRIMARIES in host/py/lensed_host/sources.py.
const PRIMARIES: [(&str, [f64; 8]); 3] = [
    ("rec709", [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290]),
    ("acescg", [0.713, 0.293, 0.165, 0.830, 0.128, 0.044, 0.32168, 0.33767]),
    ("aces2065-1", [0.7347, 0.2653, 0.0, 1.0, 0.0001, -0.0770, 0.32168, 0.33767]),
];

fn lookup<'a>(attributes: &'a Map<String, Value>, keys: &[&str]) -> Option<(&'a str, &'a Value)> {
    let short = |name: &str| if name.len() >= 4 && name[..4].eq_ignore_ascii_case("exr/") { name[4..].to_lowercase() } else { name.to_lowercase() };
    for key in keys {
        let key = key.to_lowercase();
        if let Some((name, value)) = attributes.iter().find(|(name, _)| short(name) == key) {
            if !value.is_null() {
                return Some((name.as_str(), value));
            }
        }
    }
    None
}

fn number(value: &Value) -> Option<f64> {
    let value = match value.as_array() {
        Some(list) if list.len() == 1 => &list[0],
        _ => value,
    };
    let n = match value {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

fn flatten(value: &Value, out: &mut Vec<f64>) -> bool {
    match value {
        Value::Array(list) => list.iter().all(|v| flatten(v, out)),
        Value::Number(n) => {
            out.push(n.as_f64().unwrap_or(f64::NAN));
            true
        }
        _ => false,
    }
}

// A 4 by 4 matrix from a header value: 16 numbers, or text holding them.
fn matrix(value: &Value) -> Option<[f64; 16]> {
    let mut flat = vec![];
    match value {
        Value::String(s) => {
            for word in s.replace([',', '[', ']'], " ").split_whitespace() {
                flat.push(word.parse::<f64>().ok()?);
            }
        }
        Value::Array(_) => {
            if !flatten(value, &mut flat) {
                return None;
            }
        }
        _ => return None,
    }
    if flat.len() != 16 || flat.iter().any(|v| !v.is_finite()) {
        return None;
    }
    flat.try_into().ok()
}

fn transposed(m: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| m[(i % 4) * 4 + i / 4])
}

// A header matrix in the column vector convention: one with translation in the last column and a last row of (0, 0, 0, 1) is kept, every other one is transposed.
fn to_column_convention(m: &[f64; 16]) -> [f64; 16] {
    let near_zero = |v: &[f64]| v.iter().all(|x| x.abs() <= 1e-8);
    let affine = near_zero(&m[12..15]) && (m[15] - 1.0).abs() <= 1e-9 * m[15].abs().max(1.0);
    let column_translation = !near_zero(&[m[3], m[7], m[11]]);
    if affine && column_translation {
        *m
    } else {
        transposed(m)
    }
}

// The inverse of a 4 by 4 matrix by Gauss-Jordan elimination with partial pivoting, or None when it is singular.
fn inverse(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut a = [[0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = m[r * 4 + c];
        }
        a[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col] == 0.0 {
            return None;
        }
        a.swap(col, pivot);
        let scale = a[col][col];
        for v in a[col].iter_mut() {
            *v /= scale;
        }
        for r in 0..4 {
            if r != col {
                let factor = a[r][col];
                if factor != 0.0 {
                    let row = a[col];
                    for (v, p) in a[r].iter_mut().zip(row) {
                        *v -= factor * p;
                    }
                }
            }
        }
    }
    Some(std::array::from_fn(|i| a[i / 4][4 + i % 4]))
}

// Camera fields from header attributes, or null when no field is present, camera_metadata in exr.py.
fn camera_metadata(attributes: &Map<String, Value>) -> Result<Value, ApiError> {
    let mut camera = Map::new();
    let mut sources = Map::new();
    let fields: [(&str, &[&str]); 6] = [
        ("focalLengthMm", &FOCAL_LENGTH_KEYS),
        ("horizontalApertureMm", &HORIZONTAL_APERTURE_KEYS),
        ("fovDegrees", &FOV_DEGREES_KEYS),
        ("pixelAspect", &PIXEL_ASPECT_KEYS),
        ("fNumber", &FNUMBER_KEYS),
        ("focusDistance", &FOCUS_DISTANCE_KEYS),
    ];
    for (field, keys) in fields {
        if let Some((name, value)) = lookup(attributes, keys) {
            if let Some(n) = number(value) {
                camera.insert(field.into(), json!(n));
                sources.insert(field.into(), json!(name));
            }
        }
    }
    let get = |camera: &Map<String, Value>, key: &str| camera.get(key).and_then(Value::as_f64);
    if let Some(fov) = get(&camera, "fovDegrees").filter(|f| *f > 0.0 && *f < 180.0) {
        let half = (fov.to_radians() / 2.0).tan();
        match (get(&camera, "focalLengthMm"), get(&camera, "horizontalApertureMm")) {
            (None, Some(aperture)) => {
                camera.insert("focalLengthMm".into(), json!(aperture / (2.0 * half)));
                sources.insert("focalLengthMm".into(), sources["fovDegrees"].clone());
            }
            (Some(focal), None) => {
                camera.insert("horizontalApertureMm".into(), json!(2.0 * focal * half));
                sources.insert("horizontalApertureMm".into(), sources["fovDegrees"].clone());
            }
            _ => {}
        }
    }
    let singular = || ApiError::new(500, "LinAlgError: Singular matrix");
    let world = lookup(attributes, &WORLD_TO_CAMERA_KEYS).and_then(|(name, value)| matrix(value).map(|m| (name, m)));
    let pair = match world {
        Some((name, raw)) => {
            let world_to_camera = to_column_convention(&raw);
            Some((name, world_to_camera, inverse(&world_to_camera).ok_or_else(singular)?))
        }
        None => match lookup(attributes, &CAMERA_TO_WORLD_KEYS).and_then(|(name, value)| matrix(value).map(|m| (name, m))) {
            Some((name, raw)) => {
                let camera_to_world = to_column_convention(&raw);
                Some((name, inverse(&camera_to_world).ok_or_else(singular)?, camera_to_world))
            }
            None => None,
        },
    };
    if let Some((name, world_to_camera, camera_to_world)) = pair {
        camera.insert("worldToCamera".into(), json!(world_to_camera));
        camera.insert("cameraToWorld".into(), json!(camera_to_world));
        sources.insert("worldToCamera".into(), json!(name));
        sources.insert("cameraToWorld".into(), json!(name));
    }
    if camera.is_empty() {
        return Ok(Value::Null);
    }
    camera.insert("sources".into(), Value::Object(sources));
    Ok(Value::Object(camera))
}

fn folded(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn colorspace_from_text(text: &str) -> Option<&'static str> {
    let f = folded(text);
    if f.contains("acescg") || f.contains("ap1") {
        Some("acescg")
    } else if f.contains("2065") || f.contains("ap0") || f == "aces" {
        Some("aces2065-1")
    } else if f.contains("709") || f.contains("srgb") {
        Some("rec709")
    } else {
        None
    }
}

// The primaries a header names, as {colorspace, attribute}, or null, colorspace_hint in exr.py.
// Checked in order: acesImageContainerFlag equal to 1 (SMPTE ST 2065-4), the chromaticities matched against the known primaries within 0.001, then a text attribute whose name ends in colorspace.
fn colorspace_hint(attributes: &Map<String, Value>) -> Value {
    for (name, value) in attributes {
        if name.to_lowercase() == "acesimagecontainerflag" && number(value) == Some(1.0) {
            return json!({ "colorspace": "aces2065-1", "attribute": name });
        }
    }
    for (name, value) in attributes {
        let Some(list) = value.as_array().filter(|l| l.len() == 8 && name.to_lowercase() == "chromaticities") else { continue };
        let got: Vec<f64> = list.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect();
        for (space, want) in PRIMARIES {
            if got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-3 + 1e-5 * b.abs()) {
                return json!({ "colorspace": space, "attribute": name });
            }
        }
    }
    for (name, value) in attributes {
        if let (true, Some(text)) = (folded(name).ends_with("colorspace"), value.as_str()) {
            if let Some(space) = colorspace_from_text(text) {
                return json!({ "colorspace": space, "attribute": name });
            }
        }
    }
    Value::Null
}

// Channel names grouped by layer (the name before the last dot), in first seen order.
fn layers(names: &[String]) -> Value {
    let mut grouped = Map::new();
    for name in names {
        let (layer, channel) = name.rsplit_once('.').unwrap_or(("", name));
        if let Value::Array(list) = grouped.entry(layer.to_string()).or_insert_with(|| json!([])) {
            list.push(json!(channel));
        }
    }
    Value::Object(grouped)
}

// The answer of /api/exr/info for a described file, info in exr.py.
pub fn info(found: &Described) -> Result<Value, ApiError> {
    let mut camera = Value::Null;
    for part in &found.parts {
        camera = camera_metadata(&part.attributes)?;
        if !camera.is_null() {
            break;
        }
    }
    let names = found.channels();
    let parts: Vec<Value> = found
        .parts
        .iter()
        .map(|p| json!({ "index": p.index, "name": p.name, "channels": p.channels, "dataWindow": p.data_window, "displayWindow": p.display_window, "format": p.format, "deep": false, "tile": p.tile }))
        .collect();
    Ok(json!({
        "path": shown(&found.path),
        "width": found.width(),
        "height": found.height(),
        "fileFormat": found.format,
        "encoding": if found.srgb { "srgb" } else { "linear" },
        "channels": names,
        "layers": layers(&names),
        "parts": parts,
        "metadata": found.parts[0].attributes,
        "camera": camera,
        "colorspace": colorspace_hint(&found.parts[0].attributes),
    }))
}

// A frame number from a query or a body: absent, or an integer of 0 or more.
pub(crate) fn frame_number(value: Option<&Value>) -> Result<Option<u64>, ApiError> {
    let bad = |shown: String| ApiError::bad(format!("frame must be an integer, got {shown}"));
    let n = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.is_empty() => return Ok(None),
        Some(Value::String(s)) => s.trim().parse::<i64>().map_err(|_| bad(format!("{s:?}")))?,
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)).ok_or_else(|| bad(n.to_string()))?,
        Some(other) => return Err(bad(other.to_string())),
    };
    if n < 0 {
        return Err(ApiError::bad(format!("frame must be >= 0, got {n}")));
    }
    Ok(Some(n as u64))
}

// Describes the file a route names; a file with content this reader has not been checked on goes to the sidecar when it can start.
fn open(api: &Api, r: &Request, path: Option<&Value>, frame: Option<&Value>) -> Routed<Described> {
    let text = path.and_then(Value::as_str).unwrap_or("");
    let path = api.resolve_input(text, frame_number(frame)?)?;
    let found = describe(&path)?;
    if r.python && !found.unverified.is_empty() {
        return Err(Stop::Python(format!("content the native reader does not read as OpenImageIO does: {}", found.unverified.join(", "))));
    }
    Ok(found)
}

pub(crate) fn info_route(api: &Api, r: &Request) -> Routed<Value> {
    let query = |key: &str| r.query(key).map(|v| json!(v));
    Ok(info(&open(api, r, query("path").as_ref(), query("frame").as_ref())?)?)
}

// The colorspace hint of the first part, as a primaries id.
fn hinted(found: &Described) -> Option<String> {
    colorspace_hint(&found.parts[0].attributes).get("colorspace").and_then(Value::as_str).map(String::from)
}

fn known_primaries(space: &str) -> Result<(), ApiError> {
    if PRIMARIES.iter().any(|(name, _)| *name == space) {
        return Ok(());
    }
    Err(ApiError::bad(format!("ValueError: colorspace must be one of ['aces2065-1', 'acescg', 'rec709'], got {space:?}")))
}

fn names_of(value: Option<&Value>) -> Option<Vec<String>> {
    let list = value?.as_array()?;
    (!list.is_empty()).then(|| list.iter().map(|v| v.as_str().unwrap_or_default().to_string()).collect())
}

// sRGB transfer of a linear value clipped to 0 to 1 (IEC 61966-2-1).
fn srgb_encode(v: f64) -> f64 {
    let l = v.clamp(0.0, 1.0);
    if l <= 0.0031308 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

// An sRGB PNG of one, three, or four channels of a described file, preview_png in exr.py.
// `names` defaults to the generic color guess, then the first three channels of the first part; `max_size` limits the longer side by box averaging with the smallest integer step that fits.
// Three or four channels are converted to Rec. 709 from `colorspace` (default: the header hint, then Rec. 709); a fourth channel is alpha, which divides the color where it is above zero.
pub fn preview_png(found: &Described, names: Option<Vec<String>>, exposure: f64, max_size: Option<u64>, colorspace: Option<&str>) -> Routed<Vec<u8>> {
    let mut names = match names {
        Some(names) => names,
        None => match channels::guess(&found.channels(), "generic").map_err(ApiError::bad)?.1 {
            Some(color) => color,
            None => found.parts[0].channels.iter().take(3).cloned().collect(),
        },
    };
    if names.len() == 2 {
        names.truncate(1);
    }
    if !matches!(names.len(), 1 | 3 | 4) {
        return Err(ApiError::bad(format!("ValueError: preview takes 1, 3, or 4 channels, got {}", names.len())).into());
    }
    let step = match max_size {
        Some(limit) if limit > 0 => (found.width().max(found.height()) as u64).div_ceil(limit).max(1) as usize,
        _ => 1,
    };
    let space = match (names.len(), colorspace) {
        (1, _) => "rec709".to_string(),
        (_, Some(space)) => space.to_string(),
        (_, None) => hinted(found).unwrap_or_else(|| "rec709".into()),
    };
    let to_rec709 = if space == "rec709" {
        None
    } else {
        known_primaries(&space)?;
        Some(conversion_matrix(&space, "rec709").map_err(|e| ApiError::bad(e.to_string()))?)
    };
    let planes = read_channels(found, &names, step)?;
    let count = names.len();
    let gain = 2f64.powf(exposure);
    let clean = lensed_core::sources::plate_value;
    let mut out = Vec::with_capacity(planes.width * planes.height * count);
    for p in 0..planes.width * planes.height {
        if count == 1 {
            out.push((srgb_encode(clean(planes.data[0][p]) * gain) * 255.0).round_ties_even() as u8);
            continue;
        }
        let mut rgb = [clean(planes.data[0][p]), clean(planes.data[1][p]), clean(planes.data[2][p])];
        if let Some(m) = &to_rec709 {
            rgb = [0, 1, 2].map(|i| m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2]);
        }
        let alpha = (count == 4).then(|| clean(planes.data[3][p]));
        if let Some(a) = alpha.filter(|a| *a > 0.0) {
            rgb = rgb.map(|v| v / a);
        }
        out.extend(rgb.map(|v| (srgb_encode(v * gain) * 255.0).round_ties_even() as u8));
        if let Some(a) = alpha {
            out.push((a.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8);
        }
    }
    let kind = match count {
        1 => image::ExtendedColorType::L8,
        3 => image::ExtendedColorType::Rgb8,
        _ => image::ExtendedColorType::Rgba8,
    };
    let mut png = vec![];
    let encoder =
        image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::NoFilter);
    image::ImageEncoder::write_image(encoder, &out, planes.width as u32, planes.height as u32, kind).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(png)
}

pub(crate) fn preview_route(api: &Api, r: &Request, body: &Value) -> Routed<Vec<u8>> {
    let found = open(api, r, body.get("path"), body.get("frame"))?;
    let exposure = match body.get("exposure") {
        None | Some(Value::Null) => 0.0,
        Some(v) => number(v).ok_or_else(|| ApiError::bad("exposure must be a number"))?,
    };
    let max_size = match body.get("maxSize") {
        None | Some(Value::Null) => None,
        Some(v) => Some(number(v).filter(|n| *n >= 0.0).ok_or_else(|| ApiError::bad("maxSize must be a number"))? as u64),
    };
    let colorspace = body.get("colorspace").and_then(Value::as_str).filter(|s| !s.is_empty());
    preview_png(&found, names_of(body.get("channels")), exposure, max_size, colorspace)
}

// Whether a focal length the page sends is the one the extraction computes from the lens.
fn same_focal_length(sent: Option<&Value>, own: f64) -> bool {
    match sent {
        None | Some(Value::Null) => true,
        Some(v) => v.as_f64().is_some_and(|sent| (sent.abs() - own.abs()).abs() <= 1e-9 * own.abs()),
    }
}

// True when the request names no image scale, or the image scale [across, down] of the rig for a source at sources.assumedDistanceMm (lensed_core::sensor::image_scale) within 1e-9 relative.
fn same_image_scale(sent: Option<&Value>, rig: &Rig) -> bool {
    match sent {
        None | Some(Value::Null) => true,
        Some(Value::Array(list)) if list.len() == 2 => match lensed_core::sensor::image_scale(rig, Some(rig.sources.assumed_distance_mm)) {
            Ok(own) => same_focal_length(Some(&list[0]), own[0]) && same_focal_length(Some(&list[1]), own[1]),
            Err(_) => false,
        },
        Some(_) => false,
    }
}

// POST /api/exr/emitters for sources.mode luminance, api_exr_emitters in serve.py.
pub(crate) fn emitters_route(api: &Api, r: &Request, body: &Value) -> Routed<Value> {
    let found = open(api, r, body.get("path"), body.get("frame"))?;
    let rig_value = body.get("rig").filter(|v| v.is_object()).ok_or_else(|| ApiError::bad("rig is required"))?;
    let mode = rig_value.pointer("/sources/mode").and_then(Value::as_str);
    match mode {
        Some("luminance") => {}
        Some("position") => return Err(Stop::Python("position mode is extracted by the sidecar".into())),
        other => return Err(ApiError::bad(format!("sources.mode {} does not read an EXR", other.map_or("None".into(), |m| format!("{m:?}")))).into()),
    }
    let described = info(&found)?;
    let requested = match body.get("channels") {
        Some(Value::Array(list)) => json!({ "color": list }),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        _ => json!({}),
    };
    let preset = body.get("preset").and_then(Value::as_str).unwrap_or("generic");
    let (_, guessed) = channels::guess(&found.channels(), preset).map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    let color = names_of(requested.get("color")).or(guessed).ok_or_else(|| ApiError::bad("no color channels found, pass channels.color"))?;
    let hint = described["colorspace"].clone();
    let colorspace = body
        .get("colorspace")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| hinted(&found))
        .unwrap_or_else(|| "rec709".into());
    known_primaries(&colorspace)?;
    if color.len() < 3 {
        return Err(ApiError::bad(format!("ValueError: image needs 3 channels, got {}", color.len())).into());
    }
    let rig = Rig::from_value(rig_value).map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    let working = rig.working_space();
    if working != WorkingSpace::Rec709 {
        return Err(Stop::Python("extraction in an ACEScg working space uses the sidecar's luminance weights".into()));
    }
    let paraxial = paraxial_trace(&rig.lens, lensed_core::rig::AUTO_FOCUS_LAMBDA_NM).map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    if !same_focal_length(body.get("eflMm"), paraxial.efl) || !same_focal_length(body.get("eflXMm"), paraxial.efl_x) {
        return Err(Stop::Python("the request names a focal length that is not the lens's own".into()));
    }
    if !same_image_scale(body.get("imageScaleMm"), &rig) {
        return Err(Stop::Python("the request names an image scale that is not the rig's own".into()));
    }
    let planes = read_channels(&found, &color[..3], 1)?;
    let convert =
        if colorspace == working.name() { None } else { Some(conversion_matrix(&colorspace, working.name()).map_err(|e| ApiError::bad(e.to_string()))?) };
    let mut data = vec![0f32; planes.width * planes.height * 3];
    for (p, px) in data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let rgb = [planes.data[0][p] as f64, planes.data[1][p] as f64, planes.data[2][p] as f64];
        let rgb = match &convert {
            Some(m) => [0, 1, 2].map(|i| m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2]),
            None => rgb,
        };
        px.copy_from_slice(&rgb.map(|v| v as f32));
    }
    let view = ImageView { width: planes.width, height: planes.height, data: &data };
    let found_emitters = emitters_from_luminance(&view, &rig).map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    // The sidecar's emitters carry no bounding box, so it is left out here too.
    let mut emitters = serde_json::to_value(found_emitters).map_err(|e| ApiError::new(500, e.to_string()))?;
    for emitter in emitters.as_array_mut().into_iter().flatten() {
        if let Some(fields) = emitter.as_object_mut() {
            fields.remove("bbox");
        }
    }
    Ok(json!({
        "path": shown(&found.path),
        "mode": "luminance",
        "channels": { "color": color },
        "colorspace": colorspace,
        "colorspaceHint": hint,
        "workingColorspace": working.name(),
        "camera": described["camera"],
        "emitters": emitters,
    }))
}

// Header attributes from a JSON object of text and number values.
fn metadata(value: Option<&Value>, label: &str) -> Result<Vec<(String, Meta)>, ApiError> {
    let map = match value {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(ApiError::bad(format!("{label} must be a JSON object"))),
    };
    map.iter()
        .map(|(key, item)| match item {
            Value::String(s) => Ok((key.clone(), Meta::text(s.clone()))),
            Value::Number(n) => Ok((key.clone(), Meta::number(n.as_f64().unwrap_or(0.0)))),
            _ => Err(ApiError::bad(format!("{label} value {key:?} must be a string or a number"))),
        })
        .collect()
}

const LAYERS_CONTENT_TYPE: &str = "application/x-lensed-layers";
const LAYERS_MAGIC: &[u8; 4] = b"VGLY";

// The header and layers of a framed layers body, parse_layers_body in exr.py.
// Bytes 0 to 3 are VGLY and bytes 4 to 7 the length of a UTF-8 JSON header, which is zero padded to a multiple of 4 bytes and followed by the RGB values of each layer with `bytes` above 0.
fn parse_layers_body(body: &[u8]) -> Result<(Value, Vec<OutLayer>), String> {
    if body.len() < 8 || &body[..4] != LAYERS_MAGIC {
        return Err("layers body must start with VGLY".into());
    }
    let size = u32::from_le_bytes([body[4], body[5], body[6], body[7]]) as usize;
    if 8 + size > body.len() {
        return Err("layers header runs past the end of the body".into());
    }
    let header: Value = serde_json::from_slice(&body[8..8 + size]).map_err(|e| e.to_string())?;
    let item = match header.get("dtype").and_then(Value::as_str) {
        Some("half") => 2,
        Some("float") => 4,
        _ => return Err("dtype must be half or float".into()),
    };
    let int = |v: Option<&Value>| v.and_then(Value::as_i64).unwrap_or(0);
    let (width, height) = (int(header.get("width")), int(header.get("height")));
    if width <= 0 || height <= 0 {
        return Err("width and height must be positive".into());
    }
    let mut offset = 8 + size + (4 - size % 4) % 4;
    let mut layers = vec![];
    for entry in header.get("layers").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let (w, h, count) = (int(entry.get("width")), int(entry.get("height")), int(entry.get("bytes")) as usize);
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if w <= 0 || h <= 0 || w > width || h > height {
            return Err(format!("layer {name:?} is {w} by {h}, which must be positive and at most {width} by {height}"));
        }
        let (w, h) = (w as usize, h as usize);
        if count == 0 {
            layers.push(OutLayer { name, width: w, height: h, data: None });
            continue;
        }
        if count != w * h * 3 * item {
            return Err(format!("layer {name:?} has {count} bytes, expected {}", w * h * 3 * item));
        }
        let Some(bytes) = body.get(offset..offset + count) else { return Err(format!("layer {name:?} runs past the end of the body")) };
        let data: Vec<f32> = if item == 2 {
            bytes.as_chunks::<2>().0.iter().map(|b| half::f16::from_le_bytes([b[0], b[1]]).to_f32()).collect()
        } else {
            bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        };
        layers.push(OutLayer { name, width: w, height: h, data: Some(data) });
        offset += count;
    }
    if offset != body.len() {
        return Err(format!("layers body has {} bytes after the last layer", body.len().saturating_sub(offset)));
    }
    if layers.is_empty() {
        return Err("no layers".into());
    }
    Ok((header, layers))
}

// Writes a framed layers body: every layer upsampled to the image size, float16 or float32, and the optional PNG preview of the layer named "".
fn write_layers(api: &Api, path: &Path, body: &[u8]) -> Routed<Value> {
    let (header, layers) = parse_layers_body(body).map_err(|e| ApiError::bad(format!("layers body: {e}")))?;
    let attributes = metadata(header.get("metadata"), "metadata")?;
    let (width, height) = (header["width"].as_u64().unwrap_or(0) as usize, header["height"].as_u64().unwrap_or(0) as usize);
    let png = header.get("png").filter(|p| p.is_object());
    let png_path = match png {
        Some(png) => {
            let path = api.resolve_path(png.get("path").and_then(Value::as_str).unwrap_or(""))?;
            if super::extension(&path) != "png" {
                return Err(ApiError::bad("png.path must end in .png").into());
            }
            Some(path)
        }
        None => None,
    };
    let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
    let half = header["dtype"] == "half";
    exr_out::write_layers(path, width, height, &layers, &LayerFile { half, upsample: Upsample::Lit }, &attributes)
        .map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    let mut result = json!({ "ok": true, "path": shown(path), "width": width, "height": height, "layers": names, "dtype": header["dtype"] });
    if let (Some(png_path), Some(png)) = (png_path, png) {
        let beauty = layers.iter().find(|l| l.name.is_empty() && l.width == width && l.height == height).and_then(|l| l.data.as_ref());
        let beauty = beauty.ok_or_else(|| ApiError::bad("png needs a full size layer named \"\""))?;
        let exposure = png.get("exposure").and_then(Value::as_f64).unwrap_or(0.0);
        exr_out::write_preview(&png_path, beauty, width, height, exposure).map_err(|e| ApiError::new(500, e))?;
        result["png"] = json!(shown(&png_path));
    }
    Ok(result)
}

// POST /api/exr/write?path=: an EXR from raw float32 channels named by X-Channels, or from a framed layers body.
pub(crate) fn write_route(api: &Api, r: &Request) -> Routed<Value> {
    let path = api.resolve_path(r.query("path").unwrap_or(""))?;
    if super::extension(&path) != "exr" {
        return Err(ApiError::bad("path must end in .exr").into());
    }
    if r.content_type() == LAYERS_CONTENT_TYPE {
        return write_layers(api, &path, &r.body);
    }
    let size = |name: &str| r.header(name).and_then(|v| v.trim().parse::<i64>().ok()).ok_or_else(|| ApiError::bad("X-Width and X-Height must be integers"));
    let (width, height) = (size("x-width")?, size("x-height")?);
    let names: Vec<String> = r.header("x-channels").unwrap_or("").split(',').map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect();
    if width <= 0 || height <= 0 || names.is_empty() {
        return Err(ApiError::bad("X-Width, X-Height, and X-Channels are required").into());
    }
    let (width, height) = (width as usize, height as usize);
    let expected = width * height * names.len() * 4;
    if r.body.len() != expected {
        return Err(ApiError::bad(format!("body has {} bytes, expected {expected}", r.body.len())).into());
    }
    if names.iter().any(|n| n.contains('/')) {
        return Err(Stop::Python("channels named part/channel are written as a multi part file by the sidecar".into()));
    }
    let attributes = match r.header("x-metadata").filter(|t| !t.is_empty()) {
        Some(text) => {
            let value: Value =
                serde_json::from_str(&super::percent_decode(text, false)).map_err(|e| ApiError::bad(format!("X-Metadata is not valid JSON: {e}")))?;
            metadata(Some(&value), "X-Metadata")?
        }
        None => vec![],
    };
    let values: Vec<f32> = r.body.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    exr_out::write_channels(&path, width, height, &names, &values, &attributes).map_err(|e| ApiError::bad(format!("ValueError: {e}")))?;
    Ok(json!({ "ok": true, "path": shown(&path), "width": width, "height": height, "channels": names }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_fields_come_from_the_first_named_attribute() {
        let mut attributes = Map::new();
        attributes.insert("exr/cameraFocalLength".into(), json!([35.0]));
        attributes.insert("cameraFov".into(), json!("54.4"));
        attributes.insert("PixelAspectRatio".into(), json!(2.0));
        // An Imath row vector matrix: translation in elements 12 to 14.
        attributes.insert("worldToCamera".into(), json!([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 6.0, 7.0, 1.0]));
        let camera = camera_metadata(&attributes).unwrap();
        assert_eq!(camera["focalLengthMm"], 35.0);
        assert_eq!(camera["pixelAspect"], 2.0);
        assert!((camera["horizontalApertureMm"].as_f64().unwrap() - 2.0 * 35.0 * (54.4f64.to_radians() / 2.0).tan()).abs() < 1e-12);
        assert_eq!(camera["sources"]["horizontalApertureMm"], "cameraFov");
        assert_eq!(camera["worldToCamera"][3], 5.0);
        assert_eq!(camera["cameraToWorld"][3], -5.0);
        assert_eq!(camera["cameraToWorld"][11], -7.0);
        assert_eq!(camera_metadata(&Map::new()).unwrap(), Value::Null);
    }

    #[test]
    fn hints_follow_the_flag_the_chromaticities_then_the_name() {
        let mut attributes = Map::new();
        attributes.insert("oiio:ColorSpace".into(), json!("ACEScg"));
        assert_eq!(colorspace_hint(&attributes)["colorspace"], "acescg");
        attributes.insert("chromaticities".into(), json!([0.64, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329]));
        assert_eq!(colorspace_hint(&attributes), json!({ "colorspace": "rec709", "attribute": "chromaticities" }));
        attributes.insert("acesImageContainerFlag".into(), json!(1));
        assert_eq!(colorspace_hint(&attributes)["colorspace"], "aces2065-1");
    }

    #[test]
    fn a_general_inverse_inverts() {
        let m = [2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 3.0, 2.0, 0.0, 4.0, 0.0, 3.0, 0.0, 0.0, 0.0, 1.0];
        let inv = inverse(&m).unwrap();
        for r in 0..4 {
            for c in 0..4 {
                let v: f64 = (0..4).map(|k| m[r * 4 + k] * inv[k * 4 + c]).sum();
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-12);
            }
        }
        assert!(inverse(&[0.0; 16]).is_none());
    }

    #[test]
    fn layers_bodies_parse_and_refuse_bad_sizes() {
        let header =
            br#"{"width":2,"height":1,"dtype":"float","layers":[{"name":"","width":2,"height":1,"bytes":24},{"name":"g","width":1,"height":1,"bytes":0}]}"#;
        let mut body = b"VGLY".to_vec();
        body.extend((header.len() as u32).to_le_bytes());
        body.extend(header);
        body.extend(vec![0u8; (4 - header.len() % 4) % 4]);
        for v in [1f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
            body.extend(v.to_le_bytes());
        }
        let (parsed, layers) = parse_layers_body(&body).unwrap();
        assert_eq!(parsed["dtype"], "float");
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].data.as_deref(), Some(&[1f32, 2.0, 3.0, 4.0, 5.0, 6.0][..]));
        assert!(layers[1].data.is_none());
        body.push(0);
        assert!(parse_layers_body(&body).err().unwrap().contains("after the last layer"));
        assert!(parse_layers_body(b"nope").is_err());
    }
}
