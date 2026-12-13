// The archives a pack is read from, behind one trait so install and verify read a folder, a zip, or memory the same way.
// An archive lists its entries with their kind and sizes, then reads one entry at a time, never more bytes than the caller allows.
// FolderArchive reads an extracted pack folder, ZipArchive a zip file or zip bytes, and MemoryArchive holds entries in memory.

use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use crate::manifest::MANIFEST_FILE;
use crate::{io_error, shown, LibraryError};

/// The kind of an archive entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EntryKind {
    #[default]
    File,
    Dir,
    Symlink,
    /// Anything else an archive format can hold: a device, a hard link, or an entry the reader does not know.
    Other,
}

/// How an entry's data is stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EntryMethod {
    /// Stored as is: every folder entry and a stored zip entry.
    #[default]
    Stored,
    /// Deflate (RFC 1951).
    Deflated,
    /// Any other zip compression method, by its number.
    Other(u16),
}

/// One entry of an archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryInfo {
    /// The entry's name as the archive stores it, folders separated by `/`.
    pub name: String,
    pub kind: EntryKind,
    /// The unpacked size the archive states, in bytes.
    pub size: u64,
    /// The packed size the archive states, in bytes; equal to `size` for an archive that does not compress.
    pub compressed: u64,
    /// How the entry's data is stored.
    pub method: EntryMethod,
    /// Whether the entry is encrypted.
    pub encrypted: bool,
}

/// A source of pack entries.
pub trait Archive {
    /// A name for messages: the file or folder the archive was opened from.
    fn label(&self) -> String;
    /// Every entry, in the archive's order.
    fn entries(&mut self) -> Result<Vec<EntryInfo>, String>;
    /// The bytes of entry `index` of `entries`; fails when the entry holds more than `limit` bytes.
    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, String>;
}

/// Opens the archive at `path`: a `.zip` file, a pack folder, or a folder holding exactly one pack folder.
pub fn open_archive(path: &Path) -> Result<Box<dyn Archive>, LibraryError> {
    let meta = std::fs::metadata(path).map_err(|e| io_error(path, e))?;
    if meta.is_dir() {
        return Ok(Box::new(FolderArchive::open(path)?));
    }
    if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
        return Ok(Box::new(ZipArchive::open(path)?));
    }
    Err(LibraryError::Io { path: shown(path), message: "a lens pack is a .zip file or an extracted pack folder".into() })
}

/// A pack folder on disk, read as an archive whose top folder is the folder's own name.
/// Symbolic links and junctions inside it are listed as such, never followed.
pub struct FolderArchive {
    dir: PathBuf,
    top: String,
    files: Vec<(EntryInfo, PathBuf)>,
}

impl FolderArchive {
    /// The pack folder `dir` (it holds lensed-pack.json), or the one pack folder inside `dir`.
    pub fn open(dir: &Path) -> Result<FolderArchive, LibraryError> {
        let pack = if dir.join(MANIFEST_FILE).is_file() {
            dir.to_path_buf()
        } else {
            let inner: Vec<PathBuf> = std::fs::read_dir(dir)
                .map_err(|e| io_error(dir, e))?
                .flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| e.path())
                .collect();
            match &inner[..] {
                [one] if one.join(MANIFEST_FILE).is_file() => one.clone(),
                _ => return Err(LibraryError::Io { path: shown(dir), message: format!("holds no {MANIFEST_FILE}, and not one pack folder that does") }),
            }
        };
        let top = pack.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut files = vec![];
        walk(&pack, &top, &mut files);
        files.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        Ok(FolderArchive { dir: pack, top, files })
    }

    /// The pack folder read.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The name of the pack folder, the archive's top folder.
    pub fn top(&self) -> &str {
        &self.top
    }
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(EntryInfo, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        let name = format!("{prefix}/{}", e.file_name().to_string_lossy());
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let t = meta.file_type();
        let kind = if t.is_symlink() {
            EntryKind::Symlink
        } else if t.is_dir() {
            EntryKind::Dir
        } else if t.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let size = if kind == EntryKind::File { meta.len() } else { 0 };
        let dir_name = if kind == EntryKind::Dir { format!("{name}/") } else { name.clone() };
        out.push((EntryInfo { name: dir_name, kind, size, compressed: size, ..Default::default() }, path.clone()));
        if kind == EntryKind::Dir {
            walk(&path, &name, out);
        }
    }
}

impl Archive for FolderArchive {
    fn label(&self) -> String {
        shown(&self.dir)
    }

    fn entries(&mut self) -> Result<Vec<EntryInfo>, String> {
        Ok(self.files.iter().map(|(e, _)| e.clone()).collect())
    }

    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, String> {
        let (entry, path) = self.files.get(index).ok_or("no such entry")?;
        if entry.kind != EntryKind::File {
            return Err(format!("{} is not a file", entry.name));
        }
        // The file is checked again at open, so a link swapped in after listing is not followed.
        let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", entry.name))?;
        if !meta.file_type().is_file() {
            return Err(format!("{} is no longer a plain file", entry.name));
        }
        read_limited(std::fs::File::open(path).map_err(|e| format!("{}: {e}", entry.name))?, limit).map_err(|e| format!("{}: {e}", entry.name))
    }
}

/// Reads at most `limit` bytes from `reader`, failing when it holds more.
pub fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    reader.take(limit.saturating_add(1)).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err(format!("holds more than {limit} bytes"));
    }
    Ok(out)
}

/// Entries held in memory, for tests and for a host that has unpacked an archive itself.
/// An entry's bytes may be absent, which makes its read fail, as an archive cut short does.
#[derive(Default)]
pub struct MemoryArchive {
    pub label: String,
    pub entries: Vec<(EntryInfo, Option<Vec<u8>>)>,
}

impl MemoryArchive {
    pub fn new(label: &str) -> MemoryArchive {
        MemoryArchive { label: label.to_string(), entries: vec![] }
    }

    /// Adds a file entry, its packed size equal to its size.
    pub fn file(mut self, name: &str, bytes: impl Into<Vec<u8>>) -> MemoryArchive {
        let bytes = bytes.into();
        let size = bytes.len() as u64;
        self.entries.push((EntryInfo { name: name.into(), kind: EntryKind::File, size, compressed: size, ..Default::default() }, Some(bytes)));
        self
    }

    /// Adds an entry as given.
    pub fn entry(mut self, info: EntryInfo, bytes: Option<Vec<u8>>) -> MemoryArchive {
        self.entries.push((info, bytes));
        self
    }
}

impl Archive for MemoryArchive {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn entries(&mut self) -> Result<Vec<EntryInfo>, String> {
        Ok(self.entries.iter().map(|(e, _)| e.clone()).collect())
    }

    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, String> {
        let (entry, bytes) = self.entries.get(index).ok_or("no such entry")?;
        let bytes = bytes.as_ref().ok_or_else(|| format!("{}: the archive ends before this entry's data", entry.name))?;
        read_limited(&bytes[..], limit).map_err(|e| format!("{}: {e}", entry.name))
    }
}

// The file type bits of a unix mode, and the types a pack may hold.
const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;

/// A zip file or zip bytes (the `zip` crate, stored and deflate entries).
/// Entries are listed from the central directory as the archive states them: name, kind from the unix mode where the zip records one, sizes, method, and encryption; reads decompress one entry under the caller's limit.
pub struct ZipArchive<R: Read + Seek> {
    label: String,
    zip: zip::ZipArchive<R>,
}

impl ZipArchive<std::fs::File> {
    /// Opens a zip file; a file that is not a readable zip is refused.
    pub fn open(path: &Path) -> Result<ZipArchive<std::fs::File>, LibraryError> {
        let file = std::fs::File::open(path).map_err(|e| io_error(path, e))?;
        ZipArchive::new(&shown(path), file)
    }
}

impl ZipArchive<Cursor<Vec<u8>>> {
    /// Reads zip bytes, as a host receives an upload; `label` names them in messages.
    pub fn from_bytes(label: &str, bytes: Vec<u8>) -> Result<ZipArchive<Cursor<Vec<u8>>>, LibraryError> {
        ZipArchive::new(label, Cursor::new(bytes))
    }
}

impl<R: Read + Seek> ZipArchive<R> {
    fn new(label: &str, reader: R) -> Result<ZipArchive<R>, LibraryError> {
        let zip = zip::ZipArchive::new(reader)
            .map_err(|e| LibraryError::Refused { pack: label.to_string(), findings: vec![format!("not a readable zip file: {e}")] })?;
        Ok(ZipArchive { label: label.to_string(), zip })
    }
}

impl<R: Read + Seek> Archive for ZipArchive<R> {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn entries(&mut self) -> Result<Vec<EntryInfo>, String> {
        let mut out = Vec::with_capacity(self.zip.len());
        for i in 0..self.zip.len() {
            let f = self.zip.by_index_raw(i).map_err(|e| format!("entry {i}: {e}"))?;
            // A name that is not UTF-8 is kept with replacement characters, which the name checks refuse.
            let name = String::from_utf8_lossy(f.name_raw()).into_owned();
            let utf8 = std::str::from_utf8(f.name_raw()).is_ok();
            let mode = f.unix_mode().map(|m| m & S_IFMT).filter(|m| *m != 0);
            let kind = match mode {
                Some(S_IFLNK) => EntryKind::Symlink,
                Some(S_IFDIR) => EntryKind::Dir,
                Some(S_IFREG) if !name.ends_with('/') => EntryKind::File,
                Some(_) => EntryKind::Other,
                None if name.ends_with('/') => EntryKind::Dir,
                None => EntryKind::File,
            };
            let method = match f.compression() {
                zip::CompressionMethod::Stored => EntryMethod::Stored,
                zip::CompressionMethod::Deflated => EntryMethod::Deflated,
                #[allow(deprecated)]
                other => EntryMethod::Other(other.to_u16()),
            };
            let kind = if utf8 { kind } else { EntryKind::Other };
            out.push(EntryInfo { name, kind, size: f.size(), compressed: f.compressed_size(), method, encrypted: f.encrypted() });
        }
        Ok(out)
    }

    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, String> {
        let f = self.zip.by_index(index).map_err(|e| format!("entry {index}: {e}"))?;
        let name = String::from_utf8_lossy(f.name_raw()).into_owned();
        read_limited(f, limit).map_err(|e| format!("{name}: {e}"))
    }
}
