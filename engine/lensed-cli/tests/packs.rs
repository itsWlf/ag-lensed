// lensed pack and lensed lenses end to end against a temporary user folder: the fixture pack (tests/fixtures/packs/lensed-test.fixture) installs, lists, verifies, and removes, and a render of a scene that names a pack that is not installed is refused with the pack's name.
// The user folder of each run is a temporary one, given through APPDATA, HOME, and XDG_DATA_HOME; LENSED_LENS_PATH is cleared.
// None of these tests uses the GPU: a refused render fails while the scene loads, before an engine is made.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const ID: &str = "lensed-test.fixture";
const LENS: &str = "tessar-1902.50mm.json";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-cli-packs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// The user lens folder lensed reads when its environment points at `home`.
fn user_root(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("Lensed")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Lensed")
    } else {
        home.join("lensed")
    }
}

fn lensed(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lensed"))
        .args(args)
        .env("APPDATA", home)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("LENSED_LENS_PATH")
        .current_dir(root())
        .output()
        .expect("lensed runs")
}

fn ok(home: &Path, args: &[&str]) -> String {
    let out = lensed(home, args);
    assert!(out.status.success(), "lensed {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn fails(home: &Path, args: &[&str]) -> String {
    let out = lensed(home, args);
    assert!(!out.status.success(), "lensed {} succeeded", args.join(" "));
    assert_eq!(out.status.code(), Some(1));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn fixture() -> String {
    root().join("tests/fixtures/packs").join(ID).to_string_lossy().into_owned()
}

#[test]
fn install_list_verify_lenses_remove() {
    let home = temp("cycle");
    assert_eq!(ok(&home, &["pack", "list"]).trim(), "no lens packs installed");
    let installed = ok(&home, &["pack", "install", &fixture()]);
    assert!(installed.starts_with("Installed Lensed Test Fixture 1.0.0 (1 lens) into "), "{installed}");
    assert!(user_root(&home).join("packs").join(ID).join("lenses").join(LENS).is_file());
    let again = ok(&home, &["pack", "install", &fixture()]);
    assert!(again.trim_end().ends_with(", replacing 1.0.0"), "{again}");

    let list = ok(&home, &["pack", "list"]);
    assert!(list.starts_with(&format!("{ID}  1.0.0  Lensed Test Fixture  1 lens  user  ")), "{list}");
    let json: serde_json::Value = serde_json::from_str(&ok(&home, &["pack", "list", "--json"])).unwrap();
    assert_eq!(json["packs"][0]["id"], ID);
    assert_eq!(json["roots"][0]["kind"], "user");

    assert!(ok(&home, &["pack", "verify", ID]).starts_with(&format!("ok  {ID} 1.0.0 (Lensed Test Fixture): 1 lens, 0 previews")));
    assert!(ok(&home, &["pack", "verify", &fixture()]).starts_with("ok  "));
    let lenses = ok(&home, &["lenses"]);
    assert!(lenses.contains(&format!("pack:{ID}/{LENS}  Tessar 50mm f/5.5  (Lensed Test Fixture 1.0.0)  ")), "{lenses}");

    let removed = ok(&home, &["pack", "remove", ID]);
    assert!(removed.starts_with("Removed Lensed Test Fixture 1.0.0 from "), "{removed}");
    assert!(fails(&home, &["pack", "remove", ID]).contains(&format!("lens pack {ID} is not installed in ")));
    assert!(fails(&home, &["pack", "verify", ID]).contains("neither a file, a folder, nor an installed pack id"));
    let _ = std::fs::remove_dir_all(&home);
}

// The zip of the fixture pack verifies and installs, and its lens and preview land in the user folder.
#[test]
fn a_pack_zip_verifies_and_installs() {
    let home = temp("zip");
    let zip = root().join("tests/fixtures/packs").join(format!("{ID}-1.0.0.zip"));
    let zip = zip.to_str().unwrap();
    assert!(ok(&home, &["pack", "verify", zip]).starts_with(&format!("ok  {ID} 1.0.0 (Lensed Test Fixture): 1 lens, 1 preview")));
    assert!(ok(&home, &["pack", "install", zip]).starts_with("Installed Lensed Test Fixture 1.0.0 (1 lens) into "));
    let pack = user_root(&home).join("packs").join(ID);
    assert!(pack.join("lenses").join(LENS).is_file());
    assert!(pack.join("previews/v3/21966d53aaff54f2.webp").is_file());
    assert!(ok(&home, &["pack", "verify", ID]).contains("1 preview"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_studio_folder_takes_installs_with_to() {
    let home = temp("studio");
    let studio = home.join("studio");
    ok(&home, &["pack", "install", &fixture(), "--to", studio.to_str().unwrap()]);
    assert!(studio.join("packs").join(ID).join("lensed-pack.json").is_file());
    assert!(!user_root(&home).join("packs").exists());
    ok(&home, &["pack", "remove", ID, "--from", studio.to_str().unwrap()]);
    assert!(!studio.join("packs").join(ID).exists());
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_broken_pack_is_refused_with_its_findings() {
    let home = temp("broken");
    let pack = home.join("src").join(ID);
    std::fs::create_dir_all(pack.join("lenses")).unwrap();
    for rel in ["lensed-pack.json", "LICENSE.txt", "README.md"] {
        std::fs::copy(Path::new(&fixture()).join(rel), pack.join(rel)).unwrap();
    }
    std::fs::write(pack.join("lenses").join(LENS), b"{\"lens\": {}}").unwrap();
    std::fs::write(pack.join("setup.exe"), b"MZ").unwrap();
    let e = fails(&home, &["pack", "install", pack.to_str().unwrap()]);
    assert!(e.contains("refused:") && e.contains("setup.exe"), "{e}");
    std::fs::remove_file(pack.join("setup.exe")).unwrap();
    let e = fails(&home, &["pack", "verify", pack.to_str().unwrap()]);
    assert!(e.contains("its hash is"), "{e}");
    assert!(!user_root(&home).join("packs").join(ID).exists());
    let zip = home.join("pack.zip");
    std::fs::write(&zip, b"PK\x05\x06").unwrap();
    assert!(fails(&home, &["pack", "install", zip.to_str().unwrap()]).contains("not a readable zip file"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_render_of_a_pack_that_is_not_installed_is_refused() {
    let home = temp("missing");
    let scene = home.join("scene.lensedscene.json");
    let doc = serde_json::json!({
        "lensed": 1,
        "kind": "scene",
        "rig": { "path": format!("pack:{ID}/{LENS}") },
        "emitters": { "mode": "manual", "manual": [{ "on": true, "xDeg": 5, "yDeg": 3, "intensity": 20, "sizeDeg": 0.2 }] },
    });
    std::fs::write(&scene, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let want = format!("lens pack {ID} is not installed (lens {LENS}). Install it, or add its folder to LENSED_LENS_PATH.");
    let e = fails(&home, &["render", scene.to_str().unwrap(), "--out", home.join("out").to_str().unwrap()]);
    assert!(e.contains(&want), "{e}");
    let e = fails(&home, &["render", "--rig", &format!("pack:{ID}/{LENS}"), "--emitter", "5,3,20,0.2", "--out", home.join("out").to_str().unwrap()]);
    assert!(e.contains(&want), "{e}");
    assert!(fails(&home, &["rimloss", "--rig", "pack:../x.json"]).contains("lens reference"));
    assert!(!home.join("out").exists());
    let _ = std::fs::remove_dir_all(&home);
}
