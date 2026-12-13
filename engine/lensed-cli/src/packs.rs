// The lens pack and lens library commands (docs/PACKS.md): lensed pack install, list, remove, verify, and lensed lenses.
// The roots are those of lensed-library Roots::from_env with the built in root `lenses/` beside the binary, as the command line release lays it out.

use std::path::{Path, PathBuf};

use lensed_library::install::lens_count;
use lensed_library::{install_path, open_archive, remove, shown, verify, Library, LibraryError};
use serde_json::{json, Value};

use crate::USAGE;

/// The built in lens folder: `lenses/` beside the binary, when there is one.
pub fn builtin_root() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("lenses");
    dir.is_dir().then_some(dir)
}

/// The lens library of the command line.
pub fn library() -> Library {
    Library::from_env(builtin_root())
}

// The folder a pack installs into or is removed from: the one given, else the user folder.
fn target_root(given: Option<&str>, lib: &Library) -> Result<PathBuf, String> {
    match given {
        Some(p) => Ok(PathBuf::from(p)),
        None => {
            lib.roots.user.clone().ok_or_else(|| "no user lens folder: the environment names none (APPDATA, HOME, or XDG_DATA_HOME); give a folder".to_string())
        }
    }
}

fn refused(e: LibraryError) -> String {
    match e {
        LibraryError::Refused { pack, findings } => format!("lens pack {pack} refused:\n  {}", findings.join("\n  ")),
        other => other.to_string(),
    }
}

/// Runs `lensed pack <sub> ...` or `lensed lenses ...`; `args` are the words after the command.
pub fn run(command: &str, args: &[String]) -> Result<(), String> {
    let mut words: Vec<&str> = vec![];
    let (mut to, mut json_out, mut menu) = (None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--to" | "--from" => to = Some(it.next().ok_or(format!("{a} needs a folder"))?.as_str()),
            "--json" => json_out = true,
            "--menu" => menu = true,
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            s => words.push(s),
        }
    }
    let lib = library();
    if command == "lenses" {
        return if menu { menu_listing(&lib, json_out) } else { lenses(&lib, json_out) };
    }
    match words.as_slice() {
        ["install", zip] => {
            let root = target_root(to, &lib)?;
            let r = install_path(Path::new(zip), &root).map_err(refused)?;
            if json_out {
                let summary = r.summary();
                println!(
                    "{}",
                    json!({ "id": r.id, "name": r.name, "version": r.version, "lenses": r.lenses, "dir": shown(&r.dir), "replaced": r.replaced, "summary": summary })
                );
                return Ok(());
            }
            let replaced = r.replaced.as_ref().map(|v| format!(", replacing {v}")).unwrap_or_default();
            println!("{} into {}{replaced}", r.summary(), shown(&r.dir));
            Ok(())
        }
        ["list"] => {
            let packs = lib.packs();
            if json_out {
                let roots: Vec<Value> = lib.roots.pack_roots().iter().map(|r| json!({ "kind": r.kind.name(), "path": shown(&r.path) })).collect();
                println!("{}", json!({ "roots": roots, "packs": packs.iter().map(|p| p.to_json()).collect::<Vec<_>>() }));
            } else if packs.is_empty() {
                println!("no lens packs installed");
            } else {
                lib.pack_lines().iter().for_each(|l| println!("{l}"));
            }
            Ok(())
        }
        ["remove", id] => {
            let root = target_root(to, &lib)?;
            let r = remove(&root, id).map_err(|e| e.to_string())?;
            let what = match (&r.name, &r.version) {
                (Some(n), Some(v)) => format!("{n} {v}"),
                _ => r.id.clone(),
            };
            if json_out {
                println!("{}", json!({ "id": r.id, "name": r.name, "version": r.version, "summary": format!("Removed {what}") }));
                return Ok(());
            }
            println!("Removed {what} from {}", shown(&r.dir));
            Ok(())
        }
        ["verify", what] => {
            let path = Path::new(what);
            let mut archive = if path.exists() {
                open_archive(path).map_err(|e| e.to_string())?
            } else {
                let pack = lib.find_pack(what).ok_or_else(|| format!("{what} is neither a file, a folder, nor an installed pack id"))?;
                open_archive(&pack.dir).map_err(|e| e.to_string())?
            };
            let v = verify(archive.as_mut()).map_err(refused)?;
            let previews = if v.previews == 1 { "1 preview".to_string() } else { format!("{} previews", v.previews) };
            println!("ok  {} {} ({}): {}, {previews}", v.manifest.id, v.manifest.version, v.manifest.name, lens_count(v.lenses));
            Ok(())
        }
        _ => Err(USAGE.to_string()),
    }
}

// Prints the menu listing of the pack and user lenses that OpenFX, After Effects, and Nuke show: reference, label, and path.
fn menu_listing(lib: &Library, json_out: bool) -> Result<(), String> {
    let menu = lib.menu();
    if json_out {
        let list: Vec<Value> = menu.iter().map(|e| json!({ "ref": e.reference, "label": e.label, "path": e.path })).collect();
        println!("{}", json!({ "menu": list }));
        return Ok(());
    }
    for e in &menu {
        println!("{}  {}  {}", e.reference, e.label, e.path);
    }
    Ok(())
}

// Prints every lens of every root: reference, label, and path.
fn lenses(lib: &Library, json_out: bool) -> Result<(), String> {
    let all = lib.lenses();
    if json_out {
        let list: Vec<Value> = all
            .iter()
            .map(|e| json!({ "ref": e.reference, "title": e.title, "path": shown(&e.path), "root": e.root.kind.name(), "pack": e.pack, "hash": e.hash, "error": e.error }))
            .collect();
        println!("{}", json!({ "lenses": list }));
        return Ok(());
    }
    for e in &all {
        let from = e.pack.as_ref().map(|p| format!("{} {}", p.name, p.version)).unwrap_or_else(|| e.root.kind.name().to_string());
        println!("{}  {}  ({from})  {}", e.reference, e.title, shown(&e.path));
    }
    if all.is_empty() {
        println!("no lenses found");
    }
    Ok(())
}
