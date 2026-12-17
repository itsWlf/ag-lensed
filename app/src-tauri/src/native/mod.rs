// Tauri commands of the native render path (docs/APP.md, Native render): the Render dialog's frames and STMaps drawn by the lensed-gpu engine in process and written in Rust.
// The page calls them through host/web/io/native.js; progress reaches it as render:progress events with the fields runRender's onProgress receives.
// The interactive viewport's commands (lensed_view_*, docs/APP.md, Native viewport) draw on the same engine; its frames are raw RGBA8 bytes (viewport::ViewFrame::to_bytes) served by frame_server.rs, or by lensed_view_frame when that server could not start.
// One renderer holds the app's one engine, created on the first render and reused; a panic inside it drops the engine, and the next render creates a new one.
// A viewport command that changes the scene records the change on the viewport's progress handle before it waits for the renderer (Progress::supersede), so a frame in flight that does not show it is canceled and the command does not wait for that frame to finish.

pub mod frame_server;
pub mod render;
pub mod stmap;
pub mod viewport;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lensed_core::progress::Progress;
use serde_json::{Value, json};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, State};

use render::{FrameOptions, FrameResult, RenderError, Renderer, StmapFile, StmapOptions};
use viewport::{ScenePatch, ViewReadback, ViewRequest};

// Name of the progress event.
pub const PROGRESS_EVENT: &str = "render:progress";

// Environment variables of the idle trim (docs/APP.md, Idle trim): the milliseconds without a renderer call after which the engine releases its scratch (Trim::Scratch), and after which it releases its scene's layers and tables too (Trim::Scene).
pub const IDLE_TRIM_VAR: &str = "LENSED_IDLE_TRIM_MS";
pub const IDLE_RELEASE_VAR: &str = "LENSED_IDLE_RELEASE_MS";
pub const IDLE_TRIM_MS: u64 = 3000;
pub const IDLE_RELEASE_MS: u64 = 30000;

// The milliseconds since the process started at the end of the last renderer call, and the trim level done since it (0 none, 1 scratch, 2 scene).
static LAST_USE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TRIMMED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

// The milliseconds of an idle trim variable, or its default when it is unset or not a number; 0 turns that trim off.
fn idle_ms(var: &str, default: u64) -> u64 {
    std::env::var(var).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

// Trims the engine while the app is idle: a thread looks every 500 ms and, once no renderer call has run for the trim time, releases the scratch (Trim::Scratch), and after the release time the scene's layers and tables too (Trim::Scene).
// It takes the renderer only when it is free, so it never waits behind a frame.
fn start_idle_trim(renderer: Arc<Mutex<Renderer>>) {
    let (trim_ms, release_ms) = (idle_ms(IDLE_TRIM_VAR, IDLE_TRIM_MS), idle_ms(IDLE_RELEASE_VAR, IDLE_RELEASE_MS));
    if trim_ms == 0 && release_ms == 0 {
        return;
    }
    let _ = std::thread::Builder::new().name("lensed idle trim".into()).spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let idle = now_ms().saturating_sub(LAST_USE_MS.load(Ordering::Relaxed));
        let done = TRIMMED.load(Ordering::Relaxed);
        let level = if release_ms > 0 && idle >= release_ms { 2 } else if trim_ms > 0 && idle >= trim_ms { 1 } else { 0 };
        if level <= done {
            continue;
        }
        if let Ok(mut r) = renderer.try_lock() {
            let _ = catch_unwind(AssertUnwindSafe(|| r.trim(if level == 2 { lensed_session::Trim::Scene } else { lensed_session::Trim::Scratch })));
            TRIMMED.store(level, Ordering::Relaxed);
        }
    });
}

pub struct NativeState {
    renderer: Arc<Mutex<Renderer>>,
    cancel: Arc<AtomicBool>,
    // The viewport's progress handle (Viewport::progress), read and superseded without the renderer's lock.
    view_progress: Progress,
    // The viewport's frame server, started by the first lensed_view_begin.
    frames: Mutex<Option<frame_server::FrameServer>>,
}

impl NativeState {
    // The state of an app whose repository (or packaged resources) is at `base` and that writes to `folders`.
    pub fn new(base: PathBuf, folders: crate::Folders) -> NativeState {
        let renderer = Renderer::with_folders(base, folders);
        let view_progress = renderer.viewport.progress();
        let renderer = Arc::new(Mutex::new(renderer));
        start_idle_trim(renderer.clone());
        NativeState { renderer, cancel: Arc::new(AtomicBool::new(false)), view_progress, frames: Mutex::new(None) }
    }

    // Cancels the frames in flight, the viewport's and the Render dialog's, as the app quits; returns true when the renderer was free within `wait`.
    pub fn stop(&self, wait: std::time::Duration) -> bool {
        self.cancel.store(true, Ordering::SeqCst);
        self.view_progress.set_cancel_grace(0);
        self.view_progress.supersede();
        let deadline = std::time::Instant::now() + wait;
        loop {
            if self.renderer.try_lock().is_ok() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".into()
    }
}

// Runs f on the renderer on the calling thread; a panic drops the engine and becomes an error.
pub(crate) fn with_renderer<T>(renderer: &Mutex<Renderer>, f: impl FnOnce(&mut Renderer) -> Result<T, RenderError>) -> Result<T, RenderError> {
    let mut r = renderer.lock().unwrap_or_else(|p| p.into_inner());
    let out = catch_unwind(AssertUnwindSafe(|| f(&mut r)));
    crate::report::note_engine(r.info());
    // Every renderer call counts as activity for the idle trim.
    LAST_USE_MS.store(now_ms(), Ordering::Relaxed);
    TRIMMED.store(0, Ordering::Relaxed);
    match out {
        Ok(result) => result,
        Err(p) => {
            r.reset();
            Err(RenderError::new(format!("the native engine stopped ({}); the next render starts it again", panic_message(p.as_ref()))))
        }
    }
}

// Runs f on the renderer on a blocking thread, so the window stays responsive.
async fn on_renderer<T: Send + 'static>(
    renderer: Arc<Mutex<Renderer>>,
    f: impl FnOnce(&mut Renderer) -> Result<T, RenderError> + Send + 'static,
) -> Result<T, RenderError> {
    tauri::async_runtime::spawn_blocking(move || with_renderer(&renderer, f)).await.map_err(|e| RenderError::new(format!("native render task failed: {e}")))?
}

// Applies a change of the viewport's scene on the calling thread: records it on the viewport's progress handle first, so a frame in flight that does not show it is canceled (Progress::supersede), then runs f on the renderer.
pub fn view_change<T>(renderer: &Mutex<Renderer>, progress: &Progress, f: impl FnOnce(&mut Renderer) -> Result<T, RenderError>) -> Result<T, RenderError> {
    progress.supersede();
    with_renderer(renderer, f)
}

// As view_change on a blocking thread.
async fn on_view_change<T: Send + 'static>(
    state: &NativeState,
    f: impl FnOnce(&mut Renderer) -> Result<T, RenderError> + Send + 'static,
) -> Result<T, RenderError> {
    let (renderer, progress) = (state.renderer.clone(), state.view_progress.clone());
    tauri::async_runtime::spawn_blocking(move || view_change(&renderer, &progress, f)).await.map_err(|e| RenderError::new(format!("native render task failed: {e}")))?
}

// Starts a run: clears an earlier cancel and reports the engine, "" before its first render.
#[tauri::command]
pub async fn lensed_render_begin(state: State<'_, NativeState>) -> Result<Value, RenderError> {
    state.cancel.store(false, Ordering::SeqCst);
    let info = match state.renderer.try_lock() {
        Ok(r) => r.info().to_string(),
        Err(_) => return Err(RenderError::new("a native render is already running")),
    };
    Ok(json!({ "engine": info }))
}

// Asks the running render to stop at its next step.
// The render's session asks the flag between the engine's units of GPU work too (lensed_core::progress::with_cancel_check).
#[tauri::command]
pub fn lensed_render_cancel(state: State<'_, NativeState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

// Renders one frame of `scene` (a core/scene.js document, see render::Renderer::render_frame) with the dialog's `options` and writes its files.
#[tauri::command]
pub async fn lensed_render_frame(app: AppHandle, state: State<'_, NativeState>, scene: Value, options: FrameOptions) -> Result<FrameResult, RenderError> {
    let cancel = state.cancel.clone();
    on_renderer(state.renderer.clone(), move |r| {
        r.render_frame(&scene, &options, &|| cancel.load(Ordering::SeqCst), &mut |p| {
            let _ = app.emit(PROGRESS_EVENT, p);
        })
    })
    .await
}

// Writes the STMaps of the scene's rig that `options` asks for.
#[tauri::command]
pub async fn lensed_render_stmaps(app: AppHandle, state: State<'_, NativeState>, scene: Value, options: StmapOptions) -> Result<Vec<StmapFile>, RenderError> {
    let cancel = state.cancel.clone();
    on_renderer(state.renderer.clone(), move |r| {
        r.render_stmaps(&scene, &options, &|| cancel.load(Ordering::SeqCst), &mut |p| {
            let _ = app.emit(PROGRESS_EVENT, p);
        })
    })
    .await
}

// Keeps a plate the page decoded itself: the raw body is little endian float32 RGB, rows top first, in the working space, with headers lensed-key, lensed-width, and lensed-height.
#[tauri::command]
pub async fn lensed_set_plate(state: State<'_, NativeState>, request: Request<'_>) -> Result<(), RenderError> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err(RenderError::new("lensed_set_plate takes the plate as a raw body")) };
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).map(String::from);
    let key = header("lensed-key").ok_or_else(|| RenderError::new("lensed_set_plate needs a lensed-key header"))?;
    let size = |k: &str| header(k).and_then(|v| v.parse::<u32>().ok()).ok_or_else(|| RenderError::new(format!("lensed_set_plate needs a {k} header")));
    let (width, height) = (size("lensed-width")?, size("lensed-height")?);
    let bytes = bytes.clone();
    on_renderer(state.renderer.clone(), move |r| {
        let image = render::plate_from_bytes(width, height, &bytes).map_err(RenderError::new)?;
        r.set_page_plate(key, image);
        Ok(())
    })
    .await
}

// Starts the native viewport: creates the engine when there is none and starts the frame server, and reports {engine, frameUrl, progressUrl}, both URLs null when the server could not start (frames then come through lensed_view_frame, and no progress is served).
// A failure here makes the page draw with the browser engine.
#[tauri::command]
pub async fn lensed_view_begin(state: State<'_, NativeState>) -> Result<Value, RenderError> {
    let (engine, progress) = on_renderer(state.renderer.clone(), |r| {
        r.start_engine(&mut |_| {})?;
        Ok((r.info().to_string(), r.viewport.progress()))
    })
    .await?;
    let mut frames = state.frames.lock().unwrap_or_else(|p| p.into_inner());
    if frames.is_none() {
        match frame_server::start(state.renderer.clone(), progress) {
            Ok(server) => *frames = Some(server),
            Err(e) => log::warn!("native viewport frame server: {e}"),
        }
    }
    Ok(json!({ "engine": engine, "frameUrl": frames.as_ref().map(|f| f.url()), "progressUrl": frames.as_ref().map(|f| f.progress_url()) }))
}

// Applies a scene change of the viewport: {rig, emitters, frame}, fields left out keep their value; the scene is packed on the next frame.
#[tauri::command]
pub async fn lensed_view_scene(state: State<'_, NativeState>, patch: ScenePatch) -> Result<(), RenderError> {
    on_view_change(&state, move |r| r.viewport.set_scene(&patch)).await
}

// Sets the viewport's plate from a raw body of little endian float32 RGB with headers lensed-width and lensed-height; an empty body clears it.
#[tauri::command]
pub async fn lensed_view_plate(state: State<'_, NativeState>, request: Request<'_>) -> Result<(), RenderError> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err(RenderError::new("lensed_view_plate takes the plate as a raw body")) };
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u32>().ok());
    let (width, height) = (header("lensed-width").unwrap_or(0), header("lensed-height").unwrap_or(0));
    let bytes = bytes.clone();
    on_view_change(&state, move |r| {
        let plate = if bytes.is_empty() { None } else { Some(render::plate_from_bytes(width, height, &bytes).map_err(RenderError::new)?) };
        r.viewport.set_plate(plate);
        Ok(())
    })
    .await
}

// Sets the viewport's depth layers from a scene's inputs.depth with absolute paths (docs/SCENE.md), read natively at the viewport's frame; null clears them.
#[tauri::command]
pub async fn lensed_view_depth(state: State<'_, NativeState>, depth: Option<Value>) -> Result<(), RenderError> {
    on_view_change(&state, move |r| r.viewport.set_depth(depth)).await
}

// Draws one display frame of the viewport with `view` and returns it as raw bytes: a 32 byte header and the RGBA8 pixels (viewport::ViewFrame::to_bytes).
// The page uses it only when the frame server did not start, since a command's raw response is about four times slower than the loopback server for a 1200 by 800 frame.
#[tauri::command]
pub async fn lensed_view_frame(state: State<'_, NativeState>, view: ViewRequest) -> Result<Response, RenderError> {
    let frame = on_renderer(state.renderer.clone(), move |r| {
        let progress = r.viewport.progress();
        progress.begin(None);
        let drawn = r.view_frame(&view);
        progress.end();
        drawn
    })
    .await?;
    Ok(Response::new(frame.to_bytes()))
}

// Reads back the viewport's linear composite with `view` at `exposure` stops (0 when left out) and returns its sum and peak, for the peak readout.
#[tauri::command]
pub async fn lensed_view_readback(state: State<'_, NativeState>, view: ViewRequest, exposure: Option<f64>) -> Result<ViewReadback, RenderError> {
    on_renderer(state.renderer.clone(), move |r| {
        r.viewport.progress().begin(None);
        let read = r.view_readback(&view, exposure.unwrap_or(0.0)).map(|(stats, _)| stats);
        r.viewport.progress().end();
        read
    })
    .await
}

// Id of the View menu's check item that switches the viewport between the native and the browser engine (lib.rs build_menu).
pub const VIEW_MENU_ID: &str = "native-viewport";

// Sets the check mark of the View menu's native viewport item to the mode the page draws in.
#[tauri::command]
pub fn lensed_view_mode(app: AppHandle, native: bool) -> Result<(), RenderError> {
    let menu = app.menu().ok_or_else(|| RenderError::new("no menu"))?;
    let item = menu.get(VIEW_MENU_ID).or_else(|| menu.items().ok()?.into_iter().find_map(|i| i.as_submenu().and_then(|s| s.get(VIEW_MENU_ID))));
    if let Some(check) = item.as_ref().and_then(|i| i.as_check_menuitem()) {
        check.set_checked(native).map_err(|e| RenderError::new(e.to_string()))?;
    }
    Ok(())
}

// Value of a percent encoded query parameter.
pub(crate) fn query_param(query: &str, key: &str) -> Option<String> {
    let raw = query.split('&').find_map(|kv| kv.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))?;
    let b = raw.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::query_param;

    #[test]
    fn query_params_are_percent_decoded() {
        assert_eq!(query_param("a=1&view=%7B%22x%22%3A1%7D", "view").as_deref(), Some(r#"{"x":1}"#));
        assert_eq!(query_param("view=a+b%2", "view").as_deref(), Some("a b%2"));
        assert_eq!(query_param("views=1", "view"), None);
    }
}
