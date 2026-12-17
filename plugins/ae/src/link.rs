// The Open in Lensed button: hands the effect's frame, lens, and look to the Lensed app and takes them back, by the host link of docs/SCENE.md.
// The Nuke node's side of the same link is plugins/nuke/lensed_link.py, which this file follows field by field.
//
// The button reads the frame at the current time (render::load_frame) and writes its plate to an EXR, the depth layer to another, and a link file, `<name>.lensedlink.json`, beside them: a scene document with the rig the effect renders with, the plate, the depth layer, the layer switches and gains, and a link block.
// It starts the app on the link file (`--link <path>`), or opens a running server in a browser when no app is found, and waits in a small window.
// The app's Accept or Cancel writes `<name>.lensedreturn.json` beside the link file; an accepted scene is applied to the effect's parameters and rig state.
// Files go in `<project folder>/<project name>_lensed/`, or in the temp folder for a project that is not saved.
// Each press names its files by the effect and the time, and removes those of the effect's earlier presses; a rig file an answer brought stays, named by its content.
// The app is found from the environment variable LENSED_APP (the executable), then its install folders, then its Start menu shortcut; LENSED_URL names a running server (default http://127.0.0.1:8190), used when none is found.

use crate::params::{check_value, enable_key, float_value, gain_key, pixel8, popup_value, set_check, set_float, set_popup};
use crate::render::{color_at, point_at};
use crate::*;
use serde_json::{Map, Value, json};

const LINK_SUFFIX: &str = ".lensedlink.json";
const RETURN_SUFFIX: &str = ".lensedreturn.json";
const PLATE_SUFFIX: &str = ".plate.exr";
const DEPTH_SUFFIX: &str = ".depth.exr";
const DEFAULT_URL: &str = "http://127.0.0.1:8190";
// The host name the app shows beside the node.
const HOST: &str = "After Effects";
// The host name this plugin records in meta.writtenBy of the rigs and scenes it writes (lensed_core with_written_by).
const WRITER: &str = "lensed-ae";
// The node name the app shows, and the stem of the link files.
const NODE: &str = "lensed";

// The scene's colorspace id of each LENSED_COLORSPACE_ value.
const COLORSPACE_IDS: [&str; 3] = ["rec709", "acescg", "aces2065-1"];
// The link's sources value and the rig's sources.mode of each Sources choice, as the Nuke node sends them.
const LINK_SOURCES: [&str; 4] = ["plate", "3d", "manual", "plate3d"];
const SOURCE_MODES: [&str; 4] = ["luminance", "usd", "luminance", "luminance"];

// The folder of the link files: beside the project, or in the temp folder for a project that is not saved.
fn session_dir() -> Result<String, String> {
    let project = ae::aegp::suites::Project::new().and_then(|s| s.project_by_index(0).and_then(|h| s.project_path(h))).unwrap_or_default();
    let path = std::path::Path::new(&project);
    let folder = match (path.parent(), path.file_stem()) {
        (Some(parent), Some(stem)) if !project.is_empty() && !parent.as_os_str().is_empty() => parent.join(format!("{}_lensed", stem.to_string_lossy())),
        _ => std::env::temp_dir().join("lensed_ae"),
    };
    std::fs::create_dir_all(&folder).map_err(|e| format!("the folder {} could not be made ({e}).", folder.display()))?;
    Ok(folder.to_string_lossy().replace('\\', "/"))
}

// A gain as the app's layer rows hold it, in stops.
fn stops(gain: f64) -> f64 {
    if gain > 0.0 { (gain.log2() * 1e6).round() / 1e6 } else { -20.0 }
}

// Sets the member at a path of an object, making the objects on the way.
fn set_at(root: &mut Value, path: &[&str], value: Value) {
    let mut node = root;
    for part in &path[..path.len() - 1] {
        if !node.get(*part).is_some_and(Value::is_object) {
            node[*part] = Value::Object(Map::new());
        }
        node = &mut node[*part];
    }
    node[path[path.len() - 1]] = value;
}

// The rows of the Layers group, in its order: a layer has a switch and a gain, a view row that is not a layer a switch alone.
fn layer_rows(params: &ae::Parameters<Pk>) -> Map<String, Value> {
    let g = globals();
    let mut rows = Map::new();
    for name in g.layers.iter().chain(g.view_rows.iter()) {
        if rows.contains_key(name) {
            continue;
        }
        let on = check_value(params, enable_key(name));
        let row = if g.layers.contains(name) {
            let gain = float_value(params, gain_key(name));
            json!({ "visible": on && gain > 0.0, "solo": false, "gain": stops(gain) })
        } else {
            json!({ "visible": on, "solo": false, "gain": 0.0 })
        };
        rows.insert(name.clone(), row);
    }
    rows
}

// What the engine slot holds of the frame: the rig inputs as they were sent, the plate, and the depth plate, empty without a depth layer.
struct Rendered {
    rig_text: String,
    overrides: String,
    patch: String,
    view_rows: String,
    plate: Vec<f32>,
    size: (usize, usize),
    frame: i64,
    scale: (f64, f64),
    colorspace: i32,
    depth_rgba: Vec<f32>,
    depth_mm: Vec<f32>,
    depth_size: (usize, usize),
}

fn rendered(id: u64, doc: &RigDoc) -> Rendered {
    let arc = slot(id);
    let s = arc.lock().unwrap();
    let has_render = !s.rig_text.is_empty();
    let or_null = |t: &str| if t.is_empty() { "null".to_string() } else { t.to_string() };
    Rendered {
        rig_text: if has_render { s.rig_text.clone() } else { doc.rig_text() },
        overrides: if has_render { or_null(&s.overrides) } else { or_null(&doc.overrides) },
        patch: if has_render { or_null(&s.patch) } else { "null".to_string() },
        view_rows: if has_render { or_null(&s.view_rows) } else { "null".to_string() },
        plate: if s.plate.len() == s.plate_size.0 * s.plate_size.1 * 3 { s.plate.clone() } else { Vec::new() },
        size: s.plate_size,
        frame: s.plate_frame,
        scale: s.plate_scale,
        colorspace: s.plate_colorspace,
        depth_rgba: if s.depth_set { s.depth_rgba.clone() } else { Vec::new() },
        depth_mm: if s.depth_set { s.depth_mm.clone() } else { Vec::new() },
        depth_size: s.depth_size,
    }
}

// The scene document the app opens: the rig the effect renders with and the parameter values the engine takes apart from the rig, the plate, the depth layer, and the layer switches and gains.
fn build_scene(doc: &RigDoc, params: &ae::Parameters<Pk>, in_data: &InData, r: &Rendered, plate_path: Option<&str>, depth_path: Option<&str>, project: &str) -> Result<Value, String> {
    let merged = lf::state::merged_rig(&r.rig_text, &r.overrides, &r.patch, &r.view_rows)?;
    let mut rig: Value = serde_json::from_str(&merged).map_err(|e| format!("the rig does not read ({e})."))?;
    let choice = popup_value(params, P_SOURCES).clamp(0, 3) as usize;
    let exposure = float_value(params, P_EXPOSURE);
    set_at(&mut rig, &["sources", "mode"], json!(SOURCE_MODES[choice]));
    set_at(&mut rig, &["sources", "threshold"], json!(float_value(params, P_THRESHOLD)));
    set_at(&mut rig, &["sources", "gain"], json!(float_value(params, P_SOURCE_GAIN).max(0.0)));
    set_at(&mut rig, &["sources", "track", "enabled"], json!(check_value(params, P_TRACK)));
    set_at(&mut rig, &["render", "exposure"], json!(exposure));
    let tint = color_at(params, P_FLARE_TINT_COLOR);
    set_at(
        &mut rig,
        &["render", "flareTint"],
        json!({ "enabled": check_value(params, P_FLARE_TINT), "color": [tint[0].max(0.0), tint[1].max(0.0), tint[2].max(0.0)] }),
    );
    let ghost_scale = float_value(params, P_GHOST_SCALE);
    if ghost_scale > 0.0 {
        set_at(&mut rig, &["render", "ghostScale"], json!(ghost_scale.clamp(1.0 / 16.0, 1.0)));
    }

    // The manual source in the plate's pixels, x from the left and y from the bottom, as the link counts them; without a plate the layer's own size stands in.
    let (w, h, scale) = if r.plate.is_empty() {
        (in_data.width().max(1) as f64, in_data.height().max(1) as f64, (1.0, 1.0))
    } else {
        (r.size.0 as f64, r.size.1 as f64, r.scale)
    };
    let light_on = check_value(params, P_LIGHT);
    let (x, y) = point_at(params, P_LIGHT_POSITION);
    let manual_px = json!({
        "on": light_on,
        "x": x * scale.0,
        "y": h - y * scale.1,
        "sizePx": (float_value(params, P_LIGHT_SIZE) * scale.0).max(0.5),
        "brightness": float_value(params, P_LIGHT_BRIGHTNESS),
        "width": w,
        "height": h,
    });
    let mut link = json!({
        "host": HOST,
        "node": NODE,
        "script": project,
        "frame": r.frame,
        "version": 1,
        "manualPx": manual_px,
        "sources": LINK_SOURCES[choice],
        "lookOn": true,
    });
    if reads_scene(choice as i32) {
        let lights = std::fs::read_to_string(&doc.scene_lights).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
        match lights {
            Some(l) if l.get("camera").is_some() => link["sceneLights"] = l,
            _ => return Err(format!("Sources is {}; choose a Scene lights file with a camera first.", SOURCES_LABELS[choice])),
        }
    }
    let colorspace = COLORSPACE_IDS[(r.colorspace.clamp(0, 2)) as usize];
    // The app's manual emitter is the scene schema's default one, switched as Add manual source is; the link's manualPx places it.
    let mut manual: Value = serde_json::from_str(MANUAL_EMITTER).map_err(|e| format!("the default manual source does not read ({e})."))?;
    manual["on"] = json!(light_on);
    Ok(json!({
        "kind": "scene",
        "name": NODE,
        "rig": rig,
        "inputs": scene_inputs(plate_path, depth_path, colorspace),
        "emitters": { "mode": "manual", "manual": [manual], "track": null, "plate": reads_plate(choice as i32), "enabled": true },
        "frame": null,
        "view": { "exposure": exposure, "layers": { "rows": layer_rows(params) } },
        "link": link,
    }))
}

// The scene's inputs (docs/SCENE.md): the plate, and the depth layer with its depth in mm, or null without either.
fn scene_inputs(plate_path: Option<&str>, depth_path: Option<&str>, colorspace: &str) -> Value {
    let mut inputs = Map::new();
    if let Some(p) = plate_path {
        inputs.insert("plate".to_string(), json!({ "path": p, "colorspace": colorspace }));
    }
    if let Some(p) = depth_path {
        inputs.insert(
            "depth".to_string(),
            json!({ "layers": [{ "path": p, "depthChannel": "depth.Z" }], "depthUnit": "mm", "depthFrom": "custom", "depthInverse": false, "colorspace": colorspace }),
        );
    }
    if inputs.is_empty() { Value::Null } else { Value::Object(inputs) }
}

// Writes the depth layer as the engine takes it, rows top first: the premultiplied RGBA, and the depth in mm in depth.Z, as a 32 bit float EXR.
fn write_depth(path: &str, rgba: &[f32], mm: &[f32], w: usize, h: usize) -> bool {
    use exr::prelude::{AnyChannel, AnyChannels, FlatSamples, Image, SmallVec, WritableImage};
    if w == 0 || h == 0 || mm.len() != w * h || rgba.len() != w * h * 4 {
        return false;
    }
    let mut list: SmallVec<[AnyChannel<FlatSamples>; 4]> = SmallVec::new();
    for (c, name) in ["R", "G", "B", "A"].into_iter().enumerate() {
        list.push(AnyChannel::new(name, FlatSamples::F32(rgba.iter().skip(c).step_by(4).copied().collect())));
    }
    list.push(AnyChannel::new("depth.Z", FlatSamples::F32(mm.to_vec())));
    Image::from_channels((w, h), AnyChannels::sort(list)).write().to_file(path).is_ok()
}

// Writes the plate, rows top first and three floats per pixel, as a 32 bit float EXR.
fn write_plate(path: &str, plate: &[f32], w: usize, h: usize) -> bool {
    if w == 0 || h == 0 || plate.len() != w * h * 3 {
        return false;
    }
    exr::prelude::write_rgb_file(path, w, h, |x, y| {
        let i = (y * w + x) * 3;
        (plate[i], plate[i + 1], plate[i + 2])
    })
    .is_ok()
}

// A rig written as a rig file named by its content beside the link files, so a new rig is a new path.
fn write_rig_file(folder: &str, stem: &str, rig: &Value) -> Result<String, String> {
    let text = serde_json::to_string_pretty(&lensed_core::with_written_by(rig, WRITER)).map_err(|e| e.to_string())?;
    // FNV-1a over the text, which only has to tell one rig of this effect from another.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash = (hash ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let path = format!("{folder}/{stem}.{:010x}.rig.json", hash & 0xff_ffff_ffff);
    if !std::path::Path::new(&path).is_file() {
        std::fs::write(&path, text).map_err(|e| format!("the rig file {path} could not be written ({e})."))?;
    }
    Ok(path)
}

fn number_at(v: &Value, path: &str) -> Option<f64> {
    v.pointer(path).and_then(Value::as_f64)
}

fn bool_at(v: &Value, path: &str) -> Option<bool> {
    v.pointer(path).and_then(Value::as_bool)
}

// Applies a scene the app sent back: the look, the sources, the manual source, and the layers, plus the rig as a rig file and the ghost resolution when they were edited in the app.
// The Sources choice stays the effect's: the app shows what the effect reads and does not change it.
// A number of the rig the app sent back, when it differs from the one it was sent.
fn edited_number(sent: &Value, rig: &Value, path: &str) -> Option<f64> {
    let v = number_at(rig, path)?;
    let same = number_at(sent, path).is_some_and(|s| (v - s).abs() <= 1e-9 * s.abs().max(v.abs()));
    (!same).then_some(v)
}

fn apply_return(scene: &Value, sent: &Value, doc: &mut RigDoc, params: &mut ae::Parameters<Pk>, r: &Rendered, folder: &str, stem: &str) -> Result<(), String> {
    let g = globals();
    let rig = scene.get("rig").filter(|v| v.is_object());
    let lens_edited = bool_at(scene, "/link/lensEdited").unwrap_or(true);
    let ghost_edited = bool_at(scene, "/link/ghostScaleEdited").unwrap_or(true);
    if let Some(rig) = rig
        && lens_edited
    {
        doc.rig = write_rig_file(folder, stem, rig)?;
        // The app's rig was the rig file with the overrides and the section switches in it, so the new rig file holds them.
        doc.overrides.clear();
    }
    let empty = Value::Null;
    let rig = rig.unwrap_or(&empty);
    if let Some(v) = number_at(scene, "/view/exposure").or_else(|| number_at(rig, "/render/exposure")) {
        set_float(params, P_EXPOSURE, v);
    }
    if let Some(v) = number_at(rig, "/sources/threshold") {
        set_float(params, P_THRESHOLD, v);
    }
    if let Some(v) = number_at(rig, "/sources/gain") {
        set_float(params, P_SOURCE_GAIN, v);
    }
    if let Some(v) = number_at(rig, "/render/ghostScale").filter(|v| *v > 0.0 && ghost_edited) {
        set_float(params, P_GHOST_SCALE, v);
    }
    if let Some(v) = bool_at(rig, "/render/flareTint/enabled") {
        set_check(params, P_FLARE_TINT, v);
    }
    if let Some(c) = rig.pointer("/render/flareTint/color").and_then(Value::as_array).filter(|c| c.len() == 3) {
        let rgb: Vec<f64> = c.iter().map(|v| v.as_f64().unwrap_or(1.0)).collect();
        if let Ok(mut p) = params.get_mut(P_FLARE_TINT_COLOR)
            && let Ok(mut color) = p.as_color_mut()
        {
            color.set_value(pixel8([rgb[0], rgb[1], rgb[2]]));
        }
    }
    if let Some(i) = rig.pointer("/camera/fit").and_then(Value::as_str).and_then(|fit| CAMERA_FIT_VALUES.iter().position(|v| *v == fit)) {
        set_popup(params, P_CAMERA_FIT, i as i32);
    }
    // The focus, the plate's squeeze, and the scene unit of a parameter replace the rig's at every render, so an edit of one in the app goes to the parameter.
    let sent_rig = sent.get("rig").unwrap_or(&empty);
    if let Some(v) = edited_number(sent_rig, rig, "/sensor/focusDistanceMm").filter(|_| popup_value(params, P_FOCUS_FROM) != FOCUS_RIG) {
        set_popup(params, P_FOCUS_FROM, FOCUS_DISTANCE);
        set_float(params, P_FOCUS_DISTANCE, v.clamp(1e-6, FOCUS_INFINITY_MM));
    }
    if let Some(v) = edited_number(sent_rig, rig, "/camera/sceneUnitToMm").filter(|v| *v > 0.0 && float_value(params, P_SCENE_UNIT) > 0.0) {
        set_float(params, P_SCENE_UNIT, v);
    }
    if let Some(v) = rig.pointer("/sources/plateSqueeze").filter(|v| sent_rig.pointer("/sources/plateSqueeze") != Some(v)).and_then(Value::as_str) {
        set_popup(params, P_PLATE_SQUEEZE, if v == "squeezed" { 2 } else { 1 });
    }
    for f in FLICKER_PARAMS {
        let Some(v) = rig.pointer(&format!("/flicker/{}", f.field.replace('.', "/"))) else { continue };
        match f.kind {
            b'b' => {
                if let Some(b) = v.as_bool() {
                    set_check(params, Pk(f.name), b);
                }
            }
            b'l' => {
                if let Some(i) = v.as_f64().and_then(|hz| FLICKER_LINE_HZ.iter().position(|&h| h == hz.round() as i64)) {
                    set_popup(params, Pk(f.name), i as i32);
                }
            }
            b'i' => {
                if let Some(x) = v.as_f64() {
                    set_float(params, Pk(f.name), x.round());
                }
            }
            _ => {
                if let Some(x) = v.as_f64() {
                    set_float(params, Pk(f.name), x);
                }
            }
        }
    }
    if let Some(v) = bool_at(rig, "/sources/track/enabled") {
        set_check(params, P_TRACK, v);
    }
    for t in TRACK_PARAMS {
        let Some(v) = rig.pointer(&format!("/sources/track/{}", t.field)) else { continue };
        match t.kind {
            b'b' => {
                if let Some(b) = v.as_bool() {
                    set_check(params, Pk(t.name), b);
                }
            }
            b'i' => {
                if let Some(x) = v.as_f64() {
                    set_float(params, Pk(t.name), x.round());
                }
            }
            _ => {
                if let Some(x) = v.as_f64() {
                    set_float(params, Pk(t.name), x);
                }
            }
        }
    }
    // The manual source back from the plate's pixels to the layer's.
    if let Some(mp) = scene.pointer("/link/manualPx").filter(|v| v.is_object()) {
        let scale = if r.plate.is_empty() { (1.0, 1.0) } else { r.scale };
        if let Some(on) = mp.get("on").and_then(Value::as_bool) {
            set_check(params, P_LIGHT, on);
        }
        if let (Some(x), Some(y), Some(height)) = (number_at(mp, "/x"), number_at(mp, "/y"), number_at(mp, "/height"))
            && let Ok(mut p) = params.get_mut(P_LIGHT_POSITION)
        {
            if let Ok(mut point) = p.as_point_mut() {
                point.set_value(((x / scale.0) as f32, ((height - y) / scale.1) as f32));
            }
            p.set_value_changed();
        }
        if let Some(b) = number_at(mp, "/brightness").filter(|b| *b > 0.0) {
            set_float(params, P_LIGHT_BRIGHTNESS, b);
        }
        if let Some(size) = number_at(mp, "/sizePx").filter(|s| *s > 0.0) {
            set_float(params, P_LIGHT_SIZE, size / scale.0);
        }
    }
    // The layer rows: a soloed row shows alone, and a gain comes back from stops, six significant digits keeping 2^log2(100) at 100.
    if let Some(rows) = scene.pointer("/view/layers/rows").and_then(Value::as_object) {
        let rows_back = rows_on(&doc.rig_text(), &doc.overrides);
        let soloed: Vec<&String> = rows.iter().filter(|(_, row)| row.get("solo").and_then(Value::as_bool).unwrap_or(false)).map(|(k, _)| k).collect();
        for (name, row) in rows {
            if !g.layers.contains(name) && !g.view_rows.contains(name) {
                continue;
            }
            // A view row's switch is its effect's switch in the rig, so it follows the rig that came back; the plate and a layer with no view row follow the row.
            let shown = match (row_index(name).filter(|_| g.view_rows.contains(name)), &rows_back) {
                (Some(k), Some(on)) => on[k],
                _ => row.get("visible").and_then(Value::as_bool).unwrap_or(true) && (soloed.is_empty() || soloed.contains(&name)),
            };
            set_check(params, enable_key(name), shown);
            if g.layers.contains(name) {
                let gain = 2f64.powf(row.get("gain").and_then(Value::as_f64).unwrap_or(0.0));
                let digits = 5 - gain.abs().log10().floor() as i32;
                let rounded = if gain > 0.0 && digits.abs() < 300 { (gain * 10f64.powi(digits)).round() / 10f64.powi(digits) } else { gain };
                set_float(params, gain_key(name), rounded);
            }
        }
    }
    Ok(())
}

// The app's executable or Start menu shortcut, or None.
fn find_app() -> Option<String> {
    let exists = |p: &str| std::path::Path::new(p).is_file();
    if let Ok(p) = std::env::var("LENSED_APP")
        && exists(&p)
    {
        return Some(p);
    }
    let mut candidates = Vec::new();
    for var in ["LOCALAPPDATA", "ProgramFiles"] {
        if let Ok(base) = std::env::var(var) {
            candidates.push(format!("{base}\\lensed\\lensed.exe"));
            candidates.push(format!("{base}\\Programs\\lensed\\lensed.exe"));
        }
    }
    for var in ["APPDATA", "ProgramData"] {
        if let Ok(base) = std::env::var(var) {
            candidates.push(format!("{base}\\Microsoft\\Windows\\Start Menu\\Programs\\lensed.lnk"));
        }
    }
    candidates.into_iter().find(|p| exists(p))
}

// Whether a Lensed server answers at a URL of the form http://host:port.
fn server_answers(url: &str) -> bool {
    use std::io::{Read, Write};
    let Some(address) = url.strip_prefix("http://") else { return false };
    let address = address.trim_end_matches('/');
    let Ok(mut addrs) = std::net::ToSocketAddrs::to_socket_addrs(address) else { return false };
    let Some(addr) = addrs.next() else { return false };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(2)) else { return false };
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    if stream.write_all(format!("GET /api/health HTTP/1.0\r\nHost: {address}\r\n\r\n").as_bytes()).is_err() {
        return false;
    }
    let mut head = [0u8; 16];
    matches!(stream.read(&mut head), Ok(n) if n >= 12 && &head[9..12] == b"200")
}

// A path as a URL query value.
fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// What ended the wait for the app's answer.
#[derive(PartialEq)]
enum Wait {
    Answered,
    AppClosed,
    Stopped,
}

#[cfg(windows)]
mod windows {
    use super::Wait;
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BS_DEFPUSHBUTTON, DLGTEMPLATE, DS_CENTER, DS_MODALFRAME, DS_SETFONT, DialogBoxIndirectParamW, EndDialog, IDCANCEL, KillTimer, SW_SHOWNORMAL, SetTimer,
        WM_COMMAND, WM_INITDIALOG, WM_TIMER, WS_CAPTION, WS_CHILD, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // A started app's process, closed when dropped; None inside for a start that gave no process.
    pub struct Started(HANDLE);

    impl Started {
        pub fn exited(&self) -> bool {
            !self.0.is_null() && unsafe { WaitForSingleObject(self.0, 0) } == WAIT_OBJECT_0
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    // Opens a file, a shortcut, or a URL with the shell, with parameters for a program; None when the shell refuses.
    pub fn shell_open(target: &str, parameters: &str) -> Option<Started> {
        let verb = wide("open");
        let file = wide(target);
        let args = wide(parameters);
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = if parameters.is_empty() { std::ptr::null() } else { args.as_ptr() };
        info.nShow = SW_SHOWNORMAL;
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            return None;
        }
        Some(Started(info.hProcess))
    }

    // A check the wait window runs on its timer.
    type Check = Box<dyn FnMut() -> Option<Wait>>;

    thread_local! {
        // The check the wait window runs on its timer: Some(reason) ends the wait.
        static CHECK: RefCell<Option<Check>> = const { RefCell::new(None) };
        static RESULT: RefCell<Wait> = const { RefCell::new(Wait::Stopped) };
    }

    const TIMER_ID: usize = 1;
    const POLL_MS: u32 = 300;

    unsafe extern "system" fn dialog_proc(hwnd: HWND, message: u32, wparam: WPARAM, _lparam: LPARAM) -> isize {
        match message {
            WM_INITDIALOG => {
                unsafe { SetTimer(hwnd, TIMER_ID, POLL_MS, None) };
                1
            }
            WM_TIMER => {
                let done = CHECK.with(|c| c.borrow_mut().as_mut().and_then(|check| check()));
                if let Some(reason) = done {
                    RESULT.with(|r| *r.borrow_mut() = reason);
                    unsafe {
                        KillTimer(hwnd, TIMER_ID);
                        EndDialog(hwnd, 1);
                    }
                }
                1
            }
            WM_COMMAND if (wparam & 0xffff) as i32 == IDCANCEL => {
                RESULT.with(|r| *r.borrow_mut() = Wait::Stopped);
                unsafe {
                    KillTimer(hwnd, TIMER_ID);
                    EndDialog(hwnd, 0);
                }
                1
            }
            _ => 0,
        }
    }

    // Appends a dialog item to a template: aligned to four bytes, with a predefined window class (0x0080 button, 0x0082 static).
    // Each argument is a field of the dialog item.
    #[allow(clippy::too_many_arguments)]
    fn push_item(t: &mut Vec<u16>, style: u32, x: i16, y: i16, cx: i16, cy: i16, id: u16, class: u16, text: &str) {
        if t.len() % 2 == 1 {
            t.push(0);
        }
        t.extend_from_slice(&[style as u16, (style >> 16) as u16, 0, 0, x as u16, y as u16, cx as u16, cy as u16, id, 0xffff, class]);
        t.extend(wide(text));
        t.push(0);
    }

    // Shows a modal window owned by `owner` with a line of text and one button, and runs `check` a few times a second until it gives a reason or the button is pressed.
    pub fn wait_window(owner: HWND, title: &str, text: &str, button: &str, check: Box<dyn FnMut() -> Option<Wait>>) -> Wait {
        let style = DS_MODALFRAME as u32 | DS_CENTER as u32 | DS_SETFONT as u32 | WS_POPUP | WS_CAPTION | WS_SYSMENU;
        // DLGTEMPLATE, then no menu, the default class, the title, and the font; sizes are in dialog units.
        let mut t: Vec<u16> = vec![style as u16, (style >> 16) as u16, 0, 0, 2, 0, 0, 230, 62, 0, 0];
        t.extend(wide(title));
        t.push(9);
        t.extend(wide("Segoe UI"));
        push_item(&mut t, WS_CHILD | WS_VISIBLE, 10, 10, 210, 24, 0xffff, 0x0082, text);
        push_item(&mut t, WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 150, 40, 70, 14, IDCANCEL as u16, 0x0080, button);
        CHECK.with(|c| *c.borrow_mut() = Some(check));
        RESULT.with(|r| *r.borrow_mut() = Wait::Stopped);
        unsafe { DialogBoxIndirectParamW(std::ptr::null_mut(), t.as_ptr() as *const DLGTEMPLATE, owner, Some(dialog_proc), 0) };
        CHECK.with(|c| *c.borrow_mut() = None);
        RESULT.with(|r| std::mem::replace(&mut *r.borrow_mut(), Wait::Stopped))
    }
}

// Removes the link, return, plate, and depth files of an effect's earlier presses; its rig files stay, since the project names them.
fn remove_earlier(folder: &str, effect: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let prefix = format!("{effect}_");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && ([LINK_SUFFIX, RETURN_SUFFIX, PLATE_SUFFIX, DEPTH_SUFFIX].iter().any(|s| name.ends_with(s))) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// The scene of a return file, once the app has written it whole.
fn read_return(path: &str) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Value>(&text).ok().filter(Value::is_object)
}

// Hands the effect's frame and look to the app, waits for its answer, and applies an accepted one; an error is a sentence for the user.
#[cfg(windows)]
pub fn open_in_app(id: u64, doc: &mut RigDoc, params: &mut ae::Parameters<Pk>, in_data: InData) -> Result<(), String> {
    match crate::render::load_frame(id, doc, in_data, params) {
        Ok(()) => {}
        Err(Failure::Cancel) => return Ok(()),
        Err(Failure::Skip(message) | Failure::Error(message)) => return Err(format!("the frame could not be sent to the app: {message}.")),
    }
    let r = rendered(id, doc);
    if r.rig_text.is_empty() {
        return Err("the rig file was not found. Choose a lens first.".to_string());
    }
    let folder = session_dir()?;
    // The effect's files start with its id; each open adds the time, so an app window left open from an earlier press answers its own files and holds no file this press writes.
    let effect = format!("{NODE}_{:08x}", id & 0xffff_ffff);
    remove_earlier(&folder, &effect);
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let stem = format!("{effect}_{seconds}");
    let link_path = format!("{folder}/{stem}{LINK_SUFFIX}");
    let return_path = format!("{folder}/{stem}{RETURN_SUFFIX}");
    let plate_path = format!("{folder}/{stem}{PLATE_SUFFIX}");
    let depth_path = format!("{folder}/{stem}{DEPTH_SUFFIX}");
    let plate = write_plate(&plate_path, &r.plate, r.size.0, r.size.1).then_some(plate_path.as_str());
    let depth = write_depth(&depth_path, &r.depth_rgba, &r.depth_mm, r.depth_size.0, r.depth_size.1).then_some(depth_path.as_str());
    let project = ae::aegp::suites::Project::new().and_then(|s| s.project_by_index(0).and_then(|h| s.project_path(h))).unwrap_or_default().replace('\\', "/");
    let sent = build_scene(doc, params, &in_data, &r, plate, depth, &project)?;
    let _ = std::fs::remove_file(&return_path);
    let text = serde_json::to_string_pretty(&lensed_core::with_written_by(&sent, WRITER)).map_err(|e| e.to_string())?;
    std::fs::write(&link_path, text).map_err(|e| format!("the link file {link_path} could not be written ({e})."))?;
    debug_log(|| format!("link: wrote {link_path}, plate {}, depth {}", plate.unwrap_or("none"), depth.unwrap_or("none")));

    let started = match find_app() {
        Some(app) => windows::shell_open(&app, &format!("--link \"{link_path}\"")).ok_or_else(|| format!("the app {app} could not be started."))?,
        None => {
            let url = std::env::var("LENSED_URL").unwrap_or_else(|_| DEFAULT_URL.to_string());
            let url = url.trim_end_matches('/').to_string();
            if !server_answers(&url) {
                return Err(format!("the Lensed app was not found. Install it, or set LENSED_APP to its executable.\n\nLink file: {link_path}"));
            }
            windows::shell_open(&format!("{url}/?link={}", percent_encode(&link_path)), "").ok_or_else(|| "the browser could not be opened.".to_string())?
        }
    };

    let owner = ae::aegp::suites::Utility::new().and_then(|u| u.main_hwnd()).unwrap_or(std::ptr::null_mut());
    let watched = return_path.clone();
    let answer = std::rc::Rc::new(std::cell::RefCell::new(None::<Value>));
    let found = answer.clone();
    let check = Box::new(move || {
        // The window may close right after it writes its answer, so the file is read before the process is checked.
        let exited = started.exited();
        if let Some(scene) = read_return(&watched) {
            *found.borrow_mut() = Some(scene);
            return Some(Wait::Answered);
        }
        exited.then_some(Wait::AppClosed)
    });
    let ended = windows::wait_window(owner as _, "Lensed", "Editing in the Lensed app. Accept or Cancel there to come back.", "Stop waiting", check);
    debug_log(|| {
        format!(
            "link: wait ended, {}",
            match ended {
                Wait::Answered => "answered",
                Wait::AppClosed => "the app closed",
                Wait::Stopped => "stopped",
            }
        )
    });
    let Some(scene) = answer.borrow_mut().take() else { return Ok(()) };
    if scene.pointer("/link/action").and_then(Value::as_str).unwrap_or("accept") != "accept" {
        return Ok(());
    }
    apply_return(&scene, &sent, doc, params, &r, &folder, &effect)?;
    params::sync(params, doc);
    Ok(())
}

#[cfg(not(windows))]
pub fn open_in_app(_id: u64, _doc: &mut RigDoc, _params: &mut ae::Parameters<Pk>, _in_data: InData) -> Result<(), String> {
    Err("opening the Lensed app is not available on this system.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_number_the_app_left_alone_is_not_edited() {
        let sent = json!({ "sensor": { "focusDistanceMm": 435.0 } });
        let path = "/sensor/focusDistanceMm";
        assert_eq!(edited_number(&sent, &json!({ "sensor": { "focusDistanceMm": 435 } }), path), None);
        assert_eq!(edited_number(&sent, &json!({ "sensor": { "focusDistanceMm": 2235 } }), path), Some(2235.0));
        assert_eq!(edited_number(&sent, &json!({}), path), None);
        assert_eq!(edited_number(&json!({}), &sent, path), Some(435.0));
    }

    #[test]
    fn the_depth_layer_goes_to_the_app_with_its_depth_in_mm() {
        let path = std::env::temp_dir().join(format!("lensed_ae_depth_{}.exr", std::process::id())).to_string_lossy().replace('\\', "/");
        let rgba: Vec<f32> = (0..2 * 2 * 4).map(|i| i as f32 * 0.25).collect();
        let mm = [505.0f32, 2301.0, 4961.0, f32::INFINITY];
        assert!(!write_depth(&path, &rgba, &[], 2, 2));
        assert!(write_depth(&path, &rgba, &mm, 2, 2));
        let image = exr::prelude::read_first_flat_layer_from_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let values = |name: &str| {
            let c = image.layer_data.channel_data.list.iter().find(|c| c.name.to_string() == name).unwrap();
            c.sample_data.values_as_f32().collect::<Vec<f32>>()
        };
        assert_eq!(values("depth.Z"), mm);
        assert_eq!(values("G"), [0.25, 1.25, 2.25, 3.25]);
        let inputs = scene_inputs(Some("p.exr"), Some(&path), "rec709");
        assert_eq!(inputs["depth"]["layers"][0]["path"], json!(path));
        assert_eq!(inputs["depth"]["depthUnit"], "mm");
        assert_eq!(inputs["plate"]["path"], "p.exr");
        assert!(scene_inputs(None, None, "rec709").is_null());
    }
}
