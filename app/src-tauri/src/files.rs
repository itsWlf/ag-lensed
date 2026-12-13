// Scene files and lens presets: the shell's Save and Open dialogs, the write of a chosen file through a temporary file and a rename, the window title, and the question before unsaved changes are lost (docs/APP.md, Scene files).
// The page writes only a path the user chose in one of these dialogs this session, so no file is replaced without the user picking it.
// The page reports whether there are unsaved changes; while there are, closing the window or quitting is held back and the page is asked (CLOSE_EVENT).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};

// The event that asks the page about unsaved changes before the window closes or the app quits (host/web/io/native.js onCloseRequested).
pub const CLOSE_EVENT: &str = "native:close-requested";

// How long a close request waits for the page to show it is answering before the next request closes the window anyway.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

// The labels of the unsaved changes question's buttons.
const SAVE_LABEL: &str = "Save";
const DISCARD_LABEL: &str = "Don't Save";
const CANCEL_LABEL: &str = "Cancel";

// The paths the user chose this session, the page's unsaved changes flag, and the last close request the page has not answered.
#[derive(Default)]
pub struct FilesState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    chosen: HashSet<PathBuf>,
    dirty: bool,
    asked: Option<Instant>,
    answered: bool,
}

impl FilesState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    // Records a path the user chose in a dialog, which writes may then replace.
    pub fn choose(&self, path: &Path) {
        self.lock().chosen.insert(path.to_path_buf());
    }

    // Whether the page may write `path`: only a path chosen in a dialog this session.
    pub fn may_write(&self, path: &Path) -> bool {
        self.lock().chosen.contains(path)
    }

    // Sets the unsaved changes flag; a call from the page also shows it is answering.
    pub fn set_dirty(&self, dirty: bool) {
        let mut inner = self.lock();
        inner.dirty = dirty;
        inner.answered = true;
    }

    // Records that the page is answering the last close request.
    pub fn answering(&self) {
        self.lock().answered = true;
    }

    // Whether a close request at `now` is held back for the page: true while there are unsaved changes.
    // A request after one the page left unanswered for ANSWER_WAIT is not held, so a page that stopped answering cannot keep the window open.
    pub fn hold_close(&self, now: Instant) -> bool {
        let mut inner = self.lock();
        if !inner.dirty {
            return false;
        }
        if let Some(t) = inner.asked
            && !inner.answered
            && now.duration_since(t) > ANSWER_WAIT
        {
            return false;
        }
        inner.asked = Some(now);
        inner.answered = false;
        true
    }
}

// Writes `text` to `path` through a temporary file in the same folder, flushed to disk, then renamed over the target, so a crash during the write leaves the old file whole.
// Returns the number of bytes written.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<u64> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|_| text.len() as u64)
}

// The file types a dialog of `kind` offers: "scene" opens scenes, rigs, and prescriptions and saves scenes; "preset" opens presets, rigs, and prescriptions and saves presets; "pack" opens lens pack zips.
pub fn filters(kind: &str, save: bool) -> Vec<(&'static str, Vec<&'static str>)> {
    let lenses = ("Prescriptions", vec!["txt", "dat", "lens", "zmx"]);
    match (kind, save) {
        ("pack", _) => vec![("Lens pack", vec!["zip"])],
        ("preset", true) => vec![("Lens preset", vec!["json"])],
        ("preset", false) => vec![("Lens presets and rigs", vec!["json"]), lenses],
        (_, true) => vec![("Lensed scene", vec!["json"])],
        (_, false) => vec![("Scenes and rigs", vec!["json"]), lenses],
    }
}

// The folder and file name a Save dialog opens on, from `suggested`: a full path gives both, a bare name the name alone.
pub fn split_suggested(suggested: &str) -> (Option<PathBuf>, Option<String>) {
    if suggested.trim().is_empty() {
        return (None, None);
    }
    let path = Path::new(suggested);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let dir = path.parent().filter(|d| path.is_absolute() && !d.as_os_str().is_empty()).map(Path::to_path_buf);
    (dir, name)
}

// A file read for the page: its path and name, and its text, or its bytes for a Zemax file, whose text may be UTF-16.
#[derive(Debug, Serialize)]
pub struct Opened {
    pub path: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<Vec<u8>>,
}

// Reads a chosen file as the page takes it: a Zemax file or a zip as bytes, anything else as text.
pub fn read_opened(path: &Path) -> Result<Opened, String> {
    let shown = path.to_string_lossy().into_owned();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let data = std::fs::read(path).map_err(|e| format!("{shown}: {e}"))?;
    let binary = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zmx") || e.eq_ignore_ascii_case("zip"));
    if binary {
        return Ok(Opened { path: shown, name, text: None, bytes: Some(data) });
    }
    let text = String::from_utf8(data).map_err(|_| format!("{name} is not UTF-8 text"))?;
    Ok(Opened { path: shown, name, text: Some(text), bytes: None })
}

// The page's answer to the unsaved changes question, from the button pressed.
pub fn unsaved_answer(result: &MessageDialogResult) -> &'static str {
    match result {
        MessageDialogResult::Yes => "save",
        MessageDialogResult::No => "discard",
        MessageDialogResult::Custom(label) if label == SAVE_LABEL => "save",
        MessageDialogResult::Custom(label) if label == DISCARD_LABEL => "discard",
        _ => "cancel",
    }
}

// Opens the Save dialog for a scene or a lens preset and records the chosen path; None when canceled.
#[tauri::command]
pub async fn lensed_file_save_dialog(app: tauri::AppHandle, window: tauri::Window, kind: String, suggested: String) -> Result<Option<String>, String> {
    let title = if kind == "preset" { "Save lens preset" } else { "Save scene" };
    let mut builder = app.dialog().file().set_parent(&window).set_title(title);
    for (name, extensions) in filters(&kind, true) {
        builder = builder.add_filter(name, &extensions);
    }
    let (dir, name) = split_suggested(&suggested);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        builder = builder.set_directory(dir);
    }
    if let Some(name) = name {
        builder = builder.set_file_name(name);
    }
    let Some(chosen) = builder.blocking_save_file() else { return Ok(None) };
    let path = chosen.into_path().map_err(|e| e.to_string())?;
    app.state::<FilesState>().choose(&path);
    Ok(Some(path.to_string_lossy().into_owned()))
}

// Opens the Open dialog for a scene, a lens preset, or a lens pack zip, reads the chosen file, and records the path of a scene or preset, which Save may then write again; None when canceled.
#[tauri::command]
pub async fn lensed_file_open_dialog(app: tauri::AppHandle, window: tauri::Window, kind: String) -> Result<Option<Opened>, String> {
    let title = match kind.as_str() {
        "preset" => "Open lens",
        "pack" => "Install lens pack",
        _ => "Open",
    };
    let mut builder = app.dialog().file().set_parent(&window).set_title(title);
    for (name, extensions) in filters(&kind, false) {
        builder = builder.add_filter(name, &extensions);
    }
    let Some(chosen) = builder.blocking_pick_file() else { return Ok(None) };
    let path = chosen.into_path().map_err(|e| e.to_string())?;
    let opened = read_opened(&path)?;
    if kind != "pack" {
        app.state::<FilesState>().choose(&path);
    }
    Ok(Some(opened))
}

// Writes text to a path the user chose in a dialog this session, through a temporary file and a rename.
#[tauri::command]
pub fn lensed_file_write(state: tauri::State<'_, FilesState>, path: String, text: String) -> Result<Value, String> {
    let target = PathBuf::from(&path);
    if !state.may_write(&target) {
        return Err(format!("{path} was not chosen in a Save or Open dialog, so it is not written"));
    }
    let bytes = write_atomic(&target, &text).map_err(|e| format!("{path}: {e}"))?;
    Ok(json!({ "path": path, "bytes": bytes }))
}

// Sets the window title and the unsaved changes flag.
#[tauri::command]
pub fn lensed_document_state(window: tauri::Window, state: tauri::State<'_, FilesState>, title: String, dirty: bool) -> Result<(), String> {
    state.set_dirty(dirty);
    window.set_title(&title).map_err(|e| e.to_string())
}

// Asks whether to save the unsaved changes to `name`: "save", "discard", or "cancel".
#[tauri::command]
pub async fn lensed_ask_unsaved(app: tauri::AppHandle, window: tauri::Window, name: String) -> Result<String, String> {
    app.state::<FilesState>().answering();
    let result = app
        .dialog()
        .message(format!("Save the changes to {name}?"))
        .title("Unsaved changes")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(SAVE_LABEL.into(), DISCARD_LABEL.into(), CANCEL_LABEL.into()))
        .parent(&window)
        .blocking_show_with_result();
    Ok(unsaved_answer(&result).to_string())
}

// Asks `message` in a warning dialog over the window with the buttons `ok` and Cancel; true when the answer is `ok`.
#[tauri::command]
pub async fn lensed_confirm(app: tauri::AppHandle, window: tauri::Window, title: String, message: String, ok: String) -> Result<bool, String> {
    let result = app
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(ok.clone(), CANCEL_LABEL.into()))
        .parent(&window)
        .blocking_show_with_result();
    Ok(confirmed(&result, &ok))
}

// Whether the button pressed in a lensed_confirm dialog is its `ok` button.
pub fn confirmed(result: &MessageDialogResult, ok: &str) -> bool {
    match result {
        MessageDialogResult::Ok | MessageDialogResult::Yes => true,
        MessageDialogResult::Custom(label) => label == ok,
        _ => false,
    }
}

// Closes the main window without asking: the page calls it once the user has saved or chosen to discard.
#[tauri::command]
pub fn lensed_close_window(app: tauri::AppHandle) -> Result<(), String> {
    app.state::<FilesState>().set_dirty(false);
    match app.get_webview_window("main") {
        Some(window) => window.close().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

// Holds back a close request of the main window, or a quit, while there are unsaved changes, and asks the page; returns whether it was held.
pub fn hold_and_ask(app: &tauri::AppHandle) -> bool {
    let Some(state) = app.try_state::<FilesState>() else { return false };
    if !state.hold_close(Instant::now()) {
        return false;
    }
    let _ = app.emit(CLOSE_EVENT, ());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lensed-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temporary_file() {
        let dir = scratch("write");
        let path = dir.join("shot.lensedscene.json");
        std::fs::write(&path, "old").unwrap();
        assert_eq!(write_atomic(&path, "{\"kind\": \"scene\"}\n").unwrap(), 18);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"kind\": \"scene\"}\n");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, vec!["shot.lensedscene.json".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let dir = scratch("fail");
        let path = dir.join("missing folder").join("a.json");
        assert!(write_atomic(&path, "x").is_err());
        assert!(!path.exists());
        // A target that is a folder cannot be replaced, and the temporary file is removed.
        let folder = dir.join("taken.json");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(write_atomic(&folder, "x").is_err());
        assert!(folder.is_dir());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, vec!["taken.json".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_chosen_paths_are_written() {
        let state = FilesState::default();
        let dir = scratch("chosen");
        let chosen = dir.join("a.lens.json");
        assert!(!state.may_write(&chosen));
        state.choose(&chosen);
        assert!(state.may_write(&chosen));
        assert!(!state.may_write(&dir.join("b.lens.json")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_is_held_only_with_unsaved_changes() {
        let state = FilesState::default();
        let t0 = Instant::now();
        assert!(!state.hold_close(t0));
        state.set_dirty(true);
        assert!(state.hold_close(t0));
        // The page answered (it asked the user, who canceled), so the next request is held again.
        state.answering();
        assert!(state.hold_close(t0 + Duration::from_secs(30)));
        // A request the page left unanswered for longer than ANSWER_WAIT lets the next one close.
        assert!(!state.hold_close(t0 + Duration::from_secs(30) + ANSWER_WAIT + Duration::from_secs(1)));
        state.set_dirty(false);
        assert!(!state.hold_close(t0 + Duration::from_secs(100)));
    }

    #[test]
    fn suggested_names_split_into_folder_and_name() {
        assert_eq!(split_suggested("shot.lensedscene.json"), (None, Some("shot.lensedscene.json".into())));
        assert_eq!(split_suggested(""), (None, None));
        let full = std::env::temp_dir().join("shot.lensedscene.json");
        assert_eq!(split_suggested(&full.to_string_lossy()), (Some(std::env::temp_dir()), Some("shot.lensedscene.json".into())));
    }

    #[test]
    fn files_open_as_text_or_bytes() {
        let dir = scratch("read");
        std::fs::write(dir.join("a.lensedscene.json"), "{}").unwrap();
        std::fs::write(dir.join("b.zmx"), [0xff, 0xfe, b'V', 0]).unwrap();
        std::fs::write(dir.join("c.json"), [0xff, 0xfe]).unwrap();
        let a = read_opened(&dir.join("a.lensedscene.json")).unwrap();
        assert_eq!((a.name.as_str(), a.text.as_deref(), a.bytes.is_none()), ("a.lensedscene.json", Some("{}"), true));
        let b = read_opened(&dir.join("b.zmx")).unwrap();
        assert_eq!((b.text.is_none(), b.bytes), (true, Some(vec![0xff, 0xfe, b'V', 0])));
        assert!(read_opened(&dir.join("c.json")).unwrap_err().contains("not UTF-8"));
        std::fs::write(dir.join("d.zip"), [b'P', b'K', 3, 4, 0xff]).unwrap();
        let d = read_opened(&dir.join("d.zip")).unwrap();
        assert_eq!((d.text.is_none(), d.bytes), (true, Some(vec![b'P', b'K', 3, 4, 0xff])));
        assert!(read_opened(&dir.join("none.json")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dialogs_offer_the_file_types_of_their_kind() {
        assert_eq!(filters("scene", true), vec![("Lensed scene", vec!["json"])]);
        assert_eq!(filters("preset", true), vec![("Lens preset", vec!["json"])]);
        assert_eq!(filters("scene", false)[1].1, vec!["txt", "dat", "lens", "zmx"]);
        assert_eq!(filters("preset", false)[0].0, "Lens presets and rigs");
        assert_eq!(filters("pack", false), vec![("Lens pack", vec!["zip"])]);
    }

    #[test]
    fn confirm_is_true_only_for_its_ok_button() {
        assert!(confirmed(&MessageDialogResult::Custom("Remove".into()), "Remove"));
        assert!(confirmed(&MessageDialogResult::Ok, "Remove"));
        assert!(!confirmed(&MessageDialogResult::Custom(CANCEL_LABEL.into()), "Remove"));
        assert!(!confirmed(&MessageDialogResult::Cancel, "Remove"));
    }

    #[test]
    fn buttons_map_to_answers() {
        assert_eq!(unsaved_answer(&MessageDialogResult::Custom(SAVE_LABEL.into())), "save");
        assert_eq!(unsaved_answer(&MessageDialogResult::Custom(DISCARD_LABEL.into())), "discard");
        assert_eq!(unsaved_answer(&MessageDialogResult::Custom(CANCEL_LABEL.into())), "cancel");
        assert_eq!(unsaved_answer(&MessageDialogResult::Yes), "save");
        assert_eq!(unsaved_answer(&MessageDialogResult::No), "discard");
        assert_eq!(unsaved_answer(&MessageDialogResult::Cancel), "cancel");
    }
}
