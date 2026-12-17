// The lens listing and the gallery previews, lens_listing and the thumb routes of serve.py.
// A listing entry holds the file's name under lenses/, its path from the root, kind, size, title, meta, and `hash`, the first 16 hex digits of the SHA-1 of its bytes (FIPS 180-4).
// A lens of a collection folder is left out when a file of the same name is stored in a public patent folder.
// A lens of a linked folder or a collection folder is left out when a lens stored elsewhere has the same meta.source and name.
// Previews are WebP files at `lenses/.thumbs/<v>/<hash>.webp`, or `<project>/lens-thumbs/<v>/<hash>.webp` for a lens in a linked folder and for every new preview when the shared folder is only read.
// The folder of a preview is decided by the lens file of its hash; a preview stored for a hash no lens file has goes to the project folder.
// The lenses of installed packs and the user's own lenses (lensed-library) follow those of lenses/, each with `ref`, its reference, which GET /api/lenses/file serves.
// Their previews are read from the pack, else from the user folder's `thumbs/<v>/`, where a preview rendered on this machine is stored.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::{json, Map, Value};

use super::{Api, ApiError, Response};

// Folders of lenses/ that hold a local collection, linked or copied in.
const COLLECTION_FOLDERS: [&str; 2] = ["p2p", "anamorphic-patents"];
// Folders of lenses/ that hold the public copies of collection lenses, each under the file name of its original.
const PUBLIC_PATENT_FOLDERS: [&str; 2] = ["patents/anamorphic", "patents/photo"];
// Largest gallery preview accepted, in bytes of WebP.
const THUMB_MAX_BYTES: usize = 1024 * 1024;

// SHA-1 of a byte string (FIPS 180-4), as lower case hex.
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0.iter() {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

fn kind_of(path: &Path) -> &'static str {
    match super::extension(path).as_str() {
        "json" => "rig",
        "txt" | "dat" => "pbrt",
        _ => "other",
    }
}

// The number that ends `text` before `suffix`, digits with an optional fraction.
fn trailing_number(text: &str) -> Option<f64> {
    let digits = |s: &str| s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let last = digits(text);
    if last == 0 {
        return None;
    }
    let head = &text[..text.len() - last];
    let whole = head.strip_suffix('.').map(digits).unwrap_or(0);
    let start = if whole > 0 { head.len() - 1 - whole } else { text.len() - last };
    text[start..].parse().ok()
}

// The f-number a note names as f/2.8 or f2.8 at a word boundary, the first one in the text.
fn f_number(notes: &str) -> Option<f64> {
    let b = notes.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    for i in 0..b.len() {
        if !(b[i] == b'f' || b[i] == b'F') || (i > 0 && word(b[i - 1])) {
            continue;
        }
        let mut j = i + 1;
        if j < b.len() && b[j] == b'/' {
            j += 1;
        }
        let start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == start {
            continue;
        }
        // A fraction is taken when digits follow the point and a word boundary ends it.
        let mut end = j;
        if j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() {
            let mut k = j + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k == b.len() || !word(b[k]) {
                end = k;
            }
        }
        if end == b.len() || !word(b[end]) {
            return notes[start..end].parse().ok();
        }
    }
    None
}

// A meta object for a pbrt lens file from its file name and header comments, _pbrt_stub_meta in serve.py.
fn pbrt_stub_meta(path: &Path, text: &str) -> Value {
    let mut comments: Vec<String> = vec![];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            break;
        }
        comments.push(line.trim_start_matches('#').trim().trim_matches('"').trim().to_string());
    }
    let mut source = String::new();
    let mut notes: Vec<String> = vec![];
    for line in &comments {
        let lower = line.to_lowercase();
        if lower.starts_with("source:") {
            source = line.split_once(':').map_or("", |(_, s)| s).trim().to_string();
        } else if lower.starts_with("pbrt lens file") || lower.split_whitespace().next() == Some("radius") {
            continue;
        } else if !line.is_empty() {
            notes.push(line.clone());
        }
    }
    let mut meta = Map::new();
    meta.insert("category".into(), json!("reference"));
    meta.insert("maker".into(), json!("pbrt-v4 scenes"));
    meta.insert("source".into(), json!(source));
    meta.insert("type".into(), json!(notes.first().cloned().unwrap_or_else(|| "pbrt lens file".into())));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(efl) = stem.strip_suffix("mm").and_then(trailing_number) {
        meta.insert("nominalEflMm".into(), json!(efl));
    }
    if let Some(f) = f_number(&notes.join(" ")) {
        meta.insert("nominalFNumber".into(), json!(f));
    }
    meta.insert("notes".into(), json!(notes.join("; ")));
    meta.insert("stub".into(), json!(true));
    Value::Object(meta)
}

// The title, meta, and error of a lens file.
fn lens_meta(path: &Path, kind: &str, bytes: &[u8]) -> (String, Value, Option<String>) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if kind == "other" {
        return (stem, json!({}), None);
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => return (stem, json!({}), Some(e.to_string())),
    };
    if kind == "pbrt" {
        return (stem.clone(), pbrt_stub_meta(path, text), None);
    }
    let rig: Value = match serde_json::from_str(text) {
        Ok(rig) => rig,
        Err(e) => return (stem, json!({}), Some(format!("not valid JSON: {e}"))),
    };
    if !rig.is_object() {
        return (stem, json!({}), Some("not a rig object".into()));
    }
    let meta = rig.get("meta").filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({}));
    let title = rig.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(String::from).unwrap_or(stem);
    (title, meta, None)
}

// Whether a file under root sits in a folder that is a symbolic link or a junction.
fn linked(path: &Path, root: &Path) -> bool {
    let mut folder = path.parent();
    while let Some(f) = folder {
        if f == root || !f.starts_with(root) {
            break;
        }
        if std::fs::symlink_metadata(f).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            return true;
        }
        folder = f.parent();
    }
    false
}

// Every file under `folder`, with the components of its path from the listing's root.
fn walk(folder: &Path, parts: &mut Vec<String>, out: &mut Vec<(Vec<String>, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        parts.push(name);
        if path.is_dir() {
            walk(&path, parts, out);
        } else if path.is_file() {
            out.push((parts.clone(), path));
        }
        parts.pop();
    }
}

// The key files are ordered by, as pathlib orders paths: component by component, without case on Windows.
fn sort_key(parts: &[String]) -> Vec<String> {
    if cfg!(windows) {
        parts.iter().map(|p| p.to_lowercase()).collect()
    } else {
        parts.to_vec()
    }
}

// The files under lenses/ in listing order, with the components of each path from lenses/.
fn lens_files(api: &Api) -> Vec<(Vec<String>, PathBuf)> {
    let mut files = vec![];
    walk(&api.root.join("lenses"), &mut vec![], &mut files);
    files.sort_by_cached_key(|(parts, _)| sort_key(parts));
    files
}

// Reads the hashes of the lens files under lenses/, (linked, stored), and keeps them for thumb_path.
fn read_lens_hashes(api: &Api) -> (HashSet<String>, HashSet<String>) {
    let root = api.root.join("lenses");
    let (mut linked_hashes, mut stored_hashes) = (HashSet::new(), HashSet::new());
    for (_, path) in lens_files(api) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let hash = sha1_hex(&bytes)[..16].to_string();
        if linked(&path, &root) {
            linked_hashes.insert(hash)
        } else {
            stored_hashes.insert(hash)
        };
    }
    let hashes = (linked_hashes, stored_hashes);
    *api.lens_hashes.lock().unwrap_or_else(|p| p.into_inner()) = hashes.clone();
    hashes
}

// GET /api/lenses: the files under lenses/; with `thumbs`, each entry says whether a preview of that version is stored.
pub fn listing(api: &Api, thumbs: Option<&str>) -> Result<Value, ApiError> {
    let root = api.root.join("lenses");
    let files = lens_files(api);
    // The hashes are kept before the previews are looked up, so each lens finds its own folder.
    let (mut linked_hashes, mut stored_hashes) = (HashSet::new(), HashSet::new());
    let mut read = vec![];
    for (parts, path) in &files {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let hash = sha1_hex(&bytes)[..16].to_string();
        let is_linked = linked(path, &root);
        if is_linked {
            linked_hashes.insert(hash.clone())
        } else {
            stored_hashes.insert(hash.clone())
        };
        read.push((parts, path, bytes, hash, is_linked));
    }
    *api.lens_hashes.lock().unwrap_or_else(|p| p.into_inner()) = (linked_hashes, stored_hashes);
    // Each entry: its JSON, whether it is in a linked or collection folder, whether it is in a collection folder, its file name, and its source and name.
    type Listed = (Value, bool, bool, String, Option<(String, String)>);
    let mut entries: Vec<Listed> = vec![];
    let mut public_names: HashSet<String> = HashSet::new();
    for (parts, path, bytes, hash, is_linked) in read {
        let kind = kind_of(path);
        let (title, meta, error) = lens_meta(path, kind, &bytes);
        let name = parts.join("/");
        let mut entry = Map::new();
        entry.insert("name".into(), json!(name));
        entry.insert("path".into(), json!(format!("lenses/{name}")));
        entry.insert("kind".into(), json!(kind));
        entry.insert("bytes".into(), json!(bytes.len()));
        entry.insert("hash".into(), json!(hash));
        entry.insert("title".into(), json!(title));
        let source = meta.get("source").and_then(Value::as_str).filter(|s| !s.is_empty() && kind == "rig").map(|s| (s.to_string(), title.clone()));
        entry.insert("meta".into(), meta);
        if is_linked {
            entry.insert("linked".into(), json!(true));
        }
        if let Some(error) = error {
            entry.insert("error".into(), json!(error));
        }
        if let Some(version) = thumbs {
            entry.insert("thumb".into(), json!(thumb_path(api, &hash, version, false)?.is_file()));
        }
        let file_name = parts.last().cloned().unwrap_or_default();
        if !is_linked && parts.len() > 1 && PUBLIC_PATENT_FOLDERS.contains(&parts[..parts.len() - 1].join("/").as_str()) {
            public_names.insert(file_name.clone());
        }
        let in_collection = COLLECTION_FOLDERS.contains(&parts[0].as_str());
        entries.push((Value::Object(entry), is_linked || in_collection, in_collection, file_name, source));
    }
    let stored: Vec<(String, String)> = entries.iter().filter(|e| !e.1).filter_map(|e| e.4.clone()).collect();
    let lenses: Vec<Value> = entries
        .into_iter()
        .filter(|(_, collected, in_collection, file_name, key)| !((*in_collection && public_names.contains(file_name)) || (*collected && key.as_ref().is_some_and(|k| stored.contains(k)))))
        .map(|(entry, ..)| entry)
        .chain(api.library.gallery(thumbs))
        .collect();
    Ok(json!({ "lenses": lenses }))
}

fn thumb_key(text: &str) -> bool {
    (1..=32).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
}

// The file of one gallery preview, _thumb_path in serve.py.
// With `write`, a hash not yet seen has the lens files read again, and one no lens file has goes to the project folder.
fn thumb_path(api: &Api, hash: &str, version: &str, write: bool) -> Result<PathBuf, ApiError> {
    if !thumb_key(hash) || !thumb_key(version) {
        return Err(ApiError::bad("hash and v must be 1 to 32 lowercase letters or digits"));
    }
    let file = format!("{hash}.webp");
    let shared = api.thumbs.clone().unwrap_or_else(|| api.root.join("lenses").join(".thumbs")).join(version).join(&file);
    let local = api.local_thumbs.clone().unwrap_or_else(|| api.project.join("lens-thumbs")).join(version).join(&file);
    // Whether the lens file of the hash is in a linked folder, or None when no lens file seen has it.
    let decide = |known: &(HashSet<String>, HashSet<String>)| {
        if known.0.contains(hash) {
            Some(true)
        } else if known.1.contains(hash) {
            Some(false)
        } else {
            None
        }
    };
    let mut is_linked = decide(&api.lens_hashes.lock().unwrap_or_else(|p| p.into_inner()));
    if write && is_linked.is_none() {
        is_linked = decide(&read_lens_hashes(api));
    }
    Ok(match is_linked {
        Some(true) => local,
        Some(false) if api.shared_thumbs_read_only && (write || !shared.is_file()) => local,
        Some(false) => shared,
        None if write || (local.is_file() && !shared.is_file()) => local,
        None => shared,
    })
}

// Whether a hash is that of a pack lens or one of the user's own lenses.
fn added_hash(api: &Api, hash: &str) -> bool {
    api.library.gallery(None).iter().any(|e| e["hash"] == hash)
}

// GET /api/lenses/thumb: the stored preview, else the one of a pack or the user folder, 404 when there is none.
pub fn thumb(api: &Api, hash: &str, version: &str) -> Result<Response, ApiError> {
    let mut path = thumb_path(api, hash, version, false)?;
    if !path.is_file() {
        path = api.library.preview(hash, version).unwrap_or(path);
    }
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Response::bytes("image/webp", bytes)),
        Err(_) => Err(ApiError::missing("no preview stored")),
    }
}

// POST /api/lenses/thumb {hash, v, webp}: stores a preview through a temporary file and a rename.
pub fn store_thumb(api: &Api, body: &Value) -> Result<Value, ApiError> {
    let text = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or("");
    let path = match api.library.preview_store(text("hash"), text("v")) {
        Some(store) if added_hash(api, text("hash")) => store,
        _ => thumb_path(api, text("hash"), text("v"), true)?,
    };
    let data = base64::engine::general_purpose::STANDARD.decode(text("webp")).map_err(|e| ApiError::bad(format!("webp is not base64: {e}")))?;
    if !(data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP") {
        return Err(ApiError::bad("webp is not a WebP file"));
    }
    if data.len() > THUMB_MAX_BYTES {
        return Err(ApiError::new(413, format!("previews are at most {THUMB_MAX_BYTES} bytes")));
    }
    let fail = |e: std::io::Error| ApiError::new(500, format!("{}: {e}", super::shown(&path)));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let tmp = path
        .with_file_name(format!("{}.{:?}.tmp", path.file_name().unwrap_or_default().to_string_lossy(), std::thread::current().id()).replace(['(', ')'], ""));
    std::fs::write(&tmp, &data).and_then(|_| std::fs::rename(&tmp, &path)).map_err(fail)?;
    Ok(json!({ "ok": true, "bytes": data.len() }))
}

// GET /api/lenses/file?ref=: the lens file a reference names, read only from inside a known root.
pub fn file(api: &Api, reference: &str) -> Result<Response, ApiError> {
    if reference.is_empty() {
        return Err(ApiError::bad("ref is required"));
    }
    let resolved = api.library.resolve(reference).map_err(super::packs::library_error)?;
    let bytes = std::fs::read(&resolved.path).map_err(|e| ApiError::new(500, format!("{}: {e}", super::shown(&resolved.path))))?;
    Ok(Response::bytes("application/json", bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test vectors of FIPS 180-4.
    #[test]
    fn sha1_matches_the_standard_vectors() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    }

    #[test]
    fn pbrt_headers_give_a_stub_meta() {
        let text = "# Source: Smith, Modern Lens Design\n# \"Wide angle f/2.8\"\n# radius thickness index\n10 1 1.5 5\n# later\n";
        let meta = pbrt_stub_meta(Path::new("lenses/wide.24mm.dat"), text);
        assert_eq!(meta["source"], "Smith, Modern Lens Design");
        assert_eq!(meta["type"], "Wide angle f/2.8");
        assert_eq!(meta["nominalEflMm"], 24.0);
        assert_eq!(meta["nominalFNumber"], 2.8);
        assert_eq!(meta["notes"], "Wide angle f/2.8");
        assert_eq!(trailing_number("dgauss.50"), Some(50.0));
        assert_eq!(trailing_number("a12.5"), Some(12.5));
        assert_eq!(trailing_number("x"), None);
        assert_eq!(f_number("half of 4"), None);
        assert_eq!(f_number("an F4 lens"), Some(4.0));
        assert_eq!(f_number("if2 f/1.4."), Some(1.4));
    }

    #[test]
    fn previews_store_and_read() {
        let dir = std::env::temp_dir().join(format!("lensed-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let api = Api::new(dir.clone(), None);
        assert_eq!(thumb(&api, "abc123", "v1").unwrap_err().status, 404);
        assert_eq!(thumb(&api, "ABC", "v1").unwrap_err().status, 400);
        let mut webp = b"RIFF\x10\0\0\0WEBPVP8 ".to_vec();
        webp.extend([0u8; 8]);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&webp);
        let stored = store_thumb(&api, &json!({ "hash": "abc123", "v": "v1", "webp": encoded })).unwrap();
        assert_eq!(stored["bytes"], webp.len());
        assert_eq!(thumb(&api, "abc123", "v1").unwrap().body, webp);
        assert_eq!(store_thumb(&api, &json!({ "hash": "abc123", "v": "v1", "webp": "AAAA" })).unwrap_err().status, 400);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Makes `link` a junction (Windows) or a symbolic link to `target`, as a local lens collection is linked into lenses/.
    fn link_folder(link: &Path, target: &Path) {
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(link).arg(target).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    // The folder of a preview comes from its lens file, with no listing asked for first, as after a restart.
    #[test]
    fn a_preview_of_a_linked_lens_is_never_stored_beside_the_lenses() {
        let dir = std::env::temp_dir().join(format!("lensed-linked-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root/lenses")).unwrap();
        std::fs::create_dir_all(dir.join("collection")).unwrap();
        std::fs::write(dir.join("root/lenses/public.json"), r#"{"name":"Public"}"#).unwrap();
        std::fs::write(dir.join("collection/private.json"), r#"{"name":"Private"}"#).unwrap();
        let link = dir.join("root").join("lenses").join("linked");
        link_folder(&link, &dir.join("collection"));
        let mut api = Api::new(dir.join("root"), None);
        api.thumbs = Some(dir.join("shared"));
        api.local_thumbs = Some(dir.join("local"));
        let stored = sha1_hex(br#"{"name":"Public"}"#)[..16].to_string();
        let private = sha1_hex(br#"{"name":"Private"}"#)[..16].to_string();
        let mut webp = b"RIFF\x10\0\0\0WEBPVP8 ".to_vec();
        webp.extend([0u8; 8]);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&webp);
        for hash in [&private, &stored, &"feed01".to_string()] {
            store_thumb(&api, &json!({ "hash": hash, "v": "v1", "webp": encoded })).unwrap();
        }
        assert!(dir.join(format!("local/v1/{private}.webp")).is_file());
        assert!(!dir.join(format!("shared/v1/{private}.webp")).exists());
        assert!(dir.join(format!("shared/v1/{stored}.webp")).is_file());
        assert!(dir.join("local/v1/feed01.webp").is_file());
        assert!(!dir.join("shared/v1/feed01.webp").exists());
        assert_eq!(thumb(&api, &private, "v1").unwrap().body, webp);
        let listed = listing(&api, Some("v1")).unwrap();
        let entry = listed["lenses"].as_array().unwrap().iter().find(|e| e["hash"] == private.as_str()).unwrap().clone();
        assert_eq!((entry["linked"].clone(), entry["thumb"].clone()), (json!(true), json!(true)));
        std::fs::remove_dir(&link).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // With the shared folder only read, a stored lens's preview is written to the local folder and read from the shared one first.
    #[test]
    fn a_read_only_shared_folder_sends_new_previews_to_the_project() {
        let dir = std::env::temp_dir().join(format!("lensed-read-only-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root/lenses")).unwrap();
        std::fs::write(dir.join("root/lenses/one.json"), r#"{"name":"One"}"#).unwrap();
        std::fs::write(dir.join("root/lenses/two.json"), r#"{"name":"Two"}"#).unwrap();
        let mut api = Api::new(dir.join("root"), Some(dir.join("user/project")));
        api.thumbs = Some(dir.join("shared"));
        api.shared_thumbs_read_only = true;
        let one = sha1_hex(br#"{"name":"One"}"#)[..16].to_string();
        let two = sha1_hex(br#"{"name":"Two"}"#)[..16].to_string();
        let mut webp = b"RIFF\x10\0\0\0WEBPVP8 ".to_vec();
        webp.extend([0u8; 8]);
        std::fs::create_dir_all(dir.join("shared/v1")).unwrap();
        std::fs::write(dir.join(format!("shared/v1/{one}.webp")), &webp).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&webp);
        store_thumb(&api, &json!({ "hash": two, "v": "v1", "webp": encoded })).unwrap();
        assert!(dir.join(format!("user/project/lens-thumbs/v1/{two}.webp")).is_file());
        assert!(!dir.join(format!("shared/v1/{two}.webp")).exists());
        assert_eq!(thumb(&api, &one, "v1").unwrap().body, webp);
        assert_eq!(thumb(&api, &two, "v1").unwrap().body, webp);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A collection lens with a public copy of the same file name is left out, and so is one with the same meta.source and name as a stored lens.
    #[test]
    fn a_collection_lens_with_a_public_copy_is_left_out() {
        let dir = std::env::temp_dir().join(format!("lensed-public-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lenses = dir.join("lenses");
        for folder in ["anamorphic-patents", "p2p", "patents/anamorphic", "patents/photo", "other"] {
            std::fs::create_dir_all(lenses.join(folder)).unwrap();
        }
        let write = |rel: &str, text: &str| std::fs::write(lenses.join(rel), text).unwrap();
        write("anamorphic-patents/US1_Example01.json", r#"{"name":"Long patent name","lens":{},"meta":{"source":"US1, Example01"}}"#);
        write("patents/anamorphic/US1_Example01.json", r#"{"name":"Maker anamorphic lens","lens":{},"meta":{"source":"US 1, Example 1"}}"#);
        write("p2p/US2_Example01P.json", r#"{"name":"P2P name","lens":{},"meta":{"source":"P"}}"#);
        write("patents/photo/US2_Example01P.json", r#"{"name":"Picked name","lens":{},"meta":{"source":"Q"}}"#);
        write("anamorphic-patents/US3_Example01.json", r#"{"name":"Kept","lens":{},"meta":{"source":"R"}}"#);
        write("other/US3_Example01.json", r#"{"name":"Other","lens":{},"meta":{"source":"S"}}"#);
        write("p2p/same.json", r#"{"name":"Same","lens":{},"meta":{"source":"T"}}"#);
        write("same_copy.json", r#"{"name":"Same","lens":{},"meta":{"source":"T"}}"#);
        let mut api = Api::new(dir.clone(), None);
        api.library = lensed_library::Library::new(lensed_library::Roots { builtin: Some(lenses.clone()), ..Default::default() });
        let listed = listing(&api, None).unwrap();
        let mut names: Vec<String> = listed["lenses"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["anamorphic-patents/US3_Example01.json", "other/US3_Example01.json", "patents/anamorphic/US1_Example01.json", "patents/photo/US2_Example01P.json", "same_copy.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
