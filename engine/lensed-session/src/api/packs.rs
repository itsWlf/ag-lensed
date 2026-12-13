// The lens pack routes: the installed packs, install from zip bytes, and remove, over the lens library of lensed-library (docs/PACKS.md).
// Install and remove write only into the user folder; studio folders are written by `lensed pack install --to` alone.

use lensed_library::{install, remove, LibraryError, RootKind, ZipArchive};
use serde_json::{json, Value};

use super::{percent_decode, Api, ApiError, Request};

/// Largest pack zip POST /api/packs/install accepts, in bytes (the unpacked limit of a pack).
pub const PACK_MAX_BYTES: u64 = lensed_library::MAX_TOTAL_BYTES;

// An error of the library as an answer: 404 for a pack or lens that is not there, 500 for a file system error, 400 otherwise; a refusal lists every finding.
pub fn library_error(e: LibraryError) -> ApiError {
    let status = match &e {
        LibraryError::PackNotInstalled { .. } | LibraryError::LensNotInPack { .. } | LibraryError::LensMissing { .. } | LibraryError::NotInstalled { .. } => 404,
        LibraryError::Io { .. } => 500,
        _ => 400,
    };
    let mut message = e.to_string();
    if let LibraryError::Refused { pack, findings } = &e {
        if findings.len() > 1 {
            message = format!("lens pack {pack} refused: {}", findings.join("; "));
        }
    }
    ApiError::new(status, message)
}

// The user folder, or a 400 answer when this machine has none.
fn user_root(api: &Api) -> Result<std::path::PathBuf, ApiError> {
    api.library.roots.user.clone().ok_or_else(|| ApiError::bad("no user lens folder on this machine: APPDATA (Windows) or HOME is not set"))
}

// GET /api/packs: every installed pack (id, name, version, author, license line, lens count, folder kind and folder, shadowed, error), and the folders searched.
pub fn listing(api: &Api) -> Value {
    let packs: Vec<Value> = api.library.packs().iter().map(|p| p.to_json()).collect();
    let roots: Vec<Value> = api.library.roots.all().iter().map(|r| json!({ "kind": r.kind.name(), "path": lensed_library::shown(&r.path) })).collect();
    let user = api.library.roots.user.as_ref().map(|u| lensed_library::shown(u));
    json!({ "packs": packs, "roots": roots, "user": user })
}

// Whether a manifest's readme names a plain file at the top of its pack.
fn top_file(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

// GET /api/packs/readme?id=&root=: the readme text of an installed pack, from the folder `root` names (a `rootPath` of GET /api/packs), else from the copy in use.
pub fn readme_route(api: &Api, r: &Request) -> Result<Value, ApiError> {
    let id = r.query("id").unwrap_or("");
    let root = r.query("root").filter(|s| !s.is_empty());
    let pack = api
        .library
        .packs()
        .into_iter()
        .find(|p| p.id == id && root.map_or(!p.shadowed, |root| lensed_library::shown(&p.root.path) == root))
        .ok_or_else(|| ApiError::new(404, format!("lens pack {id} is not installed")))?;
    let no_readme = || ApiError::new(404, format!("lens pack {id} has no readme"));
    let file = pack.manifest.as_ref().and_then(|m| m.readme.clone()).filter(|f| top_file(f)).ok_or_else(no_readme)?;
    let path = pack.dir.join(&file);
    let size = std::fs::metadata(&path).map_err(|_| no_readme())?.len();
    if size > lensed_library::MAX_FILE_BYTES {
        return Err(ApiError::bad(format!("the readme of lens pack {id} is larger than {} bytes", lensed_library::MAX_FILE_BYTES)));
    }
    let bytes = std::fs::read(&path).map_err(|e| ApiError::new(500, format!("{}: {e}", lensed_library::shown(&path))))?;
    Ok(json!({ "id": pack.id, "name": pack.name(), "version": pack.version(), "file": file, "text": String::from_utf8_lossy(&bytes) }))
}

// POST /api/packs/install: the body is the bytes of a pack zip, X-File-Name its percent encoded file name; installs into the user folder.
pub fn install_route(api: &Api, r: &Request) -> Result<Value, ApiError> {
    if r.body.is_empty() {
        return Err(ApiError::bad("the body must hold the bytes of a lens pack zip"));
    }
    if r.body.len() as u64 > PACK_MAX_BYTES {
        return Err(ApiError::new(413, format!("lens pack zips are at most {PACK_MAX_BYTES} bytes")));
    }
    let label = r.header("x-file-name").map(|n| percent_decode(n, false)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "pack.zip".into());
    let root = user_root(api)?;
    let mut archive = ZipArchive::from_bytes(&label, r.body.clone()).map_err(library_error)?;
    let report = install(&mut archive, &root).map_err(library_error)?;
    Ok(json!({
        "ok": true,
        "id": report.id,
        "name": report.name,
        "version": report.version,
        "lenses": report.lenses,
        "dir": lensed_library::shown(&report.dir),
        "replaced": report.replaced,
        "summary": report.summary(),
    }))
}

// POST /api/packs/remove {id}: removes the pack from the user folder.
pub fn remove_route(api: &Api, body: &Value) -> Result<Value, ApiError> {
    let id = body.get("id").and_then(Value::as_str).ok_or_else(|| ApiError::bad("id must be a pack id"))?;
    let root = user_root(api)?;
    if let Some(p) = api.library.find_pack(id).filter(|p| p.root.kind != RootKind::User) {
        return Err(ApiError::bad(format!("lens pack {id} is installed in the studio folder {}, which the app does not change", lensed_library::shown(&p.root.path))));
    }
    let report = remove(&root, id).map_err(library_error)?;
    let named = match (&report.name, &report.version) {
        (Some(n), Some(v)) => format!("{n} {v}"),
        _ => report.id.clone(),
    };
    Ok(json!({ "ok": true, "id": report.id, "name": report.name, "version": report.version, "summary": format!("Removed {named}") }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Outcome, Response};
    use lensed_library::{Library, Roots};
    use std::path::{Path, PathBuf};

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn fixture_zip() -> Vec<u8> {
        std::fs::read(repo().join("tests/fixtures/packs/lensed-test.fixture-1.0.0.zip")).unwrap()
    }

    // An Api over the repository whose user folder is a temporary one.
    fn api(name: &str) -> (Api, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lensed-packs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut api = Api::new(repo(), Some(dir.join("project")));
        api.library = Library::new(Roots { builtin: Some(repo().join("lenses")), studio: vec![], user: Some(dir.join("user")) });
        (api, dir)
    }

    fn answer(api: &Api, r: &Request) -> (u16, Value, Vec<u8>) {
        let Outcome::Done(Response { status, body, .. }) = api.handle(r) else { panic!("{} went to the sidecar", r.path) };
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null), body)
    }

    fn post(path: &str, body: Vec<u8>, content_type: &str) -> Request {
        let mut r = Request::new("POST", path);
        r.headers.push(("content-type".into(), content_type.into()));
        r.body = body;
        r
    }

    #[test]
    fn a_pack_installs_lists_serves_and_removes() {
        let (api, dir) = api("routes");
        let (status, listed, _) = answer(&api, &Request::new("GET", "/api/packs"));
        assert_eq!(status, 200);
        assert_eq!(listed["packs"], json!([]));
        assert_eq!(listed["roots"][0]["kind"], "builtin");

        let mut r = post("/api/packs/install", fixture_zip(), "application/zip");
        r.headers.push(("x-file-name".into(), "lensed-test.fixture-1.0.0.zip".into()));
        let (status, installed, _) = answer(&api, &r);
        assert_eq!(status, 200, "{installed}");
        assert_eq!(installed["summary"], "Installed Lensed Test Fixture 1.0.0 (1 lens)");
        assert!(dir.join("user/packs/lensed-test.fixture/lensed-pack.json").is_file());

        let (_, listed, _) = answer(&api, &Request::new("GET", "/api/packs"));
        assert_eq!(listed["packs"][0]["id"], "lensed-test.fixture");
        assert_eq!(listed["packs"][0]["root"], "user");

        let (_, lenses, _) = answer(&api, &Request::new("GET", "/api/lenses?thumbs=v3"));
        let entry = lenses["lenses"].as_array().unwrap().iter().find(|e| e["pack"]["id"] == "lensed-test.fixture").unwrap().clone();
        let reference = entry["ref"].as_str().unwrap().to_string();
        assert!(reference.starts_with("pack:lensed-test.fixture/"));
        assert_eq!(entry["root"], "user");
        assert_eq!(entry["thumb"], true, "the pack ships its preview");

        let (status, _, bytes) = answer(&api, &Request::new("GET", &format!("/api/lenses/file?ref={reference}")));
        assert_eq!(status, 200);
        let rig: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(rig["meta"]["pack"]["id"], "lensed-test.fixture");

        let hash = entry["hash"].as_str().unwrap();
        let Outcome::Done(preview) = api.handle(&Request::new("GET", &format!("/api/lenses/thumb?hash={hash}&v=v3"))) else { panic!() };
        assert_eq!((preview.status, &preview.body[..4]), (200, &b"RIFF"[..]));

        let (status, readme, _) = answer(&api, &Request::new("GET", "/api/packs/readme?id=lensed-test.fixture"));
        assert_eq!(status, 200, "{readme}");
        assert_eq!((&readme["file"], &readme["version"]), (&json!("README.md"), &json!("1.0.0")));
        assert!(readme["text"].as_str().unwrap().starts_with("# Lensed Test Fixture"), "{readme}");
        let root = lensed_library::shown(&dir.join("user"));
        let (status, same, _) = answer(&api, &Request::new("GET", &format!("/api/packs/readme?id=lensed-test.fixture&root={root}")));
        assert_eq!((status, &same), (200, &readme));
        let (status, _, _) = answer(&api, &Request::new("GET", "/api/packs/readme?id=lensed-test.fixture&root=/elsewhere"));
        assert_eq!(status, 404);

        let (status, gone, _) = answer(&api, &post("/api/packs/remove", serde_json::to_vec(&json!({ "id": "lensed-test.fixture" })).unwrap(), "application/json"));
        assert_eq!(status, 200, "{gone}");
        assert_eq!(gone["summary"], "Removed Lensed Test Fixture 1.0.0");
        let (status, missing, _) = answer(&api, &Request::new("GET", &format!("/api/lenses/file?ref={reference}")));
        assert_eq!(status, 404);
        assert!(missing["error"].as_str().unwrap().contains("lens pack lensed-test.fixture is not installed"), "{missing}");
        let (status, missing, _) = answer(&api, &Request::new("GET", "/api/packs/readme?id=lensed-test.fixture"));
        assert_eq!((status, &missing["error"]), (404, &json!("lens pack lensed-test.fixture is not installed")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_zip_or_reference_is_refused_without_a_write() {
        let (api, dir) = api("refused");
        let (status, refused, _) = answer(&api, &post("/api/packs/install", b"not a zip".to_vec(), "application/octet-stream"));
        assert_eq!(status, 400);
        assert!(refused["error"].as_str().unwrap().contains("refused"), "{refused}");
        assert!(!dir.join("user/packs/lensed-test.fixture").exists());
        assert_eq!(answer(&api, &post("/api/packs/install", vec![], "application/zip")).0, 400);
        for bad in ["pack:../x/a.json", "user:/abs.json", "pack:lensed-test.fixture/..%2Fa.json", "C:/x.json"] {
            let (status, _, _) = answer(&api, &Request::new("GET", &format!("/api/lenses/file?ref={bad}")));
            assert_eq!(status, 400, "{bad}");
        }
        assert_eq!(answer(&api, &post("/api/packs/remove", br#"{"id":"no.such-pack"}"#.to_vec(), "application/json")).0, 404);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
