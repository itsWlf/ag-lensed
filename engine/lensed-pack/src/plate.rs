// Plate input: an EXR, PNG, or JPEG file read into the linear plate of the engine, RGB float32 rows top first in the rig's working space (render.colorspace).
// EXR is read with the exr crate: half, float, and uint channels, scanline and tiled, single and multi part, every compression the crate decodes (none, rle, zip, zips, piz, pxr24, b44, b44a, dwaa, dwab).
// A part or layer is chosen by name; the data window is placed in the display window, which sets the plate size.
// Only the channels a plate uses are decoded (RGB or Y, and for a depth layer its alpha and depth channel), and only the blocks of the parts that hold them are read.
// PNG and JPEG are read with the image crate as sRGB encoded (IEC 61966-2-1) and linearized, with straight alpha multiplied in, as host/web/io/image.js decodes them.
// Embedded gamma, chromaticities, and ICC profiles of PNG and JPEG are ignored, as the browser and the sidecar ignore them.
// A sample that is not finite is read before any conversion by the rule of every reader (lensed_core::sources::plate_value, docs/INPUTS.md, Plate values): NaN and negative infinity as 0, positive infinity as 65504; a depth of field layer reads every one as 0 (depth_layer_value).
// Primaries follow the EXR header hint or an explicit input color space (docs/INPUTS.md), converted with a Bradford adaptation as host/py/lensed_host/sources.py does.
// Spaces with a log or display transfer need OpenColorIO, which the sidecar (host/py) has; they are refused here with a message naming it.

use std::collections::HashMap;
use std::path::Path;

use exr::meta::attribute::{AttributeValue, SampleType, Text};
use exr::meta::MetaData;
use lensed_core::sources::{depth_layer_value, plate_value};
use lensed_core::WorkingSpace;

use crate::input::{DepthPlateImage, PlateImage};
use crate::Error;

// Options of read_plate.
#[derive(Clone, Debug, Default)]
pub struct PlateOptions {
    // EXR part or layer name: a part of that name, or channels named `<layer>.R`, `<layer>.G`, `<layer>.B`; None takes the unnamed R, G, B of the first part that has them, else the first layer that does.
    pub layer: Option<String>,
    // Input color space id (docs/INPUTS.md): linear_rec709, srgb, acescg, or aces2065_1; None takes the EXR header hint, else linear Rec. 709 for EXR and sRGB for PNG and JPEG.
    pub colorspace: Option<String>,
}

// A plate read from a file.
#[derive(Clone, Debug)]
pub struct PlateFile {
    // The plate in the working space.
    pub image: PlateImage,
    // The input color space id the file was read as.
    pub colorspace: String,
    // The EXR part or layer the channels came from, empty for the unnamed channels and for PNG and JPEG.
    pub layer: String,
}

// Video file extensions, VIDEO_TYPES of serve.py; the reader decodes no video.
const VIDEO_EXTENSIONS: [&str; 5] = ["mp4", "mov", "mxf", "mkv", "webm"];

type M3 = [[f64; 3]; 3];

fn apply(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

// The 3 by 3 matrix taking linear RGB in `source` primaries to `target` primaries, with a Bradford adaptation between white points (lensed_core::color::conversion_matrix).
pub fn conversion_matrix(source: &str, target: &str) -> Result<M3, Error> {
    lensed_core::color::conversion_matrix(source, target).map_err(|bad| {
        Error::new(format!("plate: primaries must be one of {}, got {bad}", lensed_core::color::PRIMARIES.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")))
    })
}

// sRGB to linear transfer, IEC 61966-2-1, srgbToLinear in host/web/io/image.js.
pub fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

// An input color space: whether it carries the sRGB transfer, and its primaries.
struct InputSpace {
    srgb: bool,
    primaries: &'static str,
}

// The input color spaces the packer converts itself; the others of docs/INPUTS.md need the sidecar's OpenColorIO.
fn input_space(id: &str) -> Result<InputSpace, Error> {
    Ok(match id {
        "linear_rec709" | "rec709" => InputSpace { srgb: false, primaries: "rec709" },
        "srgb" => InputSpace { srgb: true, primaries: "rec709" },
        "acescg" => InputSpace { srgb: false, primaries: "acescg" },
        "aces2065_1" | "aces2065-1" => InputSpace { srgb: false, primaries: "aces2065-1" },
        other => {
            return Err(Error::new(format!(
                "plate: input color space {other} needs OpenColorIO; convert the plate with the sidecar (host/py, python serve.py) or give one of linear_rec709, srgb, acescg, aces2065_1"
            )))
        }
    })
}

fn working_primaries(w: WorkingSpace) -> &'static str {
    match w {
        WorkingSpace::Rec709 => "rec709",
        WorkingSpace::Acescg => "acescg",
    }
}

// Converts linear RGB in place from `primaries` to the working space.
fn to_working(data: &mut [f32], primaries: &str, working: WorkingSpace) -> Result<(), Error> {
    let target = working_primaries(working);
    if primaries == target {
        return Ok(());
    }
    let m = conversion_matrix(primaries, target)?;
    let (pixels, _) = data.as_chunks_mut::<3>();
    for px in pixels {
        let v = apply(&m, [px[0] as f64, px[1] as f64, px[2] as f64]);
        *px = [v[0] as f32, v[1] as f32, v[2] as f32];
    }
    Ok(())
}

// Folds a name to lower case letters and digits.
fn folded(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

// Primaries named by a colorspace string, _colorspace_from_text in host/py/lensed_host/exr.py.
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

fn number(v: &AttributeValue) -> Option<f64> {
    match v {
        AttributeValue::I32(x) => Some(*x as f64),
        AttributeValue::F32(x) => Some(*x as f64),
        AttributeValue::F64(x) => Some(*x),
        _ => None,
    }
}

// The primaries an EXR header names, colorspace_hint in host/py/lensed_host/exr.py: acesImageContainerFlag 1, then the chromaticities matched within 0.001, then a string attribute whose name ends in colorspace.
fn colorspace_hint(header: &exr::meta::header::Header) -> Option<&'static str> {
    let others: Vec<(&Text, &AttributeValue)> = header.own_attributes.other.iter().chain(header.shared_attributes.other.iter()).collect();
    for (name, value) in &others {
        if name.to_string().to_lowercase() == "acesimagecontainerflag" && number(value) == Some(1.0) {
            return Some("aces2065-1");
        }
    }
    if let Some(c) = &header.shared_attributes.chromaticities {
        let v = [c.red.0, c.red.1, c.green.0, c.green.1, c.blue.0, c.blue.1, c.white.0, c.white.1];
        for (space, p) in lensed_core::color::PRIMARIES {
            let want = [p[0][0], p[0][1], p[1][0], p[1][1], p[2][0], p[2][1], p[3][0], p[3][1]];
            if v.iter().zip(want).all(|(a, b)| (*a as f64 - b).abs() <= 1e-3) {
                return Some(space);
            }
        }
    }
    for (name, value) in &others {
        if folded(&name.to_string()).ends_with("colorspace") {
            if let AttributeValue::Text(t) = value {
                if let Some(space) = colorspace_from_text(&t.to_string()) {
                    return Some(space);
                }
            }
        }
    }
    None
}

// The headers of an EXR file.
fn exr_meta(path: &Path) -> Result<MetaData, Error> {
    MetaData::read_from_file(path, false).map_err(|e| Error::new(format!("{}: {e}", path.display())))
}

// The samples of channels of an EXR file as float32, by (part, channel), each over its part's data window, rows top first.
type Planes = HashMap<(usize, usize), Vec<f32>>;

// Decodes the channels `wanted` (part index, channel index) of an EXR file at its largest resolution level.
// Only the blocks of the parts named are read, and of each block only the wanted channels are kept.
fn load_exr_channels(path: &Path, meta: &MetaData, wanted: &[(usize, usize)]) -> Result<Planes, Error> {
    use exr::block::reader::ChunksReader;
    let shown = path.display();
    let mut planes: Planes = HashMap::new();
    for &(part, channel) in wanted {
        let header = &meta.headers[part];
        let c = &header.channels.list[channel];
        if header.deep {
            return Err(Error::new(format!("{shown}: part {part} holds deep data, which a plate cannot be read from")));
        }
        if c.sampling != exr::math::Vec2(1, 1) {
            return Err(Error::new(format!("{shown}: channel {} is subsampled, which a plate cannot be read from", c.name)));
        }
        planes.entry((part, channel)).or_insert_with(|| vec![0.0; header.layer_size.0 * header.layer_size.1]);
    }
    let fail = |e: exr::error::Error| {
        let dwa = meta.headers.iter().any(|h| matches!(h.compression, exr::compression::Compression::DWAA(_) | exr::compression::Compression::DWAB(_)));
        if dwa {
            Error::new(format!("{shown}: {e}; this DWA compressed EXR cannot be decoded natively, read it through the sidecar (host/py exr.py, python serve.py) or write it with another compression"))
        } else {
            Error::new(format!("{shown}: {e}"))
        }
    };
    let file = std::fs::File::open(path).map_err(|e| Error::new(format!("{shown}: {e}")))?;
    let reader = exr::block::read(std::io::BufReader::new(file), false).map_err(fail)?;
    let used: Vec<bool> = (0..meta.headers.len()).map(|i| wanted.iter().any(|w| w.0 == i)).collect();
    let chunks = reader.filter_chunks(false, |_, tile, block| used[block.layer] && tile.is_largest_resolution_level()).map_err(fail)?;
    chunks
        .decompress_parallel(false, |meta, block| {
            let header = &meta.headers[block.index.layer];
            let width = header.layer_size.0;
            for line in block.lines(&header.channels) {
                let at = (line.location.layer, line.location.channel);
                let Some(plane) = planes.get_mut(&at) else { continue };
                let start = line.location.position.1 * width + line.location.position.0;
                let row = &mut plane[start..start + line.location.sample_count];
                match header.channels.list[at.1].sample_type {
                    SampleType::F16 => row.iter_mut().zip(line.read_samples::<half::f16>()).for_each(|(o, s)| *o = s.map_or(0.0, |h| h.to_f32())),
                    SampleType::F32 => row.iter_mut().zip(line.read_samples::<f32>()).for_each(|(o, s)| *o = s.unwrap_or(0.0)),
                    SampleType::U32 => row.iter_mut().zip(line.read_samples::<u32>()).for_each(|(o, s)| *o = s.map_or(0.0, |u| u as f32)),
                }
            }
            Ok(())
        })
        .map_err(fail)?;
    Ok(planes)
}

// The RGB channels an EXR plate is read from: the part index, the channel indices, the label of the part or layer, and the channel name prefix.
struct RgbPick {
    index: usize,
    rgb: [usize; 3],
    label: String,
    prefix: String,
}

// Chooses the RGB (or Y) channels of the part or layer named `layer`, or the first unnamed ones, else the first layer that has them.
fn pick_rgb(meta: &MetaData, layer: Option<&str>, shown: &std::path::Display) -> Result<RgbPick, Error> {
    // Candidates in file order: every RGB triple and every lone Y channel of every part, with its part index, channels, label, and channel name prefix (empty for unnamed channels).
    let mut candidates: Vec<(usize, [usize; 3], String, String)> = vec![];
    for (index, part) in meta.headers.iter().enumerate() {
        let part_name = part.own_attributes.layer_name.as_ref().map(|t| t.to_string()).unwrap_or_default();
        let names: Vec<String> = part.channels.list.iter().map(|c| c.name.to_string()).collect();
        let find = |n: &str| names.iter().position(|x| x == n);
        let mut prefixes: Vec<String> = vec![String::new()];
        for n in &names {
            if let Some(dot) = n.rfind('.') {
                let p = n[..dot].to_string();
                if !prefixes.contains(&p) {
                    prefixes.push(p);
                }
            }
        }
        for prefix in prefixes {
            let q = |c: &str| if prefix.is_empty() { c.to_string() } else { format!("{prefix}.{c}") };
            let rgb = match (find(&q("R")), find(&q("G")), find(&q("B"))) {
                (Some(r), Some(g), Some(b)) => Some([r, g, b]),
                _ => find(&q("Y")).map(|y| [y, y, y]),
            };
            let Some(rgb) = rgb else { continue };
            let label = match (part_name.is_empty(), prefix.is_empty()) {
                (true, _) => prefix.clone(),
                (false, true) => part_name.clone(),
                (false, false) => format!("{part_name}/{prefix}"),
            };
            let matches = match layer {
                None => true,
                Some(l) => l == label || l == prefix,
            };
            if matches {
                candidates.push((index, rgb, label, prefix));
            }
        }
    }
    // A named layer takes its first match; otherwise the first unnamed channels, else the first layer.
    let chosen = candidates.iter().find(|c| layer.is_some() || c.3.is_empty()).or(candidates.first()).cloned();
    let Some((index, rgb, label, prefix)) = chosen else {
        return Err(Error::new(match layer {
            Some(l) => format!("{shown}: no part or layer named {l} with R, G, B or Y channels"),
            None => format!("{shown}: no R, G, B or Y channels"),
        }));
    };
    Ok(RgbPick { index, rgb, label, prefix })
}

// The display window's size of an EXR image, an error when it is empty.
fn display_size(meta: &MetaData, shown: &std::path::Display) -> Result<(usize, usize), Error> {
    let display = meta.headers.first().ok_or_else(|| Error::new(format!("{shown}: no part")))?.shared_attributes.display_window;
    let (dw, dh) = (display.size.0, display.size.1);
    if dw == 0 || dh == 0 {
        return Err(Error::new(format!("{shown}: empty display window")));
    }
    Ok((dw, dh))
}

// Channel `channel` of part `index`, decoded into `planes`, placed in the display window: `outside` where the part's data window does not reach, and `missing` everywhere inside it when the channel is None.
fn place(meta: &MetaData, planes: &Planes, index: usize, channel: Option<usize>, outside: f32, missing: f32) -> Vec<f32> {
    let part = &meta.headers[index];
    let display = part.shared_attributes.display_window;
    let (dw, dh) = (display.size.0, display.size.1);
    let (lw, lh) = (part.layer_size.0, part.layer_size.1);
    let origin = part.own_attributes.layer_position;
    let off = (origin.0 as i64 - display.position.0 as i64, origin.1 as i64 - display.position.1 as i64);
    let values = channel.map(|c| &planes[&(index, c)]);
    let mut out = vec![outside; dw * dh];
    for y in 0..lh {
        let ty = y as i64 + off.1;
        if ty < 0 || ty >= dh as i64 {
            continue;
        }
        for x in 0..lw {
            let tx = x as i64 + off.0;
            if tx < 0 || tx >= dw as i64 {
                continue;
            }
            out[ty as usize * dw + tx as usize] = values.as_ref().map_or(missing, |v| v[y * lw + x]);
        }
    }
    out
}

// Reads an EXR plate: its RGB (or Y) channels of the chosen part or layer, in the display window, with the header's primaries hint.
fn read_exr(path: &Path, layer: Option<&str>) -> Result<(PlateImage, Option<&'static str>, String), Error> {
    let shown = path.display();
    let meta = exr_meta(path)?;
    let pick = pick_rgb(&meta, layer, &shown)?;
    let (dw, dh) = display_size(&meta, &shown)?;
    let planes = load_exr_channels(path, &meta, &pick.rgb.map(|c| (pick.index, c)))?;
    let channels: Vec<Vec<f32>> = pick.rgb.iter().map(|&c| place(&meta, &planes, pick.index, Some(c), 0.0, 0.0)).collect();
    drop(planes);
    let mut data = vec![0.0f32; dw * dh * 3];
    for (i, px) in data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        for (c, v) in px.iter_mut().enumerate() {
            *v = plate_value(channels[c][i]) as f32;
        }
    }
    let hint = meta.headers.get(pick.index).and_then(colorspace_hint);
    Ok((PlateImage { width: dw as u32, height: dh as u32, data }, hint, pick.label))
}

// The input color space id of an EXR part: the one given, else the header's hint, else linear Rec. 709.
fn exr_space_id(given: &Option<String>, hint: Option<&'static str>) -> String {
    match (given, hint) {
        (Some(c), _) => c.clone(),
        (None, Some("acescg")) => "acescg".into(),
        (None, Some("aces2065-1")) => "aces2065_1".into(),
        _ => "linear_rec709".into(),
    }
}

// One layer of a depth plate: an EXR file, its part or layer of RGB as in PlateOptions, and the name of its depth channel.
#[derive(Clone, Debug, Default)]
pub struct DepthLayerFile {
    pub path: std::path::PathBuf,
    pub layer: Option<String>,
    // The depth channel's name; None takes the channel find_depth_channel finds.
    pub depth_channel: Option<String>,
    // A depth in the plate's depth unit that every pixel takes in place of a depth channel, never read as an inverse.
    pub depth: Option<f64>,
}

// How the layers of a depth plate are read.
#[derive(Clone, Debug)]
pub struct DepthPlateOptions {
    // Input color space id of every layer's RGB, as PlateOptions.colorspace.
    pub colorspace: Option<String>,
    // Millimeters per unit of the depth channel.
    pub unit_mm: f64,
    // True when the depth channel holds the inverse of the depth (1 / depth in its units), 0 at infinity; read with from "custom".
    pub inverse: bool,
    // The depth convention (docs/SCENE.md, Depth from): "auto", a DEPTH_CONVENTIONS id, or "custom", which reads inverse, normalized, and the unit as given.
    pub from: String,
    // True when the depth channel holds depth normalized between near and far; read with from "custom", in place of inverse.
    pub normalized: bool,
    // The depths in the depth unit where a normalized value is 0 and 1 (1 and 0 with white_near).
    pub near: Option<f64>,
    pub far: Option<f64>,
    // True when a normalized value of 1 lies at near; read with from "custom".
    pub white_near: bool,
}

impl Default for DepthPlateOptions {
    fn default() -> Self {
        DepthPlateOptions { colorspace: None, unit_mm: 1000.0, inverse: false, from: "custom".into(), normalized: false, near: None, far: None, white_near: false }
    }
}

// The depth units of a scene's inputs.depth.depthUnit (docs/SCENE.md) with their millimeters per unit.
pub const DEPTH_UNITS: [(&str, f64); 5] = [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)];

// Millimeters per unit of a depth unit name, None for a name not in DEPTH_UNITS.
pub fn depth_unit_mm(unit: &str) -> Option<f64> {
    DEPTH_UNITS.iter().find(|(n, _)| *n == unit).map(|(_, mm)| *mm)
}

// The depth channel rule (docs/SCENE.md, Depth channel), shared with host/py/lensed_host/depth.py and host/web/panes/focusPick.js.
// Exact names looked for after <layer>.Z, in this order.
pub const DEPTH_CHANNEL_NAMES: [&str; 6] = ["Z", "depth.Z", "depth", "Depth.Z", "Pz", "z"];
// Last components a channel of a depth layer may have, case insensitive, in order of preference.
pub const DEPTH_LAYER_CHANNELS: [&str; 3] = ["z", "y", "r"];
// Layer names that never hold depth, compared after normalize_depth_word; a name containing "position" or "normal" is left out as well.
pub const NOT_DEPTH_LAYERS: [&str; 10] = ["p", "n", "pworld", "pref", "wp", "worldp", "vector", "motion", "velocity", "mist"];
// The words of the error that says what was looked for.
pub const DEPTH_RULE_TEXT: &str = "Z, depth.Z, depth, or a depth layer such as Depth.Z";

// A name component lowercased with `_`, `-`, and spaces removed.
fn normalize_depth_word(word: &str) -> String {
    word.chars().filter(|c| !matches!(c, '_' | '-' | ' ')).flat_map(char::to_lowercase).collect()
}

// True for a layer or bare channel name that names depth: z, pz, or a word ending in depth (Depth, zDepth, Z-depth, WorldDepth).
fn is_depth_word(word: &str) -> bool {
    let w = normalize_depth_word(word);
    w == "z" || w == "pz" || w.ends_with("depth")
}

// True for a layer name of a position, normal, motion, or mist pass.
fn is_not_depth_layer(word: &str) -> bool {
    let w = normalize_depth_word(word);
    NOT_DEPTH_LAYERS.contains(&w.as_str()) || w.contains("position") || w.contains("normal")
}

// The rank of a channel the general pattern accepts, lower first, and the name of its parent layer; None for any other channel.
// A bare name that is a depth word ranks 0; a layered name ranks by its last component in DEPTH_LAYER_CHANNELS when its layer is a depth word.
fn depth_pattern(name: &str) -> Option<(usize, String)> {
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() == 1 {
        return is_depth_word(name).then(|| (0, String::new()));
    }
    let (last, layer) = (parts[parts.len() - 1], parts[parts.len() - 2]);
    let rank = DEPTH_LAYER_CHANNELS.iter().position(|c| last.eq_ignore_ascii_case(c))?;
    is_depth_word(layer).then(|| (rank, parts[..parts.len() - 2].join(".")))
}

// Finds the depth channel of an EXR by the depth channel rule: parts holds the channel names of each part, the part of the RGB first; prefix is the RGB layer's prefix ("" for bare R, G, B); named is the depth channel field.
// Returns the index into parts and the channel name.
// Order: named exactly; <prefix>.Z; DEPTH_CHANNEL_NAMES in order; a channel of the pattern beside the RGB layer (with the same parent layer); a channel of the pattern anywhere.
// Exact names are looked for in every part, the RGB part first; pattern matches of one step are ordered by part, then rank, then name.
// A channel of the RGB layer and a channel under a position, normal, motion, or mist layer (NOT_DEPTH_LAYERS) is never taken unless named.
pub fn find_depth_channel(parts: &[Vec<String>], prefix: &str, named: Option<&str>) -> Option<(usize, String)> {
    let exact = |w: &str| parts.iter().enumerate().find_map(|(i, names)| names.iter().any(|n| n == w).then(|| (i, w.to_string())));
    if let Some(n) = named {
        return exact(n);
    }
    let own = |n: &str| !prefix.is_empty() && ["R", "G", "B", "A", "Y"].iter().any(|c| n == format!("{prefix}.{c}"));
    let allowed = |n: &str| !own(n) && !n.split('.').rev().skip(1).any(is_not_depth_layer);
    let mut wanted: Vec<String> = Vec::new();
    if !prefix.is_empty() {
        wanted.push(format!("{prefix}.Z"));
    }
    wanted.extend(DEPTH_CHANNEL_NAMES.iter().map(|s| s.to_string()));
    if let Some(found) = wanted.iter().filter(|w| allowed(w.as_str())).find_map(|w| exact(w.as_str())) {
        return Some(found);
    }
    let mut matches: Vec<(usize, usize, String, String)> = Vec::new();
    for (i, names) in parts.iter().enumerate() {
        for n in names.iter().filter(|n| allowed(n.as_str())) {
            if let Some((rank, parent)) = depth_pattern(n) {
                matches.push((i, rank, n.clone(), parent));
            }
        }
    }
    matches.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    let parent = prefix.rsplit_once('.').map_or("", |(p, _)| p);
    let beside = (!prefix.is_empty()).then(|| matches.iter().find(|m| m.3 == parent)).flatten();
    beside.or(matches.first()).map(|m| (m.0, m.2.clone()))
}

// How a depth channel holds depth: the distance in the depth unit, its inverse (unit / value), or a value normalized between a near and a far depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthEncoding {
    Distance,
    Inverse,
    Normalized,
}

impl DepthEncoding {
    pub fn name(self) -> &'static str {
        match self {
            DepthEncoding::Distance => "distance",
            DepthEncoding::Inverse => "inverse",
            DepthEncoding::Normalized => "normalized",
        }
    }
}

// The depth convention of a renderer (docs/SCENE.md, Depth from), shared with host/py/lensed_host/depth.py and host/web/panes/focusPick.js.
#[derive(Clone, Copy, Debug)]
pub struct DepthConvention {
    // The value of inputs.depth.depthFrom.
    pub id: &'static str,
    // The name the dropdown and the readout show.
    pub label: &'static str,
    // The value of a software attribute (any case of the name) whose start, in any case, identifies the renderer; empty for none.
    pub software: &'static str,
    // The start of a header attribute name that identifies the renderer; empty for none.
    pub attribute: &'static str,
    // Lowercase text that identifies the renderer within a depth channel's name.
    pub marks: &'static [&'static str],
    // Channel names looked for first, exactly, when the convention is chosen by name.
    pub channels: &'static [&'static str],
    pub encoding: DepthEncoding,
    // True when a normalized value of 1 lies at near.
    pub white_near: bool,
    // The depth unit Auto reads the channel in, and the unit choosing the convention sets; None leaves the depth unit as set.
    pub unit: Option<&'static str>,
}

// The renderer conventions, in the order Auto looks for their stamps and marks.
pub const DEPTH_CONVENTIONS: [DepthConvention; 7] = [
    DepthConvention { id: "blender", label: "Blender", software: "blender", attribute: "", marks: &[], channels: &[], encoding: DepthEncoding::Distance, white_near: false, unit: Some("m") },
    DepthConvention { id: "arnold", label: "Arnold", software: "", attribute: "arnold/", marks: &[], channels: &["Z"], encoding: DepthEncoding::Distance, white_near: false, unit: None },
    DepthConvention { id: "karma", label: "Karma", software: "", attribute: "", marks: &[], channels: &["depth"], encoding: DepthEncoding::Distance, white_near: false, unit: None },
    DepthConvention { id: "redshift", label: "Redshift", software: "", attribute: "rs/", marks: &[], channels: &[], encoding: DepthEncoding::Distance, white_near: false, unit: None },
    DepthConvention { id: "vray", label: "V-Ray", software: "", attribute: "", marks: &["vrayzdepth"], channels: &[], encoding: DepthEncoding::Normalized, white_near: false, unit: None },
    DepthConvention { id: "unreal", label: "Unreal", software: "", attribute: "unreal/", marks: &["movierenderqueue_worlddepth"], channels: &[], encoding: DepthEncoding::Distance, white_near: false, unit: Some("cm") },
    DepthConvention { id: "nuke", label: "Nuke", software: "", attribute: "", marks: &[], channels: &["depth.Z"], encoding: DepthEncoding::Inverse, white_near: false, unit: None },
];

// The convention of a depthFrom id, None for "auto", "custom", and an unknown id.
pub fn depth_convention(id: &str) -> Option<&'static DepthConvention> {
    DEPTH_CONVENTIONS.iter().find(|c| c.id == id)
}

// The finite values of a depth channel over the display window: how many, the least, and the greatest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthStats {
    pub finite: u64,
    pub min: f64,
    pub max: f64,
}

// The statistics of a depth channel's values, None when none is finite.
pub fn depth_stats(values: impl IntoIterator<Item = f32>) -> Option<DepthStats> {
    let mut s = DepthStats { finite: 0, min: f64::INFINITY, max: f64::NEG_INFINITY };
    for v in values.into_iter().filter(|v| v.is_finite()) {
        s.finite += 1;
        s.min = s.min.min(v as f64);
        s.max = s.max.max(v as f64);
    }
    (s.finite > 0).then_some(s)
}

// True when a channel's statistics agree with an encoding: a distance has a value above 1, a normalized depth lies within 0 to 1; no statistics agree with any encoding.
fn depth_stats_agree(encoding: DepthEncoding, stats: Option<&DepthStats>) -> bool {
    match (encoding, stats) {
        (_, None) => true,
        (DepthEncoding::Distance, Some(s)) => s.max > 1.0,
        (DepthEncoding::Normalized, Some(s)) => s.min >= 0.0 && s.max <= 1.0,
        (DepthEncoding::Inverse, Some(_)) => true,
    }
}

// The name of a depth unit of DEPTH_UNITS by its millimeters, else the millimeters followed by "mm".
pub fn depth_unit_name(unit_mm: f64) -> String {
    DEPTH_UNITS.iter().find(|(_, mm)| *mm == unit_mm).map_or_else(|| format!("{unit_mm} mm"), |(n, _)| n.to_string())
}

// How a depth layer's channel is read, as depth_reading resolves it.
#[derive(Clone, Debug, PartialEq)]
pub struct DepthReading {
    // The convention id in effect, None for a custom reading and for Auto without a confident convention.
    pub convention: Option<&'static str>,
    pub encoding: DepthEncoding,
    pub white_near: bool,
    pub unit_mm: f64,
    pub near: Option<f64>,
    pub far: Option<f64>,
    // False when Auto found no convention, or evidence that disagrees, and reads a distance in the depth unit.
    pub confident: bool,
    // The text of the Depth layers readout, such as "Auto: Blender, m".
    pub readout: String,
}

impl DepthReading {
    // True unless a normalized depth lacks a near and a far depth that are finite, not negative, and different.
    pub fn ready(&self) -> bool {
        let ok = |v: Option<f64>| v.is_some_and(|x| x.is_finite() && x >= 0.0);
        self.encoding != DepthEncoding::Normalized || (ok(self.near) && ok(self.far) && self.near != self.far)
    }

    // The depth in mm of a channel value, infinity where it is not finite or not positive.
    pub fn depth_mm(&self, v: f64) -> f64 {
        let d = match self.encoding {
            DepthEncoding::Distance => v * self.unit_mm,
            DepthEncoding::Inverse => self.unit_mm / v,
            DepthEncoding::Normalized => {
                let (near, far) = (self.near.unwrap_or(f64::NAN), self.far.unwrap_or(f64::NAN));
                let t = if self.white_near { 1.0 - v } else { v };
                (near + t * (far - near)) * self.unit_mm
            }
        };
        if d.is_finite() && d > 0.0 {
            d
        } else {
            f64::INFINITY
        }
    }
}

// Resolves how a depth layer's channel is read (docs/SCENE.md, Depth from).
// attributes holds the EXR header's attributes as (name, text), a value that is not text as ""; channel is the depth channel found; stats those of its values.
// Auto takes the convention whose software or attribute stamp the header carries, else the one whose mark the channel name holds; a stamp and a mark of two conventions disagree.
// Auto is confident when a convention is found and the statistics agree with its encoding; otherwise it reads a distance in the depth unit and says it is unconfirmed.
pub fn depth_reading(options: &DepthPlateOptions, attributes: &[(String, String)], channel: Option<&str>, stats: Option<&DepthStats>) -> DepthReading {
    let auto = depth_convention(&options.from).is_none() && options.from != "custom";
    let named = depth_convention(&options.from);
    let (convention, confident) = if auto {
        let stamped = DEPTH_CONVENTIONS.iter().find(|c| {
            attributes.iter().any(|(n, v)| {
                (!c.software.is_empty() && n.eq_ignore_ascii_case("software") && v.to_lowercase().starts_with(c.software))
                    || (!c.attribute.is_empty() && n.starts_with(c.attribute))
            })
        });
        let lower = channel.unwrap_or("").to_lowercase();
        let marked = DEPTH_CONVENTIONS.iter().find(|c| c.marks.iter().any(|m| lower.contains(m)));
        let found = match (stamped, marked) {
            (Some(a), Some(b)) if a.id != b.id => None,
            (a, b) => a.or(b),
        };
        match found {
            Some(c) if depth_stats_agree(c.encoding, stats) => (Some(c), true),
            _ => (None, false),
        }
    } else {
        (named, true)
    };
    let (encoding, white_near) = match (convention, options.from.as_str()) {
        (Some(c), _) => (c.encoding, c.white_near),
        (None, "custom") if options.normalized => (DepthEncoding::Normalized, options.white_near),
        (None, "custom") if options.inverse => (DepthEncoding::Inverse, false),
        _ => (DepthEncoding::Distance, false),
    };
    let unit_mm = match (auto, convention.and_then(|c| c.unit)) {
        (true, Some(u)) => depth_unit_mm(u).unwrap_or(options.unit_mm),
        _ => options.unit_mm,
    };
    let mut reading = DepthReading { convention: convention.map(|c| c.id), encoding, white_near, unit_mm, near: options.near, far: options.far, confident, readout: String::new() };
    reading.readout = depth_readout(&reading, auto);
    reading
}

// The readout text of a reading: "Blender, m", "Nuke, inverse, m", "V-Ray, normalized: enter near and far", "distance, m", with "Auto: " before it under Auto and " (unconfirmed)" after it when not confident.
fn depth_readout(r: &DepthReading, auto: bool) -> String {
    let unit = depth_unit_name(r.unit_mm);
    let body = if r.ready() { format!("{}, {unit}", r.encoding.name()) } else { "normalized: enter near and far".to_string() };
    let label = r.convention.and_then(depth_convention).map(|c| c.label);
    let text = match label {
        Some(l) if r.encoding == DepthEncoding::Distance => format!("{l}, {unit}"),
        Some(l) => format!("{l}, {body}"),
        None => body,
    };
    format!("{}{text}{}", if auto { "Auto: " } else { "" }, if r.confident { "" } else { " (unconfirmed)" })
}

// The attributes of an EXR's headers as (name, text) for depth_reading, the part `first` first, each name once; the software attribute the exr crate parses is named "software".
fn exr_attributes(meta: &MetaData, first: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let order = std::iter::once(first).chain((0..meta.headers.len()).filter(|&i| i != first));
    for i in order {
        let h = &meta.headers[i];
        if let Some(s) = &h.own_attributes.software_name {
            out.push(("software".into(), s.to_string()));
        }
        for (name, value) in h.own_attributes.other.iter().chain(h.shared_attributes.other.iter()) {
            let text = if let AttributeValue::Text(t) = value { t.to_string() } else { String::new() };
            out.push((name.to_string(), text));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|(n, _)| seen.insert(n.clone()));
    out
}

// The depth channel of a layer: the named one exactly, else under a convention chosen by name the first of its channels the file has, else the one find_depth_channel finds.
pub fn find_layer_channel(parts: &[Vec<String>], prefix: &str, named: Option<&str>, from: &str) -> Option<(usize, String)> {
    if named.is_none() {
        let listed = depth_convention(from).map_or(&[][..], |c| c.channels);
        let hit = listed.iter().find_map(|w| parts.iter().position(|names| names.iter().any(|n| n == w)).map(|i| (i, w.to_string())));
        if hit.is_some() {
            return hit;
        }
    }
    find_depth_channel(parts, prefix, named)
}

// What depth_reading reads from one layer's file: the header attributes, the depth channel found, and the statistics of its values; None for each a layer with a depth of its own does not read.
#[derive(Clone, Debug, PartialEq)]
pub struct DepthEvidence {
    pub attributes: Vec<(String, String)>,
    pub channel: Option<String>,
    pub stats: Option<DepthStats>,
}

// Reads the evidence of a depth layer's reading, decoding only its depth channel; a missing channel leaves channel and stats None.
pub fn depth_layer_evidence(file: &DepthLayerFile, options: &DepthPlateOptions) -> Result<DepthEvidence, Error> {
    let path = &file.path;
    let shown = path.display();
    let meta = exr_meta(path)?;
    let pick = pick_rgb(&meta, file.layer.as_deref(), &shown)?;
    let attributes = exr_attributes(&meta, pick.index);
    if file.depth.is_some() {
        return Ok(DepthEvidence { attributes, channel: None, stats: None });
    }
    let mut parts: Vec<usize> = vec![pick.index];
    parts.extend((0..meta.headers.len()).filter(|&i| i != pick.index));
    let names: Vec<Vec<String>> = parts.iter().map(|&i| meta.headers[i].channels.list.iter().map(|c| c.name.to_string()).collect()).collect();
    let Some((k, name)) = find_layer_channel(&names, &pick.prefix, file.depth_channel.as_deref(), &options.from) else {
        return Ok(DepthEvidence { attributes, channel: None, stats: None });
    };
    let part = parts[k];
    let c = meta.headers[part].channels.list.iter().position(|c| c.name.to_string() == name).expect("a listed channel");
    let planes = load_exr_channels(path, &meta, &[(part, c)])?;
    let stats = depth_stats(place(&meta, &planes, part, Some(c), f32::INFINITY, f32::INFINITY));
    Ok(DepthEvidence { attributes, channel: Some(name), stats })
}

// One layer of a depth plate as read: its size, premultiplied RGBA in the working space, and depth in mm.
type DepthLayer = (u32, u32, Vec<f32>, Vec<f32>);

// Reads one layer of a depth plate: premultiplied RGBA in the working space (alpha 1 inside the data window when the file has no A) and the depth in mm, infinity where it is not finite or not positive.
fn read_depth_layer(file: &DepthLayerFile, options: &DepthPlateOptions, working: WorkingSpace) -> Result<DepthLayer, Error> {
    let path = &file.path;
    let shown = path.display();
    if path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() != Some("exr") {
        return Err(Error::new(format!("{shown}: depth plate layers are read from .exr files")));
    }
    if let Some(d) = file.depth.filter(|d| !(d.is_finite() && *d > 0.0)) {
        return Err(Error::new(format!("{shown}: the layer's depth must be a number > 0, got {d}")));
    }
    let meta = exr_meta(path)?;
    let pick = pick_rgb(&meta, file.layer.as_deref(), &shown)?;
    let (dw, dh) = display_size(&meta, &shown)?;
    let q = |c: &str| if pick.prefix.is_empty() { c.to_string() } else { format!("{}.{c}", pick.prefix) };
    let channel_of = |part: usize, name: &str| meta.headers[part].channels.list.iter().position(|c| c.name.to_string() == name);
    let alpha = channel_of(pick.index, &q("A"));
    // The depth channel is found by find_depth_channel, the RGB part first, then every other part; a layer with a depth of its own reads none.
    let mut parts: Vec<usize> = vec![pick.index];
    parts.extend((0..meta.headers.len()).filter(|&i| i != pick.index));
    let names: Vec<Vec<String>> = parts.iter().map(|&i| meta.headers[i].channels.list.iter().map(|c| c.name.to_string()).collect()).collect();
    let depth = if file.depth.is_some() { None } else { find_layer_channel(&names, &pick.prefix, file.depth_channel.as_deref(), &options.from).and_then(|(k, n)| channel_of(parts[k], &n).map(|c| (parts[k], c, n))) };
    if depth.is_none() && file.depth.is_none() {
        let looked = match &file.depth_channel {
            Some(n) => n.clone(),
            None if pick.prefix.is_empty() => DEPTH_RULE_TEXT.to_string(),
            None => format!("{}, {DEPTH_RULE_TEXT}", q("Z")),
        };
        return Err(Error::new(format!("{shown}: no depth channel (looked for {looked}); give the layer a depth to read it without one")));
    }
    let space = input_space(&exr_space_id(&options.colorspace, meta.headers.get(pick.index).and_then(colorspace_hint)))?;
    // Only the RGB, the alpha, and the depth channel are decoded.
    let mut decode: Vec<(usize, usize)> = pick.rgb.iter().chain(alpha.iter()).map(|&c| (pick.index, c)).collect();
    decode.extend(depth.as_ref().map(|d| (d.0, d.1)));
    let planes = load_exr_channels(path, &meta, &decode)?;
    let n = dw * dh;
    let mut data = vec![0.0f32; n * 3];
    for (c, &ch) in pick.rgb.iter().enumerate() {
        for (i, v) in place(&meta, &planes, pick.index, Some(ch), 0.0, 0.0).into_iter().enumerate() {
            let v = depth_layer_value(v);
            data[i * 3 + c] = if space.srgb { srgb_to_linear(v) as f32 } else { v as f32 };
        }
    }
    to_working(&mut data, space.primaries, working)?;
    let a = place(&meta, &planes, pick.index, alpha, 0.0, 1.0);
    let mut rgba = vec![0.0f32; n * 4];
    for i in 0..n {
        rgba[4 * i..4 * i + 3].copy_from_slice(&data[3 * i..3 * i + 3]);
        rgba[4 * i + 3] = depth_layer_value(a[i]) as f32;
    }
    if let Some(d) = file.depth {
        return Ok((dw as u32, dh as u32, rgba, vec![(d * options.unit_mm) as f32; n]));
    }
    let (zi, zc, name) = depth.expect("a depth channel");
    let values = place(&meta, &planes, zi, Some(zc), f32::INFINITY, f32::INFINITY);
    let reading = depth_reading(options, &exr_attributes(&meta, pick.index), Some(&name), depth_stats(values.iter().copied()).as_ref());
    if !reading.ready() {
        return Err(Error::new(format!("{shown}: {}", reading.readout)));
    }
    let depth_mm: Vec<f32> = values.into_iter().map(|v| reading.depth_mm(v as f64) as f32).collect();
    Ok((dw as u32, dh as u32, rgba, depth_mm))
}

// Gives each pixel of every layer but the last that holds light or coverage and no finite depth the nearest depth among its 8 neighbors, repeated up to 8 times, so the antialiased edge of a layer takes the depth of the surface it belongs to.
// Such a pixel left without a depth lies at infinity, as do the pixels of the last layer without one.
pub fn fill_edge_depth(p: &mut DepthPlateImage) {
    let (w, h) = (p.width as usize, p.height as usize);
    let plane = w * h;
    for l in 0..(p.layers as usize).saturating_sub(1) {
        let o = l * plane;
        for _ in 0..8 {
            let prev = p.depth_mm[o..o + plane].to_vec();
            let mut changed = false;
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let c = &p.rgba[4 * (o + i)..4 * (o + i) + 4];
                    if prev[i].is_finite() || !c.iter().any(|&v| v > 0.0) {
                        continue;
                    }
                    let mut best = f32::INFINITY;
                    for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                        let (xx, yy) = (x as i64 + dx, y as i64 + dy);
                        if xx >= 0 && yy >= 0 && xx < w as i64 && yy < h as i64 {
                            best = best.min(prev[yy as usize * w + xx as usize]);
                        }
                    }
                    if best.is_finite() {
                        p.depth_mm[o + i] = best;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
}

// Reads the layers of a depth plate, nearest first, into the working space and fills their edge depths (fill_edge_depth); every layer must have the size of the first.
pub fn read_depth_plate(files: &[DepthLayerFile], options: &DepthPlateOptions, working: WorkingSpace) -> Result<DepthPlateImage, Error> {
    if files.is_empty() || files.len() > 3 {
        return Err(Error::new(format!("a depth plate has 1 to 3 layers, got {}", files.len())));
    }
    let mut out = DepthPlateImage { width: 0, height: 0, layers: files.len() as u32, rgba: vec![], depth_mm: vec![] };
    for (k, f) in files.iter().enumerate() {
        let (w, h, rgba, depth) = read_depth_layer(f, options, working)?;
        if k == 0 {
            (out.width, out.height) = (w, h);
        } else if (w, h) != (out.width, out.height) {
            return Err(Error::new(format!("{}: {w} by {h} pixels, the first depth layer is {} by {}", f.path.display(), out.width, out.height)));
        }
        out.rgba.extend(rgba);
        out.depth_mm.extend(depth);
    }
    fill_edge_depth(&mut out);
    Ok(out)
}

// The layers of a depth plate composited front over back: the plate a camera with every layer in focus sees.
pub fn flatten_depth_plate(p: &DepthPlateImage) -> PlateImage {
    let n = (p.width * p.height) as usize;
    let mut data = vec![0.0f32; n * 3];
    let mut transmit = vec![1.0f32; n];
    for l in 0..p.layers as usize {
        for i in 0..n {
            let c = &p.rgba[4 * (l * n + i)..4 * (l * n + i) + 4];
            for k in 0..3 {
                data[3 * i + k] += transmit[i] * c[k];
            }
            transmit[i] *= (1.0 - c[3]).clamp(0.0, 1.0);
        }
    }
    PlateImage { width: p.width, height: p.height, data }
}

// The depth under one plate pixel, as the focus picker reads it (docs/schema/depthoffield.md, Focus picker).
#[derive(Clone, Debug, PartialEq)]
pub struct DepthSample {
    // The pixel sampled, from the left and from the top.
    pub x: u32,
    pub y: u32,
    // The layer the depth comes from, nearest first; None when no layer covers the pixel.
    pub layer: Option<u32>,
    // The median depth in mm of the layer's samples in the neighborhood; infinity for a pixel at infinity or one no layer covers.
    pub depth_mm: f64,
    // The number of samples the median is taken over.
    pub samples: u32,
}

// Half the side of the square neighborhood whose median is the sampled depth: 1 gives 3 by 3 pixels.
pub const DEPTH_SAMPLE_RADIUS: i64 = 1;

// The depth at the plate point (u, v), fractions of the plate's width and height from its top left corner.
// With `coverage`, the depth is read from the nearest layer whose alpha is above 0 at the pixel, and only its pixels with alpha above 0 enter the median; without it, from the first layer and every pixel.
// The median of an even count is the lower of the two middle samples, and a sample at infinity sorts above every finite one.
pub fn sample_depth(p: &DepthPlateImage, u: f64, v: f64, coverage: bool) -> Result<DepthSample, Error> {
    if !(u.is_finite() && v.is_finite() && (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)) {
        return Err(Error::new(format!("the point ({u}, {v}) lies outside the plate")));
    }
    let (w, h) = (p.width as usize, p.height as usize);
    let plane = w * h;
    let x = ((u * w as f64).floor() as usize).min(w - 1);
    let y = ((v * h as f64).floor() as usize).min(h - 1);
    let covers = |l: usize, i: usize| !coverage || p.rgba[4 * (l * plane + i) + 3] > 0.0;
    let Some(layer) = (0..p.layers as usize).find(|&l| covers(l, y * w + x)) else {
        return Ok(DepthSample { x: x as u32, y: y as u32, layer: None, depth_mm: f64::INFINITY, samples: 0 });
    };
    let mut values: Vec<f64> = vec![];
    for dy in -DEPTH_SAMPLE_RADIUS..=DEPTH_SAMPLE_RADIUS {
        for dx in -DEPTH_SAMPLE_RADIUS..=DEPTH_SAMPLE_RADIUS {
            let (xx, yy) = (x as i64 + dx, y as i64 + dy);
            if xx < 0 || yy < 0 || xx >= w as i64 || yy >= h as i64 {
                continue;
            }
            let i = yy as usize * w + xx as usize;
            if covers(layer, i) {
                let d = p.depth_mm[layer * plane + i] as f64;
                values.push(if d.is_finite() && d > 0.0 { d } else { f64::INFINITY });
            }
        }
    }
    values.sort_by(f64::total_cmp);
    Ok(DepthSample { x: x as u32, y: y as u32, layer: Some(layer as u32), depth_mm: values[(values.len() - 1) / 2], samples: values.len() as u32 })
}

// Reads a PNG or JPEG plate as sRGB encoded samples, linearized and multiplied by straight alpha, as rgba8ToLinear and decodePNG in host/web/io/image.js.
fn read_sdr(path: &Path, linearize: bool) -> Result<PlateImage, Error> {
    let shown = path.display();
    let img = image::ImageReader::open(path)
        .map_err(|e| Error::new(format!("{shown}: {e}")))?
        .with_guessed_format()
        .map_err(|e| Error::new(format!("{shown}: {e}")))?
        .decode()
        .map_err(|e| Error::new(format!("{shown}: {e}")))?;
    let (width, height) = (img.width(), img.height());
    let n = (width * height) as usize;
    let mut data = vec![0.0f32; n * 3];
    let wide = matches!(
        img.color(),
        image::ColorType::L16
            | image::ColorType::La16
            | image::ColorType::Rgb16
            | image::ColorType::Rgba16
            | image::ColorType::Rgb32F
            | image::ColorType::Rgba32F
    );
    let curve = |v: f64| if linearize { srgb_to_linear(v) } else { v };
    if wide {
        let lut: Vec<f32> = (0..65536u32).map(|i| curve(i as f64 / 65535.0) as f32).collect();
        let rgba = img.to_rgba16();
        for (i, p) in rgba.pixels().enumerate() {
            let a = p.0[3] as f32 / 65535.0;
            for c in 0..3 {
                data[i * 3 + c] = lut[p.0[c] as usize] * a;
            }
        }
    } else {
        let lut: Vec<f32> = (0..256u32).map(|i| curve(i as f64 / 255.0) as f32).collect();
        let rgba = img.to_rgba8();
        for (i, p) in rgba.pixels().enumerate() {
            let a = p.0[3] as f32 / 255.0;
            for c in 0..3 {
                data[i * 3 + c] = lut[p.0[c] as usize] * a;
            }
        }
    }
    Ok(PlateImage { width, height, data })
}

// Reads a plate file into the working space: EXR by its extension (.exr), PNG and JPEG otherwise; a video file is refused with a message that says how to render it.
pub fn read_plate(path: &Path, options: &PlateOptions, working: WorkingSpace) -> Result<PlateFile, Error> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (mut image, space_id, layer) = match ext.as_str() {
        "exr" => {
            let (image, hint, layer) = read_exr(path, options.layer.as_deref())?;
            let id = exr_space_id(&options.colorspace, hint);
            (image, id, layer)
        }
        "png" | "jpg" | "jpeg" => {
            if options.layer.is_some() {
                return Err(Error::new(format!("{}: a layer name applies to EXR plates only", path.display())));
            }
            let id = options.colorspace.clone().unwrap_or_else(|| "srgb".into());
            let space = input_space(&id)?;
            (read_sdr(path, space.srgb)?, id, String::new())
        }
        e if VIDEO_EXTENSIONS.contains(&e) => {
            return Err(Error::new(format!(
                "{}: the command line tool does not decode video; render a scene with a video in the app, or convert the video to an EXR sequence (/api/video/import of the sidecar, docs/INPUTS.md) and name that sequence",
                path.display()
            )))
        }
        _ => {
            return Err(Error::new(format!(
                "{}: plates are read from .exr, .png, .jpg, or .jpeg files; other formats go through the sidecar (host/py, python serve.py)",
                path.display()
            )))
        }
    };
    let space = input_space(&space_id)?;
    if space.srgb && ext == "exr" {
        for v in image.data.iter_mut() {
            *v = srgb_to_linear(*v as f64) as f32;
        }
    }
    to_working(&mut image.data, space.primaries, working)?;
    Ok(PlateFile { image, colorspace: space_id, layer })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The AP1 to Rec. 709 matrix of the Bradford conversion, as host/py/lensed_host/sources.py computes it.
    #[test]
    fn acescg_to_rec709_matches_the_sidecar_matrix() {
        let m = conversion_matrix("acescg", "rec709").unwrap();
        let want = [[1.70505099, -0.62179212, -0.08325888], [-0.13025642, 1.14080474, -0.01054832], [-0.02400336, -0.12896898, 1.15297233]];
        for i in 0..3 {
            for j in 0..3 {
                assert!((m[i][j] - want[i][j]).abs() < 2e-4, "{i} {j}: {} vs {}", m[i][j], want[i][j]);
            }
        }
        let id = conversion_matrix("rec709", "rec709").unwrap();
        for i in 0..3 {
            for j in 0..3 {
                assert!((id[i][j] - if i == j { 1.0 } else { 0.0 }).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn srgb_transfer_matches_the_browser_decode() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-15);
        assert!((srgb_to_linear(0.5) - 0.21404114048223255).abs() < 1e-15);
    }
}
