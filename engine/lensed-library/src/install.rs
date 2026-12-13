// Verify, install, and remove of lens packs (docs/PACKS.md, Install).
// Entry names, types, and sizes are checked before any entry is read; the manifest is read next; then every file is read within its limit and checked against the manifest.
// Install writes into `packs/.staging-<token>/` while reading, and only a pack with no finding is renamed into place: the previous version moves to `packs/.old-<id>-<token>/`, the staged one to `packs/<id>/`, and the old one is deleted.
// A failure at any step deletes the staging folder and leaves the previous version installed; dot folders never list, so an install cut short by a crash is never read.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::archive::{open_archive, Archive, EntryInfo, EntryKind, EntryMethod};
use crate::manifest::{preview_key, Manifest, MANIFEST_FILE};
use crate::reference::{check_path, valid_pack_id};
use crate::{io_error, lens_hash, shown, LibraryError, MAX_ENTRIES, MAX_FILE_BYTES, MAX_PREVIEW_BYTES, MAX_RATIO, MAX_TOTAL_BYTES, RATIO_FLOOR_BYTES};

// Most findings reported for one pack.
const MAX_FINDINGS: usize = 100;
// Age after which a staging or old folder left by an install that was cut short is deleted.
const STALE_AFTER: Duration = Duration::from_secs(3600);
// File types a pack may hold, by extension.
const DATA_TYPES: [&str; 4] = ["json", "webp", "txt", "md"];

/// A pack that passed verification.
#[derive(Debug, Clone, PartialEq)]
pub struct Verified {
    pub manifest: Manifest,
    /// Lens files read.
    pub lenses: usize,
    /// Previews read.
    pub previews: usize,
}

/// The result of an install.
#[derive(Debug, Clone, PartialEq)]
pub struct InstallReport {
    pub id: String,
    pub name: String,
    pub version: String,
    pub lenses: usize,
    /// The installed pack folder, `<root>/packs/<id>`.
    pub dir: PathBuf,
    /// The version the install replaced, when one was installed.
    pub replaced: Option<String>,
}

impl InstallReport {
    /// The status line hosts show: "Installed Example Anamorphic 1.2.0 (7 lenses)".
    pub fn summary(&self) -> String {
        format!("Installed {} {} ({})", self.name, self.version, lens_count(self.lenses))
    }
}

/// The result of a remove.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoveReport {
    pub id: String,
    /// The removed pack's name and version, when its manifest could be read.
    pub name: Option<String>,
    pub version: Option<String>,
    pub dir: PathBuf,
}

/// "1 lens" or "n lenses".
pub fn lens_count(n: usize) -> String {
    if n == 1 {
        "1 lens".into()
    } else {
        format!("{n} lenses")
    }
}

// What a file of a pack is, decided from its path and the manifest.
#[derive(Debug, Clone, PartialEq)]
enum Role {
    Manifest,
    Text,
    Lens(String),
    Preview(String),
    Json,
}

struct Planned {
    index: usize,
    rel: String,
    role: Role,
    size: u64,
}

/// Checks a pack without writing anything.
pub fn verify(archive: &mut dyn Archive) -> Result<Verified, LibraryError> {
    scan(archive, &mut |_, _| Ok(()))
}

/// Opens the pack at `path` (open_archive) and installs it into `root` (install).
pub fn install_path(path: &Path, root: &Path) -> Result<InstallReport, LibraryError> {
    let mut archive = open_archive(path)?;
    install(archive.as_mut(), root)
}

/// Installs a pack into the studio or user root `root`, replacing an installed version of the same id.
pub fn install(archive: &mut dyn Archive, root: &Path) -> Result<InstallReport, LibraryError> {
    let packs = root.join("packs");
    std::fs::create_dir_all(&packs).map_err(|e| io_error(&packs, e))?;
    tidy(&packs);
    let token = token();
    let staging = packs.join(format!(".staging-{token}"));
    std::fs::create_dir(&staging).map_err(|e| io_error(&staging, e))?;
    let scanned = scan(archive, &mut |rel, bytes| write_new(&staging.join(rel), bytes));
    let verified = match scanned {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let m = &verified.manifest;
    let target = packs.join(&m.id);
    let replaced = std::fs::read_to_string(target.join(MANIFEST_FILE)).ok().and_then(|t| Manifest::from_json(&t).ok()).map(|p| p.version);
    let old = packs.join(format!(".old-{}-{token}", m.id));
    let had = std::fs::symlink_metadata(&target).is_ok();
    if had {
        if let Err(e) = std::fs::rename(&target, &old) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(io_error(&target, e));
        }
    }
    if let Err(e) = std::fs::rename(&staging, &target) {
        if had {
            let _ = std::fs::rename(&old, &target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(io_error(&target, e));
    }
    if had {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(InstallReport { id: m.id.clone(), name: m.name.clone(), version: m.version.clone(), lenses: verified.lenses, dir: target, replaced })
}

/// Removes the pack `id` from the studio or user root `root`; the user's own lenses and previews are not touched.
pub fn remove(root: &Path, id: &str) -> Result<RemoveReport, LibraryError> {
    if !valid_pack_id(id) {
        return Err(LibraryError::BadReference { reference: id.to_string(), reason: "not a pack id".into() });
    }
    let packs = root.join("packs");
    let target = packs.join(id);
    if std::fs::symlink_metadata(&target).is_err() {
        return Err(LibraryError::NotInstalled { id: id.to_string(), root: shown(root) });
    }
    let manifest = std::fs::read_to_string(target.join(MANIFEST_FILE)).ok().and_then(|t| Manifest::from_json(&t).ok());
    let gone = packs.join(format!(".removing-{id}-{}", token()));
    std::fs::rename(&target, &gone).map_err(|e| io_error(&target, e))?;
    remove_folder(&gone).map_err(|e| io_error(&gone, e))?;
    Ok(RemoveReport { id: id.to_string(), name: manifest.as_ref().map(|m| m.name.clone()), version: manifest.map(|m| m.version), dir: target })
}

// Removes a folder, or only the link when it is a symbolic link or a junction.
fn remove_folder(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path))
    } else {
        std::fs::remove_dir_all(path)
    }
}

// A name part unique to this call: the process id, the time, and a counter.
fn token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    format!("{:x}{:x}{:x}", std::process::id(), nanos, COUNTER.fetch_add(1, Ordering::Relaxed))
}

// Puts back a previous version that a crash left in an old folder with no pack in its place, and deletes staging and old folders older than STALE_AFTER.
fn tidy(packs: &Path) {
    let Ok(read) = std::fs::read_dir(packs) else { return };
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if let Some(rest) = name.strip_prefix(".old-") {
            if let Some((id, _)) = rest.rsplit_once('-') {
                let target = packs.join(id);
                if valid_pack_id(id) && std::fs::symlink_metadata(&target).is_err() && std::fs::rename(&path, &target).is_ok() {
                    continue;
                }
            }
        }
        let stale = [".staging-", ".old-", ".removing-"].iter().any(|p| name.starts_with(p))
            && e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE_AFTER);
        if stale {
            let _ = remove_folder(&path);
        }
    }
}

// Writes a new file and its folders; a file that exists is an error, so nothing already there is followed or replaced.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), LibraryError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| io_error(path, e))?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|e| io_error(path, e))
}

// What receives each file of a pack once read: its path under the top folder and its bytes.
type Sink<'a> = dyn FnMut(&str, &[u8]) -> Result<(), LibraryError> + 'a;
// The files of a pack as (entry index, path under the top folder).
type Files = Vec<(usize, String)>;

// Every check of a pack; each file that passes the entry checks is handed to `sink` with its path under the top folder once read.
fn scan(archive: &mut dyn Archive, sink: &mut Sink) -> Result<Verified, LibraryError> {
    let label = archive.label();
    let refuse = |pack: &str, findings: Vec<String>| LibraryError::Refused { pack: pack.to_string(), findings };
    let entries = archive.entries().map_err(|e| refuse(&label, vec![format!("the archive cannot be read: {e}")]))?;
    let (top, files) = check_entries(&entries).map_err(|f| refuse(&label, f))?;

    // The manifest.
    let Some(mf) = files.iter().find(|(_, rel)| rel == MANIFEST_FILE) else {
        return Err(refuse(&label, vec![format!("{top}/{MANIFEST_FILE} is missing")]));
    };
    let text = archive.read(mf.0, MAX_FILE_BYTES).map_err(|e| refuse(&label, vec![format!("{MANIFEST_FILE} cannot be read: {e}")]))?;
    let text = String::from_utf8(text).map_err(|_| refuse(&label, vec![format!("{MANIFEST_FILE} is not UTF-8 text")]))?;
    let manifest = Manifest::from_json(&text).map_err(|e| refuse(&label, vec![e]))?;
    let pack = format!("{} {}", manifest.id, manifest.version);
    let mut findings = manifest.check();
    if manifest.id != top {
        findings.push(format!("the top folder {top:?} is not the pack id {:?}", manifest.id));
    }
    if !findings.is_empty() {
        return Err(refuse(&pack, findings));
    }

    // Every file's role and limit, before anything else is read.
    let hashes: HashMap<&str, &str> = manifest.lenses.iter().map(|l| (l.sha1.as_str(), l.file.as_str())).collect();
    let mut planned = vec![];
    for (index, rel) in &files {
        let size = entries[*index].size;
        let role = match role_of(rel, &manifest, &hashes) {
            Ok(r) => r,
            Err(f) => {
                findings.push(f);
                continue;
            }
        };
        let limit = if matches!(role, Role::Preview(_)) { MAX_PREVIEW_BYTES } else { MAX_FILE_BYTES };
        if size > limit {
            findings.push(format!("{rel} is {size} bytes, more than the {limit} a pack allows"));
            continue;
        }
        planned.push(Planned { index: *index, rel: rel.clone(), role, size });
    }
    if !findings.is_empty() {
        return Err(refuse(&pack, findings));
    }

    // Read and check each file; a read that fails ends the scan.
    let (mut lenses, mut previews) = (0, 0);
    let mut seen: HashSet<String> = HashSet::new();
    for p in &planned {
        let bytes = archive.read(p.index, p.size).map_err(|e| refuse(&pack, vec![format!("{} cannot be read: {e}", p.rel)]))?;
        sink(&p.rel, &bytes)?;
        seen.insert(p.rel.clone());
        match &p.role {
            Role::Manifest => {
                if bytes != text.as_bytes() {
                    findings.push(format!("{MANIFEST_FILE} changed while the pack was read"));
                }
            }
            Role::Text => {
                if std::str::from_utf8(&bytes).is_err() {
                    findings.push(format!("{} is not UTF-8 text", p.rel));
                }
            }
            Role::Json => {
                if !serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v.is_object()) {
                    findings.push(format!("{} is not a JSON object", p.rel));
                }
            }
            Role::Preview(_) => {
                previews += 1;
                if !(bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP") {
                    findings.push(format!("{} is not a WebP file", p.rel));
                }
            }
            Role::Lens(file) => {
                lenses += 1;
                findings.extend(check_lens(file, &bytes, &manifest));
            }
        }
        if findings.len() >= MAX_FINDINGS {
            break;
        }
    }
    for l in &manifest.lenses {
        if !seen.contains(&format!("lenses/{}", l.file)) {
            findings.push(format!("lens {} is listed and not in the pack", l.file));
        }
        if let Some(p) = &l.preview {
            if !seen.contains(p) {
                findings.push(format!("preview {p} is listed and not in the pack"));
            }
        }
    }
    for (list, folder) in [(&manifest.presets, "presets"), (&manifest.scenes, "scenes")] {
        for f in list {
            if !seen.contains(&format!("{folder}/{f}")) {
                findings.push(format!("{folder}/{f} is listed and not in the pack"));
            }
        }
    }
    for f in std::iter::once(&manifest.license).chain(manifest.readme.iter()) {
        if !seen.contains(f) {
            findings.push(format!("{f} is named by the manifest and not in the pack"));
        }
    }
    findings.truncate(MAX_FINDINGS);
    if !findings.is_empty() {
        return Err(refuse(&pack, findings));
    }
    Ok(Verified { manifest, lenses, previews })
}

// The checks of entry names, kinds, types, counts, and sizes; returns the top folder and every file as (index, path under the top folder).
fn check_entries(entries: &[EntryInfo]) -> Result<(String, Files), Vec<String>> {
    if entries.len() > MAX_ENTRIES {
        return Err(vec![format!("the pack has {} entries, more than the {MAX_ENTRIES} a pack allows", entries.len())]);
    }
    let mut findings = vec![];
    let mut tops: HashSet<String> = HashSet::new();
    let mut folded: HashSet<String> = HashSet::new();
    let mut files = vec![];
    let mut total: u64 = 0;
    for (index, e) in entries.iter().enumerate() {
        let name = if e.kind == EntryKind::Dir { e.name.strip_suffix('/').unwrap_or(&e.name) } else { e.name.as_str() };
        if let Err(reason) = check_path(name, false) {
            findings.push(format!("entry {:?}: {reason}", e.name));
            continue;
        }
        match e.kind {
            EntryKind::Symlink => {
                findings.push(format!("entry {:?} is a symbolic link, which a pack may not hold", e.name));
                continue;
            }
            EntryKind::Other => {
                findings.push(format!("entry {:?} is not a file or a folder", e.name));
                continue;
            }
            _ => {}
        }
        if e.encrypted {
            findings.push(format!("entry {:?} is encrypted, which a pack may not be", e.name));
            continue;
        }
        if let EntryMethod::Other(m) = e.method {
            findings.push(format!("entry {:?} uses compression method {m}; a pack uses stored or deflate entries only", e.name));
            continue;
        }
        if !folded.insert(name.to_lowercase()) {
            findings.push(format!("entry {:?} has the name of another entry, ignoring case", e.name));
            continue;
        }
        let (top, rel) = name.split_once('/').unwrap_or((name, ""));
        tops.insert(top.to_string());
        if e.kind == EntryKind::Dir {
            continue;
        }
        if rel.is_empty() {
            findings.push(format!("entry {:?} is a file outside the pack's top folder", e.name));
            continue;
        }
        let ext = rel.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase()).unwrap_or_default();
        if !DATA_TYPES.contains(&ext.as_str()) {
            findings.push(format!("entry {:?}: only .json, .webp, .txt, and .md files may be in a pack", e.name));
            continue;
        }
        if e.size >= RATIO_FLOOR_BYTES && e.size > e.compressed.saturating_mul(MAX_RATIO) {
            findings.push(format!("entry {:?} unpacks {} bytes from {}, more than {MAX_RATIO} to 1", e.name, e.size, e.compressed));
            continue;
        }
        total = total.saturating_add(e.size);
        files.push((index, rel.to_string()));
    }
    if total > MAX_TOTAL_BYTES {
        findings.push(format!("the pack unpacks to {total} bytes, more than the {MAX_TOTAL_BYTES} a pack allows"));
    }
    if tops.len() > 1 {
        let mut list: Vec<String> = tops.iter().cloned().collect();
        list.sort();
        findings.push(format!("the pack has more than one top folder: {}", list.join(", ")));
    }
    let top = tops.into_iter().next().unwrap_or_default();
    if findings.is_empty() && !valid_pack_id(&top) {
        findings.push(format!("the top folder {top:?} is not a pack id"));
    }
    if findings.is_empty() {
        Ok((top, files))
    } else {
        findings.truncate(MAX_FINDINGS);
        Err(findings)
    }
}

// The role of a file of the pack from its path under the top folder.
fn role_of(rel: &str, m: &Manifest, hashes: &HashMap<&str, &str>) -> Result<Role, String> {
    if rel == MANIFEST_FILE {
        return Ok(Role::Manifest);
    }
    if rel == m.license || m.readme.as_deref() == Some(rel) {
        return Ok(Role::Text);
    }
    let (folder, rest) = rel.split_once('/').unwrap_or(("", rel));
    let listed = |list: &Vec<String>| list.iter().any(|f| f == rest);
    match folder {
        _ if check_path(rest, true).is_err() || (!folder.is_empty() && check_path(folder, true).is_err()) => {
            Err(format!("{rel} is not a lower case path of a to z, 0 to 9, dots, underscores, and dashes"))
        }
        "lenses" if m.lenses.iter().any(|l| l.file == rest) => Ok(Role::Lens(rest.to_string())),
        "lenses" => Err(format!("{rel} is not listed in the manifest")),
        "previews" => {
            let (version, file) = rest.split_once('/').unwrap_or(("", rest));
            let hash = file.strip_suffix(".webp").unwrap_or("");
            if m.preview_version.as_deref() != Some(version) {
                Err(format!("{rel} is not in previews/{}/", m.preview_version.as_deref().unwrap_or("<previewVersion>")))
            } else if !preview_key(hash) || !hashes.contains_key(hash) {
                Err(format!("{rel} is not named by the hash of a listed lens"))
            } else {
                Ok(Role::Preview(hash.to_string()))
            }
        }
        "presets" if listed(&m.presets) => Ok(Role::Json),
        "scenes" if listed(&m.scenes) => Ok(Role::Json),
        "presets" | "scenes" => Err(format!("{rel} is not listed in the manifest")),
        _ => Err(format!("{rel} is not a file a pack holds (the manifest, license, readme, lenses/, previews/, presets/, scenes/)")),
    }
}

// The checks of one lens file against the manifest: hash, JSON with a lens, meta.pack, schema version, and that the rig normalizes (which migrates it).
fn check_lens(file: &str, bytes: &[u8], m: &Manifest) -> Vec<String> {
    let mut out = vec![];
    let want = m.lens(file).map(|l| l.sha1.as_str()).unwrap_or("");
    let got = lens_hash(bytes);
    if got != want {
        out.push(format!("lens {file}: its hash is {got}, the manifest says {want}"));
    }
    let doc: Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(e) => {
            out.push(format!("lens {file} is not valid JSON: {e}"));
            return out;
        }
    };
    if !doc.as_object().is_some_and(|o| o.contains_key("lens")) {
        out.push(format!("lens {file} is not a rig (it holds no lens)"));
        return out;
    }
    let stamp = doc.pointer("/meta/pack/id").and_then(Value::as_str);
    if stamp != Some(m.id.as_str()) {
        out.push(format!("lens {file}: meta.pack.id is {}, not the pack id {}", stamp.map_or("missing".to_string(), |s| format!("{s:?}")), m.id));
    }
    let version = doc.get("lensed").and_then(Value::as_i64).unwrap_or(0);
    if version > m.requires.rig {
        out.push(format!("lens {file} is rig schema {version}, newer than the requires.rig {} of the manifest", m.requires.rig));
    }
    if let Err(e) = lensed_core::Rig::from_value(&doc) {
        out.push(format!("lens {file} does not load: {e}"));
    }
    out
}
