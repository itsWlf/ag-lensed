// Checks of lensed_lens_menu and lensed_lens_resolve on the fixture pack (docs/PACKS.md, Test fixture) in a temporary user folder.
// The user folder of this machine is never read: the test sets APPDATA, HOME, and XDG_DATA_HOME to a temporary folder and clears LENSED_LENS_PATH, in one test so no other test of this binary sees the change.
// No GPU device is opened.

use lensed_ffi::*;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

// Calls a text function twice, for the length and for the text; returns the status and the text.
fn text(call: impl Fn(*mut std::ffi::c_char, usize, *mut usize) -> LensedStatus) -> (LensedStatus, String) {
    let mut n = 0usize;
    let st = call(std::ptr::null_mut(), 0, &mut n);
    if st != LENSED_OK {
        return (st, String::new());
    }
    let mut buf = vec![0u8; n + 1];
    let st = call(buf.as_mut_ptr() as *mut std::ffi::c_char, buf.len(), &mut n);
    buf.truncate(n);
    (st, String::from_utf8(buf).unwrap())
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

#[test]
fn pack_lenses_list_and_resolve_and_a_missing_pack_is_named() {
    let home = std::env::temp_dir().join(format!("lensed-ffi-lens-refs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    // SAFETY: this is the only test of this binary, so no other thread reads the environment while it changes.
    unsafe {
        for name in ["APPDATA", "HOME", "XDG_DATA_HOME"] {
            std::env::set_var(name, &home);
        }
        std::env::remove_var("LENSED_LENS_PATH");
    }
    let user = lensed_library::Roots::from_env(None).user.expect("a user folder under the temporary home");
    copy_dir(&repo().join("tests/fixtures/packs/lensed-test.fixture"), &user.join("packs/lensed-test.fixture"));
    let builtin = CString::new(repo().join("lenses").to_string_lossy().replace('\\', "/")).unwrap();

    let (st, menu) = text(|d, c, n| unsafe { lensed_lens_menu(builtin.as_ptr(), d, c, n) });
    assert_eq!(st, LENSED_OK, "{}", last_error());
    let lines: Vec<&str> = menu.lines().collect();
    assert_eq!(lines.len(), 1, "{menu}");
    let cols: Vec<&str> = lines[0].split('\t').collect();
    assert_eq!(cols[..2], ["pack:lensed-test.fixture/tessar-1902.50mm.json", "Lensed Test Fixture  |  Tessar 50mm f/5.5"]);
    assert!(cols[2].ends_with("/packs/lensed-test.fixture/lenses/tessar-1902.50mm.json"), "{}", cols[2]);
    assert!(!cols[2].contains('\\'), "{}", cols[2]);

    let resolve = |reference: &str| {
        let r = CString::new(reference).unwrap();
        text(|d, c, n| unsafe { lensed_lens_resolve(builtin.as_ptr(), r.as_ptr(), d, c, n) })
    };
    assert_eq!(resolve("pack:lensed-test.fixture/tessar.50mm.json"), (LENSED_OK, cols[2].to_string()));
    let (st, dgauss) = resolve("dgauss.50mm.json");
    assert_eq!(st, LENSED_OK);
    assert!(dgauss.ends_with("lenses/dgauss.50mm.json"), "{dgauss}");
    assert_eq!(resolve("pack:lensed-test.fixture/../x.json").0, LENSED_INVALID_ARGUMENT);
    assert_eq!(resolve("pack:lensed-test.fixture/missing.json").0, LENSED_NOT_FOUND);

    std::fs::remove_dir_all(user.join("packs/lensed-test.fixture")).unwrap();
    assert_eq!(resolve("pack:lensed-test.fixture/tessar-1902.50mm.json").0, LENSED_NOT_FOUND);
    assert_eq!(
        last_error(),
        "lens pack lensed-test.fixture is not installed (lens tessar-1902.50mm.json). Install it, or add its folder to LENSED_LENS_PATH."
    );
    let (st, menu) = text(|d, c, n| unsafe { lensed_lens_menu(std::ptr::null(), d, c, n) });
    assert_eq!((st, menu.as_str()), (LENSED_OK, ""));
    let _ = std::fs::remove_dir_all(&home);
}
