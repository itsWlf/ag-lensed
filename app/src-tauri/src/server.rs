// The shell's loopback server (docs/APP.md, Routes): the page's files and the API of serve.py, answered in Rust.
// Static files come from the repository root or the packaged resources, with caching disabled and the content types serve.py sends.
// API requests go to the routes of lensed_session::api; a request those send on (a USD stage, a video file, an OpenColorIO color space, another image format) goes to the Python sidecar, which starts with the first of them (python.rs).
// When the sidecar cannot start, a request the Rust routes can answer less completely is answered by them, and the others answer 503 with the sidecar's message.
// It binds 127.0.0.1 on a free port; every request must carry that host, and API requests a same origin Origin header when one is present, as serve.py requires.
// Files under a dot folder are not served, except the gallery previews in lenses/.thumbs.
// Each connection gets its own thread and is kept alive between requests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lensed_session::api::packs::PACK_MAX_BYTES;
use lensed_session::api::{Api, Outcome, Request, Response, UPLOAD_MAX_BYTES, percent_decode};
use serde_json::{Value, json};

use crate::python::{Python, forward};

// Bytes of a request line and its headers that a connection may send before it is closed.
const MAX_HEAD_BYTES: usize = 64 * 1024;

// The header that tells the page how many times the sidecar has started, sent with every answer that came from it.
pub const PYTHON_HEADER: &str = "X-Lensed-Python";

// Longest wait for the sidecar to close a video file before an upload replaces it.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Shell {
    pub base: PathBuf,
    pub api: Api,
    pub python: Python,
}

impl Shell {
    pub fn new(base: PathBuf, log_path: PathBuf) -> Shell {
        let folders = crate::Folders::of_repo(&base);
        Shell::with_folders(base, log_path, folders)
    }

    // The shell of an app at `base` whose project folder and output root are those of `folders`; a packaged app only reads the shared gallery previews.
    pub fn with_folders(base: PathBuf, log_path: PathBuf, folders: crate::Folders) -> Shell {
        let mut api = Api::new(base.clone(), Some(folders.project.clone()));
        api.output_root = folders.output_root.clone();
        api.shared_thumbs_read_only = folders.packaged;
        Shell { api, python: Python::with_folders(base.clone(), log_path, folders), base }
    }

    // The answer of GET /api/health: the shell's own lists, replaced by the sidecar's once it runs, and `sidecar`, its state.
    pub fn health(&self) -> Value {
        let mut health = self.api.health();
        let (status, python) = self.python.summary();
        if let Some(Value::Object(theirs)) = python {
            for key in ["python", "executable", "versions", "channelPresets", "colorspaces", "colorspaceNotes"] {
                if let Some(value) = theirs.get(key) {
                    health[key] = value.clone();
                }
            }
        }
        health["sidecar"] = json!({ "state": status.state, "message": status.message, "starts": self.python.starts() });
        health
    }

    // Has a running sidecar close its open reader of a video file, which an upload is about to replace; a sidecar that is not running holds no file.
    pub fn release_video(&self, path: &Path) {
        if let Some(port) = self.python.port() {
            let body = json!({ "path": path.to_string_lossy() }).to_string();
            let headers = [("content-type".to_string(), "application/json".to_string())];
            let _ = forward(port, "POST", "/api/video/release", &headers, body.as_bytes(), RELEASE_TIMEOUT);
        }
    }

    // Answers one API request, and says whether the answer came from the sidecar.
    pub fn answer(&self, mut request: Request, target: &str) -> (Response, bool) {
        if request.method == "GET" && request.path == "/api/health" {
            return (Response::json(200, &self.health()), false);
        }
        request.python = self.python.usable();
        let reason = match self.api.handle(&request) {
            Outcome::Done(response) => return (response, false),
            Outcome::Python(reason) => reason,
        };
        match self.python.ask(&reason, &request.method, target, &request.headers, &request.body) {
            Ok(answer) => (Response { status: answer.status, content_type: answer.content_type, body: answer.body }, true),
            Err(message) => {
                request.python = false;
                match self.api.handle(&request) {
                    Outcome::Done(response) => (response, false),
                    Outcome::Python(_) => (Response::error(503, &message), false),
                }
            }
        }
    }
}

// Starts the server on a thread of its own and returns its port.
pub fn start(shell: Arc<Shell>) -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::Builder::new().name("lensed-server".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let shell = shell.clone();
            let _ = std::thread::Builder::new().name("lensed-connection".into()).spawn(move || serve(stream, &shell, port));
        }
    })?;
    Ok(port)
}

// The content type of a file by its extension, extensions_map of serve.py over the defaults of Python's http.server.
fn content_type(path: &Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "wgsl" | "md" | "txt" | "usda" => "text/plain; charset=utf-8",
        "exr" => "image/x-exr",
        "hdr" => "image/vnd.radiance",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "ico" => "image/vnd.microsoft.icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        "xml" => "text/xml",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}

// Dot folders the page reads files from, as path segments from the repository root, STATIC_DOT_FOLDERS in serve.py.
const STATIC_DOT_FOLDERS: &[&[&str]] = &[&["lenses", ".thumbs"]];

// Whether every segment that starts with a dot opens one of STATIC_DOT_FOLDERS.
fn dot_segments_allowed(segments: &[String]) -> bool {
    segments.iter().enumerate().all(|(i, segment)| {
        !segment.starts_with('.') || STATIC_DOT_FOLDERS.iter().any(|folder| folder.len() == i + 1 && folder.iter().zip(segments).all(|(a, b)| a == b))
    })
}

// The file a URL path names under `base`: `..` and `.` components are dropped, and a folder gives its index.html.
// A path through a folder or file whose name starts with a dot is not served, outside STATIC_DOT_FOLDERS, by its URL path or by the file it resolves to.
fn static_file(base: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path, false);
    let mut path = base.to_path_buf();
    let mut segments = vec![];
    for part in Path::new(decoded.trim_start_matches('/')).components() {
        if let Component::Normal(name) = part {
            path.push(name);
            segments.push(name.to_string_lossy().into_owned());
        }
    }
    if !dot_segments_allowed(&segments) {
        return None;
    }
    if path.is_dir() {
        path.push("index.html");
    }
    if !path.is_file() {
        return None;
    }
    // A file reached through a linked folder resolves outside the base, and only its URL path is checked.
    if let (Ok(real), Ok(real_base)) = (std::fs::canonicalize(&path), std::fs::canonicalize(base))
        && let Ok(relative) = real.strip_prefix(&real_base)
    {
        let resolved: Vec<String> = relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if !dot_segments_allowed(&resolved) {
            return None;
        }
    }
    Some(path)
}

// Whether a request is addressed to this server by its loopback name, the Host check of serve.py.
fn host_allowed(head: &Head, port: u16) -> bool {
    let host = head.header("host").unwrap_or("");
    [format!("127.0.0.1:{port}"), format!("localhost:{port}"), "127.0.0.1".to_string(), "localhost".to_string()].iter().any(|h| h == host)
}

struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

// Reads a request line and its headers, or None when the connection closed or sent too much.
fn read_head(reader: &mut BufReader<TcpStream>) -> Option<Head> {
    let mut line = String::new();
    let mut size = reader.read_line(&mut line).ok().filter(|n| *n > 0)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = vec![];
    loop {
        let mut h = String::new();
        size += reader.read_line(&mut h).ok().filter(|n| *n > 0)?;
        if h == "\r\n" || h == "\n" {
            break;
        }
        if size > MAX_HEAD_BYTES {
            return None;
        }
        if let Some((name, value)) = h.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    Some(Head { method, target, headers })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

// Writes one answer; `starts` adds the sidecar header, and a HEAD request gets the headers alone.
fn respond(out: &mut TcpStream, response: &Response, starts: Option<u64>, head_only: bool) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store, no-cache, must-revalidate, max-age=0\r\nPragma: no-cache\r\nExpires: 0\r\nConnection: keep-alive\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len()
    );
    if let Some(starts) = starts {
        head.push_str(&format!("{PYTHON_HEADER}: {starts}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    if !head_only {
        out.write_all(&response.body)?;
    }
    out.flush()
}

// Refuses an API request that is not addressed to this server from its own page, _check_origin in serve.py.
fn check_origin(head: &Head, port: u16) -> Result<(), Response> {
    if !host_allowed(head, port) {
        return Err(Response::error(403, "API requests must be addressed to 127.0.0.1 or localhost"));
    }
    match head.header("origin") {
        Some(origin) if origin != format!("http://127.0.0.1:{port}") && origin != format!("http://localhost:{port}") => {
            Err(Response::error(403, &format!("cross origin API request from {origin} refused")))
        }
        _ => Ok(()),
    }
}

// Answers the requests of one connection until it closes.
fn serve(stream: TcpStream, shell: &Shell, port: u16) {
    let _ = stream.set_nodelay(true);
    let Ok(mut out) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    while let Some(head) = read_head(&mut reader) {
        let length = head.header("content-length").map(|v| v.parse::<u64>().ok());
        let route = head.target.split('?').next().unwrap_or("").to_string();
        let head_only = head.method == "HEAD";
        let mut starts = None;
        let mut close = false;
        let response = if !route.starts_with("/api/") && !host_allowed(&head, port) {
            close = true;
            Response::error(403, "requests must be addressed to 127.0.0.1 or localhost")
        } else if !route.starts_with("/api/") {
            match (head.method.as_str(), static_file(&shell.base, &route)) {
                ("GET" | "HEAD", Some(path)) => match std::fs::read(&path) {
                    Ok(body) => Response::bytes(content_type(&path), body),
                    Err(_) => Response::error(404, "File not found"),
                },
                ("GET" | "HEAD", None) => Response::error(404, "File not found"),
                _ => Response::error(404, &format!("no API route {} {route}", head.method)),
            }
        } else if let Err(refused) = check_origin(&head, port) {
            close = true;
            refused
        } else if head.method == "POST" && route == "/api/upload" {
            // The body is streamed to the plates folder; an upload that is refused leaves its body unread, so the connection closes.
            let stored = shell.api.upload(head.header("x-file-name"), length.flatten(), &mut reader, &|path| shell.release_video(path));
            close = stored.is_err();
            match stored {
                Ok(value) => Response::json(200, &value),
                Err(e) => Response::error(e.status, &e.message),
            }
        } else {
            // A lens pack zip is read whole, so its body is held to the pack limit before it is read.
            let limit = if route == "/api/packs/install" { PACK_MAX_BYTES } else { UPLOAD_MAX_BYTES };
            match length.unwrap_or(Some(0)) {
                Some(size) if size <= limit => {
                    let mut body = vec![0u8; size as usize];
                    if reader.read_exact(&mut body).is_err() {
                        return;
                    }
                    let mut request = Request::new(&head.method, &head.target);
                    request.headers = head.headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.clone())).collect();
                    request.body = body;
                    let (response, from_python) = shell.answer(request, &head.target);
                    if from_python {
                        starts = Some(shell.python.starts());
                    }
                    response
                }
                _ => {
                    close = true;
                    Response::error(413, "the request body is too large")
                }
            }
        };
        // A request outside the API with a body is not read further.
        if !route.starts_with("/api/") && length.flatten().unwrap_or(0) > 0 {
            close = true;
        }
        if respond(&mut out, &response, starts, head_only).is_err() || close {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A repository root with a page, a lens, and a folder to drop `..` out of.
    fn fixture(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lensed-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root/lenses")).unwrap();
        std::fs::create_dir_all(dir.join("root/host/web")).unwrap();
        std::fs::write(dir.join("root/index.html"), "<!doctype html>page").unwrap();
        std::fs::write(dir.join("root/host/web/a b.js"), "export {};").unwrap();
        std::fs::write(dir.join("root/lenses/one.json"), r#"{"name":"One","meta":{"source":"test"}}"#).unwrap();
        std::fs::create_dir_all(dir.join("root/.git")).unwrap();
        std::fs::write(dir.join("root/.git/HEAD"), "ref: refs/heads/main").unwrap();
        std::fs::write(dir.join("root/.gitignore"), "target").unwrap();
        std::fs::create_dir_all(dir.join("root/lenses/.thumbs/v1")).unwrap();
        std::fs::write(dir.join("root/lenses/.thumbs/v1/seen.webp"), "RIFF").unwrap();
        std::fs::write(dir.join("secret.txt"), "outside").unwrap();
        dir
    }

    // One request on a new connection: (status, headers in lower case, body).
    fn get(port: u16, request: &str) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut raw = vec![];
        stream.read_to_end(&mut raw).unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_lowercase();
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, head, raw[split + 4..].to_vec())
    }

    #[test]
    fn the_page_and_the_routes_answer_without_python() {
        let dir = fixture("routes");
        let shell = Arc::new(Shell::new(dir.join("root"), dir.join("sidecar.log")));
        let port = start(shell.clone()).unwrap();
        let host = format!("Host: 127.0.0.1:{port}\r\n");

        let (status, head, body) = get(port, &format!("GET / HTTP/1.1\r\n{host}\r\n"));
        assert_eq!((status, body.as_slice()), (200, &b"<!doctype html>page"[..]));
        assert!(head.contains("content-type: text/html") && head.contains("cache-control: no-store"));
        let (status, head, body) = get(port, &format!("GET /host/web/a%20b.js?v=1 HTTP/1.1\r\n{host}\r\n"));
        assert_eq!((status, body.as_slice()), (200, &b"export {};"[..]));
        assert!(head.contains("content-type: text/javascript"));
        assert_eq!(get(port, &format!("GET /../secret.txt HTTP/1.1\r\n{host}\r\n")).0, 404);
        assert_eq!(get(port, &format!("GET /%2e%2e/secret.txt HTTP/1.1\r\n{host}\r\n")).0, 404);
        assert_eq!(get(port, &format!("GET /missing.js HTTP/1.1\r\n{host}\r\n")).0, 404);
        let (status, head, body) = get(port, &format!("HEAD /index.html HTTP/1.1\r\n{host}\r\n"));
        assert!(status == 200 && body.is_empty() && head.contains("content-length: 19"));

        // A page whose name was rebound to the loopback address is refused the files, and dot folders are not served.
        assert_eq!(get(port, "GET /index.html HTTP/1.1\r\nHost: attacker.test\r\n\r\n").0, 403);
        assert_eq!(get(port, &format!("HEAD /index.html HTTP/1.1\r\nHost: attacker.test:{port}\r\n\r\n")).0, 403);
        assert_eq!(get(port, &format!("GET /index.html HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")).0, 200);
        for path in ["/.git/HEAD", "/.gitignore", "/%2egit/HEAD", "/lenses/../.git/HEAD", "/lenses/.thumbs/../../.git/HEAD"] {
            assert_eq!(get(port, &format!("GET {path} HTTP/1.1\r\n{host}\r\n")).0, 404, "{path}");
        }
        let (status, _, body) = get(port, &format!("GET /lenses/.thumbs/v1/seen.webp HTTP/1.1\r\n{host}\r\n"));
        assert_eq!((status, body.as_slice()), (200, &b"RIFF"[..]));

        let (status, _, body) = get(port, &format!("GET /api/health HTTP/1.1\r\n{host}\r\n"));
        let health: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, 200);
        assert_eq!(health["ok"], true);
        assert_eq!(health["sidecar"]["state"], "idle");
        let (status, head, body) = get(port, &format!("GET /api/lenses HTTP/1.1\r\n{host}\r\n"));
        let listing: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, 200);
        assert_eq!(listing["lenses"][0]["title"], "One");
        assert!(!head.contains("x-lensed-python"));

        // Two requests on one connection, the second a POST with a body.
        let thumb = r#"{"hash":"abc","v":"v1","webp":"UklGRhAAAABXRUJQVlA4IAAAAAAAAAAA"}"#;
        let (status, _, body) = get(
            port,
            &format!(
                "GET /api/startup HTTP/1.1\r\n{host}\r\nPOST /api/lenses/thumb HTTP/1.1\r\n{host}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{thumb}",
                thumb.len()
            ),
        );
        assert_eq!(status, 404);
        assert!(String::from_utf8_lossy(&body).contains("HTTP/1.1 200 OK"));
        // No lens file has the hash, so the preview is kept in the project folder.
        assert!(dir.join("root/project/lens-thumbs/v1/abc.webp").is_file());
        assert!(!dir.join("root/lenses/.thumbs/v1/abc.webp").exists());

        let (status, _, body) = get(port, &format!("POST /api/upload HTTP/1.1\r\n{host}X-File-Name: plate%201.exr\r\nContent-Length: 5\r\n\r\nhello"));
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        assert_eq!(std::fs::read(dir.join("root/project/plates/plate 1.exr")).unwrap(), b"hello");
        assert_eq!(get(port, &format!("POST /api/upload HTTP/1.1\r\n{host}X-File-Name: notes.txt\r\nContent-Length: 5\r\n\r\nhello")).0, 400);

        assert_eq!(get(port, "GET /api/health HTTP/1.1\r\nHost: attacker.test\r\n\r\n").0, 403);
        assert_eq!(get(port, &format!("GET /api/health HTTP/1.1\r\n{host}Origin: http://example.com\r\n\r\n")).0, 403);
        assert_eq!(get(port, &format!("GET /api/health HTTP/1.1\r\n{host}Origin: http://127.0.0.1:{port}\r\n\r\n")).0, 200);
        assert_eq!(get(port, &format!("GET /api/nope HTTP/1.1\r\n{host}\r\n")).0, 404);

        // Nothing above needed the sidecar.
        assert_eq!(shell.python.starts(), 0);
        assert!(shell.python.port().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn json_request(target: &str, body: Value) -> Request {
        let mut request = Request::new("POST", target);
        request.headers.push(("content-type".into(), "application/json".into()));
        request.body = serde_json::to_vec(&body).unwrap();
        request
    }

    // An EXR plate is described, previewed, extracted from, and written with the sidecar never started.
    #[test]
    fn an_exr_plate_is_read_and_written_without_python() {
        let dir = fixture("plate");
        let shell = Shell::new(dir.join("root"), dir.join("sidecar.log"));
        let (width, height) = (32usize, 24usize);
        let mut values = vec![0.05f32; width * height * 3];
        for y in 8..12 {
            for x in 10..15 {
                values[(y * width + x) * 3..][..3].copy_from_slice(&[6.0, 5.0, 4.0]);
            }
        }
        let plate = dir.join("plate.0001.exr");
        let names = ["R", "G", "B"].map(String::from);
        lensed_session::exr_out::write_channels(&plate, width, height, &names, &values, &[]).unwrap();
        let path = plate.to_string_lossy().replace('\\', "/");
        let body = |response: &Response| serde_json::from_slice::<Value>(&response.body).unwrap();

        let (found, _) = shell.answer(Request::new("GET", &format!("/api/sequence?path={path}")), "");
        assert_eq!((found.status, &body(&found)["frames"]), (200, &json!([1])));
        let (info, _) = shell.answer(Request::new("GET", &format!("/api/exr/info?path={path}")), "");
        assert_eq!(info.status, 200, "{}", String::from_utf8_lossy(&info.body));
        assert_eq!(body(&info)["channels"], json!(["R", "G", "B"]));
        let (preview, _) = shell.answer(json_request("/api/exr/preview", json!({ "path": path, "maxSize": 16 })), "");
        assert_eq!(preview.status, 200);
        assert!(preview.body.starts_with(b"\x89PNG"));
        let rig = json!({
            "lensed": 1,
            "lens": { "surfaces": [
                { "type": "sphere", "radius": 40.0, "thickness": 4.0, "glass": { "n": 1.6, "v": 50.0 }, "semiDiameter": 12.0 },
                { "type": "sphere", "radius": -120.0, "thickness": 3.0, "glass": "air", "semiDiameter": 12.0 },
                { "type": "stop", "radius": 0.0, "thickness": 40.0, "glass": "air", "semiDiameter": 8.0 },
            ] },
            "sensor": { "width": 36.0, "height": 24.0, "cols": width, "rows": height },
            "sources": { "mode": "luminance", "threshold": 1.0, "minPixels": 2 },
        });
        let (emitters, _) = shell.answer(json_request("/api/exr/emitters", json!({ "path": path, "rig": rig })), "");
        assert_eq!(emitters.status, 200, "{}", String::from_utf8_lossy(&emitters.body));
        let list = body(&emitters)["emitters"].clone();
        assert_eq!(list.as_array().map(Vec::len), Some(1));
        assert_eq!(list[0]["pixelCount"], 20);

        let out = dir.join("out/copy.exr");
        let mut write = Request::new("POST", &format!("/api/exr/write?path={}", out.to_string_lossy().replace('\\', "/")));
        write.headers = vec![("x-width".into(), width.to_string()), ("x-height".into(), height.to_string()), ("x-channels".into(), "R,G,B".into())];
        write.body = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let (written, _) = shell.answer(write, "");
        assert_eq!(written.status, 200, "{}", String::from_utf8_lossy(&written.body));
        assert!(out.is_file());

        assert_eq!(shell.python.starts(), 0);
        assert!(shell.python.port().is_none());
        assert_eq!(shell.health()["sidecar"]["state"], "idle");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The first request that needs a Python library starts the sidecar, and the later ones use the same process.
    // It runs serve.py of this checkout with the interpreter of host/py/.venv, and is skipped when that is absent.
    #[test]
    fn python_starts_with_the_first_sidecar_route() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").canonicalize().unwrap();
        if !crate::venv_python(&base).is_file() {
            eprintln!("skipped: no interpreter at {}", crate::venv_python(&base).display());
            return;
        }
        let dir = fixture("ondemand");
        let stage = dir.join("stage.usda");
        std::fs::write(&stage, "#usda 1.0\n(\n    metersPerUnit = 0.01\n    upAxis = \"Y\"\n)\ndef Camera \"cam\"\n{\n}\ndef SphereLight \"key\"\n{\n    float inputs:intensity = 10\n}\n").unwrap();
        let shell = Shell::new(base, dir.join("sidecar.log"));
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = seen.clone();
        shell.python.on_status(move |s| sink.lock().unwrap().push((s.state, s.message.clone())));

        let (lenses, from_python) = shell.answer(Request::new("GET", "/api/lenses"), "/api/lenses");
        assert_eq!((lenses.status, from_python), (200, false));
        assert!(shell.python.port().is_none() && seen.lock().unwrap().is_empty());

        let request = json_request("/api/usd/inventory", json!({ "path": stage.to_string_lossy() }));
        let (inventory, from_python) = shell.answer(request.clone(), "/api/usd/inventory");
        assert!(from_python);
        assert_eq!(inventory.status, 200, "{}", String::from_utf8_lossy(&inventory.body));
        let listed: Value = serde_json::from_slice(&inventory.body).unwrap();
        assert_eq!(listed["cameras"].as_array().map(Vec::len), Some(1));
        let port = shell.python.port().expect("the sidecar runs");
        assert_eq!(shell.python.starts(), 1);
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), ["starting", "running"]);
            assert_eq!(seen[0].1, "Starting Python: USD stages are read with usd-core");
        }
        let health = shell.health();
        assert_eq!(health["sidecar"]["state"], "running");
        assert!(health["versions"]["OpenImageIO"].is_string());
        assert!(health["colorspaces"].as_array().is_some_and(|l| l.len() > 4));

        let (again, from_python) = shell.answer(request, "/api/usd/inventory");
        assert!(from_python && again.status == 200);
        assert_eq!((shell.python.starts(), shell.python.port()), (1, Some(port)));
        shell.python.stop();
        assert!(shell.python.port().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sidecar_route_without_python_answers_503_with_one_message() {
        let dir = fixture("nopython");
        // The interpreter is named, and is not a program, so the start fails at once.
        let python = crate::venv_python(&dir.join("root"));
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, b"").unwrap();
        let shell = Shell::new(dir.join("root"), dir.join("sidecar.log"));
        let mut request = Request::new("POST", "/api/usd/inventory");
        request.headers.push(("content-type".into(), "application/json".into()));
        request.body = b"{}".to_vec();
        let (response, from_python) = shell.answer(request.clone(), "/api/usd/inventory");
        assert_eq!((response.status, from_python), (503, false));
        let message: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(message["error"].as_str().unwrap().starts_with("Python "), "{message}");
        assert_eq!(shell.health()["sidecar"]["state"], "failed");
        // The routes that need no library still answer.
        let (response, _) = shell.answer(Request::new("GET", "/api/lenses"), "/api/lenses");
        assert_eq!(response.status, 200);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
