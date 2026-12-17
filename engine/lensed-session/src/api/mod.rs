// The app's API routes that need no Python library, as serve.py answers them (docs/APP.md, Routes).
// Api::handle takes one request and returns its response, or Outcome::Python with the reason when the request needs the sidecar's libraries.
// The desktop shell calls it from its loopback server and from the lensed_api command; nothing here opens a socket or creates a GPU device.
// Status codes follow serve.py: 400 for a bad request, 404 for a missing file or route, 413 for a body over a limit, 500 otherwise.

pub mod channels;
pub mod depth;
pub mod footage;
pub mod image;
pub mod lenses;
pub mod packs;
pub mod sequence;

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

// One request: the route without its query, the decoded query pairs, the headers with lower case names, and the body.
// `python` says whether the caller can start the sidecar: when false, a request the sidecar would answer more completely is answered here.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub python: bool,
}

impl Request {
    // A request for `target`, a route with an optional query string.
    pub fn new(method: &str, target: &str) -> Request {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Request { method: method.into(), path: path.into(), query: parse_query(query), headers: vec![], body: vec![], python: true }
    }

    pub fn query(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    // The content type without its parameters, in lower case.
    pub fn content_type(&self) -> String {
        self.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase()
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, value: &Value) -> Response {
        Response { status, content_type: "application/json".into(), body: serde_json::to_vec(value).unwrap_or_default() }
    }

    pub fn bytes(content_type: &str, body: Vec<u8>) -> Response {
        Response { status: 200, content_type: content_type.into(), body }
    }

    pub fn error(status: u16, message: &str) -> Response {
        Response::json(status, &json!({ "error": message }))
    }
}

// What a request came to: its response, or the reason it goes to the sidecar.
#[derive(Clone, Debug)]
pub enum Outcome {
    Done(Response),
    Python(String),
}

// An error answer: an HTTP status and the text of its `error` field.
#[derive(Clone, Debug)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> ApiError {
        ApiError { status, message: message.into() }
    }

    pub fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new(400, message)
    }

    pub fn missing(message: impl Into<String>) -> ApiError {
        ApiError::new(404, message)
    }
}

// The result of a route: a response, a deferral to the sidecar, or an error answer.
pub enum Stop {
    Error(ApiError),
    Python(String),
}

impl From<ApiError> for Stop {
    fn from(e: ApiError) -> Stop {
        Stop::Error(e)
    }
}

pub type Routed<T> = Result<T, Stop>;

// Decodes a query string into pairs, with percent escapes and + as a space, as urllib.parse.parse_qs does.
pub fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (percent_decode(k, true), percent_decode(v, true))
        })
        .collect()
}

// Decodes percent escapes; `plus` also turns + into a space.
pub fn percent_decode(text: &str, plus: bool) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' && i + 2 < b.len() { std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match (b[i], hex) {
            (_, Some(v)) => {
                out.push(v);
                i += 3;
            }
            (b'+', _) if plus => {
                out.push(b' ');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// A typed or pasted path without surrounding whitespace, one pair of surrounding quotes, or a file:// prefix, clean_path in serve.py.
pub fn clean_path(text: &str) -> String {
    let mut path = text.trim().to_string();
    let first = path.chars().next();
    if path.len() >= 2 && matches!(first, Some('"') | Some('\'')) && path.chars().last() == first {
        path = path[1..path.len() - 1].trim().to_string();
    }
    if path.len() >= 7 && path[..7].eq_ignore_ascii_case("file://") {
        let mut rest = &path[7..];
        if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case("localhost") {
            rest = &rest[9..];
        }
        let mut decoded = percent_decode(rest, false);
        let b = decoded.as_bytes();
        // A Windows file URL keeps a slash before the drive letter.
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            decoded.remove(0);
        }
        path = decoded;
    }
    path
}

// A path with a leading ~ replaced by the home folder.
fn expand_user(text: &str) -> PathBuf {
    if text == "~" || text.starts_with("~/") || text.starts_with("~\\") {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        if let Some(home) = home {
            return PathBuf::from(home).join(text[1..].trim_start_matches(['/', '\\']));
        }
    }
    PathBuf::from(text)
}

// An absolute path without `.` and `..` components; the file need not exist.
pub fn absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// The path as text, without the \\?\ prefix a canonical Windows path carries.
pub fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.to_string(),
        _ => text.into_owned(),
    }
}

// The canonical form of an existing path, as text.
fn resolved(path: &Path) -> PathBuf {
    PathBuf::from(shown(&path.canonicalize().unwrap_or_else(|_| absolute(path))))
}

// The routes' folders: the repository root or the packaged resources, the project folder, and the folder relative output paths resolve against.
pub struct Api {
    pub root: PathBuf,
    pub project: PathBuf,
    // The folder a relative output path resolves against, the root unless set.
    pub output_root: PathBuf,
    // The folder of the shared gallery previews, `lenses/.thumbs` under the root when None.
    pub thumbs: Option<PathBuf>,
    // The folder of the previews of lenses in linked folders, `lens-thumbs` in the project folder when None.
    pub local_thumbs: Option<PathBuf>,
    // Whether the shared gallery previews are only read: a preview stored for any lens then goes to the local folder, and one read falls back to it.
    pub shared_thumbs_read_only: bool,
    // Hashes of the lens files under lenses/: (linked, stored), those under linked folders and the others; the lens listing fills them, and a preview stored for a hash in neither has them read again.
    lens_hashes: Mutex<(HashSet<String>, HashSet<String>)>,
    // The depth layers or plate POST /api/depth/sample read last, kept while its files and options hold.
    depth_cache: Mutex<depth::DepthCache>,
    // The lens library: `lenses/` under the root, the studio folders of LENSED_LENS_PATH, and the user folder (docs/PACKS.md).
    pub library: lensed_library::Library,
}

// Largest file /api/upload accepts, in bytes (4 GiB).
pub const UPLOAD_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
// The file types /api/upload stores, UPLOAD_TYPES of serve.py.
const UPLOAD_TYPES: [&str; 17] = ["exr", "usd", "usda", "usdc", "usdz", "mp4", "mov", "mxf", "mkv", "webm", "tif", "tiff", "dpx", "webp", "bmp", "tga", "gif"];
pub const VIDEO_TYPES: [&str; 5] = ["mp4", "mov", "mxf", "mkv", "webm"];
const LINK_SUFFIX: &str = ".lensedlink.json";
const RETURN_SUFFIX: &str = ".lensedreturn.json";
const STARTUP_SCENE: &str = "startup.lensedscene.json";

// The lower case extension of a path, without the dot.
pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

impl Api {
    // The routes of an app whose repository or packaged resources are at `root`, with the project folder `project` (`<root>/project` when None).
    pub fn new(root: PathBuf, project: Option<PathBuf>) -> Api {
        let project = project.unwrap_or_else(|| root.join("project"));
        let library = lensed_library::Library::from_env(Some(root.join("lenses")));
        let output_root = root.clone();
        Api { root, project, output_root, thumbs: None, local_thumbs: None, shared_thumbs_read_only: false, lens_hashes: Mutex::new((HashSet::new(), HashSet::new())), depth_cache: Mutex::new(None), library }
    }

    pub fn plates_dir(&self) -> PathBuf {
        self.project.join("plates")
    }

    // An output path: a relative one resolves against the output root, resolve_path in serve.py.
    pub fn resolve_path(&self, text: &str) -> Result<PathBuf, ApiError> {
        let text = clean_path(text);
        if text.is_empty() {
            return Err(ApiError::bad("path is required"));
        }
        let path = expand_user(&text);
        Ok(absolute(&if path.is_absolute() { path } else { self.output_root.join(path) }))
    }

    // The places a path is looked up: itself when absolute, else the root and the plates folder.
    fn candidates(&self, given: &Path) -> Vec<PathBuf> {
        if given.is_absolute() {
            vec![given.to_path_buf()]
        } else {
            vec![self.root.join(given), self.plates_dir().join(given)]
        }
    }

    fn not_found(&self, given: &Path, shown_as: &str) -> ApiError {
        if given.is_absolute() {
            return ApiError::missing(format!("no such file: {shown_as}"));
        }
        let places: Vec<String> = self.candidates(given).iter().map(|c| shown(&absolute(c.parent().unwrap_or(c)))).collect();
        ApiError::missing(format!(
            "{shown_as} not found: a relative path is looked up in {}. Use Browse, drop the file on the app, or enter an absolute path.",
            places.join(" and ")
        ))
    }

    // An existing input file, with `frame` filled into a sequence pattern, resolve_input in serve.py.
    pub fn resolve_input(&self, text: &str, frame: Option<u64>) -> Result<PathBuf, ApiError> {
        let text = clean_path(text);
        if text.is_empty() {
            return Err(ApiError::bad("path is required"));
        }
        let given = expand_user(&text);
        let of_frame = |p: &Path| match frame {
            Some(f) => PathBuf::from(sequence::frame_path(&p.to_string_lossy(), f)),
            None => p.to_path_buf(),
        };
        for candidate in self.candidates(&given) {
            let path = of_frame(&candidate);
            if path.is_file() {
                return Ok(resolved(&path));
            }
        }
        Err(self.not_found(&given, &of_frame(&given).to_string_lossy()))
    }

    // Answers one request, or names why it goes to the sidecar.
    pub fn handle(&self, request: &Request) -> Outcome {
        match self.route(request) {
            Ok(response) => Outcome::Done(response),
            Err(Stop::Python(reason)) => Outcome::Python(reason),
            Err(Stop::Error(e)) => Outcome::Done(Response::error(e.status, &e.message)),
        }
    }

    fn route(&self, r: &Request) -> Routed<Response> {
        let json_body = || -> Result<Value, ApiError> {
            if r.content_type() != "application/json" {
                return Err(ApiError::new(415, "POST bodies must be application/json"));
            }
            let value: Value =
                if r.body.is_empty() { json!({}) } else { serde_json::from_slice(&r.body).map_err(|e| ApiError::bad(format!("invalid JSON: {e}")))? };
            if !value.is_object() {
                return Err(ApiError::bad("JSON body must be an object"));
            }
            Ok(value)
        };
        let ok = |value: Value| Ok(Response::json(200, &value));
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/api/health") => ok(self.health()),
            ("GET", "/api/lenses") => ok(lenses::listing(self, r.query("thumbs").filter(|t| !t.is_empty()))?),
            ("GET", "/api/lenses/thumb") => Ok(lenses::thumb(self, r.query("hash").unwrap_or(""), r.query("v").unwrap_or(""))?),
            ("POST", "/api/lenses/thumb") => ok(lenses::store_thumb(self, &json_body()?)?),
            ("GET", "/api/lenses/file") => Ok(lenses::file(self, r.query("ref").unwrap_or(""))?),
            ("GET", "/api/packs") => ok(packs::listing(self)),
            ("GET", "/api/packs/readme") => ok(packs::readme_route(self, r)?),
            ("POST", "/api/packs/install") => ok(packs::install_route(self, r)?),
            ("POST", "/api/packs/remove") => ok(packs::remove_route(self, &json_body()?)?),
            ("GET", "/api/startup") => ok(self.startup()?),
            ("GET", "/api/link/read") => ok(self.link_read(r.query("path").unwrap_or(""))?),
            ("POST", "/api/link/write") => ok(self.link_write(&json_body()?)?),
            ("GET", "/api/sequence") => ok(sequence::route(self, r.query("path").unwrap_or(""))?),
            ("POST", "/api/files/exist") => ok(self.files_exist(&json_body()?)?),
            ("GET", "/api/exr/info") => ok(footage::info_route(self, r)?),
            ("POST", "/api/exr/preview") => Ok(Response::bytes("image/png", footage::preview_route(self, r, &json_body()?)?)),
            ("POST", "/api/exr/emitters") => ok(footage::emitters_route(self, r, &json_body()?)?),
            ("POST", "/api/exr/write") => ok(footage::write_route(self, r)?),
            ("POST", "/api/depth/sample") => ok(depth::sample_route(self, &json_body()?)?),
            ("POST", "/api/depth/reading") => ok(depth::reading_route(self, &json_body()?)?),
            ("GET", "/api/link/view") => Err(Stop::Python("the viewer transform of a host link is built with OpenColorIO".into())),
            ("POST", "/api/usd/emitters" | "/api/usd/camera" | "/api/usd/inventory") => Err(Stop::Python("USD stages are read with usd-core".into())),
            ("GET", "/api/video/info" | "/api/video/frame" | "/api/video/progress") | ("POST", "/api/video/import") => {
                Err(Stop::Python("video files are read with PyAV".into()))
            }
            ("POST", "/api/reveal" | "/api/browse") => Err(Stop::Python("the sidecar opens this dialog".into())),
            (method, path) => Err(ApiError::missing(format!("no API route {method} {path}")).into()),
        }
    }

    // The answer of GET /api/health before the sidecar runs: the channel presets and the input color spaces the plate reader converts itself.
    pub fn health(&self) -> Value {
        json!({
            "ok": true,
            "python": null,
            "executable": null,
            "versions": {},
            "error": null,
            "channelPresets": channels::preset_names(),
            "colorspaces": [
                { "id": "srgb", "label": "sRGB" },
                { "id": "acescg", "label": "ACEScg" },
                { "id": "aces2065_1", "label": "ACES2065-1" },
                { "id": "linear_rec709", "label": "Linear Rec. 709" },
            ],
            "colorspaceNotes": [],
        })
    }

    fn read_json(path: &Path) -> Result<Value, ApiError> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = std::fs::read_to_string(path).map_err(|e| ApiError::bad(format!("{name}: {e}")))?;
        serde_json::from_str(&text).map_err(|e| ApiError::bad(format!("{name}: {e}")))
    }

    // The startup scene of the project folder, 404 when there is none.
    fn startup(&self) -> Result<Value, ApiError> {
        let path = self.project.join(STARTUP_SCENE);
        if !path.is_file() {
            return Err(ApiError::missing(format!("{} does not exist", shown(&path))));
        }
        Api::read_json(&path)
    }

    // Whether a path names an input on disk, files_exist in serve.py: a file, or a frame pattern of which a frame exists; a relative path is looked up as an input is.
    pub fn input_exists(&self, text: &str) -> bool {
        let text = clean_path(text);
        if text.is_empty() {
            return false;
        }
        let given = expand_user(&text);
        self.candidates(&given).iter().any(|c| {
            if c.is_file() {
                return true;
            }
            let name = c.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            matches!(sequence::split_name(&name), Some(sequence::Split { frame: None, .. })) && sequence::list_sequence(c).is_ok()
        })
    }

    // POST /api/files/exist {paths}: one boolean per path, input_exists.
    fn files_exist(&self, body: &Value) -> Result<Value, ApiError> {
        let paths = body.get("paths").and_then(Value::as_array).ok_or_else(|| ApiError::bad("paths must be an array of strings"))?;
        let exists: Vec<bool> = paths.iter().map(|p| p.as_str().is_some_and(|t| self.input_exists(t))).collect();
        Ok(json!({ "exists": exists }))
    }

    // A host link file: it must exist and end in .lensedlink.json.
    fn link_path(&self, text: &str) -> Result<PathBuf, ApiError> {
        let path = self.resolve_path(text)?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !name.ends_with(LINK_SUFFIX) {
            return Err(ApiError::bad(format!("{name} is not a link file (*{LINK_SUFFIX})")));
        }
        if !path.is_file() {
            return Err(ApiError::missing(format!("{} does not exist", shown(&path))));
        }
        Ok(path)
    }

    fn link_read(&self, text: &str) -> Result<Value, ApiError> {
        Api::read_json(&self.link_path(text)?)
    }

    // Writes the scene beside the link file, through a temporary file and a rename.
    fn link_write(&self, body: &Value) -> Result<Value, ApiError> {
        let path = self.link_path(body.get("path").and_then(Value::as_str).unwrap_or(""))?;
        let scene = body.get("scene").filter(|s| s.is_object()).ok_or_else(|| ApiError::bad("scene must be an object"))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let out = path.with_file_name(format!("{}{RETURN_SUFFIX}", &name[..name.len() - LINK_SUFFIX.len()]));
        let tmp = out.with_file_name(format!("{}.tmp", out.file_name().unwrap_or_default().to_string_lossy()));
        let text = serde_json::to_string_pretty(scene).map_err(|e| ApiError::new(500, e.to_string()))? + "\n";
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &out)).map_err(|e| ApiError::new(500, format!("{}: {e}", shown(&out))))?;
        Ok(json!({ "ok": true, "path": shown(&out) }))
    }

    // The file name of an upload from its percent encoded header, _upload_name in serve.py.
    fn upload_name(text: &str) -> Result<String, ApiError> {
        let name = percent_decode(text, false).trim().to_string();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(ApiError::bad("X-File-Name must hold a bare file name"));
        }
        if name.chars().any(|c| "<>:\"|?*".contains(c) || (c as u32) < 32) {
            return Err(ApiError::bad(format!("X-File-Name {name:?} has characters a file name cannot hold")));
        }
        if !UPLOAD_TYPES.contains(&extension(Path::new(&name)).as_str()) {
            let mut types: Vec<String> = UPLOAD_TYPES.iter().map(|t| format!(".{t}")).collect();
            types.sort();
            return Err(ApiError::bad(format!("only {} files are uploaded, got {name:?}", types.join(", "))));
        }
        Ok(name)
    }

    // Streams `length` bytes of `body` to `<project>/plates/<name>` through a `.part` file, renamed into place when complete.
    // `release` is called with the stored path of a video before the rename, to close the file where another process holds it open, since Windows refuses to replace an open file.
    pub fn upload(&self, name_header: Option<&str>, length: Option<u64>, body: &mut dyn std::io::Read, release: &dyn Fn(&Path)) -> Result<Value, ApiError> {
        let name = Api::upload_name(name_header.unwrap_or(""))?;
        let length = length.ok_or_else(|| ApiError::new(411, "Content-Length is required"))?;
        if length > UPLOAD_MAX_BYTES {
            return Err(ApiError::new(413, format!("{name} is {length} bytes; uploads are limited to {UPLOAD_MAX_BYTES} bytes")));
        }
        if length == 0 {
            return Err(ApiError::bad(format!("{name} is empty")));
        }
        let folder = self.plates_dir();
        let fail = |e: std::io::Error| ApiError::new(500, format!("{name}: {e}"));
        std::fs::create_dir_all(&folder).map_err(fail)?;
        let target = folder.join(&name);
        let partial = folder.join(format!("{name}.part"));
        let copied = (|| {
            let mut out = std::fs::File::create(&partial).map_err(fail)?;
            let copied = std::io::copy(&mut std::io::Read::take(&mut *body, length), &mut out).map_err(fail)?;
            if copied != length {
                return Err(ApiError::bad(format!("{name}: the body ended after {copied} of {length} bytes")));
            }
            drop(out);
            if VIDEO_TYPES.contains(&extension(&target).as_str()) {
                release(&resolved(&target));
            }
            std::fs::rename(&partial, &target).map_err(fail)
        })();
        if copied.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        copied?;
        Ok(json!({ "path": shown(&resolved(&target)), "name": name, "bytes": length }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_cleaned_as_serve_py_cleans_them() {
        assert_eq!(clean_path("  \"D:/a b/c.exr\" "), "D:/a b/c.exr");
        assert_eq!(clean_path("'x.exr'"), "x.exr");
        assert_eq!(clean_path("file:///D:/shots/a%20b.exr"), "D:/shots/a b.exr");
        assert_eq!(clean_path("FILE://localhost/tmp/a.exr"), "/tmp/a.exr");
        assert_eq!(clean_path("\"x"), "\"x");
    }

    #[test]
    fn queries_are_decoded() {
        let r = Request::new("GET", "/api/exr/info?path=D%3A%2Fa+b%2Fc.exr&frame=3");
        assert_eq!(r.path, "/api/exr/info");
        assert_eq!(r.query("path"), Some("D:/a b/c.exr"));
        assert_eq!(r.query("frame"), Some("3"));
        assert_eq!(percent_decode("a%2", true), "a%2");
        assert_eq!(percent_decode("100%", true), "100%");
    }

    #[test]
    fn relative_output_paths_resolve_against_the_output_root() {
        let root = std::env::temp_dir().join("lensed-root");
        let mut api = Api::new(root.clone(), None);
        assert_eq!(api.resolve_path("out/a.exr").unwrap(), absolute(&root.join("out/a.exr")));
        let user = std::env::temp_dir().join("lensed-user");
        api.output_root = user.clone();
        assert_eq!(api.resolve_path("out/a.exr").unwrap(), absolute(&user.join("out/a.exr")));
        let given = std::env::temp_dir().join("elsewhere").join("b.exr");
        assert_eq!(api.resolve_path(&given.to_string_lossy()).unwrap(), absolute(&given));
    }

    #[test]
    fn upload_names_are_bare_file_names_of_known_types() {
        assert_eq!(Api::upload_name("plate%201.exr").unwrap(), "plate 1.exr");
        assert!(Api::upload_name("../x.exr").is_err());
        assert!(Api::upload_name("x.txt").is_err());
        assert_eq!(Api::upload_name("plate.tif").unwrap(), "plate.tif");
        assert_eq!(Api::upload_name("plate.gif").unwrap(), "plate.gif");
        assert!(Api::upload_name("a:b.exr").is_err());
    }

    #[test]
    fn uploads_and_links_round_trip() {
        let dir = std::env::temp_dir().join(format!("lensed-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let api = Api::new(dir.clone(), None);
        let released = std::cell::RefCell::new(vec![]);
        let release = |path: &Path| released.borrow_mut().push(path.to_path_buf());
        let mut body: &[u8] = b"12345678";
        let stored = api.upload(Some("a.exr"), Some(8), &mut body, &release).unwrap();
        assert_eq!(stored["bytes"], 8);
        assert_eq!(std::fs::read(dir.join("project/plates/a.exr")).unwrap(), b"12345678");
        assert!(released.borrow().is_empty(), "an image is not released");
        let mut clip: &[u8] = b"1234";
        api.upload(Some("c.mp4"), Some(4), &mut clip, &release).unwrap();
        assert_eq!(released.borrow().len(), 1, "a video is released before it is replaced");
        assert!(released.borrow()[0].ends_with("c.mp4"));
        let mut nothing: &[u8] = b"";
        assert_eq!(api.upload(Some("zero.exr"), Some(0), &mut nothing, &release).unwrap_err().status, 400);
        assert!(!dir.join("project/plates/zero.exr").exists());
        let mut short: &[u8] = b"123";
        assert_eq!(api.upload(Some("b.exr"), Some(8), &mut short, &release).unwrap_err().status, 400);
        assert!(!dir.join("project/plates/b.exr.part").exists());

        let link = dir.join("Lens1.lensedlink.json");
        std::fs::write(&link, r#"{"link":{"host":"nuke"}}"#).unwrap();
        let read = api.handle(&Request::new("GET", &format!("/api/link/read?path={}", link.to_string_lossy().replace('\\', "/"))));
        let Outcome::Done(read) = read else { panic!("link/read went to the sidecar") };
        assert_eq!(read.status, 200);
        let mut write = Request::new("POST", "/api/link/write");
        write.headers.push(("content-type".into(), "application/json".into()));
        write.body = serde_json::to_vec(&json!({ "path": link.to_string_lossy(), "scene": { "a": 1 } })).unwrap();
        let Outcome::Done(written) = api.handle(&write) else { panic!("link/write went to the sidecar") };
        assert_eq!(written.status, 200);
        let text = std::fs::read_to_string(dir.join("Lens1.lensedreturn.json")).unwrap();
        assert_eq!(text, "{\n  \"a\": 1\n}\n");
        let Outcome::Done(none) = api.handle(&Request::new("GET", "/api/startup")) else { panic!() };
        assert_eq!(none.status, 404);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_exist_as_files_or_as_frames_of_a_pattern() {
        let dir = std::env::temp_dir().join(format!("lensed-api-exist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        std::fs::create_dir_all(dir.join("project/plates")).unwrap();
        for name in ["shots/a.exr", "shots/seq.0001.exr", "shots/seq.0002.exr", "project/plates/up.exr"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let api = Api::new(dir.clone(), None);
        let full = |p: &str| dir.join(p).to_string_lossy().replace('\\', "/");
        let paths = json!([
            full("shots/a.exr"),
            full("shots/b.exr"),
            full("shots/seq.%04d.exr"),
            full("shots/seq.####.exr"),
            full("shots/other.%04d.exr"),
            full("nowhere/seq.%04d.exr"),
            "shots/a.exr",
            "up.exr",
            "",
            3,
        ]);
        let mut request = Request::new("POST", "/api/files/exist");
        request.headers.push(("content-type".into(), "application/json".into()));
        request.body = serde_json::to_vec(&json!({ "paths": paths })).unwrap();
        let Outcome::Done(answer) = api.handle(&request) else { panic!("files/exist went to the sidecar") };
        assert_eq!(answer.status, 200);
        let body: Value = serde_json::from_slice(&answer.body).unwrap();
        assert_eq!(body["exists"], json!([true, false, true, true, false, false, true, true, false, false]));
        request.body = serde_json::to_vec(&json!({ "paths": "a.exr" })).unwrap();
        let Outcome::Done(bad) = api.handle(&request) else { panic!() };
        assert_eq!(bad.status, 400);
        let _ = std::fs::remove_dir_all(&dir);
        // The sample depth plate of LENSED_DEPTH_SAMPLES, when it is on this machine.
        let samples = std::env::var("LENSED_DEPTH_SAMPLES").unwrap_or_default();
        let sample = Path::new(&samples).join("attic_shot01_depth.exr");
        if !samples.is_empty() && sample.is_file() {
            assert!(api.input_exists(&sample.to_string_lossy()));
            assert!(!api.input_exists(&Path::new(&samples).join("attic_shot99_depth.exr").to_string_lossy()));
        }
    }
}
