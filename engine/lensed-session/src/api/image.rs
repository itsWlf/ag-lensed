// Reads the header and named channels of an EXR, PNG, or JPEG file as the sidecar's exr.py does through OpenImageIO.
// describe lists the parts with their channels, windows, and header attributes under the names OpenImageIO gives them.
// read_channels returns named channels as float32 planes over the display window of the first part, at full size or box averaged by an integer step.
// EXR blocks are decoded one at a time and only the asked channels are kept, so memory holds the output planes and one block.
// PNG and JPEG are taken as sRGB encoded (IEC 61966-2-1) with straight alpha: color is linearized and then multiplied by alpha.
// A file this reader does not cover goes to the sidecar: another format, an EXR the exr crate refuses, and the PNG and JPEG features listed at inspect_png and inspect_jpeg.
// The metadata of a PNG or JPEG holds the color space, the pixel aspect, the alpha flag, and the chroma subsampling; the text, resolution, EXIF, and ICC entries OpenImageIO adds are left out.

use std::io::BufReader;
use std::path::{Path, PathBuf};

use exr::meta::attribute::{AttributeValue, SampleType};
use exr::meta::header::Header;
use exr::meta::BlockDescription;
use serde_json::{json, Map, Value};

use super::{extension, shown, ApiError, Routed, Stop};

// One part of a file: an EXR part, or the one image of a PNG or JPEG.
#[derive(Clone, Debug)]
pub struct Part {
    pub index: usize,
    pub name: String,
    // Channel names as the file holds them, in OpenImageIO's order.
    pub raw: Vec<String>,
    // The names qualified as `part/channel` when the file has more than one part.
    pub channels: Vec<String>,
    // x, y, width, height.
    pub data_window: [i64; 4],
    pub display_window: [i64; 4],
    pub format: String,
    pub tile: [usize; 2],
    pub alpha: Option<usize>,
    pub attributes: Map<String, Value>,
    // The index in the file's channel list of each entry of `raw`.
    file_index: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Described {
    pub path: PathBuf,
    // OpenImageIO's format name: openexr, png, or jpeg.
    pub format: &'static str,
    // True for the formats whose values are sRGB encoded.
    pub srgb: bool,
    pub parts: Vec<Part>,
    // Header content whose OpenImageIO name or value this reader has not been checked against.
    pub unverified: Vec<String>,
}

impl Described {
    pub fn width(&self) -> usize {
        self.parts[0].display_window[2] as usize
    }

    pub fn height(&self) -> usize {
        self.parts[0].display_window[3] as usize
    }

    pub fn channels(&self) -> Vec<String> {
        self.parts.iter().flat_map(|p| p.channels.iter().cloned()).collect()
    }
}

fn python(reason: impl Into<String>) -> Stop {
    Stop::Python(reason.into())
}

// The order OpenImageIO 3.1 lists the channels of an EXR part in, found by writing files and reading their channel names back: by layer (the name before the last dot), then the names of this list without case, then by name.
// A Z channel sits after Y when its layer has an X channel, and at its place in the list otherwise.
const SPECIAL: [&str; 21] =
    ["R", "Red", "G", "Green", "B", "Blue", "X", "Y", "real", "imag", "A", "Alpha", "AR", "RA", "AG", "GA", "AB", "BA", "Z", "Depth", "Zback"];

fn split_layer(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or(("", name))
}

fn channel_key(name: &str, names: &[String]) -> (String, usize, String) {
    let (layer, suffix) = split_layer(name);
    let with_x = || names.iter().any(|n| split_layer(n).0 == layer && split_layer(n).1.eq_ignore_ascii_case("X"));
    let special = if suffix.eq_ignore_ascii_case("Z") && with_x() {
        2 * 7 + 1
    } else {
        SPECIAL.iter().position(|s| s.eq_ignore_ascii_case(suffix)).map_or(10000, |i| 2 * i)
    };
    (layer.to_string(), special, suffix.to_string())
}

fn f(v: f32) -> Value {
    json!(v as f64)
}

// The JSON value of a header attribute this reader passes on under its own name, or None for a type it does not.
fn custom(value: &AttributeValue) -> Option<Value> {
    Some(match value {
        AttributeValue::Text(t) => json!(t.to_string()),
        AttributeValue::F32(x) => f(*x),
        AttributeValue::F64(x) => json!(x),
        AttributeValue::I32(x) => json!(x),
        AttributeValue::Matrix4x4(m) => Value::Array(m.iter().map(|x| f(*x)).collect()),
        AttributeValue::Matrix3x3(m) => Value::Array(m.iter().map(|x| f(*x)).collect()),
        AttributeValue::FloatVec2(v) => json!([v.0 as f64, v.1 as f64]),
        AttributeValue::FloatVec3(v) => json!([v.0 as f64, v.1 as f64, v.2 as f64]),
        AttributeValue::IntVec2(v) => json!([v.0, v.1]),
        AttributeValue::IntVec3(v) => json!([v.0, v.1, v.2]),
        AttributeValue::Rational(r) => json!([r.0, r.1]),
        _ => return None,
    })
}

fn compression_name(c: &exr::compression::Compression) -> Option<&'static str> {
    use exr::compression::Compression::*;
    Some(match c {
        Uncompressed => "none",
        RLE => "rle",
        ZIP1 => "zips",
        ZIP16 => "zip",
        PIZ => "piz",
        PXR24 => "pxr24",
        B44 => "b44",
        B44A => "b44a",
        DWAA(_) => "dwaa",
        DWAB(_) => "dwab",
        _ => return None,
    })
}

// The attributes of one EXR header under OpenImageIO's names.
fn exr_attributes(header: &Header, parts: usize, unverified: &mut Vec<String>) -> Map<String, Value> {
    let mut out = Map::new();
    let own = &header.own_attributes;
    let shared = &header.shared_attributes;
    match compression_name(&header.compression) {
        Some(name) => {
            out.insert("compression".into(), json!(name));
            if let exr::compression::Compression::DWAA(level) | exr::compression::Compression::DWAB(level) = header.compression {
                if let Some(level) = level {
                    out.insert("openexr:dwaCompressionLevel".into(), f(level));
                }
            }
        }
        None => unverified.push("compression".into()),
    }
    out.insert(
        "openexr:lineOrder".into(),
        json!(match header.line_order {
            exr::meta::attribute::LineOrder::Increasing => "increasingY",
            exr::meta::attribute::LineOrder::Decreasing => "decreasingY",
            exr::meta::attribute::LineOrder::Unspecified => "randomY",
        }),
    );
    out.insert("PixelAspectRatio".into(), f(shared.pixel_aspect));
    out.insert("screenWindowCenter".into(), json!([own.screen_window_center.0 as f64, own.screen_window_center.1 as f64]));
    out.insert("screenWindowWidth".into(), f(own.screen_window_width));
    out.insert("oiio:subimages".into(), json!(parts));
    if parts > 1 {
        if let Some(name) = &own.layer_name {
            out.insert("name".into(), json!(name.to_string()));
            out.insert("oiio:subimagename".into(), json!(name.to_string()));
        }
        out.insert("openexr:chunkCount".into(), json!(header.chunk_count));
    } else if own.layer_name.is_some() {
        unverified.push("name".into());
    }
    if let Some(c) = &shared.chromaticities {
        out.insert(
            "chromaticities".into(),
            Value::Array([c.red.0, c.red.1, c.green.0, c.green.1, c.blue.0, c.blue.1, c.white.0, c.white.1].iter().map(|x| f(*x)).collect()),
        );
    }
    let text = |out: &mut Map<String, Value>, key: &str, value: &Option<exr::meta::attribute::Text>| {
        if let Some(t) = value {
            out.insert(key.into(), json!(t.to_string()));
        }
    };
    let number = |out: &mut Map<String, Value>, key: &str, value: &Option<f32>| {
        if let Some(x) = value {
            out.insert(key.into(), f(*x));
        }
    };
    text(&mut out, "DateTime", &own.capture_date);
    text(&mut out, "Copyright", &own.owner);
    text(&mut out, "ImageDescription", &own.comments);
    text(&mut out, "Software", &own.software_name);
    number(&mut out, "ExposureTime", &own.exposure);
    number(&mut out, "FNumber", &own.aperture);
    number(&mut out, "XResolution", &own.horizontal_density);
    if let Some(r) = own.frames_per_second {
        out.insert("FramesPerSecond".into(), json!([r.0, r.1]));
    }
    if let Some(m) = own.world_to_camera {
        out.insert("worldToCamera".into(), Value::Array(m.iter().map(|x| f(*x)).collect()));
    }
    if let Some(m) = own.world_to_normalized_device {
        out.insert("worldToNDC".into(), Value::Array(m.iter().map(|x| f(*x)).collect()));
    }
    // Standard attributes whose OpenImageIO names were not checked.
    let unchecked: [(&str, bool); 21] = [
        ("whiteLuminance", own.white_luminance.is_some()),
        ("adoptedNeutral", own.adopted_neutral.is_some()),
        ("renderingTransform", own.rendering_transform_name.is_some()),
        ("lookModTransform", own.look_modification_transform_name.is_some()),
        ("utcOffset", own.utc_offset.is_some()),
        ("longitude", own.longitude.is_some()),
        ("latitude", own.latitude.is_some()),
        ("altitude", own.altitude.is_some()),
        ("focus", own.focus.is_some()),
        ("isoSpeed", own.iso_speed.is_some()),
        ("envmap", own.environment_map.is_some()),
        ("keyCode", own.film_key_code.is_some()),
        ("wrapmodes", own.wrap_mode_name.is_some()),
        ("multiView", own.multi_view_names.is_some()),
        ("deepImageState", own.deep_image_state.is_some()),
        ("originalDataWindow", own.original_data_window.is_some()),
        ("preview", own.preview.is_some()),
        ("view", own.view_name.is_some()),
        ("nearClip or farClip", own.near_clip_plane.is_some() || own.far_clip_plane.is_some()),
        ("fieldOfView", own.horizontal_field_of_view.is_some() || own.vertical_field_of_view.is_some()),
        ("timeCode", shared.time_code.is_some()),
    ];
    unverified.extend(unchecked.iter().filter(|(_, present)| *present).map(|(name, _)| name.to_string()));
    for (name, value) in own.other.iter().chain(shared.other.iter()) {
        let name = name.to_string();
        match custom(value) {
            Some(v) => {
                out.insert(name, v);
            }
            None => unverified.push(name),
        }
    }
    out
}

fn describe_exr(path: &Path) -> Routed<Described> {
    let meta = exr::meta::MetaData::read_from_file(path, false).map_err(|e| python(format!("the EXR reader refuses {}: {e}", shown(path))))?;
    let count = meta.headers.len();
    let mut unverified = vec![];
    let mut parts = vec![];
    for (index, header) in meta.headers.iter().enumerate() {
        if header.deep {
            return Err(python("the file holds deep data"));
        }
        let list = &header.channels.list;
        let mut order: Vec<usize> = (0..list.len()).collect();
        let stored: Vec<String> = list.iter().map(|c| c.name.to_string()).collect();
        // OpenImageIO reads luminance and chroma channels as R, G, B.
        if stored.iter().any(|n| matches!(split_layer(n).1, "RY" | "BY")) {
            return Err(python("the file holds luminance and chroma channels"));
        }
        order.sort_by_cached_key(|&i| channel_key(&stored[i], &stored));
        let raw: Vec<String> = order.iter().map(|&i| stored[i].clone()).collect();
        let format = match header.channels.uniform_sample_type {
            Some(SampleType::F16) => "half",
            Some(SampleType::F32) => "float",
            Some(SampleType::U32) => "uint",
            None => {
                unverified.push("channels of mixed sample types".into());
                "float"
            }
        };
        let tile = match header.blocks {
            BlockDescription::ScanLines => [0, 0],
            BlockDescription::Tiles(t) => {
                if t.level_mode != exr::meta::attribute::LevelMode::Singular {
                    unverified.push("resolution levels".into());
                }
                [t.tile_size.0, t.tile_size.1]
            }
        };
        let display = header.shared_attributes.display_window;
        let own = &header.own_attributes;
        let name = own.layer_name.as_ref().map(|t| t.to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("part{index}"));
        let alpha = raw.iter().position(|n| {
            let suffix = n.rsplit_once('.').map_or(n.as_str(), |(_, s)| s);
            suffix.eq_ignore_ascii_case("A") || suffix.eq_ignore_ascii_case("Alpha")
        });
        parts.push(Part {
            index,
            channels: raw.iter().map(|c| if count > 1 { format!("{name}/{c}") } else { c.clone() }).collect(),
            name,
            raw,
            data_window: [own.layer_position.0 as i64, own.layer_position.1 as i64, header.layer_size.0 as i64, header.layer_size.1 as i64],
            display_window: [display.position.0 as i64, display.position.1 as i64, display.size.0 as i64, display.size.1 as i64],
            format: format.into(),
            tile,
            alpha,
            attributes: exr_attributes(header, count, &mut unverified),
            file_index: order,
        });
    }
    if parts.is_empty() || parts[0].display_window[2] <= 0 || parts[0].display_window[3] <= 0 {
        return Err(ApiError::bad(format!("{} has no image parts", shown(path))).into());
    }
    Ok(Described { path: path.to_path_buf(), format: "openexr", srgb: false, parts, unverified })
}

// The chunks of a PNG file before its pixel data: (type, data).
fn png_chunks(bytes: &[u8]) -> Option<Vec<(String, &[u8])>> {
    let mut at = 8;
    let mut out = vec![];
    while at + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let kind = std::str::from_utf8(&bytes[at + 4..at + 8]).ok()?.to_string();
        let end = (at + 8).checked_add(size)?;
        if end + 4 > bytes.len() {
            return None;
        }
        if kind == "IDAT" || kind == "IEND" {
            break;
        }
        out.push((kind, &bytes[at + 8..end]));
        at = end + 4;
    }
    Some(out)
}

// The color space name, gamma, and pixel aspect OpenImageIO 3.1 reports for a PNG, or the reason the file goes to the sidecar.
// A pHYs chunk without a unit whose two densities differ gives the pixel aspect, the vertical density over the horizontal one.
// The sidecar reads the samples of every PNG as sRGB encoded, whatever its gAMA, cHRM, sRGB, and iCCP chunks say, and so does this reader; only the reported name follows the gAMA chunk.
// Sent to the sidecar: fewer than 8 bits per sample, a palette, interlacing, a tRNS or cICP chunk, densities in pixels per meter that differ, and a gamma other than 1.0, 1.8, or 2.2.
fn inspect_png(bytes: &[u8]) -> Result<(&'static str, Option<f32>, Option<f32>), String> {
    let chunks = png_chunks(bytes).ok_or("the PNG chunks could not be listed")?;
    let (_, header) = chunks.iter().find(|(k, _)| k == "IHDR").filter(|(_, d)| d.len() >= 13).ok_or("the PNG has no header")?;
    let (depth, color, interlace) = (header[8], header[9], header[12]);
    if !matches!(depth, 8 | 16) {
        return Err(format!("a PNG of {depth} bits per sample"));
    }
    if color == 3 {
        return Err("a PNG with a palette".into());
    }
    if interlace != 0 {
        return Err("an interlaced PNG".into());
    }
    let mut space = ("srgb_rec709_scene", None);
    let mut aspect = None;
    let srgb = chunks.iter().any(|(k, _)| k == "sRGB");
    for (kind, data) in &chunks {
        match kind.as_str() {
            "cICP" | "tRNS" => return Err(format!("a PNG with a {kind} chunk")),
            "pHYs" if data.len() >= 9 && data[..4] != data[4..8] => {
                let (x, y) = (u32::from_be_bytes([data[0], data[1], data[2], data[3]]), u32::from_be_bytes([data[4], data[5], data[6], data[7]]));
                if data[8] != 0 || x == 0 || y == 0 {
                    return Err("a PNG with pixels that are not square".into());
                }
                aspect = Some(y as f32 / x as f32);
            }
            "gAMA" if !srgb && data.len() >= 4 => {
                space = match u32::from_be_bytes([data[0], data[1], data[2], data[3]]) {
                    45455 => ("g22_rec709_scene", Some(2.2)),
                    55556 => ("g18_rec709_scene", Some(1.8)),
                    100000 => ("lin_rec709_scene", None),
                    other => return Err(format!("a PNG with a gamma of {}", other as f64 / 100000.0)),
                }
            }
            _ => {}
        }
    }
    Ok((space.0, space.1, aspect))
}

// What a JPEG's markers say: why it goes to the sidecar, and the chroma subsampling of a color file.
// EXIF orientation and ICC profiles are not applied to the pixels by the sidecar's reader (OpenImageIO 3.1) or by this one.
// Sent to the sidecar: an Adobe marker (CMYK and YCCK files carry one), pixels that are not square, samples that are not 8 bit, lossless and arithmetic coded files, and chroma subsampling other than 4:4:4, 4:2:2, 4:2:0, 4:1:1, and 4:4:0.
fn inspect_jpeg(bytes: &[u8]) -> (Option<String>, Option<&'static str>) {
    let mut at = 2;
    let mut subsampling = None;
    while at + 4 <= bytes.len() && bytes[at] == 0xFF {
        let marker = bytes[at + 1];
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            at += 2;
            continue;
        }
        let size = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        let Some(data) = bytes.get(at + 4..at + 2 + size) else { return (Some("the JPEG markers could not be listed".into()), None) };
        match marker {
            0xEE if data.starts_with(b"Adobe") => return (Some("a JPEG with an Adobe marker".into()), None),
            0xE0 if data.starts_with(b"JFIF\0") && data.len() >= 12 && data[8..10] != data[10..12] => {
                return (Some("a JPEG with pixels that are not square".into()), None)
            }
            0xC0..=0xC2 if data.len() >= 6 => {
                if data[0] != 8 {
                    return (Some("a JPEG that is not 8 bits per sample".into()), None);
                }
                let components = data[5] as usize;
                if components == 3 && data.len() >= 6 + 9 {
                    let (h, v) = (data[7] >> 4, data[7] & 15);
                    let chroma_full = data[10] == 0x11 && data[13] == 0x11;
                    subsampling = match (h, v, chroma_full) {
                        (1, 1, true) => Some("4:4:4"),
                        (2, 1, true) => Some("4:2:2"),
                        (2, 2, true) => Some("4:2:0"),
                        (4, 1, true) => Some("4:1:1"),
                        (1, 2, true) => Some("4:4:0"),
                        _ => return (Some("a JPEG with an unusual chroma subsampling".into()), None),
                    };
                } else if components != 1 {
                    return (Some(format!("a JPEG of {components} components")), None);
                }
            }
            0xC3..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC => return (Some("a JPEG that is not baseline or progressive".into()), None),
            0xDA => break,
            _ => {}
        }
        at += 2 + size;
    }
    (None, subsampling)
}

fn describe_sdr(path: &Path, ext: &str) -> Routed<Described> {
    let bytes = std::fs::read(path).map_err(|e| ApiError::missing(format!("{}: {e}", shown(path))))?;
    let png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let jpeg = bytes.starts_with(&[0xFF, 0xD8]);
    if png != (ext == "png") || jpeg == (ext == "png") {
        return Err(python("the file's content does not match its extension"));
    }
    let mut attributes = Map::new();
    attributes.insert("oiio:ColorSpace".into(), json!("srgb_rec709_scene"));
    let (raw, format): (Vec<&str>, &str);
    let (width, height);
    if png {
        let (space, gamma, aspect) = inspect_png(&bytes).map_err(python)?;
        if let Some(aspect) = aspect {
            attributes.insert("PixelAspectRatio".into(), f(aspect));
        }
        attributes.insert("oiio:ColorSpace".into(), json!(space));
        if let Some(gamma) = gamma {
            attributes.insert("oiio:Gamma".into(), f(gamma));
        }
        let header = &bytes[16..33];
        width = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as i64;
        height = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as i64;
        format = if header[8] == 16 { "uint16" } else { "uint8" };
        raw = match header[9] {
            0 => vec!["Y"],
            4 => vec!["Y", "A"],
            2 => vec!["R", "G", "B"],
            _ => vec!["R", "G", "B", "A"],
        };
        attributes.insert("oiio:UnassociatedAlpha".into(), json!(1));
    } else {
        let (refused, subsampling) = inspect_jpeg(&bytes);
        if let Some(reason) = refused {
            return Err(python(reason));
        }
        let decoder =
            image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&bytes)).map_err(|e| python(format!("the JPEG reader refuses {}: {e}", shown(path))))?;
        let (w, h) = image::ImageDecoder::dimensions(&decoder);
        (width, height) = (w as i64, h as i64);
        format = "uint8";
        raw = match image::ImageDecoder::color_type(&decoder) {
            image::ColorType::L8 => vec!["Y"],
            image::ColorType::Rgb8 => vec!["R", "G", "B"],
            other => return Err(python(format!("a JPEG decoded as {other:?}"))),
        };
        if let Some(s) = subsampling {
            attributes.insert("jpeg:subsampling".into(), json!(s));
        }
    }
    let raw: Vec<String> = raw.into_iter().map(String::from).collect();
    let part = Part {
        index: 0,
        name: "part0".into(),
        channels: raw.clone(),
        alpha: raw.iter().position(|c| c == "A"),
        file_index: (0..raw.len()).collect(),
        raw,
        data_window: [0, 0, width, height],
        display_window: [0, 0, width, height],
        format: format.into(),
        tile: [0, 0],
        attributes,
    };
    // Color JPEG samples from this decoder and from the sidecar's differ by up to 4 code values of 255 (measured on 4:2:0 files), so a JPEG is read here only when the sidecar cannot start.
    let unverified = if png { vec![] } else { vec!["JPEG samples, which the two decoders round differently".to_string()] };
    Ok(Described { path: path.to_path_buf(), format: if png { "png" } else { "jpeg" }, srgb: true, parts: vec![part], unverified })
}

// Describes a file, or sends it to the sidecar: a video, another image format, or content this reader does not cover.
pub fn describe(path: &Path) -> Routed<Described> {
    if !path.is_file() {
        return Err(ApiError::missing(format!("no such file: {}", shown(path))).into());
    }
    let ext = extension(path);
    match ext.as_str() {
        "exr" => describe_exr(path),
        "png" | "jpg" | "jpeg" => describe_sdr(path, &ext),
        other if super::VIDEO_TYPES.contains(&other) => Err(python("video files are read with PyAV")),
        other => Err(python(format!(".{other} files are read with OpenImageIO"))),
    }
}

// The part and the index in its channel list of a qualified or bare channel name, _resolve in exr.py.
fn resolve(found: &Described, name: &str) -> Result<(usize, usize), ApiError> {
    for part in &found.parts {
        if let Some(at) = part.channels.iter().position(|c| c == name) {
            return Ok((part.index, at));
        }
    }
    let matches: Vec<(usize, usize)> = found.parts.iter().filter_map(|p| p.raw.iter().position(|c| c == name).map(|at| (p.index, at))).collect();
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(ApiError::bad(format!("ValueError: channel {name:?} not found"))),
        _ => Err(ApiError::bad(format!(
            "ValueError: channel {name:?} is ambiguous, qualify it as part/channel: {:?}",
            matches.iter().map(|(p, _)| found.parts[*p].name.clone()).collect::<Vec<_>>()
        ))),
    }
}

// Named channels of one file: one float32 plane per name, rows top first.
pub struct Planes {
    pub width: usize,
    pub height: usize,
    pub data: Vec<Vec<f32>>,
}

// Where samples land: planes at full size, or sums over blocks of `step` display pixels.
struct Target {
    step: usize,
    // Display size and output size.
    full: [usize; 2],
    out: [usize; 2],
    exact: Vec<Vec<f32>>,
    sums: Vec<Vec<f64>>,
}

impl Target {
    fn new(count: usize, width: usize, height: usize, step: usize) -> Target {
        let out = [width.div_ceil(step), height.div_ceil(step)];
        let (exact, sums) = if step == 1 { (vec![vec![0f32; width * height]; count], vec![]) } else { (vec![], vec![vec![0f64; out[0] * out[1]]; count]) };
        Target { step, full: [width, height], out, exact, sums }
    }

    // Stores a run of samples of plane `k` whose first sample sits at display position (x, y); samples outside the display window are dropped.
    fn put(&mut self, k: usize, x: i64, y: i64, samples: &[f32]) {
        if y < 0 || y >= self.full[1] as i64 {
            return;
        }
        let skip = (-x).max(0) as usize;
        let x0 = x.max(0) as usize;
        if skip >= samples.len() || x0 >= self.full[0] {
            return;
        }
        let run = &samples[skip..samples.len().min(skip + self.full[0] - x0)];
        if self.step == 1 {
            let row = y as usize * self.full[0] + x0;
            self.exact[k][row..row + run.len()].copy_from_slice(run);
            return;
        }
        let row = (y as usize / self.step) * self.out[0];
        for (i, v) in run.iter().enumerate() {
            self.sums[k][row + (x0 + i) / self.step] += lensed_core::sources::plate_value(*v);
        }
    }

    // The planes: the stored values, or each block's sum over its count of display pixels.
    fn finish(self) -> Planes {
        if self.step == 1 {
            return Planes { width: self.full[0], height: self.full[1], data: self.exact };
        }
        let [w, h] = self.out;
        let count = |i: usize, full: usize| self.step.min(full - i * self.step) as f64;
        let data =
            self.sums.iter().map(|plane| (0..w * h).map(|p| (plane[p] / (count(p / w, self.full[1]) * count(p % w, self.full[0]))) as f32).collect()).collect();
        Planes { width: w, height: h, data }
    }
}

fn read_exr(found: &Described, wanted: &[(usize, usize)], step: usize) -> Routed<Planes> {
    let mut target = Target::new(wanted.len(), found.width(), found.height(), step);
    let display = found.parts[0].display_window;
    // Per part, the planes each file channel fills.
    let mut fills: Vec<Vec<Vec<usize>>> = found.parts.iter().map(|p| vec![vec![]; p.raw.len()]).collect();
    for (k, (part, at)) in wanted.iter().enumerate() {
        fills[*part][found.parts[*part].file_index[*at]].push(k);
    }
    let fail = |e: exr::error::Error| python(format!("the EXR reader refuses {}: {e}", shown(&found.path)));
    let file = std::fs::File::open(&found.path).map_err(|e| ApiError::missing(format!("{}: {e}", shown(&found.path))))?;
    let reader = exr::block::read(BufReader::new(file), false).map_err(fail)?;
    let used: Vec<bool> = fills.iter().map(|part| part.iter().any(|f| !f.is_empty())).collect();
    let chunks = reader.filter_chunks(false, |_, tile, block| used[block.layer] && tile.is_largest_resolution_level()).map_err(fail)?;
    let mut line = vec![];
    use exr::block::reader::ChunksReader;
    chunks
        .decompress_parallel(false, |meta, block| {
            let header = &meta.headers[block.index.layer];
            let part = &found.parts[block.index.layer];
            for l in block.lines(&header.channels) {
                let planes = &fills[l.location.layer][l.location.channel];
                if planes.is_empty() {
                    continue;
                }
                line.clear();
                match header.channels.list[l.location.channel].sample_type {
                    SampleType::F16 => line.extend(l.read_samples::<half::f16>().map(|s| s.map(|h| h.to_f32()).unwrap_or(0.0))),
                    SampleType::F32 => line.extend(l.read_samples::<f32>().map(|s| s.unwrap_or(0.0))),
                    SampleType::U32 => line.extend(l.read_samples::<u32>().map(|s| s.map(|u| u as f32).unwrap_or(0.0))),
                }
                let x = part.data_window[0] + l.location.position.0 as i64 - display[0];
                let y = part.data_window[1] + l.location.position.1 as i64 - display[1];
                for &k in planes {
                    target.put(k, x, y, &line);
                }
            }
            Ok(())
        })
        .map_err(fail)?;
    Ok(target.finish())
}

// Inverse of the sRGB transfer function (IEC 61966-2-1) in float32, _srgb_decode in exr.py.
fn srgb_decode(e: f32) -> f32 {
    if e <= 0.04045 {
        e / 12.92
    } else {
        ((e + 0.055) / 1.055).powf(2.4)
    }
}

fn read_sdr(found: &Described, wanted: &[(usize, usize)], step: usize) -> Routed<Planes> {
    let fail = |e: image::ImageError| python(format!("the image reader refuses {}: {e}", shown(&found.path)));
    let img = image::ImageReader::open(&found.path)
        .map_err(|e| ApiError::missing(format!("{}: {e}", shown(&found.path))))?
        .with_guessed_format()
        .map_err(|e| ApiError::new(500, e.to_string()))?
        .decode()
        .map_err(fail)?;
    let part = &found.parts[0];
    let count = part.raw.len();
    let (width, height) = (img.width() as usize, img.height() as usize);
    if width != found.width() || height != found.height() || img.color().channel_count() as usize != count {
        return Err(python("the decoded image does not match its header"));
    }
    // Interleaved samples scaled to 0 to 1.
    let values: Vec<f32> = match img {
        image::DynamicImage::ImageLuma8(b) => b.into_raw().iter().map(|v| *v as f32 / 255.0).collect(),
        image::DynamicImage::ImageLumaA8(b) => b.into_raw().iter().map(|v| *v as f32 / 255.0).collect(),
        image::DynamicImage::ImageRgb8(b) => b.into_raw().iter().map(|v| *v as f32 / 255.0).collect(),
        image::DynamicImage::ImageRgba8(b) => b.into_raw().iter().map(|v| *v as f32 / 255.0).collect(),
        image::DynamicImage::ImageLuma16(b) => b.into_raw().iter().map(|v| *v as f32 / 65535.0).collect(),
        image::DynamicImage::ImageLumaA16(b) => b.into_raw().iter().map(|v| *v as f32 / 65535.0).collect(),
        image::DynamicImage::ImageRgb16(b) => b.into_raw().iter().map(|v| *v as f32 / 65535.0).collect(),
        image::DynamicImage::ImageRgba16(b) => b.into_raw().iter().map(|v| *v as f32 / 65535.0).collect(),
        _ => return Err(python("an image of another sample type")),
    };
    let mut target = Target::new(wanted.len(), width, height, step);
    let mut row = vec![0f32; width];
    for (k, (_, at)) in wanted.iter().enumerate() {
        for y in 0..height {
            for (x, out) in row.iter_mut().enumerate() {
                let px = &values[(y * width + x) * count..][..count];
                *out = if Some(*at) == part.alpha { px[*at] } else { srgb_decode(px[*at]) * part.alpha.map_or(1.0, |a| px[a]) };
            }
            target.put(k, 0, y as i64, &row);
        }
    }
    Ok(target.finish())
}

// Reads the named channels over the display window of the first part, read_channels in exr.py.
// With `step` above 1 each plane holds box averages of step by step display pixels, and non finite values count as zero.
pub fn read_channels(found: &Described, names: &[String], step: usize) -> Routed<Planes> {
    let step = step.max(1);
    let wanted: Vec<(usize, usize)> = names.iter().map(|n| resolve(found, n)).collect::<Result<_, _>>()?;
    if found.srgb {
        read_sdr(found, &wanted, step)
    } else {
        read_exr(found, &wanted, step)
    }
}
