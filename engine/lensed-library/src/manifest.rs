// The manifest of a lens pack, `<id>/lensed-pack.json` (docs/PACKS.md): id, name, version, license, requirements, the lens files with their hashes and previews, presets, scenes, and aliases.
// A manifest is checked on its own here (check); the files it names are checked against it on install and verify (crate::install).

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::reference::{check_path, valid_pack_id};

/// The manifest format version this build reads; a pack with a newer one is refused.
pub const MANIFEST_VERSION: u64 = 1;

/// The file name of a pack's manifest.
pub const MANIFEST_FILE: &str = "lensed-pack.json";

/// The pack a lens comes from, as its `meta.pack` records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackStamp {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// What a pack requires of the build that reads it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Requires {
    /// The lowest Lensed version that reads the pack.
    #[serde(default)]
    pub lensed: String,
    /// The highest rig schema version among the pack's lenses.
    #[serde(default)]
    pub rig: i64,
}

/// One lens of a manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestLens {
    /// The path under the pack's lenses/.
    pub file: String,
    /// The display name.
    #[serde(default)]
    pub name: String,
    /// The first 16 hex digits of the SHA-1 of the file's bytes.
    pub sha1: String,
    /// The preview's path in the pack, `previews/<v>/<sha1>.webp`, when the pack ships one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// A pack manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub lensed_pack: u64,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    pub license: String,
    #[serde(default)]
    pub license_line: String,
    #[serde(default)]
    pub requires: Requires,
    #[serde(default)]
    pub readme: Option<String>,
    #[serde(default)]
    pub preview_version: Option<String>,
    pub lenses: Vec<ManifestLens>,
    #[serde(default)]
    pub presets: Vec<String>,
    #[serde(default)]
    pub scenes: Vec<String>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

impl Manifest {
    /// Reads a manifest from its JSON text; the format version is checked before the other fields, so a newer manifest reports that first.
    pub fn from_json(text: &str) -> Result<Manifest, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("{MANIFEST_FILE} is not valid JSON: {e}"))?;
        match value.get("lensedPack").and_then(Value::as_u64) {
            Some(v) if v > MANIFEST_VERSION => {
                return Err(format!("{MANIFEST_FILE} is format version {v}, newer than this build of Lensed reads (up to {MANIFEST_VERSION}); update Lensed"))
            }
            Some(0) | None => return Err(format!("{MANIFEST_FILE}: lensedPack must be a format version from 1 to {MANIFEST_VERSION}")),
            Some(_) => {}
        }
        serde_json::from_value(value).map_err(|e| format!("{MANIFEST_FILE}: {e}"))
    }

    /// The stamp a lens of this pack carries in meta.pack.
    pub fn stamp(&self) -> PackStamp {
        PackStamp { id: self.id.clone(), name: self.name.clone(), version: self.version.clone() }
    }

    /// The manifest entry of a lens file, following one alias.
    pub fn lens(&self, file: &str) -> Option<&ManifestLens> {
        let file = self.aliases.get(file).map(String::as_str).unwrap_or(file);
        self.lenses.iter().find(|l| l.file == file)
    }

    /// Every finding of the manifest's own fields, empty when it is well formed and this build reads it.
    pub fn check(&self) -> Vec<String> {
        let mut out = vec![];
        if !valid_pack_id(&self.id) {
            out.push(format!("id {:?} is not a pack id (3 to 64 of a to z, 0 to 9, dots, and dashes)", self.id));
        }
        if self.name.trim().is_empty() {
            out.push("name is empty".into());
        }
        if parse_version(&self.version).is_none() {
            out.push(format!("version {:?} is not a version of three numbers such as 1.2.0", self.version));
        }
        if !plain_name(&self.license, ".txt") {
            out.push(format!("license {:?} must name a .txt file at the top of the pack", self.license));
        }
        if let Some(r) = &self.readme {
            if !plain_name(r, ".md") {
                out.push(format!("readme {r:?} must name a .md file at the top of the pack"));
            }
        }
        match parse_version(&self.requires.lensed) {
            None => out.push(format!("requires.lensed {:?} is not a version such as 0.1.0", self.requires.lensed)),
            Some(v) if Some(v) > parse_version(lensed_core::LENSED_VERSION) => {
                out.push(format!("the pack requires Lensed {} or later; this is Lensed {}", self.requires.lensed, lensed_core::LENSED_VERSION))
            }
            Some(_) => {}
        }
        if self.requires.rig < 1 {
            out.push("requires.rig must be the highest rig schema version of the pack's lenses, 1 or more".into());
        } else if self.requires.rig > lensed_core::rig::RIG_VERSION {
            out.push(format!(
                "the pack's lenses are rig schema {}, newer than this build of Lensed reads (up to {}); update Lensed",
                self.requires.rig,
                lensed_core::rig::RIG_VERSION
            ));
        }
        if let Some(v) = &self.preview_version {
            if !preview_key(v) {
                out.push(format!("previewVersion {v:?} must be 1 to 32 lower case letters or digits"));
            }
        }
        if self.lenses.is_empty() {
            out.push("the pack lists no lenses".into());
        }
        let mut files = HashSet::new();
        for l in &self.lenses {
            if let Err(e) = check_path(&l.file, true) {
                out.push(format!("lens {:?}: {e}", l.file));
            } else if !l.file.ends_with(".json") {
                out.push(format!("lens {:?} is not a .json file", l.file));
            }
            if !files.insert(l.file.clone()) {
                out.push(format!("lens {:?} is listed twice", l.file));
            }
            if !(l.sha1.len() == 16 && l.sha1.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) {
                out.push(format!("lens {:?}: sha1 must be 16 lower case hex digits", l.file));
            }
            if let Some(p) = &l.preview {
                match &self.preview_version {
                    Some(v) if *p == format!("previews/{v}/{}.webp", l.sha1) => {}
                    Some(v) => out.push(format!("lens {:?}: preview must be previews/{v}/{}.webp", l.file, l.sha1)),
                    None => out.push(format!("lens {:?} names a preview and the manifest names no previewVersion", l.file)),
                }
            }
        }
        for (list, suffix, label) in [(&self.presets, ".lens.json", "preset"), (&self.scenes, ".lensedscene.json", "scene")] {
            for p in list {
                if let Err(e) = check_path(p, true) {
                    out.push(format!("{label} {p:?}: {e}"));
                } else if !p.ends_with(suffix) {
                    out.push(format!("{label} {p:?} is not a {suffix} file"));
                }
            }
        }
        for (from, to) in &self.aliases {
            if check_path(from, true).is_err() || check_path(to, true).is_err() {
                out.push(format!("alias {from:?} to {to:?} is not a pair of lower case lens paths"));
            } else if files.contains(from) {
                out.push(format!("alias {from:?} names a lens the pack lists"));
            } else if !files.contains(to) {
                out.push(format!("alias {from:?} points to {to:?}, which the pack does not list"));
            }
        }
        out
    }
}

/// A version of three numbers, such as 1.2.0, as a tuple that compares in version order.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let mut next = || parts.next().filter(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|c| c.is_ascii_digit())).and_then(|p| p.parse().ok());
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// Whether `text` is a preview version or hash: 1 to 32 lower case letters or digits.
pub fn preview_key(text: &str) -> bool {
    (1..=32).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
}

// A file name at the top of a pack: letters of either case, digits, dots, underscores, and dashes, with the given suffix.
fn plain_name(name: &str, suffix: &str) -> bool {
    name.len() > suffix.len()
        && name.len() <= 128
        && name.to_ascii_lowercase().ends_with(suffix)
        && !name.starts_with('.')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'_' || c == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub fn sample() -> Value {
        json!({
            "lensedPack": 1,
            "id": "example.anamorphic-a",
            "name": "Example Anamorphic",
            "version": "1.2.0",
            "author": "Example",
            "license": "LICENSE.txt",
            "licenseLine": "Licensed under the terms of LICENSE.txt.",
            "requires": { "lensed": "0.1.0", "rig": 1 },
            "readme": "README.md",
            "previewVersion": "v3",
            "lenses": [{ "file": "anamorphic-a.25mm.json", "name": "Anamorphic A 25mm", "sha1": "3f1c0e9a7b2d4c11", "preview": "previews/v3/3f1c0e9a7b2d4c11.webp" }],
            "presets": [],
            "scenes": [],
            "aliases": { "old-a.25mm.json": "anamorphic-a.25mm.json" }
        })
    }

    #[test]
    fn the_sample_manifest_reads_and_checks_clean() {
        let m = Manifest::from_json(&sample().to_string()).unwrap();
        assert_eq!(m.check(), Vec::<String>::new());
        assert_eq!(m.lens("old-a.25mm.json").unwrap().file, "anamorphic-a.25mm.json");
        assert_eq!(m.stamp(), PackStamp { id: "example.anamorphic-a".into(), name: "Example Anamorphic".into(), version: "1.2.0".into() });
    }

    #[test]
    fn a_newer_format_or_requirement_is_refused() {
        let mut v = sample();
        v["lensedPack"] = json!(2);
        assert!(Manifest::from_json(&v.to_string()).unwrap_err().contains("newer than this build"));
        let mut v = sample();
        v["requires"]["lensed"] = json!("99.0.0");
        assert!(Manifest::from_json(&v.to_string()).unwrap().check()[0].contains("requires Lensed 99.0.0"));
        let mut v = sample();
        v["requires"]["rig"] = json!(lensed_core::rig::RIG_VERSION + 1);
        assert!(Manifest::from_json(&v.to_string()).unwrap().check()[0].contains("newer than this build"));
    }

    #[test]
    fn malformed_fields_are_each_reported() {
        let mut v = sample();
        v["id"] = json!("Bad Id");
        v["version"] = json!("1.2");
        v["license"] = json!("../LICENSE.txt");
        v["lenses"][0]["sha1"] = json!("XYZ");
        v["aliases"] = json!({ "a.json": "missing.json" });
        let findings = Manifest::from_json(&v.to_string()).unwrap().check();
        assert_eq!(findings.len(), 6, "{findings:#?}");
    }

    #[test]
    fn versions_compare_in_order() {
        assert!(parse_version("0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.x.3"), None);
    }
}
