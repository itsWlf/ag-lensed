// The lens library of one host: its roots, the installed packs, reference resolution, and the listings.
// The first root that holds a pack id wins; a later root with the same id lists the pack as shadowed.
// The menu and gallery listings cover the pack and user lenses, which a host lists after its built in ones; `lenses` covers every root, the built in one included.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::install::lens_count;
use crate::manifest::{preview_key, Manifest, PackStamp, MANIFEST_FILE};
use crate::reference::{valid_pack_id, LensRef};
use crate::roots::{inside, Root, RootKind, Roots};
use crate::{lens_hash, shown, LibraryError};

/// The group name of the user's own lenses in listings.
pub const MY_LENSES: &str = "My lenses";

/// A pack folder found in a root.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledPack {
    pub id: String,
    pub root: Root,
    /// `<root>/packs/<id>`.
    pub dir: PathBuf,
    /// The manifest, when it reads.
    pub manifest: Option<Manifest>,
    /// Why the pack cannot be used: an unreadable manifest, a manifest whose id is not the folder's name, or a requirement this build does not meet.
    pub error: Option<String>,
    /// True when an earlier root holds the same id, which is the one used.
    pub shadowed: bool,
}

impl InstalledPack {
    fn read(id: &str, root: &Root) -> InstalledPack {
        let dir = root.packs_dir().join(id);
        let (manifest, error) = match std::fs::read_to_string(dir.join(MANIFEST_FILE)) {
            Err(e) => (None, Some(format!("{MANIFEST_FILE} cannot be read: {e}"))),
            Ok(text) => match Manifest::from_json(&text) {
                Err(e) => (None, Some(e)),
                Ok(m) => {
                    let error =
                        if m.id != id { Some(format!("the manifest id {:?} is not the folder name {id:?}", m.id)) } else { m.check().into_iter().next() };
                    (Some(m), error)
                }
            },
        };
        InstalledPack { id: id.to_string(), root: root.clone(), dir, manifest, error, shadowed: false }
    }

    /// The pack's display name, or its id when the manifest does not read.
    pub fn name(&self) -> &str {
        self.manifest.as_ref().map_or(&self.id, |m| &m.name)
    }

    /// The pack's version, or an empty string when the manifest does not read.
    pub fn version(&self) -> &str {
        self.manifest.as_ref().map_or("", |m| &m.version)
    }

    /// Whether the pack's lenses can be listed and resolved.
    pub fn usable(&self) -> bool {
        self.error.is_none() && !self.shadowed && self.manifest.is_some()
    }

    /// The pack as the pack lists of hosts show it: id, name, version, author, license line, root kind and folder, lens count, and shadowed and error when they apply.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        o.insert("name".into(), json!(self.name()));
        o.insert("version".into(), json!(self.version()));
        if let Some(m) = &self.manifest {
            o.insert("author".into(), json!(m.author));
            o.insert("licenseLine".into(), json!(m.license_line));
            o.insert("lenses".into(), json!(m.lenses.len()));
        }
        o.insert("root".into(), json!(self.root.kind.name()));
        o.insert("rootPath".into(), json!(shown(&self.root.path)));
        o.insert("dir".into(), json!(shown(&self.dir)));
        if self.shadowed {
            o.insert("shadowed".into(), json!(true));
        }
        if let Some(e) = &self.error {
            o.insert("error".into(), json!(e));
        }
        Value::Object(o)
    }
}

/// A resolved reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The reference in its canonical form, an alias replaced by the file it names.
    pub reference: String,
    /// The lens file, inside a known root.
    pub path: PathBuf,
    pub root: Root,
    /// The pack of a pack lens.
    pub pack: Option<PackStamp>,
}

/// One lens of the library.
#[derive(Debug, Clone, PartialEq)]
pub struct LensEntry {
    pub reference: String,
    pub path: PathBuf,
    pub root: Root,
    /// The rig's name, or the file name without .json.
    pub title: String,
    /// The rig's meta object, or an empty object.
    pub meta: Value,
    /// The lens hash: from the manifest for a pack lens, from the bytes otherwise.
    pub hash: String,
    pub bytes: u64,
    pub pack: Option<PackStamp>,
    /// Why the file does not read as a rig.
    pub error: Option<String>,
}

/// One entry of the menu listing of OpenFX, After Effects, and Nuke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub reference: String,
    /// "<group>  |  <name>", the group being the pack name or "My lenses", brackets, braces, and backslashes removed, and the file name added when two labels would be the same.
    pub label: String,
    /// The lens file, with forward slashes.
    pub path: String,
}

/// The lens library of one host.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub roots: Roots,
}

impl Library {
    pub fn new(roots: Roots) -> Library {
        Library { roots }
    }

    /// The library of this process (Roots::from_env).
    pub fn from_env(builtin: Option<PathBuf>) -> Library {
        Library::new(Roots::from_env(builtin))
    }

    /// Every pack folder of every studio and user root, in search order and by id within a root; a later copy of an id is marked shadowed.
    pub fn packs(&self) -> Vec<InstalledPack> {
        let mut out = vec![];
        let mut seen: HashSet<String> = HashSet::new();
        for root in self.roots.pack_roots() {
            let Ok(read) = std::fs::read_dir(root.packs_dir()) else { continue };
            let mut ids: Vec<String> =
                read.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
            ids.sort();
            for id in ids {
                let mut p = InstalledPack::read(&id, &root);
                if !valid_pack_id(&id) {
                    p.error = Some(format!("the folder name {id:?} is not a pack id"));
                }
                p.shadowed = !seen.insert(id.clone());
                out.push(p);
            }
        }
        out
    }

    /// The pack of an id that resolution uses: the copy in the first root that holds the id.
    pub fn find_pack(&self, id: &str) -> Option<InstalledPack> {
        if !valid_pack_id(id) {
            return None;
        }
        self.roots.pack_roots().iter().find(|r| r.packs_dir().join(id).is_dir()).map(|r| InstalledPack::read(id, r))
    }

    /// The file a reference names, inside a known root; a pack reference whose pack is in no root is LibraryError::PackNotInstalled, never another lens.
    pub fn resolve(&self, reference: &str) -> Result<Resolved, LibraryError> {
        match LensRef::parse(reference)? {
            LensRef::Builtin(rel) => {
                let root = self.roots.builtin.clone().ok_or(LibraryError::NoRoot { root: "built in" })?;
                let path = root.join(&rel);
                if !(path.is_file() && inside(&path, &root)) {
                    return Err(LibraryError::LensMissing { reference: rel });
                }
                Ok(Resolved { reference: rel, path, root: Root { kind: RootKind::Builtin, path: root }, pack: None })
            }
            LensRef::User(rel) => {
                let user = self.roots.user.clone().ok_or(LibraryError::NoRoot { root: "user" })?;
                let lenses = user.join("lenses");
                let path = lenses.join(&rel);
                if !(path.is_file() && inside(&path, &lenses)) {
                    return Err(LibraryError::LensMissing { reference: format!("user:{rel}") });
                }
                Ok(Resolved { reference: format!("user:{rel}"), path, root: Root { kind: RootKind::User, path: user }, pack: None })
            }
            LensRef::Pack { id, file } => {
                let pack = self.find_pack(&id).ok_or_else(|| LibraryError::PackNotInstalled { id: id.clone(), file: file.clone() })?;
                if let Some(e) = &pack.error {
                    return Err(LibraryError::Refused { pack: format!("{id} in {}", shown(&pack.dir)), findings: vec![e.clone()] });
                }
                let m = pack.manifest.as_ref().ok_or_else(|| LibraryError::PackNotInstalled { id: id.clone(), file: file.clone() })?;
                let missing = || LibraryError::LensNotInPack { id: id.clone(), version: m.version.clone(), file: file.clone() };
                let entry = m.lens(&file).ok_or_else(missing)?;
                let lenses = pack.dir.join("lenses");
                let path = lenses.join(&entry.file);
                if !(path.is_file() && inside(&path, &lenses)) {
                    return Err(missing());
                }
                Ok(Resolved { reference: format!("pack:{id}/{}", entry.file), path, root: pack.root.clone(), pack: Some(m.stamp()) })
            }
        }
    }

    /// Every lens of every root: the built in rigs (JSON files with a lens, dot names skipped), the lenses of each usable pack, and the user's own lenses.
    pub fn lenses(&self) -> Vec<LensEntry> {
        let mut out = vec![];
        if let Some(b) = &self.roots.builtin {
            let root = Root { kind: RootKind::Builtin, path: b.clone() };
            for (rel, path) in json_files(b) {
                if let Some(e) = loose_entry(rel.clone(), &path, &root, true) {
                    out.push(e);
                }
            }
        }
        out.extend(self.added_lenses());
        out
    }

    // The lenses of the usable packs, then the user's own lenses.
    fn added_lenses(&self) -> Vec<LensEntry> {
        let mut out = vec![];
        for p in self.packs().into_iter().filter(InstalledPack::usable) {
            let m = p.manifest.as_ref().unwrap();
            let stamp = m.stamp();
            for l in &m.lenses {
                let path = p.dir.join("lenses").join(&l.file);
                let reference = format!("pack:{}/{}", m.id, l.file);
                let bytes = std::fs::metadata(&path).map(|x| x.len()).unwrap_or(0);
                let (title, meta, error) = match std::fs::read(&path) {
                    Ok(b) => rig_meta(&b, &l.file),
                    Err(e) => (String::new(), json!({}), Some(e.to_string())),
                };
                let title = if l.name.is_empty() { title } else { l.name.clone() };
                out.push(LensEntry { reference, path, root: p.root.clone(), title, meta, hash: l.sha1.clone(), bytes, pack: Some(stamp.clone()), error });
            }
        }
        if let (Some(user), Some(dir)) = (&self.roots.user, self.roots.user_lenses()) {
            let root = Root { kind: RootKind::User, path: user.clone() };
            for (rel, path) in json_files(&dir) {
                if let Some(e) = loose_entry(format!("user:{rel}"), &path, &root, false) {
                    out.push(e);
                }
            }
        }
        out
    }

    /// The menu listing of the pack and user lenses: each usable pack by name, then "My lenses"; within a group by focal length (meta.tags.focalMm, else meta.nominalEflMm), then name.
    pub fn menu(&self) -> Vec<MenuEntry> {
        let mut rows: Vec<(u8, String, f64, String, String, String)> = self
            .added_lenses()
            .into_iter()
            .filter(|e| e.error.is_none())
            .map(|e| {
                let (rank, group) = match &e.pack {
                    Some(p) => (0, p.name.clone()),
                    None => (1, MY_LENSES.to_string()),
                };
                (rank, group, focal(&e.meta), e.title, e.reference, shown(&e.path))
            })
            .collect();
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                .then(a.2.total_cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
                .then_with(|| a.4.cmp(&b.4))
        });
        let clean = |s: String| -> String { s.chars().filter(|c| !matches!(c, '[' | ']' | '{' | '}' | '\\')).collect() };
        let labels: Vec<String> = rows.iter().map(|r| clean(format!("{}  |  {}", r.1, r.3))).collect();
        let mut out = vec![];
        for (k, r) in rows.into_iter().enumerate() {
            let twice = labels.iter().filter(|l| **l == labels[k]).count() > 1;
            let file = r.4.rsplit(['/', ':']).next().unwrap_or("").to_string();
            let label = if twice { clean(format!("{} ({file})", labels[k])) } else { labels[k].clone() };
            out.push(MenuEntry { reference: r.4, label, path: r.5 });
        }
        out
    }

    /// The gallery listing of the pack and user lenses, the entry shape of GET /api/lenses plus `ref`, `root`, `rootPath`, and `pack`; with `preview_version`, `thumb` says whether a preview is stored.
    /// `name` is the reference and `path` the absolute file path, which a host serves by reference only.
    pub fn gallery(&self, preview_version: Option<&str>) -> Vec<Value> {
        self.added_lenses()
            .into_iter()
            .map(|e| {
                let mut o = Map::new();
                o.insert("name".into(), json!(e.reference));
                o.insert("ref".into(), json!(e.reference));
                o.insert("path".into(), json!(shown(&e.path)));
                o.insert("kind".into(), json!("rig"));
                o.insert("bytes".into(), json!(e.bytes));
                o.insert("hash".into(), json!(e.hash));
                o.insert("title".into(), json!(e.title));
                o.insert("meta".into(), e.meta.clone());
                o.insert("root".into(), json!(e.root.kind.name()));
                o.insert("rootPath".into(), json!(shown(&e.root.path)));
                if let Some(p) = &e.pack {
                    o.insert("pack".into(), json!(p));
                }
                if let Some(err) = &e.error {
                    o.insert("error".into(), json!(err));
                }
                if let Some(v) = preview_version {
                    o.insert("thumb".into(), json!(self.preview(&e.hash, v).is_some()));
                }
                Value::Object(o)
            })
            .collect()
    }

    /// The stored preview of a lens hash at a preview version: the one a usable pack ships, else the one rendered on this machine in the user root.
    pub fn preview(&self, hash: &str, version: &str) -> Option<PathBuf> {
        if !preview_key(hash) || !preview_key(version) {
            return None;
        }
        let file = format!("{hash}.webp");
        for p in self.packs().into_iter().filter(InstalledPack::usable) {
            let m = p.manifest.as_ref().unwrap();
            if m.preview_version.as_deref() == Some(version) && m.lenses.iter().any(|l| l.sha1 == hash && l.preview.is_some()) {
                let path = p.dir.join("previews").join(version).join(&file);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
        self.preview_store(hash, version).filter(|p| p.is_file())
    }

    /// Where a preview rendered on this machine is stored, `<user>/thumbs/<v>/<hash>.webp`; None without a user root or for a malformed hash or version.
    pub fn preview_store(&self, hash: &str, version: &str) -> Option<PathBuf> {
        if !preview_key(hash) || !preview_key(version) {
            return None;
        }
        self.roots.user_thumbs().map(|t| t.join(version).join(format!("{hash}.webp")))
    }

    /// One line per installed pack for a command line: id, version, name, lens count, root kind, folder, and shadowed or error.
    pub fn pack_lines(&self) -> Vec<String> {
        self.packs()
            .iter()
            .map(|p| {
                let count = p.manifest.as_ref().map(|m| lens_count(m.lenses.len())).unwrap_or_default();
                let mut line = format!("{}  {}  {}  {}  {}  {}", p.id, p.version(), p.name(), count, p.root.kind.name(), shown(&p.dir));
                if p.shadowed {
                    line.push_str("  (shadowed by an earlier root)");
                }
                if let Some(e) = &p.error {
                    line.push_str(&format!("  (cannot be used: {e})"));
                }
                line
            })
            .collect()
    }
}

// The focal length a menu sorts by: meta.tags.focalMm, else meta.nominalEflMm, else 0.
fn focal(meta: &Value) -> f64 {
    meta.pointer("/tags/focalMm").and_then(Value::as_f64).filter(|f| *f != 0.0).or_else(|| meta.get("nominalEflMm").and_then(Value::as_f64)).unwrap_or(0.0)
}

// The title, meta, and error of a rig file's bytes.
fn rig_meta(bytes: &[u8], rel: &str) -> (String, Value, Option<String>) {
    let stem = rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".json").to_string();
    match serde_json::from_slice::<Value>(bytes) {
        Err(e) => (stem, json!({}), Some(format!("not valid JSON: {e}"))),
        Ok(doc) if !doc.as_object().is_some_and(|o| o.contains_key("lens")) => (stem, json!({}), Some("not a rig (it holds no lens)".into())),
        Ok(doc) => {
            let meta = doc.get("meta").filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({}));
            let title = doc.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(String::from).unwrap_or(stem);
            (title, meta, None)
        }
    }
}

// The entry of a built in or user lens file; with `rigs_only`, a file that is not a rig gives none.
fn loose_entry(reference: String, path: &Path, root: &Root, rigs_only: bool) -> Option<LensEntry> {
    let bytes = std::fs::read(path).ok()?;
    let (title, meta, error) = rig_meta(&bytes, &reference);
    if rigs_only && error.is_some() {
        return None;
    }
    Some(LensEntry {
        reference,
        path: path.to_path_buf(),
        root: root.clone(),
        title,
        meta,
        hash: lens_hash(&bytes),
        bytes: bytes.len() as u64,
        pack: None,
        error,
    })
}

// Every .json file under `dir` with its path from `dir`, dot names skipped, in path order.
fn json_files(dir: &Path) -> Vec<(String, PathBuf)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(read) = std::fs::read_dir(dir) else { return };
        for e in read.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let path = e.path();
            if path.is_dir() {
                walk(&path, &rel, out);
            } else if path.is_file() && name.to_ascii_lowercase().ends_with(".json") {
                out.push((rel, path));
            }
        }
    }
    let mut out = vec![];
    walk(dir, "", &mut out);
    out.sort();
    out
}
