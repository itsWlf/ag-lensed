use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Embed the git commit of the repo this build was made from, for the About menu item.
    // The LENSED_GIT_COMMIT environment variable names it for a build from a folder that is not a git checkout.
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let commit = std::env::var("LENSED_GIT_COMMIT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short", "HEAD"])
                .current_dir(&repo_root)
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=LENSED_GIT_COMMIT={commit}");
    println!("cargo:rerun-if-env-changed=LENSED_GIT_COMMIT");

    // The bundle resources (tauri.conf.json bundle.resources) are copied next to the binary by tauri_build, which only runs again when a watched path changes.
    // A release build serves the page from that copy (find_base in src/lib.rs), so every resource folder is watched; cargo scans a watched folder's whole tree.
    for path in ["index.html", "brand", "core", "kernels", "host/web", "lenses", "serve.py", "host/py/lensed_host", "docs"] {
        println!("cargo:rerun-if-changed={}", repo_root.join(path).display());
    }
    for config in ["tauri.conf.json", "tauri.linux.conf.json", "tauri.macos.conf.json"] {
        println!("cargo:rerun-if-changed={config}");
    }
    println!("cargo:rerun-if-changed=build.rs");

    // The app's own commands get permissions (allow-lensed-api, allow-lensed-render-frame, and so on) that capabilities/default.json grants, since the page is a remote origin to Tauri and a remote origin can only call commands a capability names.
    let commands = tauri_build::AppManifest::new().commands(&[
        "lensed_api",
        "lensed_render_begin",
        "lensed_render_cancel",
        "lensed_render_frame",
        "lensed_render_stmaps",
        "lensed_set_plate",
        "lensed_view_begin",
        "lensed_view_scene",
        "lensed_view_plate",
        "lensed_view_depth",
        "lensed_view_frame",
        "lensed_view_readback",
        "lensed_view_mode",
        "lensed_file_save_dialog",
        "lensed_file_open_dialog",
        "lensed_file_write",
        "lensed_document_state",
        "lensed_ask_unsaved",
        "lensed_close_window",
        "lensed_confirm",
        "lensed_show_packs_folder",
        "lensed_diagnostics",
        "lensed_open_issue",
        "lensed_copy_text",
        "lensed_last_run",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands)).expect("tauri build step failed");
}
