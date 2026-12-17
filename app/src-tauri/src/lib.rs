// Tauri shell for lensed.
// Serves the page and the API routes that need no Python library from a loopback server (server.rs) against the repo (development) or the bundled resources (packaged), and opens the main window at its URL.
// Starts the serve.py sidecar the first time a request needs one of its libraries (python.rs).
// Owns the native menu and the web view settings of each platform: the WebView2 browser arguments WebGPU needs on Windows, the WebKitGTK WebGPU feature on Linux, and the remote debugging switch.
// Registers the native render commands of native/mod.rs, which draw the Render dialog's frames with the lensed-gpu engine in process.
// Registers the scene file commands of files.rs and holds back closing the window or quitting while the page has unsaved changes.

pub mod files;
pub mod native;
pub mod python;
pub mod report;
pub mod server;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

#[cfg(target_os = "macos")]
use tauri::menu::PredefinedMenuItem;
use tauri::menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

const GIT_COMMIT: &str = env!("LENSED_GIT_COMMIT");

// Name of the event that carries each step of the sidecar's start to the page (python::Status).
const SIDECAR_EVENT: &str = "sidecar:status";

// The shell's server with the port it answers on, for the lensed_api command, the stop on exit, and the About menu item.
struct ShellState {
    shell: Arc<server::Shell>,
    port: u16,
}

// Returns where the page is served from and serve.py runs against: the development repository, or the "repo" folder of the packaged resources.
// Both layouts are identical, and everything downstream (python lookup, cwd) takes this one path.
// A debug build (cargo run, tauri dev) prefers the repository over the copy of the bundle resources that tauri dev places next to the debug binary.
// A release build (tauri build) prefers the packaged resources.
// Either way the other location is tried as a fallback.
fn find_base(app: &tauri::App) -> Result<PathBuf, String> {
    let dev_candidate = dev_repo();
    let resource_candidate = app.path().resource_dir().ok().map(|dir| dir.join("repo"));

    let order: Vec<&PathBuf> = if cfg!(debug_assertions) {
        [dev_candidate.as_ref(), resource_candidate.as_ref()].into_iter().flatten().collect()
    } else {
        [resource_candidate.as_ref(), dev_candidate.as_ref()].into_iter().flatten().collect()
    };
    for candidate in &order {
        if candidate.join("serve.py").is_file() {
            return Ok((*candidate).clone());
        }
    }
    Err("Cannot find serve.py in the development repository or the app resources".into())
}

// The development repository: in a debug build the folder two levels above this crate (<repo>/app/src-tauri), else the first folder holding serve.py from the executable's folder upward.
// A release build carries no path of the machine it was built on.
fn dev_repo() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        Some(repo.canonicalize().unwrap_or(repo))
    }
    #[cfg(not(debug_assertions))]
    {
        std::env::current_exe().ok().and_then(|exe| exe.parent().and_then(serve_py_above))
    }
}

// The first folder holding serve.py in `start` or a folder above it.
#[cfg_attr(debug_assertions, allow(dead_code))]
fn serve_py_above(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|d| d.join("serve.py").is_file()).map(Path::to_path_buf)
}

// The folders the app writes to (docs/APP.md, User folders).
#[derive(Clone, Debug, PartialEq)]
pub struct Folders {
    // The project folder: uploaded plates, imported video, the startup scene, and gallery previews the app stores.
    pub project: PathBuf,
    // The folder a relative output path resolves against.
    pub output_root: PathBuf,
    // The folder of files the app can write again, such as the sidecar's byte code.
    pub cache: PathBuf,
    // Whether the app runs from its packaged resources, which it only reads.
    pub packaged: bool,
}

impl Folders {
    // The folders of a run from a repository at `base`: `project/` in it, and relative outputs under it.
    pub fn of_repo(base: &Path) -> Folders {
        Folders { project: base.join("project"), output_root: base.to_path_buf(), cache: base.to_path_buf(), packaged: false }
    }

    // The folders of an app whose page and serve.py are at `base`.
    // When `base` is the "repo" folder of the packaged resources and the user's folders are known, the project folder and relative outputs go to `files` and the cache to `data`; otherwise they stay in the repository.
    pub fn choose(base: &Path, resources: Option<&Path>, files: Option<&Path>, data: Option<&Path>) -> Folders {
        match (resources, files, data) {
            (Some(resources), Some(files), Some(data)) if base == resources.join("repo") => {
                Folders { project: files.join("project"), output_root: files.to_path_buf(), cache: data.to_path_buf(), packaged: true }
            }
            _ => Folders::of_repo(base),
        }
    }
}

// The folder of the user's files in a packaged app: "Lensed" in the home folder on Windows, the app's local data folder elsewhere.
// The Windows uninstaller's "Delete the application data" removes the local data folder, so no render or plate goes there.
fn user_files(app: &tauri::App) -> Option<PathBuf> {
    if cfg!(windows) { app.path().home_dir().ok().map(|home| home.join("Lensed")) } else { app.path().app_local_data_dir().ok() }
}

// The interpreter of the sidecar's environment, relative to host/py/.venv: Scripts/python.exe on Windows, bin/python elsewhere.
#[cfg(windows)]
const VENV_PYTHON: &[&str] = &["Scripts", "python.exe"];
#[cfg(not(windows))]
const VENV_PYTHON: &[&str] = &["bin", "python"];

// The command started when the environment's interpreter is absent: the py launcher on Windows, python3 on the PATH elsewhere.
#[cfg(windows)]
const FALLBACK_PYTHON: &str = "py";
#[cfg(not(windows))]
const FALLBACK_PYTHON: &str = "python3";

// The command Help > Open log folder starts on the log folder.
#[cfg(windows)]
const FILE_MANAGER: &str = "explorer";
#[cfg(target_os = "macos")]
const FILE_MANAGER: &str = "open";
#[cfg(all(unix, not(target_os = "macos")))]
const FILE_MANAGER: &str = "xdg-open";

// The command Help > Report a problem starts on the new issue URL, which opens it in the default browser.
const URL_OPENER: &str = FILE_MANAGER;

// The path of the environment's interpreter under base.
pub(crate) fn venv_python(base: &Path) -> PathBuf {
    VENV_PYTHON.iter().fold(base.join("host").join("py").join(".venv"), |path, part| path.join(part))
}

// The interpreter a packaged app carries, relative to host/py/python.
#[cfg(windows)]
const PACKAGED_PYTHON: &[&str] = &["python.exe"];
#[cfg(not(windows))]
const PACKAGED_PYTHON: &[&str] = &["bin", "python3"];

// The path of the packaged interpreter under base.
fn packaged_python(base: &Path) -> PathBuf {
    PACKAGED_PYTHON.iter().fold(base.join("host").join("py").join("python"), |path, part| path.join(part))
}

// The sidecar's interpreter: the packaged interpreter, else the environment's interpreter, else FALLBACK_PYTHON.
pub(crate) fn find_python(base: &Path) -> PathBuf {
    [packaged_python(base), venv_python(base)].into_iter().find(|c| c.is_file()).unwrap_or_else(|| PathBuf::from(FALLBACK_PYTHON))
}

pub(crate) fn pick_free_port() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    // Dropping the listener frees the port; serve.py binds it right after.
    drop(listener);
    Ok(port)
}

// The last `lines` lines of a log file, or empty when it cannot be read.
pub(crate) fn log_tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

// The arguments of serve.py after its file name: the port, the project folder, and the output root.
pub(crate) fn sidecar_args(port: u16, folders: &Folders) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec![port.to_string().into(), "--project".into(), folders.project.clone().into_os_string()];
    args.extend(["--output-root".into(), folders.output_root.clone().into_os_string()]);
    args
}

// Spawns serve.py against base on port, with stdout and stderr appended to log_path, and the project folder and output root of `folders`.
// cwd is base, so serve.py's own relative paths (host/py, lenses) resolve exactly as in development.
// A packaged app's sidecar writes its Python byte code to `pycache` in the per user data folder, since the packaged resources are only read.
pub(crate) fn spawn_sidecar(base: &Path, port: u16, log_path: &Path, folders: &Folders) -> Result<Child, String> {
    if let Some(dir) = log_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create the log folder {}: {e}", dir.display()))?;
    }
    let log_file = std::fs::File::create(log_path).map_err(|e| format!("Cannot create the sidecar log {}: {e}", log_path.display()))?;
    let log_file_err = log_file.try_clone().map_err(|e| format!("Cannot duplicate the sidecar log handle: {e}"))?;

    let mut command = Command::new(find_python(base));
    // serve.py has no --host flag: it always binds 127.0.0.1 (BIND_ADDRESS in serve.py), so only the port is passed.
    command.arg("serve.py").args(sidecar_args(port, folders)).current_dir(base).stdout(Stdio::from(log_file)).stderr(Stdio::from(log_file_err));
    if folders.packaged {
        command.env("PYTHONPYCACHEPREFIX", folders.cache.join("pycache"));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: python.exe is a console subsystem binary, so without this a console window flashes open.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        clear_inherited_dll_directory();
    }
    #[cfg(target_os = "linux")]
    end_with_parent(&mut command);
    // macOS has no signal for a parent's end, so serve.py watches for the end of this process.
    #[cfg(target_os = "macos")]
    command.args(["--end-with", &std::process::id().to_string()]);

    let child = command.spawn().map_err(|e| format!("Cannot start the sidecar ({}): {e}", log_path.display()))?;
    #[cfg(windows)]
    tie_to_app_lifetime(&child);
    Ok(child)
}

// Resets the DLL directory this process inherited from the host that started it, so the sidecar does not inherit it in turn.
// Nuke sets its install folder as the DLL directory (SetDllDirectoryW), and a child process inherits that setting.
// usd-core's usd_ms.dll then loads Nuke's tbb12.dll and tbbmalloc.dll instead of its own and fails to initialize, so the sidecar loses EXR and USD.
#[cfg(windows)]
fn clear_inherited_dll_directory() {
    // SAFETY: SetDllDirectoryW with a null pointer restores the default DLL search order and reads no memory.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(std::ptr::null());
    }
}

// Gives the window the large icon of the executable's icon resource, which the taskbar and Alt+Tab show.
// The window otherwise has only its small icon, and the taskbar then shows the icon Explorer cached for the executable's path, which can be an earlier build's.
#[cfg(windows)]
fn set_large_icon(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CYICON, SendMessageW, WM_SETICON,
    };
    // The icon resource id tauri-build gives the bundle icon (32512, IDI_APPLICATION).
    const ICON_ID: usize = 32512;
    // SAFETY: plain Win32 calls; the module handle is this executable's and hwnd is the live main window.
    unsafe {
        let icon = LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            ICON_ID as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        );
        if !icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
        }
    }
}

// Puts the sidecar in a job object that Windows ends when the app's last handle to it closes, which happens however the app ends.
// Without it, an app ended from outside (Task Manager, a crash, a host that terminates it) leaves the sidecar running, since the exit handler that kills it never runs.
// The job handle is kept open for the life of the app on purpose.
#[cfg(windows)]
fn tie_to_app_lifetime(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    // SAFETY: plain Win32 calls on a job handle created here and the child's process handle, which is valid while `child` lives.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const std::ffi::c_void, size) == 0 {
            return;
        }
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
    }
}

// Has the kernel send the sidecar SIGKILL when the thread that started it ends, which happens however the app ends.
// The signal follows the thread that started the sidecar, a thread of the shell's server or of a command, which can end before the app does, so python::Python starts every sidecar from one thread that lives as long as the app.
#[cfg(target_os = "linux")]
fn end_with_parent(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: prctl is async signal safe and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

// Whether to turn on the web view's remote debugging this run: always in a debug build, otherwise only when the environment asks for it.
// Packaged builds use this to run the same automated verification as development, without leaving a debug port open for ordinary users.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn remote_debug_requested() -> bool {
    cfg!(debug_assertions) || std::env::var_os("LENSED_REMOTE_DEBUG").is_some()
}

// The host link file named by `--link <path>` on the command line: a host such as the Nuke node (plugins/nuke/lensed_link.py) starts the app on a .lensedlink.json, and the page opens it (host/web/app.js openLink).
fn link_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--link" {
            return args.next();
        }
        if let Some(path) = arg.strip_prefix("--link=") {
            return Some(path.to_string());
        }
    }
    None
}

// Percent encoding of a query parameter value: everything but the unreserved characters of RFC 3986.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// The remote debugging port of this run, when remote_debug_requested: the port LENSED_REMOTE_DEBUG names, else a free one.
// App windows share one WebView2 browser process only when they pass it the same options, so tests that open several windows give them one port.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn remote_debug_port() -> Option<u16> {
    if !remote_debug_requested() {
        return None;
    }
    std::env::var("LENSED_REMOTE_DEBUG").ok().and_then(|v| v.parse::<u16>().ok()).filter(|&p| p > 0).or_else(|| pick_free_port().ok())
}

// Sets the environment WebView2 reads when it creates its first environment: WebGPU on, and the remote debugging port.
// Must run before Builder::default(), while the process is single threaded.
#[cfg(windows)]
fn configure_web_view_environment() {
    let mut browser_args = String::from("--enable-unsafe-webgpu --enable-features=WebGPU");
    if let Some(debug_port) = remote_debug_port() {
        browser_args.push_str(&format!(" --remote-debugging-port={debug_port}"));
        eprintln!("WebView2 remote debugging on http://127.0.0.1:{debug_port}/json");
    }
    // SAFETY: single threaded, before any other thread or the webview environment exists.
    unsafe {
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", browser_args);
    }
}

// Sets the environment WebKitGTK reads when it creates its first web view: the WebKit inspector's HTTP server on the remote debugging port.
// Must run before Builder::default(), while the process is single threaded.
#[cfg(target_os = "linux")]
fn configure_web_view_environment() {
    if let Some(debug_port) = remote_debug_port() {
        eprintln!("WebKit remote inspector on http://127.0.0.1:{debug_port}/");
        // SAFETY: single threaded, before any other thread or web view exists.
        unsafe {
            std::env::set_var("WEBKIT_INSPECTOR_HTTP_SERVER", format!("127.0.0.1:{debug_port}"));
        }
    }
}

// WKWebView has no environment switches: WebGPU follows the system's WebKit, and the page is inspectable from Safari when devtools are on.
#[cfg(target_os = "macos")]
fn configure_web_view_environment() {}

// Turns on the WebKit feature named WebGPU in the main window's settings, when this WebKitGTK has that feature, and then loads url.
// webkit2gtk 2.0 binds the WebKitGTK 2.40 API, so the feature list of WebKitGTK 2.42 is declared here.
#[cfg(target_os = "linux")]
fn open_with_webgpu(window: &tauri::WebviewWindow, url: tauri::Url) {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use webkit2gtk::WebViewExt;
    use webkit2gtk::glib::object::ObjectType;
    unsafe extern "C" {
        fn webkit_settings_get_all_features() -> *mut c_void;
        fn webkit_feature_list_get_length(list: *mut c_void) -> usize;
        fn webkit_feature_list_get(list: *mut c_void, index: usize) -> *mut c_void;
        fn webkit_feature_list_unref(list: *mut c_void);
        fn webkit_feature_get_identifier(feature: *mut c_void) -> *const c_char;
        fn webkit_settings_get_feature_enabled(settings: *mut c_void, feature: *mut c_void) -> c_int;
        fn webkit_settings_set_feature_enabled(settings: *mut c_void, feature: *mut c_void, enabled: c_int);
    }
    let page = url.to_string();
    let result = window.with_webview(move |webview| {
        let view = webview.inner();
        let state = view.settings().and_then(|settings| unsafe {
            // SAFETY: the feature list is owned here and released below; the settings object lives as long as `settings`.
            let list = webkit_settings_get_all_features();
            let mut state = None;
            for i in 0..webkit_feature_list_get_length(list) {
                let feature = webkit_feature_list_get(list, i);
                if CStr::from_ptr(webkit_feature_get_identifier(feature)).to_bytes() == b"WebGPU" {
                    let ptr = settings.as_ptr() as *mut c_void;
                    let was_on = webkit_settings_get_feature_enabled(ptr, feature) != 0;
                    webkit_settings_set_feature_enabled(ptr, feature, 1);
                    state = Some(was_on);
                    break;
                }
            }
            webkit_feature_list_unref(list);
            state
        });
        match state {
            Some(false) => eprintln!("lensed: WebKitGTK WebGPU feature turned on"),
            Some(true) => eprintln!("lensed: WebKitGTK WebGPU feature is on"),
            None => eprintln!("lensed: this WebKitGTK has no WebGPU feature"),
        }
        view.load_uri(&page);
    });
    if result.is_err() {
        let _ = window.navigate(url);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    configure_web_view_environment();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // The log file lensed.log in the app log folder (docs/APP.md, Log): warnings and errors in a release build, and this crate's own messages, which add standard output in a debug build.
            let mut log_builder = tauri_plugin_log::Builder::default()
                .clear_targets()
                .target(tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir { file_name: Some(report::LOG_NAME.into()) }))
                .max_file_size(report::LOG_MAX_BYTES)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(report::LOG_KEEP))
                .level(if cfg!(debug_assertions) { log::LevelFilter::Info } else { log::LevelFilter::Warn })
                .level_for("app_lib", log::LevelFilter::Info);
            if cfg!(debug_assertions) {
                log_builder = log_builder.target(tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout));
            }
            app.handle().plugin(log_builder.build())?;
            // The crash note of a panic and the marker of a run in progress (report.rs), which tell the page whether the last run ended unexpectedly.
            report::start(&report::log_dir(app.handle()), &app.package_info().version.to_string());
            log::info!("Lensed {} started", report::version_text(&app.package_info().version.to_string()));

            let base = find_base(app).inspect_err(|e| fatal_dialog(app, e))?;
            let resources = app.path().resource_dir().ok();
            let data = app.path().app_local_data_dir().ok();
            let folders = Folders::choose(&base, resources.as_deref(), user_files(app).as_deref(), data.as_deref());
            app.manage(native::NativeState::new(base.clone(), folders.clone()));
            app.manage(files::FilesState::default());

            let log_path = app.path().app_log_dir().unwrap_or_else(|_| std::env::temp_dir().join("lensed")).join("sidecar.log");

            let shell = Arc::new(server::Shell::with_folders(base, log_path, folders));
            let handle = app.handle().clone();
            shell.python.on_status(move |status| {
                let _ = handle.emit(SIDECAR_EVENT, status);
            });
            let port = server::start(shell.clone()).map_err(|e| {
                let msg = format!("Cannot serve the page on a loopback port: {e}");
                fatal_dialog(app, &msg);
                msg
            })?;
            app.manage(ShellState { shell, port });

            let url = match link_arg() {
                Some(link) => format!("http://127.0.0.1:{port}/?link={}", percent_encode(&link)),
                None => format!("http://127.0.0.1:{port}/"),
            };
            let page_url: tauri::Url = url.parse().map_err(|e| format!("Bad page URL: {e}"))?;
            // On Linux the window opens on a blank page and loads the page once its WebKit settings are made (open_with_webgpu).
            let first_url = if cfg!(target_os = "linux") { "about:blank".parse().map_err(|e| format!("Bad URL: {e}"))? } else { page_url.clone() };
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(first_url))
                .title("Lensed")
                .inner_size(1800.0, 1100.0)
                .background_color(tauri::webview::Color(18, 18, 18, 255))
                .build()?;
            #[cfg(windows)]
            if let Ok(hwnd) = window.hwnd() {
                set_large_icon(hwnd.0 as _);
            }
            #[cfg(target_os = "linux")]
            open_with_webgpu(&window, page_url);
            #[cfg(target_os = "macos")]
            let _ = (window, page_url);

            build_menu(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            lensed_api,
            native::lensed_render_begin,
            native::lensed_render_cancel,
            native::lensed_render_frame,
            native::lensed_render_stmaps,
            native::lensed_set_plate,
            native::lensed_view_begin,
            native::lensed_view_scene,
            native::lensed_view_plate,
            native::lensed_view_depth,
            native::lensed_view_frame,
            native::lensed_view_readback,
            native::lensed_view_mode,
            files::lensed_file_save_dialog,
            files::lensed_file_open_dialog,
            files::lensed_file_write,
            files::lensed_document_state,
            files::lensed_ask_unsaved,
            files::lensed_close_window,
            files::lensed_confirm,
            lensed_show_packs_folder,
            report::lensed_diagnostics,
            report::lensed_open_issue,
            report::lensed_copy_text,
            report::lensed_last_run
        ])
        .on_menu_event(|app_handle, event| handle_menu_event(app_handle, event.id().as_ref()))
        // Closing the main window with unsaved changes asks the page first (files::hold_and_ask).
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && files::hold_and_ask(window.app_handle())
            {
                api.prevent_close();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| match event {
            // Quitting with unsaved changes asks the page first, as closing the window does.
            tauri::RunEvent::ExitRequested { api, .. } => {
                if files::hold_and_ask(app_handle) {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                // A frame in flight stops at its next unit of GPU work, so the process does not end while the engine's thread still drives the GPU.
                if let Some(state) = app_handle.try_state::<native::NativeState>() {
                    state.stop(std::time::Duration::from_secs(5));
                }
                kill_sidecar(app_handle);
                report::finish(&report::log_dir(app_handle));
            }
            _ => {}
        });
}

fn kill_sidecar(app_handle: &tauri::AppHandle) {
    if let Some(state) = app_handle.try_state::<ShellState>() {
        state.shell.python.stop();
    }
}

// Answers one API request with a JSON body and a JSON answer, as the shell's server answers it: {status, body, python}.
// `python` is the number of times the sidecar has started when the answer came from it, else null.
// The page calls it through host/web/io/transport.js; requests with a binary body or a binary answer go to the server instead.
#[tauri::command]
async fn lensed_api(state: tauri::State<'_, ShellState>, method: String, target: String, body: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    let shell = state.shell.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut request = lensed_session::api::Request::new(&method, &target);
        if let Some(body) = &body {
            request.headers.push(("content-type".into(), "application/json".into()));
            request.body = serde_json::to_vec(body).unwrap_or_default();
        }
        let (response, from_python) = shell.answer(request, &target);
        let parsed = serde_json::from_slice::<serde_json::Value>(&response.body)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&response.body).into_owned()));
        serde_json::json!({ "status": response.status, "body": parsed, "python": from_python.then(|| shell.python.starts()) })
    })
    .await
    .map_err(|e| format!("the API task failed: {e}"))
}

// Opens the packs folder of the user lens folder (docs/PACKS.md, Folders) in the platform's file manager, making it first when it is missing; returns its path.
#[tauri::command]
fn lensed_show_packs_folder(state: tauri::State<'_, ShellState>) -> Result<String, String> {
    let user = state.shell.api.library.roots.user.clone().ok_or("no user lens folder on this machine: APPDATA (Windows) or HOME is not set")?;
    let dir = user.join("packs");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Command::new(FILE_MANAGER).arg(&dir).spawn().map_err(|e| format!("{FILE_MANAGER}: {e}"))?;
    Ok(dir.to_string_lossy().into_owned())
}

// A blocking native error dialog, used for the few failures that happen before any window exists (a release build has no console, per main.rs's windows_subsystem, so this is the only way to tell the user).
fn fatal_dialog(app: &tauri::App, message: &str) {
    eprintln!("lensed: {message}");
    app.dialog().message(message).title("Lensed could not start").kind(MessageDialogKind::Error).blocking_show();
}

fn build_menu(app: &tauri::App) -> tauri::Result<()> {
    // The shortcuts are also handled by the page, which runs a command the menu and the page both report once (host/web/app.js fileCommand).
    let file_menu = SubmenuBuilder::new(app, "File")
        .item(&MenuItemBuilder::with_id("new-scene", "New").build(app)?)
        .item(&MenuItemBuilder::with_id("open", "Open...").accelerator("CmdOrCtrl+O").build(app)?)
        .item(&MenuItemBuilder::with_id("save", "Save").accelerator("CmdOrCtrl+S").build(app)?)
        .item(&MenuItemBuilder::with_id("save-as", "Save As...").accelerator("CmdOrCtrl+Shift+S").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("open-lens", "Open Lens...").build(app)?)
        .item(&MenuItemBuilder::with_id("save-lens", "Save Lens").build(app)?)
        .item(&MenuItemBuilder::with_id("save-lens-as", "Save Lens As...").build(app)?)
        .item(&MenuItemBuilder::with_id("install-pack", "Install Lens Pack...").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("render", "Render").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit").accelerator("CmdOrCtrl+Q").build(app)?)
        .build()?;

    let view_menu = SubmenuBuilder::new(app, "View")
        .item(&MenuItemBuilder::with_id("reload", "Reload").build(app)?)
        .item(&MenuItemBuilder::with_id("devtools", "Developer tools").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("fit", "Fit").build(app)?)
        .item(&MenuItemBuilder::with_id("actual-size", "Actual size").build(app)?)
        .separator()
        .item(&CheckMenuItemBuilder::with_id(native::VIEW_MENU_ID, "Native viewport").checked(false).build(app)?)
        .build()?;

    let help_menu = SubmenuBuilder::new(app, "Help")
        .item(&MenuItemBuilder::with_id("report-problem", "Report a problem").build(app)?)
        .item(&MenuItemBuilder::with_id("copy-diagnostics", "Copy diagnostics").build(app)?)
        .item(&MenuItemBuilder::with_id("open-log-folder", "Open log folder").build(app)?)
        .item(&MenuItemBuilder::with_id("about", "About").build(app)?)
        .build()?;

    // macOS shows the first submenu as the application menu and routes the clipboard keys of the page through the Edit menu's items.
    #[cfg(target_os = "macos")]
    let menu = {
        let app_menu = SubmenuBuilder::new(app, "Lensed")
            .item(&MenuItemBuilder::with_id("about", "About Lensed").build(app)?)
            .separator()
            .item(&PredefinedMenuItem::hide(app, None)?)
            .item(&PredefinedMenuItem::hide_others(app, None)?)
            .item(&PredefinedMenuItem::show_all(app, None)?)
            .separator()
            .item(&MenuItemBuilder::with_id("quit", "Quit Lensed").accelerator("CmdOrCtrl+Q").build(app)?)
            .build()?;
        let edit_menu = SubmenuBuilder::new(app, "Edit")
            .item(&PredefinedMenuItem::undo(app, None)?)
            .item(&PredefinedMenuItem::redo(app, None)?)
            .separator()
            .item(&PredefinedMenuItem::cut(app, None)?)
            .item(&PredefinedMenuItem::copy(app, None)?)
            .item(&PredefinedMenuItem::paste(app, None)?)
            .item(&PredefinedMenuItem::select_all(app, None)?)
            .build()?;
        MenuBuilder::new(app).item(&app_menu).item(&file_menu).item(&edit_menu).item(&view_menu).item(&help_menu).build()?
    };
    #[cfg(not(target_os = "macos"))]
    let menu = MenuBuilder::new(app).item(&file_menu).item(&view_menu).item(&help_menu).build()?;
    app.set_menu(menu)?;
    Ok(())
}

// File > New, Open, Save, Save As, Open Lens, Save Lens, Save Lens As, Install Lens Pack, Render, View > Fit, Actual size, Native viewport, and Help > Report a problem, Copy diagnostics act on the page, so these emit the event native.js's onAction picks up.
// The viewport listens for Native viewport (and sets the item's check mark through lensed_view_mode), Fit, and Actual size; app.js listens for the File items; host/web/report.js listens for the Help items, which need the page's part of the diagnostics.
// Everything else (reload, devtools, the log folder, about, quit) is shell level and handled here directly; Quit asks the page first while it has unsaved changes (RunEvent::ExitRequested in run).
fn handle_menu_event(app_handle: &tauri::AppHandle, id: &str) {
    match id {
        "reload" => {
            if let Some(window) = app_handle.get_webview_window("main") {
                let _ = window.eval("location.reload()");
            }
        }
        "devtools" => {
            if let Some(window) = app_handle.get_webview_window("main") {
                window.open_devtools();
            }
        }
        "open-log-folder" => {
            if let Some(state) = app_handle.try_state::<ShellState>()
                && let Some(dir) = state.shell.python.log_path().parent()
            {
                let _ = Command::new(FILE_MANAGER).arg(dir).spawn();
            }
        }
        "about" => {
            if let Some(state) = app_handle.try_state::<ShellState>() {
                let message = format!("Lensed {}\nCopyright 2026 Seth Josephson, Enrique De la Garza, and Jeff Hodges\nApache-2.0, see NOTICE\n\nCommit: {GIT_COMMIT}\nPort: {}\n{}", env!("CARGO_PKG_VERSION"), state.port, state.shell.python.summary().0.message);
                app_handle.dialog().message(message).title("About Lensed").blocking_show();
            }
        }
        "quit" => app_handle.exit(0),
        "new-scene" | "open" | "save" | "save-as" | "open-lens" | "save-lens" | "save-lens-as" | "install-pack" | "render" | "fit" | "actual-size" | "report-problem" | "copy-diagnostics" | native::VIEW_MENU_ID => {
            let _ = app_handle.emit("native:action", id);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{FALLBACK_PYTHON, Folders, find_python, percent_encode, serve_py_above, sidecar_args, venv_python};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_repository_is_found_above_the_executable() {
        let dir = std::env::temp_dir().join(format!("lensed-serve-above-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let exe_dir = dir.join("repo/app/src-tauri/target/release");
        std::fs::create_dir_all(&exe_dir).unwrap();
        assert_eq!(serve_py_above(&exe_dir), None);
        std::fs::write(dir.join("repo/serve.py"), "").unwrap();
        assert_eq!(serve_py_above(&exe_dir), Some(dir.join("repo")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_packaged_app_writes_to_the_user_folders() {
        let resources = Path::new("install/Lensed");
        let data = Path::new("appdata/com.lensed.app");
        let files = Path::new("home/Lensed");
        let packaged = Folders::choose(&resources.join("repo"), Some(resources), Some(files), Some(data));
        assert_eq!(packaged, Folders { project: files.join("project"), output_root: files.to_path_buf(), cache: data.to_path_buf(), packaged: true });
        let repo = Path::new("checkout/lensed");
        let dev = Folders { project: repo.join("project"), output_root: repo.to_path_buf(), cache: repo.to_path_buf(), packaged: false };
        assert_eq!(Folders::choose(repo, Some(resources), Some(files), Some(data)), dev);
        assert_eq!(Folders::choose(repo, None, Some(files), Some(data)), dev);
        assert_eq!(Folders::choose(&resources.join("repo"), Some(resources), None, Some(data)), Folders::of_repo(&resources.join("repo")));
    }

    #[test]
    fn the_sidecar_is_given_its_folders() {
        let data = Path::new("appdata/com.lensed.app");
        let folders = Folders { project: data.join("project"), output_root: data.to_path_buf(), cache: data.to_path_buf(), packaged: true };
        let args: Vec<String> = sidecar_args(8190, &folders).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let expected = ["8190".to_string(), "--project".into(), data.join("project").to_string_lossy().into_owned(), "--output-root".into(), data.to_string_lossy().into_owned()];
        assert_eq!(args, expected);
    }

    #[test]
    fn python_is_the_environment_interpreter_or_the_fallback() {
        let base = Path::new("repo");
        #[cfg(windows)]
        assert_eq!(venv_python(base), PathBuf::from("repo/host/py/.venv/Scripts/python.exe"));
        #[cfg(not(windows))]
        assert_eq!(venv_python(base), PathBuf::from("repo/host/py/.venv/bin/python"));
        assert_eq!(find_python(Path::new("no such folder")), PathBuf::from(FALLBACK_PYTHON));
    }

    #[test]
    fn link_path_is_percent_encoded() {
        assert_eq!(percent_encode("D:/shots/a b/Lens1.lensedlink.json"), "D%3A%2Fshots%2Fa%20b%2FLens1.lensedlink.json");
        assert_eq!(percent_encode("caf\u{e9}"), "caf%C3%A9");
    }
}
