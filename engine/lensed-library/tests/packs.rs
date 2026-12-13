// Lens packs end to end on temporary roots: the frozen fixture pack (tests/fixtures/packs/lensed-test.fixture) installs, lists, resolves, and removes, and every hostile or broken pack is refused with nothing left installed.
// No test reads the user folder of this machine: every Library is built from folders the test made.

use std::path::{Path, PathBuf};

use lensed_library::{install, lens_hash, remove, verify, EntryInfo, EntryKind, FolderArchive, Library, LibraryError, MemoryArchive, RootKind, Roots};
use serde_json::{json, Value};

const ID: &str = "lensed-test.fixture";
const LENS: &str = "tessar-1902.50mm.json";

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/packs").join(ID)
}

fn temp(name: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lensed-library-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// The fixture's files as (name in the archive, bytes).
fn fixture_files() -> Vec<(String, Vec<u8>)> {
    let dir = fixture_dir();
    ["lensed-pack.json", "LICENSE.txt", "README.md", &format!("lenses/{LENS}")]
        .iter()
        .map(|rel| (format!("{ID}/{rel}"), std::fs::read(dir.join(rel)).unwrap()))
        .collect()
}

fn archive(files: &[(String, Vec<u8>)]) -> MemoryArchive {
    files.iter().fold(MemoryArchive::new("test pack"), |a, (n, b)| a.file(n, b.clone()))
}

fn get(files: &[(String, Vec<u8>)], rel: &str) -> Value {
    serde_json::from_slice(&files.iter().find(|(n, _)| n == &format!("{ID}/{rel}")).unwrap().1).unwrap()
}

fn set(files: &mut [(String, Vec<u8>)], rel: &str, v: &Value) {
    let name = format!("{ID}/{rel}");
    files.iter_mut().find(|(n, _)| *n == name).unwrap().1 = serde_json::to_vec_pretty(v).unwrap();
}

// The fixture with its manifest changed by `f`.
fn with_manifest(f: impl FnOnce(&mut Value)) -> Vec<(String, Vec<u8>)> {
    let mut files = fixture_files();
    let mut m = get(&files, "lensed-pack.json");
    f(&mut m);
    set(&mut files, "lensed-pack.json", &m);
    files
}

// The fixture with its lens changed by `f` and the manifest hash updated to match.
fn with_lens(f: impl FnOnce(&mut Value)) -> Vec<(String, Vec<u8>)> {
    let mut files = fixture_files();
    let mut rig = get(&files, &format!("lenses/{LENS}"));
    f(&mut rig);
    set(&mut files, &format!("lenses/{LENS}"), &rig);
    let bytes = serde_json::to_vec_pretty(&rig).unwrap();
    let mut m = get(&files, "lensed-pack.json");
    m["lenses"][0]["sha1"] = json!(lens_hash(&bytes));
    set(&mut files, "lensed-pack.json", &m);
    files
}

// The fixture under another pack id: top folder, manifest id, and meta.pack.id changed, and the lens hash updated.
fn with_id(id: &str) -> Vec<(String, Vec<u8>)> {
    let files = with_lens(|r| r["meta"]["pack"]["id"] = json!(id));
    let mut m = get(&files, "lensed-pack.json");
    m["id"] = json!(id);
    let mut files: Vec<(String, Vec<u8>)> = files.into_iter().map(|(n, b)| (n.replacen(ID, id, 1), b)).collect();
    files.iter_mut().find(|(n, _)| n.ends_with("lensed-pack.json")).unwrap().1 = serde_json::to_vec_pretty(&m).unwrap();
    files
}

fn library(user: &Path, studio: &[&Path]) -> Library {
    Library::new(Roots { builtin: None, studio: studio.iter().map(|p| p.to_path_buf()).collect(), user: Some(user.to_path_buf()) })
}

// The findings of a refused pack; panics when the pack was not refused.
fn findings(result: Result<impl std::fmt::Debug, LibraryError>) -> Vec<String> {
    match result {
        Err(LibraryError::Refused { findings, .. }) => findings,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn refused_with(files: &[(String, Vec<u8>)], words: &str) {
    let f = findings(verify(&mut archive(files)));
    assert!(f.iter().any(|x| x.contains(words)), "no finding with {words:?}: {f:#?}");
    // Install refuses the same pack and leaves nothing in the root.
    let root = temp("refused");
    assert!(matches!(install(&mut archive(files), &root), Err(LibraryError::Refused { .. })));
    assert_eq!(listing(&root.join("packs")), Vec::<String>::new(), "install left files behind");
    let _ = std::fs::remove_dir_all(&root);
}

// The names in a folder, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[test]
fn the_frozen_fixture_pack_verifies_as_stored() {
    let v = verify(&mut FolderArchive::open(&fixture_dir()).unwrap()).unwrap();
    assert_eq!((v.manifest.id.as_str(), v.manifest.version.as_str(), v.lenses, v.manifest.requires.rig), (ID, "1.0.0", 1, 1));
    // The fixture is a copy of a public lens with meta.pack added and nothing else changed.
    let public: Value = serde_json::from_str(&std::fs::read_to_string(fixture_dir().join("../../../../lenses").join(LENS)).unwrap()).unwrap();
    let mut packed: Value = serde_json::from_str(&std::fs::read_to_string(fixture_dir().join("lenses").join(LENS)).unwrap()).unwrap();
    assert_eq!(packed["meta"]["pack"], json!({ "id": ID, "name": "Lensed Test Fixture", "version": "1.0.0" }));
    packed["meta"].as_object_mut().unwrap().remove("pack");
    assert_eq!(packed, public);
}

#[test]
fn install_list_resolve_and_remove() {
    let user = temp("cycle");
    std::fs::create_dir_all(user.join("lenses")).unwrap();
    std::fs::write(user.join("lenses/mine.lens.json"), std::fs::read(fixture_dir().join("../../../../lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let lib = library(&user, &[]);
    assert!(matches!(lib.resolve(&format!("pack:{ID}/{LENS}")), Err(LibraryError::PackNotInstalled { .. })));

    let report = install(&mut archive(&fixture_files()), &user).unwrap();
    assert_eq!(report.summary(), "Installed Lensed Test Fixture 1.0.0 (1 lens)");
    assert_eq!(report.replaced, None);
    assert_eq!(listing(&user.join("packs")), vec![ID.to_string()]);

    let r = lib.resolve(&format!("pack:{ID}/{LENS}")).unwrap();
    assert_eq!(r.path, user.join("packs").join(ID).join("lenses").join(LENS));
    assert_eq!(r.pack.as_ref().unwrap().version, "1.0.0");
    assert_eq!(r.root.kind, RootKind::User);
    // An alias and a reference in another case resolve to the same file, under the canonical reference.
    let alias = lib.resolve(&format!("pack:{ID}/tessar.50mm.json")).unwrap();
    assert_eq!((alias.path.clone(), alias.reference.clone()), (r.path.clone(), format!("pack:{ID}/{LENS}")));
    assert_eq!(lib.resolve(&format!("pack:{}/{}", ID.to_uppercase(), LENS.to_uppercase())).unwrap().path, r.path);
    assert!(matches!(lib.resolve(&format!("pack:{ID}/other.50mm.json")), Err(LibraryError::LensNotInPack { .. })));
    assert_eq!(lib.resolve("user:mine.lens.json").unwrap().path, user.join("lenses/mine.lens.json"));
    assert!(matches!(lib.resolve("lookalike/x.json"), Err(LibraryError::NoRoot { .. })));

    let packs = lib.packs();
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].to_json()["lenses"], 1);
    let menu = lib.menu();
    let labels: Vec<&str> = menu.iter().map(|m| m.label.as_str()).collect();
    assert_eq!(labels, ["Lensed Test Fixture  |  Tessar 50mm f/5.5", "My lenses  |  Double Gauss 50mm"]);
    assert_eq!(menu[0].reference, format!("pack:{ID}/{LENS}"));
    let gallery = lib.gallery(Some("v3"));
    assert_eq!(gallery[0]["pack"]["id"], ID);
    assert_eq!(gallery[0]["hash"], "21966d53aaff54f2");
    assert_eq!(gallery[0]["thumb"], false);
    assert_eq!(gallery[1]["ref"], "user:mine.lens.json");

    let removed = remove(&user, ID).unwrap();
    assert_eq!(removed.version.as_deref(), Some("1.0.0"));
    assert_eq!(listing(&user.join("packs")), Vec::<String>::new());
    // Removing a pack leaves the user's own lenses.
    assert!(user.join("lenses/mine.lens.json").is_file());
    let e = lib.resolve(&format!("pack:{ID}/{LENS}")).unwrap_err();
    assert_eq!(e.to_string(), format!("lens pack {ID} is not installed (lens {LENS}). Install it, or add its folder to LENSED_LENS_PATH."));
    assert!(matches!(remove(&user, ID), Err(LibraryError::NotInstalled { .. })));
    let _ = std::fs::remove_dir_all(&user);
}

#[test]
fn an_update_replaces_the_installed_version() {
    let user = temp("update");
    install(&mut archive(&fixture_files()), &user).unwrap();
    let newer = with_manifest(|m| m["version"] = json!("1.1.0"));
    let report = install(&mut archive(&newer), &user).unwrap();
    assert_eq!((report.version.as_str(), report.replaced.as_deref()), ("1.1.0", Some("1.0.0")));
    assert_eq!(listing(&user.join("packs")), vec![ID.to_string()]);
    assert_eq!(library(&user, &[]).packs()[0].version(), "1.1.0");
    let _ = std::fs::remove_dir_all(&user);
}

#[test]
fn a_studio_root_wins_over_the_user_root() {
    let (user, studio) = (temp("shadow-user"), temp("shadow-studio"));
    install(&mut archive(&with_manifest(|m| m["version"] = json!("2.0.0"))), &user).unwrap();
    install(&mut archive(&fixture_files()), &studio).unwrap();
    let lib = library(&user, &[&studio]);
    let r = lib.resolve(&format!("pack:{ID}/{LENS}")).unwrap();
    assert_eq!((r.root.kind, r.pack.unwrap().version), (RootKind::Studio, "1.0.0".to_string()));
    let packs = lib.packs();
    assert_eq!(packs.iter().map(|p| (p.root.kind, p.shadowed)).collect::<Vec<_>>(), [(RootKind::Studio, false), (RootKind::User, true)]);
    assert_eq!(lib.menu().len(), 1);
    let _ = std::fs::remove_dir_all(&user);
    let _ = std::fs::remove_dir_all(&studio);
}

#[test]
fn a_pack_with_a_preview_serves_it() {
    let mut files = fixture_files();
    let mut webp = b"RIFF\x10\0\0\0WEBPVP8 ".to_vec();
    webp.extend([0u8; 8]);
    let hash = "21966d53aaff54f2";
    files.push((format!("{ID}/previews/v3/{hash}.webp"), webp.clone()));
    let mut m = get(&files, "lensed-pack.json");
    m["lenses"][0]["preview"] = json!(format!("previews/v3/{hash}.webp"));
    set(&mut files, "lensed-pack.json", &m);
    let user = temp("preview");
    let v = verify(&mut archive(&files)).unwrap();
    assert_eq!(v.previews, 1);
    install(&mut archive(&files), &user).unwrap();
    let lib = library(&user, &[]);
    assert_eq!(std::fs::read(lib.preview(hash, "v3").unwrap()).unwrap(), webp);
    assert_eq!(lib.preview(hash, "v4"), None);
    assert_eq!(lib.preview_store(hash, "v4"), Some(user.join("thumbs/v4").join(format!("{hash}.webp"))));
    assert_eq!(lib.gallery(Some("v3"))[0]["thumb"], true);
    // A preview not named by a listed lens's hash, and one that is not WebP, are refused.
    let mut stray = files.clone();
    stray.push((format!("{ID}/previews/v3/0000000000000000.webp"), webp.clone()));
    refused_with(&stray, "not named by the hash of a listed lens");
    let mut bad = files.clone();
    bad.last_mut().unwrap().1 = b"not a webp at all".to_vec();
    refused_with(&bad, "is not a WebP file");
    let _ = std::fs::remove_dir_all(&user);
}

#[test]
fn hostile_entry_names_are_refused() {
    let lens = std::fs::read(fixture_dir().join("lenses").join(LENS)).unwrap();
    for (name, words) in [
        (format!("{ID}/../evil.json"), ". or .. path part"),
        ("/etc/evil.json".to_string(), "absolute path"),
        ("C:/evil.json".to_string(), "drive letter"),
        (format!("{ID}\\lenses\\evil.json"), "backslash"),
        (format!("{ID}/presets//evil.json"), "empty path part"),
        ("other.top/evil.json".to_string(), "more than one top folder"),
        ("evil.json".to_string(), "outside the pack's top folder"),
        (format!("{ID}/LENSES/{}", LENS.to_uppercase()), "ignoring case"),
    ] {
        let mut files = fixture_files();
        files.push((name, lens.clone()));
        refused_with(&files, words);
    }
}

#[test]
fn a_symbolic_link_entry_is_refused() {
    let mut a = archive(&fixture_files())
        .entry(EntryInfo { name: format!("{ID}/lenses/link.json"), kind: EntryKind::Symlink, size: 0, compressed: 0, ..Default::default() }, None);
    assert!(findings(verify(&mut a)).iter().any(|f| f.contains("symbolic link")));
    let mut d =
        archive(&fixture_files()).entry(EntryInfo { name: format!("{ID}/dev"), kind: EntryKind::Other, size: 0, compressed: 0, ..Default::default() }, None);
    assert!(findings(verify(&mut d)).iter().any(|f| f.contains("not a file or a folder")));
}

// A link inside an extracted pack folder is listed as a link and refused, never followed.
#[test]
fn a_link_inside_a_pack_folder_is_refused() {
    let dir = temp("folder-link");
    let pack = dir.join(ID);
    for (name, bytes) in fixture_files() {
        let to = dir.join(&name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }
    std::fs::create_dir_all(dir.join("outside")).unwrap();
    let link = pack.join("presets");
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(&link).arg(dir.join("outside")).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("outside"), &link).unwrap();
    let f = findings(verify(&mut FolderArchive::open(&pack).unwrap()));
    assert!(f.iter().any(|x| x.contains("symbolic link")), "{f:#?}");
    std::fs::remove_dir(&link).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn executable_and_unknown_file_types_are_refused() {
    for name in ["tool.exe", "lenses/x.dll", "hook.py", "run.sh", "lenses/x.js", "noextension"] {
        let mut files = fixture_files();
        files.push((format!("{ID}/{name}"), b"MZ".to_vec()));
        refused_with(&files, "only .json, .webp, .txt, and .md files");
    }
    let mut files = fixture_files();
    files.push((format!("{ID}/notes.txt"), b"hello".to_vec()));
    refused_with(&files, "is not a file a pack holds");
}

#[test]
fn a_zip_bomb_ratio_and_oversized_entries_are_refused() {
    let mut a = archive(&fixture_files()).entry(
        EntryInfo { name: format!("{ID}/README.md"), kind: EntryKind::File, size: 5_000_000, compressed: 4_000, ..Default::default() },
        Some(vec![b' '; 10]),
    );
    // The fixture's own README.md entry is replaced by the bomb.
    a.entries.retain(|(e, b)| !(e.name.ends_with("README.md") && b.as_ref().is_some_and(|b| b.len() > 10)));
    let f = findings(verify(&mut a));
    assert!(f.iter().any(|x| x.contains("more than 100 to 1")), "{f:#?}");
    let mut big = archive(&fixture_files()).entry(
        EntryInfo { name: format!("{ID}/lenses/huge.json"), kind: EntryKind::File, size: 11 * 1024 * 1024, compressed: 11 * 1024 * 1024, ..Default::default() },
        None,
    );
    assert!(!findings(verify(&mut big)).is_empty());
    let mut total = archive(&fixture_files());
    for k in 0..12 {
        total = total.entry(
            EntryInfo {
                name: format!("{ID}/presets/p{k}.lens.json"),
                kind: EntryKind::File,
                size: 9 * 1024 * 1024,
                compressed: 9 * 1024 * 1024,
                ..Default::default()
            },
            None,
        );
    }
    assert!(findings(verify(&mut total)).iter().any(|x| x.contains("unpacks to")));
    let mut many = archive(&fixture_files());
    for k in 0..2001 {
        many = many.file(&format!("{ID}/presets/p{k}.lens.json"), b"{}".to_vec());
    }
    assert!(findings(verify(&mut many))[0].contains("entries, more than the 2000"));
    // An entry that holds more bytes than it states is cut off at the stated size and refused.
    let mut lying = MemoryArchive::new("lying");
    for (n, b) in fixture_files() {
        let size = if n.ends_with("README.md") { 4 } else { b.len() as u64 };
        lying = lying.entry(EntryInfo { name: n, kind: EntryKind::File, size, compressed: size, ..Default::default() }, Some(b));
    }
    assert!(findings(verify(&mut lying)).iter().any(|x| x.contains("cannot be read")));
}

#[test]
fn a_rig_that_does_not_validate_is_refused() {
    refused_with(&with_lens(|r| r["lens"]["surfaces"] = json!("not a list")), "does not load");
    refused_with(&with_lens(|r| r.as_object_mut().unwrap().remove("lens").map(|_| ()).unwrap()), "holds no lens");
    refused_with(&with_lens(|r| r["meta"]["pack"]["id"] = json!("someone.else")), "meta.pack.id");
    refused_with(&with_lens(|r| r["meta"].as_object_mut().unwrap().remove("pack").map(|_| ()).unwrap()), "meta.pack.id is missing");
    let mut files = fixture_files();
    files.iter_mut().find(|(n, _)| n.ends_with(LENS)).unwrap().1 = b"{ not json".to_vec();
    let mut m = get(&files, "lensed-pack.json");
    m["lenses"][0]["sha1"] = json!(lens_hash(b"{ not json"));
    set(&mut files, "lensed-pack.json", &m);
    refused_with(&files, "not valid JSON");
}

#[test]
fn a_hash_mismatch_is_refused() {
    let files = with_manifest(|m| m["lenses"][0]["sha1"] = json!("0123456789abcdef"));
    refused_with(&files, "the manifest says 0123456789abcdef");
}

#[test]
fn a_pack_for_a_newer_build_is_refused() {
    refused_with(&with_manifest(|m| m["requires"]["lensed"] = json!("99.0.0")), "requires Lensed 99.0.0 or later");
    refused_with(&with_manifest(|m| m["requires"]["rig"] = json!(lensed_core::rig::RIG_VERSION + 1)), "newer than this build of Lensed reads");
    refused_with(&with_manifest(|m| m["lensedPack"] = json!(2)), "format version 2");
    refused_with(&with_lens(|r| r["lensed"] = json!(lensed_core::rig::RIG_VERSION + 1)), "newer than the requires.rig");
}

#[test]
fn manifest_and_listing_mismatches_are_refused() {
    refused_with(&with_manifest(|m| m["id"] = json!("other.pack")), "is not the pack id");
    refused_with(
        &with_manifest(|m| {
            m["lenses"][0]["file"] = json!("renamed.json");
            m["aliases"] = json!({});
        }),
        "is not listed in the manifest",
    );
    let mut files = fixture_files();
    files.retain(|(n, _)| !n.ends_with("LICENSE.txt"));
    refused_with(&files, "LICENSE.txt is named by the manifest and not in the pack");
    let mut files = fixture_files();
    files.retain(|(n, _)| !n.ends_with("lensed-pack.json"));
    refused_with(&files, "lensed-pack.json is missing");
}

// A read that fails partway through an install, as an archive cut short, leaves no pack and no staging folder, and a previous version stays installed.
#[test]
fn an_interrupted_install_leaves_nothing_half_installed() {
    let user = temp("interrupted");
    let cut = || {
        let mut a = archive(&with_manifest(|m| m["version"] = json!("1.1.0")));
        // The lens file's data is missing, after the manifest, license, and readme were staged.
        a.entries.iter_mut().find(|(e, _)| e.name.ends_with(LENS)).unwrap().1 = None;
        a
    };
    let e = install(&mut cut(), &user).unwrap_err();
    assert!(e.to_string().contains("cannot be read"), "{e}");
    assert_eq!(listing(&user.join("packs")), Vec::<String>::new());
    install(&mut archive(&fixture_files()), &user).unwrap();
    assert!(install(&mut cut(), &user).is_err());
    // A refusal found after every file was staged keeps the previous version too.
    assert!(install(
        &mut archive(&with_manifest(|m| {
            m["version"] = json!("1.2.0");
            m["lenses"][0]["sha1"] = json!("0123456789abcdef");
        })),
        &user
    )
    .is_err());
    assert_eq!(listing(&user.join("packs")), vec![ID.to_string()]);
    let lib = library(&user, &[]);
    assert_eq!(lib.packs()[0].version(), "1.0.0");
    assert!(lib.resolve(&format!("pack:{ID}/{LENS}")).is_ok());
    let _ = std::fs::remove_dir_all(&user);
}

// What a crash leaves: a staging folder never lists or resolves, and an old folder with no pack in its place is put back by the next install.
#[test]
fn folders_left_by_a_crash_are_never_read() {
    let user = temp("crash");
    let staged = temp("crash-staged");
    install(&mut archive(&fixture_files()), &staged).unwrap();
    std::fs::create_dir_all(user.join("packs")).unwrap();
    std::fs::rename(staged.join("packs").join(ID), user.join("packs/.staging-1234")).unwrap();
    let lib = library(&user, &[]);
    assert!(lib.packs().is_empty());
    assert!(matches!(lib.resolve(&format!("pack:{ID}/{LENS}")), Err(LibraryError::PackNotInstalled { .. })));
    std::fs::rename(user.join("packs/.staging-1234"), user.join(format!("packs/.old-{ID}-abc123"))).unwrap();
    assert!(lib.packs().is_empty());
    // The next install, of any pack, puts the old folder back before it stages.
    let other = with_id("lensed-test.other");
    install(&mut archive(&other), &user).unwrap();
    assert_eq!(listing(&user.join("packs")), vec!["lensed-test.fixture".to_string(), "lensed-test.other".to_string()]);
    assert!(lib.resolve(&format!("pack:{ID}/{LENS}")).is_ok());
    let _ = std::fs::remove_dir_all(&user);
    let _ = std::fs::remove_dir_all(&staged);
}

#[test]
fn the_builtin_root_resolves_paths_inside_it_only() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses");
    let lib = Library::new(Roots { builtin: Some(root.clone()), studio: vec![], user: None });
    assert_eq!(lib.resolve("dgauss.50mm.json").unwrap().path, root.join("dgauss.50mm.json"));
    assert_eq!(lib.resolve("lenses/dgauss.50mm.json").unwrap().reference, "dgauss.50mm.json");
    assert!(matches!(lib.resolve("../README.md"), Err(LibraryError::BadReference { .. })));
    assert!(matches!(lib.resolve("missing.json"), Err(LibraryError::LensMissing { .. })));
    assert!(matches!(lib.resolve("user:x.json"), Err(LibraryError::NoRoot { root: "user" })));
    assert!(lib.lenses().iter().any(|e| e.reference == "dgauss.50mm.json" && e.root.kind == RootKind::Builtin));
}
