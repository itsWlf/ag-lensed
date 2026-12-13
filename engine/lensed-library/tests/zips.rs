// Lens packs read from zip files and zip bytes (ZipArchive): the zip of the fixture pack as the pack build tool writes it installs and verifies, and hand built hostile zips are refused before anything is installed.
// The hostile zips are written here byte by byte, so each states exactly what the test needs: a name, a unix mode, a size, a method, or an encryption flag.

use std::io::Write;
use std::path::PathBuf;

use lensed_library::{install, install_path, verify, Library, LibraryError, Roots, ZipArchive};

const ID: &str = "lensed-test.fixture";
const LENS: &str = "tessar-1902.50mm.json";

fn packs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/packs")
}

fn temp(name: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lensed-library-zip-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// CRC-32 (ISO 3309), as a zip records it.
fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

// One entry of a hand built zip.
#[derive(Clone)]
struct Raw {
    name: String,
    data: Vec<u8>,
    deflate: bool,
    // The method number written in place of the real one.
    method: Option<u16>,
    // The unpacked size written in place of the real one.
    stated: Option<u32>,
    // A unix mode written in the external attributes, with "made by" set to unix.
    mode: Option<u32>,
    encrypted: bool,
}

fn raw(name: &str, data: &[u8]) -> Raw {
    Raw { name: name.into(), data: data.to_vec(), deflate: true, method: None, stated: None, mode: None, encrypted: false }
}

// A zip of `entries`: local headers, data, central directory, and end record.
fn zip_bytes(entries: &[Raw]) -> Vec<u8> {
    let (mut out, mut central) = (vec![], vec![]);
    for e in entries {
        let packed = if e.deflate {
            let mut z = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::best());
            z.write_all(&e.data).unwrap();
            z.finish().unwrap()
        } else {
            e.data.clone()
        };
        let method = e.method.unwrap_or(if e.deflate { 8 } else { 0 });
        let flags: u16 = 0x0800 | u16::from(e.encrypted);
        let size = e.stated.unwrap_or(e.data.len() as u32);
        let crc = crc32(&e.data);
        let offset = out.len() as u32;
        let name = e.name.as_bytes();
        let mut local = vec![];
        local.extend(0x0403_4b50u32.to_le_bytes());
        local.extend(20u16.to_le_bytes());
        local.extend(flags.to_le_bytes());
        local.extend(method.to_le_bytes());
        local.extend([0, 0, 0x21, 0]);
        local.extend(crc.to_le_bytes());
        local.extend((packed.len() as u32).to_le_bytes());
        local.extend(size.to_le_bytes());
        local.extend((name.len() as u16).to_le_bytes());
        local.extend(0u16.to_le_bytes());
        out.extend(&local);
        out.extend(name);
        out.extend(&packed);
        let made_by: u16 = if e.mode.is_some() { (3 << 8) | 20 } else { 20 };
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(made_by.to_le_bytes());
        central.extend(local[4..30].iter());
        central.extend([0u8; 6]);
        central.extend((e.mode.unwrap_or(0) << 16).to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(name);
    }
    let cd_offset = out.len() as u32;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

// The fixture pack's files as zip entries under the pack's top folder.
fn fixture_entries() -> Vec<Raw> {
    let dir = packs_dir().join(ID);
    ["lensed-pack.json", "LICENSE.txt", "README.md", &format!("lenses/{LENS}")]
        .iter()
        .map(|rel| raw(&format!("{ID}/{rel}"), &std::fs::read(dir.join(rel)).unwrap()))
        .collect()
}

fn findings(entries: &[Raw]) -> Vec<String> {
    match verify(&mut ZipArchive::from_bytes("test.zip", zip_bytes(entries)).unwrap()) {
        Err(LibraryError::Refused { findings, .. }) => findings,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn refused_with(entries: &[Raw], words: &str) {
    let f = findings(entries);
    assert!(f.iter().any(|x| x.contains(words)), "no finding with {words:?}: {f:#?}");
    let root = temp("refused");
    assert!(install(&mut ZipArchive::from_bytes("test.zip", zip_bytes(entries)).unwrap(), &root).is_err());
    assert_eq!(std::fs::read_dir(root.join("packs")).unwrap().count(), 0, "install left files behind");
    let _ = std::fs::remove_dir_all(&root);
}

// The zip of the fixture pack, with its preview: it verifies, installs from the file and from bytes, and resolves.
#[test]
fn the_built_fixture_zip_installs() {
    let zip = packs_dir().join(format!("{ID}-1.0.0.zip"));
    let v = verify(&mut ZipArchive::open(&zip).unwrap()).unwrap();
    assert_eq!((v.manifest.id.as_str(), v.lenses, v.previews), (ID, 1, 1));
    let user = temp("built");
    let report = install_path(&zip, &user).unwrap();
    assert_eq!(report.summary(), "Installed Lensed Test Fixture 1.0.0 (1 lens)");
    let lib = Library::new(Roots { builtin: None, studio: vec![], user: Some(user.clone()) });
    let r = lib.resolve(&format!("pack:{ID}/{LENS}")).unwrap();
    // The lens in the zip is the tracked fixture's lens, byte for byte.
    assert_eq!(std::fs::read(&r.path).unwrap(), std::fs::read(packs_dir().join(ID).join("lenses").join(LENS)).unwrap());
    assert!(lib.preview("21966d53aaff54f2", "v3").is_some());
    let again = install(&mut ZipArchive::from_bytes("upload", std::fs::read(&zip).unwrap()).unwrap(), &user).unwrap();
    assert_eq!(again.replaced.as_deref(), Some("1.0.0"));
    let _ = std::fs::remove_dir_all(&user);
}

#[test]
fn a_hand_built_zip_of_the_fixture_installs() {
    let mut stored = fixture_entries();
    stored.iter_mut().for_each(|e| e.deflate = false);
    for entries in [fixture_entries(), stored] {
        assert_eq!(verify(&mut ZipArchive::from_bytes("test.zip", zip_bytes(&entries)).unwrap()).unwrap().lenses, 1);
    }
    let mut with_dirs = vec![Raw { mode: Some(0o040755), ..raw(&format!("{ID}/"), b"") }];
    with_dirs.extend(fixture_entries().into_iter().map(|e| Raw { mode: Some(0o100644), ..e }));
    let user = temp("dirs");
    install(&mut ZipArchive::from_bytes("test.zip", zip_bytes(&with_dirs)).unwrap(), &user).unwrap();
    let _ = std::fs::remove_dir_all(&user);
}

#[test]
fn a_traversal_or_absolute_name_is_refused() {
    for (name, words) in [
        (format!("{ID}/../evil.json"), ". or .. path part"),
        ("../evil.json".to_string(), ". or .. path part"),
        ("/etc/evil.json".to_string(), "absolute path"),
        ("C:/evil.json".to_string(), "drive letter"),
        (format!("{ID}\\..\\evil.json"), "backslash"),
    ] {
        let mut entries = fixture_entries();
        entries.push(raw(&name, b"{}"));
        refused_with(&entries, words);
    }
}

#[test]
fn a_symbolic_link_by_unix_mode_is_refused() {
    let mut entries = fixture_entries();
    entries.push(Raw { mode: Some(0o120777), deflate: false, ..raw(&format!("{ID}/lenses/link.json"), b"../../../../etc/passwd") });
    refused_with(&entries, "symbolic link");
    let mut fifo = fixture_entries();
    fifo.push(Raw { mode: Some(0o010644), ..raw(&format!("{ID}/presets/pipe.lens.json"), b"{}") });
    refused_with(&fifo, "not a file or a folder");
}

#[test]
fn a_size_lie_is_refused() {
    // The readme states 4 bytes and holds more: the read stops at the stated size and fails.
    let mut entries = fixture_entries();
    let readme = entries.iter_mut().find(|e| e.name.ends_with("README.md")).unwrap();
    readme.stated = Some(4);
    readme.deflate = false;
    let f = findings(&entries);
    assert!(f.iter().any(|x| x.contains("cannot be read")), "{f:#?}");
}

#[test]
fn a_zip_bomb_ratio_is_refused() {
    let mut entries = fixture_entries();
    let readme = entries.iter_mut().find(|e| e.name.ends_with("README.md")).unwrap();
    readme.data = vec![b' '; 4 * 1024 * 1024];
    refused_with(&entries, "more than 100 to 1");
}

#[test]
fn encrypted_and_unknown_method_entries_are_refused() {
    let mut entries = fixture_entries();
    entries[1].encrypted = true;
    refused_with(&entries, "is encrypted");
    let mut entries = fixture_entries();
    entries[1].method = Some(12);
    entries[1].deflate = false;
    refused_with(&entries, "compression method 12");
}

#[test]
fn a_file_that_is_not_a_zip_is_refused() {
    let dir = temp("notzip");
    let path = dir.join("pack.zip");
    std::fs::write(&path, b"not a zip").unwrap();
    assert!(matches!(install_path(&path, &dir), Err(LibraryError::Refused { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}
