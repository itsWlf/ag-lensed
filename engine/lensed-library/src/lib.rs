//! The lens library of Lensed: the folders lenses are read from, lens references, lens packs, and their install, verify, and remove (docs/PACKS.md).
//! Roots are searched in order: the built in `lenses/` of a host, each folder of `LENSED_LENS_PATH`, then the per user folder.
//! A reference names a lens independently of the machine: a path under the built in `lenses/`, `pack:<id>/<file>`, or `user:<file>`.
//! Nothing here reads a root it was not given: `Roots::from_env` reads the environment, and every other constructor takes the folders.

pub mod archive;
pub mod install;
pub mod library;
pub mod manifest;
pub mod reference;
pub mod roots;

pub use archive::{open_archive, Archive, EntryInfo, EntryKind, EntryMethod, FolderArchive, MemoryArchive, ZipArchive};
pub use install::{install, install_path, remove, verify, InstallReport, RemoveReport, Verified};
pub use library::{InstalledPack, LensEntry, Library, MenuEntry, Resolved};
pub use manifest::{Manifest, ManifestLens, PackStamp, MANIFEST_VERSION};
pub use reference::{is_reference, LensRef};
pub use roots::{Os, Root, RootKind, Roots, LENS_PATH_VAR};

/// Largest number of entries in a pack.
pub const MAX_ENTRIES: usize = 2000;
/// Largest lens file, preset, scene, manifest, license, or readme in a pack, in bytes.
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// Largest preview in a pack, in bytes of WebP (THUMB_MAX_BYTES of lensed-session).
pub const MAX_PREVIEW_BYTES: u64 = 1024 * 1024;
/// Largest unpacked size of a pack, in bytes.
pub const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
/// Largest ratio of an entry's unpacked size to its packed size.
pub const MAX_RATIO: u64 = 100;
/// Entries smaller than this many unpacked bytes are not held to MAX_RATIO.
pub const RATIO_FLOOR_BYTES: u64 = 64 * 1024;

/// An error of the lens library, with a message for the user.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryError {
    /// A reference that does not parse: the reference and the reason.
    BadReference { reference: String, reason: String },
    /// A pack reference whose pack is in no root.
    PackNotInstalled { id: String, file: String },
    /// A pack reference whose pack is installed without that lens.
    LensNotInPack { id: String, version: String, file: String },
    /// A user or built in reference whose file is missing.
    LensMissing { reference: String },
    /// A reference to a root this host has not got: the root's name.
    NoRoot { root: &'static str },
    /// A pack that fails verification: the pack's name or file, and every finding.
    Refused { pack: String, findings: Vec<String> },
    /// A remove of a pack the root does not hold.
    NotInstalled { id: String, root: String },
    /// A file system error: the path and the message.
    Io { path: String, message: String },
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LibraryError::BadReference { reference, reason } => write!(f, "lens reference {reference:?}: {reason}"),
            LibraryError::PackNotInstalled { id, file } => {
                write!(f, "lens pack {id} is not installed (lens {file}). Install it, or add its folder to {LENS_PATH_VAR}.")
            }
            LibraryError::LensNotInPack { id, version, file } => {
                write!(f, "lens pack {id} {version} has no lens {file}. Install the version of the pack that has it.")
            }
            LibraryError::LensMissing { reference } => write!(f, "lens {reference} is not in the lens library"),
            LibraryError::NoRoot { root } => write!(f, "no {root} lens folder on this machine"),
            LibraryError::Refused { pack, findings } => {
                write!(f, "lens pack {pack} refused: {}", findings.first().map(String::as_str).unwrap_or("no reason given"))?;
                if findings.len() > 1 {
                    write!(f, " (and {} more)", findings.len() - 1)?;
                }
                Ok(())
            }
            LibraryError::NotInstalled { id, root } => write!(f, "lens pack {id} is not installed in {root}"),
            LibraryError::Io { path, message } => write!(f, "{path}: {message}"),
        }
    }
}

impl std::error::Error for LibraryError {}

pub(crate) fn io_error(path: &std::path::Path, e: std::io::Error) -> LibraryError {
    LibraryError::Io { path: shown(path), message: e.to_string() }
}

/// A path as hosts are handed it: forward slashes, so a network path reads `//server/share/...`.
pub fn shown(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    // A verbatim prefix (\\?\) of a canonical Windows path is dropped.
    match text.strip_prefix("//?/UNC/") {
        Some(rest) => format!("//{rest}"),
        None => text.strip_prefix("//?/").map(String::from).unwrap_or(text),
    }
}

/// SHA-1 of a byte string (FIPS 180-4), as lower case hex.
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

/// The hash a lens file is known by: the first 16 hex digits of the SHA-1 of its bytes, the name of its gallery preview.
pub fn lens_hash(data: &[u8]) -> String {
    sha1_hex(data)[..16].to_string()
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
        assert_eq!(lens_hash(b"abc"), "a9993e364706816a");
    }

    #[test]
    fn shown_paths_use_forward_slashes() {
        assert_eq!(shown(std::path::Path::new(r"C:\a\b.json")), "C:/a/b.json");
        assert_eq!(shown(std::path::Path::new(r"\\?\C:\a")), "C:/a");
        assert_eq!(shown(std::path::Path::new(r"\\?\UNC\server\share\x")), "//server/share/x");
        assert_eq!(shown(std::path::Path::new(r"\\server\share\x")), "//server/share/x");
    }

    #[test]
    fn the_missing_pack_message_names_the_pack_and_the_lens() {
        let e = LibraryError::PackNotInstalled { id: "example.anamorphic-a".into(), file: "anamorphic-a.50mm.json".into() };
        assert_eq!(
            e.to_string(),
            "lens pack example.anamorphic-a is not installed (lens anamorphic-a.50mm.json). Install it, or add its folder to LENSED_LENS_PATH."
        );
    }
}
