// Frame sequences on disk, host/py/lensed_host/sequence.py: one file per frame, with the frame number in the file name.
// A frame file name is `<prefix><separator><digits><extension>` with separator `.` or `_`; a pattern holds `%0Nd`, `%d`, or one `#` per digit in place of the digits.
// A file belongs to the sequence when its name is the prefix, the frame number formatted with the sequence's padding, and the extension.
// Only names are listed; no file is opened.

use std::path::Path;

use serde_json::{json, Value};

use super::{absolute, clean_path, expand_user, extension, shown, Api, ApiError, Routed, Stop, VIDEO_TYPES};

// The parts of a file name or pattern that carries a frame number: `frame` is None for a pattern.
#[derive(Debug, PartialEq)]
pub struct Split {
    pub prefix: String,
    pub ext: String,
    pub padding: usize,
    pub frame: Option<u64>,
}

// Splits a file name or pattern, or returns None when it carries no frame number, split_name in sequence.py.
pub fn split_name(name: &str) -> Option<Split> {
    let dot = name.rfind('.')?;
    let (head, ext) = name.split_at(dot);
    if ext.len() < 2 || ext[1..].contains('_') {
        return None;
    }
    let separated = |prefix: &str| prefix.ends_with(['.', '_']);
    let digits = head.len() - head.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        let prefix = &head[..head.len() - digits];
        if !separated(prefix) {
            return None;
        }
        return Some(Split { prefix: prefix.into(), ext: ext.into(), padding: digits, frame: Some(head[head.len() - digits..].parse().ok()?) });
    }
    let hashes = head.len() - head.trim_end_matches('#').len();
    if hashes > 0 {
        let prefix = &head[..head.len() - hashes];
        return separated(prefix).then(|| Split { prefix: prefix.into(), ext: ext.into(), padding: hashes, frame: None });
    }
    let stripped = head.strip_suffix('d')?;
    let pct = stripped.rfind('%')?;
    let (prefix, spec) = (&stripped[..pct], &stripped[pct + 1..]);
    let padding = if spec.is_empty() {
        0
    } else if spec.len() >= 2 && spec.starts_with('0') && spec.bytes().all(|c| c.is_ascii_digit()) {
        spec.parse().ok()?
    } else {
        return None;
    };
    separated(prefix).then(|| Split { prefix: prefix.into(), ext: ext.into(), padding, frame: None })
}

fn format_frame(frame: u64, padding: usize) -> String {
    format!("{frame:0padding$}")
}

// The path of one frame of a sequence pattern, or the pattern unchanged when it has no token.
pub fn frame_path(pattern: &str, frame: u64) -> String {
    let cut = pattern.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (dir, name) = pattern.split_at(cut);
    match split_name(name) {
        Some(Split { prefix, ext, padding, frame: None }) => format!("{dir}{prefix}{}{ext}", format_frame(frame, padding)),
        _ => pattern.into(),
    }
}

// The frames on disk of the sequence that a frame file or a pattern belongs to, list_sequence in sequence.py.
// A missing folder, file, or sequence is an Err with the message of the FileNotFoundError the Python raises.
pub fn list_sequence(path: &Path) -> Result<Value, String> {
    let directory = path.parent().unwrap_or(Path::new(""));
    if !directory.is_dir() {
        return Err(format!("no such directory: {}", shown(directory)));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(parts) = split_name(&name) else {
        if !path.is_file() {
            return Err(format!("no such file: {}", shown(path)));
        }
        return Ok(json!({
            "pattern": shown(path), "directory": shown(directory), "prefix": name, "ext": "", "padding": 0,
            "frames": [], "first": null, "last": null, "missing": [], "frame": null, "count": 1,
        }));
    };
    let mut frames: Vec<u64> = vec![];
    for entry in std::fs::read_dir(directory).map_err(|e| format!("{}: {e}", shown(directory)))?.flatten() {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_file()
            || !entry_name.starts_with(&parts.prefix)
            || !entry_name.ends_with(&parts.ext)
            || entry_name.len() < parts.prefix.len() + parts.ext.len()
        {
            continue;
        }
        let digits = &entry_name[parts.prefix.len()..entry_name.len() - parts.ext.len()];
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(number) = digits.parse::<u64>() {
            if format_frame(number, parts.padding) == digits {
                frames.push(number);
            }
        }
    }
    frames.sort_unstable();
    frames.dedup();
    let (Some(&first), Some(&last)) = (frames.first(), frames.last()) else {
        return Err(format!("no frames of {name} in {}", shown(directory)));
    };
    let token = if parts.padding > 0 { format!("%0{}d", parts.padding) } else { "%d".to_string() };
    let missing: Vec<u64> = (first..=last).filter(|f| frames.binary_search(f).is_err()).collect();
    Ok(json!({
        "pattern": shown(&directory.join(format!("{}{token}{}", parts.prefix, parts.ext))),
        "directory": shown(directory),
        "prefix": parts.prefix,
        "ext": parts.ext,
        "padding": parts.padding,
        "frames": frames,
        "first": first,
        "last": last,
        "missing": missing,
        "frame": parts.frame,
        "count": frames.len(),
    }))
}

// The display window size and the channel names of every part of an image file, which the frames of one sequence share, _frame_shape in serve.py.
type Shape = Vec<(i64, i64, Vec<String>)>;

fn frame_shape(path: &Path) -> Routed<Shape> {
    Ok(super::image::describe(path)?.parts.iter().map(|p| (p.display_window[2], p.display_window[3], p.raw.clone())).collect())
}

// The listing of `path` alone when it names a frame file that differs from both its nearest listed frames, else `listing` unchanged, apart_from_neighbors in sequence.py.
// A neighbor `describe` cannot read matches nothing, and a `path` it cannot read keeps the listing.
// The frames of a format the Rust reader does not cover (it reads EXR, PNG, and JPEG) are compared by the sidecar, so such a request goes to it.
fn apart_from_neighbors(listing: Value, path: &Path, describe: impl Fn(&Path) -> Routed<Shape>) -> Routed<Value> {
    let frames: Vec<u64> = listing["frames"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    let Some(frame) = listing["frame"].as_u64() else { return Ok(listing) };
    let Some(at) = frames.iter().position(|&f| f == frame) else { return Ok(listing) };
    if frames.len() < 2 {
        return Ok(listing);
    }
    if !["exr", "png", "jpg", "jpeg"].contains(&extension(path).as_str()) {
        return Err(Stop::Python("the frames of this format are compared with OpenImageIO".into()));
    }
    let described = |p: &Path| describe(p).ok();
    let Some(own) = described(path) else { return Ok(listing) };
    let pattern = listing["pattern"].as_str().unwrap_or_default().to_string();
    for k in [at.checked_sub(1), Some(at + 1)].into_iter().flatten().filter(|&k| k < frames.len()) {
        if described(Path::new(&frame_path(&pattern, frames[k]))).as_ref() == Some(&own) {
            return Ok(listing);
        }
    }
    let mut alone = listing;
    alone["pattern"] = json!(shown(path));
    alone["frames"] = json!([frame]);
    alone["first"] = json!(frame);
    alone["last"] = json!(frame);
    alone["missing"] = json!([]);
    alone["count"] = json!(1);
    Ok(alone)
}

// GET /api/sequence: the listing of the first place the path is found in; a video file goes to the sidecar.
pub(crate) fn route(api: &Api, text: &str) -> Routed<Value> {
    let text = clean_path(text);
    if text.is_empty() {
        return Err(ApiError::bad("path is required").into());
    }
    let given = expand_user(&text);
    if VIDEO_TYPES.contains(&extension(&given).as_str()) {
        return Err(Stop::Python("the frames of a video file are listed with PyAV".into()));
    }
    let mut error = String::new();
    for candidate in api.candidates(&given) {
        // The folder is made canonical when it exists, so the pattern names the folder as the file system spells it.
        let full = absolute(&candidate);
        let folder = full.parent().and_then(|p| p.canonicalize().ok()).map(|p| std::path::PathBuf::from(shown(&p)));
        let target = match (folder, full.file_name()) {
            (Some(folder), Some(name)) => folder.join(name),
            _ => full,
        };
        match list_sequence(&target) {
            Ok(found) => return apart_from_neighbors(found, &target, frame_shape),
            Err(e) => error = e,
        }
    }
    if given.is_absolute() {
        return Err(ApiError::missing(error).into());
    }
    Err(api.not_found(&given, &text).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_split_as_the_sidecar_splits_them() {
        assert_eq!(split_name("plate.1001.exr"), Some(Split { prefix: "plate.".into(), ext: ".exr".into(), padding: 4, frame: Some(1001) }));
        assert_eq!(split_name("plate_007.exr"), Some(Split { prefix: "plate_".into(), ext: ".exr".into(), padding: 3, frame: Some(7) }));
        assert_eq!(split_name("plate.%04d.exr"), Some(Split { prefix: "plate.".into(), ext: ".exr".into(), padding: 4, frame: None }));
        assert_eq!(split_name("plate.%d.exr"), Some(Split { prefix: "plate.".into(), ext: ".exr".into(), padding: 0, frame: None }));
        assert_eq!(split_name("plate.####.exr"), Some(Split { prefix: "plate.".into(), ext: ".exr".into(), padding: 4, frame: None }));
        assert_eq!(split_name("plate1001.exr"), None);
        assert_eq!(split_name("plate.exr"), None);
        assert_eq!(split_name("plate.1001.e_r"), None);
        assert_eq!(split_name("plate.%4d.exr"), None);
    }

    #[test]
    fn patterns_fill_with_the_padding() {
        assert_eq!(frame_path("d/plate.%04d.exr", 7), "d/plate.0007.exr");
        assert_eq!(frame_path("d\\plate.%d.exr", 7), "d\\plate.7.exr");
        assert_eq!(frame_path("plate.###.exr", 12345), "plate.12345.exr");
        assert_eq!(frame_path("plate.0001.exr", 7), "plate.0001.exr");
    }

    #[test]
    fn a_folder_lists_one_padding_only() {
        let dir = std::env::temp_dir().join(format!("lensed-seq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["p.0001.exr", "p.0002.exr", "p.0004.exr", "p.5.exr", "p.00010.exr", "q.0003.exr"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let found = list_sequence(&dir.join("p.0002.exr")).unwrap();
        assert_eq!(found["frames"], json!([1, 2, 4]));
        assert_eq!(found["missing"], json!([3]));
        assert_eq!(found["frame"], 2);
        assert_eq!(found["padding"], 4);
        assert!(found["pattern"].as_str().unwrap().ends_with("p.%04d.exr"));
        let one = list_sequence(&dir.join("p.%d.exr")).unwrap();
        assert_eq!(one["frames"], json!([5]));
        assert!(list_sequence(&dir.join("r.0001.exr")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_frame_that_differs_from_its_neighbors_is_listed_alone() {
        let dir = std::env::temp_dir().join(format!("lensed-seq-apart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.0001.exr", "a.0002.exr", "a.0003.exr"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let sizes = |big: &'static str| move |p: &Path| -> Routed<Shape> {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            Ok(vec![(if name == big { 2 } else { 1 }, 1, vec!["R".into()])])
        };
        let path = dir.join("a.0002.exr");
        let kept = apart_from_neighbors(list_sequence(&path).unwrap(), &path, sizes("a.0009.exr")).ok().unwrap();
        assert_eq!(kept["count"], 3);
        let alone = apart_from_neighbors(list_sequence(&path).unwrap(), &path, sizes("a.0002.exr")).ok().unwrap();
        assert_eq!(alone["count"], 1);
        assert_eq!(alone["frames"], json!([2]));
        assert_eq!(alone["pattern"], json!(shown(&path)));
        let unread = apart_from_neighbors(list_sequence(&path).unwrap(), &path, |_: &Path| -> Routed<Shape> { Err(ApiError::bad("unread").into()) }).ok().unwrap();
        assert_eq!(unread["count"], 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
