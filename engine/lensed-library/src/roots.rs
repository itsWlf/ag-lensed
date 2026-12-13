// The folders lenses are read from, in search order: the built in `lenses/` of a host, each studio folder of LENSED_LENS_PATH, then the per user folder.
// Studio and user roots share one layout: `packs/<id>/` per installed pack, and in the user root `lenses/` ("My lenses") and `thumbs/<v>/` (previews rendered on this machine).
// The user root is Windows %APPDATA%\Lensed, macOS ~/Library/Application Support/Lensed, Linux $XDG_DATA_HOME/lensed (default ~/.local/share/lensed); a variable that is not set skips it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The environment variable that lists the studio lens folders, separated by `;` on Windows and `:` elsewhere.
pub const LENS_PATH_VAR: &str = "LENSED_LENS_PATH";

/// The operating system whose folder rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    /// The system this build runs on; every system that is not Windows or macOS takes the Linux rules.
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// The kind of a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootKind {
    Builtin,
    Studio,
    User,
}

impl RootKind {
    /// The kind's name in listings: "builtin", "studio", or "user".
    pub fn name(self) -> &'static str {
        match self {
            RootKind::Builtin => "builtin",
            RootKind::Studio => "studio",
            RootKind::User => "user",
        }
    }
}

/// One root: its kind and its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub kind: RootKind,
    pub path: PathBuf,
}

impl Root {
    /// The folder of the packs of a studio or user root.
    pub fn packs_dir(&self) -> PathBuf {
        self.path.join("packs")
    }
}

/// The roots of one host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    /// The `lenses/` folder the host ships, when it has one.
    pub builtin: Option<PathBuf>,
    /// The folders of LENSED_LENS_PATH, in order.
    pub studio: Vec<PathBuf>,
    /// The per user folder, when the environment names one.
    pub user: Option<PathBuf>,
}

impl Roots {
    /// The roots of this process: `builtin` as given, the studio folders of LENSED_LENS_PATH, and the user folder of this system.
    pub fn from_env(builtin: Option<PathBuf>) -> Roots {
        Roots::from_vars(builtin, &|k| std::env::var_os(k), Os::current())
    }

    /// The roots that `get`, a lookup of environment variables, names on `os`.
    pub fn from_vars(builtin: Option<PathBuf>, get: &dyn Fn(&str) -> Option<OsString>, os: Os) -> Roots {
        let studio = get(LENS_PATH_VAR).map(|v| split_lens_path(&v, os)).unwrap_or_default();
        Roots { builtin, studio, user: user_root(os, get) }
    }

    /// The roots that hold packs, in search order: the studio folders, then the user folder.
    pub fn pack_roots(&self) -> Vec<Root> {
        let mut out: Vec<Root> = self.studio.iter().map(|p| Root { kind: RootKind::Studio, path: p.clone() }).collect();
        if let Some(u) = &self.user {
            out.push(Root { kind: RootKind::User, path: u.clone() });
        }
        out
    }

    /// Every root in search order.
    pub fn all(&self) -> Vec<Root> {
        let mut out: Vec<Root> = self.builtin.iter().map(|p| Root { kind: RootKind::Builtin, path: p.clone() }).collect();
        out.extend(self.pack_roots());
        out
    }

    /// The user's own lenses ("My lenses"), `<user>/lenses`.
    pub fn user_lenses(&self) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join("lenses"))
    }

    /// The previews rendered on this machine, `<user>/thumbs`.
    pub fn user_thumbs(&self) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join("thumbs"))
    }
}

/// The folders of a LENSED_LENS_PATH value: separated by `;` on Windows and `:` elsewhere, empty entries skipped.
pub fn split_lens_path(value: &OsStr, os: Os) -> Vec<PathBuf> {
    let sep = if os == Os::Windows { ';' } else { ':' };
    value.to_string_lossy().split(sep).map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

/// The per user folder of `os` from the environment `get` reads, or None when the variables it needs are not set.
pub fn user_root(os: Os, get: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match os {
        Os::Windows => var("APPDATA").map(|a| a.join("Lensed")),
        Os::MacOs => var("HOME").map(|h| h.join("Library").join("Application Support").join("Lensed")),
        Os::Linux => var("XDG_DATA_HOME")
            .filter(|p| p.is_absolute() || p.starts_with("/"))
            .or_else(|| var("HOME").map(|h| h.join(".local").join("share")))
            .map(|d| d.join("lensed")),
    }
}

/// Whether `path` lies inside `root`, both made canonical; false when either does not exist.
pub(crate) fn inside(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(p), Ok(r)) => p.starts_with(r),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs.iter().map(|(k, v)| (k.to_string(), OsString::from(v))).collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn the_user_folder_follows_each_system() {
        let e = env(&[("APPDATA", r"C:\Profiles\me\AppData\Roaming"), ("HOME", "/home/me/u"), ("XDG_DATA_HOME", "/data/a")]);
        assert_eq!(user_root(Os::Windows, &e), Some(PathBuf::from(r"C:\Profiles\me\AppData\Roaming").join("Lensed")));
        assert_eq!(user_root(Os::MacOs, &e), Some(PathBuf::from("/home/me/u/Library/Application Support/Lensed")));
        assert_eq!(user_root(Os::Linux, &e), Some(PathBuf::from("/data/a/lensed")));
        let home_only = env(&[("HOME", "/home/me/u")]);
        assert_eq!(user_root(Os::Linux, &home_only), Some(PathBuf::from("/home/me/u/.local/share/lensed")));
        // A relative XDG_DATA_HOME is ignored, as the XDG Base Directory Specification says.
        let relative = env(&[("HOME", "/home/me/u"), ("XDG_DATA_HOME", "data")]);
        assert_eq!(user_root(Os::Linux, &relative), Some(PathBuf::from("/home/me/u/.local/share/lensed")));
    }

    #[test]
    fn a_farm_node_without_a_profile_has_no_user_folder() {
        let none = env(&[]);
        for os in [Os::Windows, Os::MacOs, Os::Linux] {
            assert_eq!(user_root(os, &none), None);
        }
        assert_eq!(user_root(Os::Windows, &env(&[("APPDATA", "")])), None);
        let roots = Roots::from_vars(None, &env(&[(LENS_PATH_VAR, "//server/lenses")]), Os::Windows);
        assert_eq!(roots.pack_roots(), vec![Root { kind: RootKind::Studio, path: PathBuf::from("//server/lenses") }]);
    }

    #[test]
    fn the_lens_path_splits_by_system() {
        let v = OsString::from("/a/b:/c;d: :/e");
        assert_eq!(split_lens_path(&v, Os::Linux), vec![PathBuf::from("/a/b"), PathBuf::from("/c;d"), PathBuf::from("/e")]);
        let w = OsString::from(r"S:\lenses;;\\server\share\lensed ;");
        assert_eq!(split_lens_path(&w, Os::Windows), vec![PathBuf::from(r"S:\lenses"), PathBuf::from(r"\\server\share\lensed")]);
    }

    #[test]
    fn studio_roots_come_before_the_user_root() {
        let e = env(&[(LENS_PATH_VAR, "/s1:/s2"), ("HOME", "/home/me/u")]);
        let roots = Roots::from_vars(Some(PathBuf::from("/app/lenses")), &e, Os::Linux);
        let kinds: Vec<(RootKind, PathBuf)> = roots.all().into_iter().map(|r| (r.kind, r.path)).collect();
        assert_eq!(
            kinds,
            vec![
                (RootKind::Builtin, PathBuf::from("/app/lenses")),
                (RootKind::Studio, PathBuf::from("/s1")),
                (RootKind::Studio, PathBuf::from("/s2")),
                (RootKind::User, PathBuf::from("/home/me/u/.local/share/lensed")),
            ]
        );
        assert_eq!(roots.user_lenses(), Some(PathBuf::from("/home/me/u/.local/share/lensed/lenses")));
    }
}
