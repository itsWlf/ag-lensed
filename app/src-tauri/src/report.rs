// Problem reports (docs/APP.md, Problem reports): the shell's part of the diagnostics text, the crash note a panic writes, the marker that tells a clean exit from an unexpected one, and the commands behind Help > Report a problem and Help > Copy diagnostics.
// The page adds its own part and formats the whole text (host/web/io/diagnostics.js); nothing here sends anything anywhere.
// Every text that leaves this module has its paths reduced to file names (reduce_paths).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

// The new issue page of the public repository; lensed_open_issue opens only URLs under it.
pub const ISSUE_URL: &str = "https://github.com/sethgjosephson/lensed/issues/new";

// The log file of the shell in the app log folder, without its extension (lensed.log), its size before it rotates, and the rotated files kept.
pub const LOG_NAME: &str = "lensed";
pub const LOG_MAX_BYTES: u128 = 1_000_000;
pub const LOG_KEEP: usize = 1;

// The lines of the log the diagnostics end with.
pub const LOG_TAIL_LINES: usize = 20;

// The files of a run in the log folder: the marker of a run in progress (one per process), the crash note of the last panic, and the crash note of the run before.
const MARKER_PREFIX: &str = "running-";
const MARKER_SUFFIX: &str = ".txt";
const CRASH: &str = "crash.txt";
const CRASH_PREVIOUS: &str = "crash-previous.txt";

// The longest panic message a crash note keeps, in characters.
const PANIC_CHARS: usize = 400;

// The adapter, backend, and layer format of the native engine as it last reported them, for a crash note and the diagnostics.
static ENGINE: Mutex<String> = Mutex::new(String::new());

// The state of the last run, read once at start (begin_run).
static LAST_RUN: Mutex<Option<LastRun>> = Mutex::new(None);

// The driver of the engine's adapter, read once (driver_text).
static DRIVER: Mutex<Option<(String, String)>> = Mutex::new(None);

// Records the engine's info string (native::render::Renderer::info); an empty string keeps the last one.
pub fn note_engine(info: &str) {
    if info.is_empty() {
        return;
    }
    if let Ok(mut engine) = ENGINE.try_lock()
        && *engine != info
    {
        *engine = info.to_string();
    }
}

fn engine_info() -> String {
    ENGINE.try_lock().map(|e| e.clone()).unwrap_or_default()
}

// The adapter name and the backend of an engine info string "adapter (Backend, Format)".
pub fn split_engine_info(info: &str) -> (String, String) {
    match info.rsplit_once(" (") {
        Some((adapter, rest)) => {
            let backend = rest.trim_end_matches(')').split(',').next().unwrap_or("").trim().to_string();
            (adapter.trim().to_string(), backend)
        }
        None => (info.trim().to_string(), String::new()),
    }
}

// What the last run left: whether it ended without the clean exit (a panic, a kill, a GPU driver crash), and its crash note if a panic wrote one.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LastRun {
    pub unclean: bool,
    pub note: Option<String>,
}

fn marker_name(pid: u32) -> String {
    format!("{MARKER_PREFIX}{pid}{MARKER_SUFFIX}")
}

// The process ids of the run markers in dir.
fn markers(dir: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_prefix(MARKER_PREFIX)?.strip_suffix(MARKER_SUFFIX)?.parse::<u32>().ok()))
        .collect()
}

// Starts a run in dir: reads what the last run left and writes this run's marker.
// A marker whose process no longer runs is a run that did not exit cleanly; a marker of a process that still runs (another window of Lensed) is left alone.
// The crash note of the last run moves to crash-previous.txt, so it is reported once.
pub fn begin_run(dir: &Path, pid: u32, alive: impl Fn(u32) -> bool, header: &str) -> LastRun {
    let mut unclean = false;
    for other in markers(dir) {
        if other != pid && alive(other) {
            continue;
        }
        unclean |= other != pid;
        let _ = std::fs::remove_file(dir.join(marker_name(other)));
    }
    let note = std::fs::read_to_string(dir.join(CRASH)).ok().filter(|n| !n.trim().is_empty());
    if note.is_some() {
        let _ = std::fs::remove_file(dir.join(CRASH_PREVIOUS));
        let _ = std::fs::rename(dir.join(CRASH), dir.join(CRASH_PREVIOUS));
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(marker_name(pid)), header);
    LastRun { unclean, note }
}

// Ends a run cleanly: removes this run's marker.
pub fn end_run(dir: &Path, pid: u32) {
    let _ = std::fs::remove_file(dir.join(marker_name(pid)));
}

// Whether the process pid runs.
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: plain Win32 calls on a handle opened and closed here.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

// The time as "YYYY-MM-DD HH:MM:SS UTC" from seconds since the Unix epoch (Hinnant's days_from_civil inverse, http://howardhinnant.github.io/date_algorithms.html).
pub fn utc_text(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// The version line of the diagnostics and the crash note: "0.1.1 (release, git abc1234)".
pub fn version_text(version: &str) -> String {
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    format!("{version} ({build}, git {})", crate::GIT_COMMIT)
}

// The text of a crash note.
pub fn crash_note(time: &str, version: &str, message: &str, location: Option<&str>, thread: &str, engine: &str) -> String {
    let message: String = reduce_paths(message).chars().take(PANIC_CHARS).collect();
    let location = location.map(reduce_paths).unwrap_or_else(|| "unknown".into());
    let engine = if engine.is_empty() { "not started".to_string() } else { reduce_paths(engine) };
    format!("Time: {time}\nLensed: {version}\nPanic: {}\nLocation: {location}\nThread: {thread}\nEngine: {engine}\n", message.replace('\n', " "))
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".into()
    }
}

// Writes a crash note to dir on every panic, then runs the hook that was installed before.
// A panic the native engine recovers from (native::with_renderer) writes a note too; only a run that does not end cleanly shows the notice.
pub fn install_panic_hook(dir: PathBuf, version: String) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location().map(|l| format!("{}:{}", file_name(l.file()), l.line()));
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let note = crash_note(&utc_text(now_secs()), &version, &panic_text(info.payload()), location.as_deref(), &thread, &engine_info());
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(CRASH), note);
        previous(info);
    }));
}

// Installs the panic hook and reads the last run, once at start; the app log folder is dir.
pub fn start(dir: &Path, version: &str) {
    let version = version_text(version);
    install_panic_hook(dir.to_path_buf(), version.clone());
    let last = begin_run(dir, std::process::id(), process_alive, &format!("Started: {}\nLensed: {version}\n", utc_text(now_secs())));
    if last.unclean {
        log::warn!("the last run of Lensed did not exit cleanly");
    }
    *LAST_RUN.lock().unwrap_or_else(|p| p.into_inner()) = Some(last);
}

// Ends the run cleanly, as the app exits.
pub fn finish(dir: &Path) {
    end_run(dir, std::process::id());
}

// The last path component of a path, either separator.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(path).to_string()
}

// Characters that end a word of a path in a text.
fn is_stop(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '|' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}')
}

// Characters no path crosses.
fn is_hard_stop(c: char) -> bool {
    matches!(c, '"' | '<' | '>' | '|' | '`' | '\r' | '\n' | '\t')
}

// Characters that may come right before a POSIX path in a text.
fn opens_posix(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '=' | '<' | '`' | ','),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PathKind {
    Windows,
    Unc,
    Tilde,
    Posix,
}

// The kind of path that starts at text[i..], or None.
fn path_start(text: &str, i: usize) -> Option<PathKind> {
    let rest = &text[i..];
    let b = rest.as_bytes();
    let prev = text[..i].chars().next_back();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && !prev.is_some_and(|c| c.is_alphanumeric()) {
        return Some(PathKind::Windows);
    }
    if rest.starts_with("\\\\") && b.get(2).is_some_and(|c| c.is_ascii_alphanumeric()) && prev != Some('\\') {
        return Some(PathKind::Unc);
    }
    let head = &text.as_bytes()[..i];
    if !(opens_posix(prev) || (head.len() >= 7 && head[head.len() - 7..].eq_ignore_ascii_case(b"file://"))) {
        return None;
    }
    if rest.starts_with("~/") {
        return Some(PathKind::Tilde);
    }
    let posix = b.first() == Some(&b'/') && b.get(1).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'~'));
    posix.then_some(PathKind::Posix)
}

// Whether a URL scheme ("https://") starts the text.
fn starts_scheme(s: &str) -> bool {
    let name = s.bytes().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-')).count();
    name > 0 && s.as_bytes()[0].is_ascii_alphabetic() && s[name..].starts_with("://")
}

// The length in bytes of the path that starts at text[i..], or 0 when none starts there.
// Folder names may hold spaces, commas, quotes, and brackets, so a path runs to the last separator before the line's end, the next path, or the next URL, and then to the end of that word.
fn path_at(text: &str, i: usize) -> usize {
    let Some(kind) = path_start(text, i) else { return 0 };
    let rest = &text[i..];
    let run = |s: &str| s.char_indices().find(|&(_, c)| is_stop(c)).map(|(k, _)| k).unwrap_or(s.len());
    let end = run(rest);
    if kind == PathKind::Posix && !rest[1..end].contains('/') {
        return 0;
    }
    let mut limit = rest.len();
    let mut after_stop = false;
    for (k, c) in rest[end..].char_indices() {
        let at = end + k;
        if is_hard_stop(c) || (after_stop && (path_start(text, i + at).is_some() || starts_scheme(&rest[at..]))) {
            limit = at;
            break;
        }
        after_stop = is_stop(c);
    }
    let span = &rest[..limit];
    let last = if matches!(kind, PathKind::Windows | PathKind::Unc) { span.rfind(['/', '\\']) } else { span.rfind('/') };
    last.map_or(end, |k| end.max(k + 1 + run(&span[k + 1..])))
}

// Decodes the encoded separators, colon, and space of a path in a query string.
fn decode_separators(text: &str) -> String {
    let mut out = text.to_string();
    for (code, c) in [("%2F", "/"), ("%2f", "/"), ("%3A", ":"), ("%3a", ":"), ("%5C", "\\"), ("%5c", "\\"), ("%20", " ")] {
        out = out.replace(code, c);
    }
    out
}

// The short form of one path: its file name, or "~" for a home folder itself.
fn short_path(path: &str) -> String {
    let trimmed = path.trim_end_matches(['.', ':', '!', '?']);
    let tail = &path[trimmed.len()..];
    let parts: Vec<&str> = trimmed.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let Some(last) = parts.last() else { return path.to_string() };
    let parent = parts.len().checked_sub(2).map(|k| parts[k].to_ascii_lowercase());
    let short = if matches!(parent.as_deref(), Some("users" | "home")) { "~".to_string() } else { last.to_string() };
    format!("{short}{tail}")
}

// Reduces every path in text to its file name: Windows drive and UNC paths, POSIX paths of two or more parts, and ~/ paths.
pub fn reduce_paths(text: &str) -> String {
    let text = decode_separators(text);
    let text = text.as_str();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let len = path_at(text, i);
        if len > 0 {
            out.push_str(&short_path(&text[i..i + len]));
            i += len;
        } else {
            let c = text[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

// The names that identify the user on this machine (the account name and the home folder's name), which the page removes from the text too.
fn private_names() -> Vec<String> {
    let mut names: Vec<String> = ["USERNAME", "USER", "LOGNAME"].iter().filter_map(|v| std::env::var(v).ok()).collect();
    for var in ["USERPROFILE", "HOME"] {
        if let Ok(home) = std::env::var(var) {
            names.push(file_name(&home));
        }
    }
    names.retain(|n| n.chars().count() >= 2);
    names.sort();
    names.dedup();
    names
}

// The operating system's name and version.
#[cfg(windows)]
fn os_text() -> String {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    // SAFETY: RtlGetVersion fills the structure whose size is set here.
    let v = unsafe {
        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        RtlGetVersion(&mut info);
        info
    };
    let name = if v.dwMajorVersion == 10 && v.dwBuildNumber >= 22000 { "Windows 11" } else { "Windows" };
    format!("{name} {}.{}.{} ({})", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber, std::env::consts::ARCH)
}

#[cfg(target_os = "macos")]
fn os_text() -> String {
    let version = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    format!("macOS {version} ({})", std::env::consts::ARCH)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_text() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|s| s.trim_matches('"').to_string()).unwrap_or_else(|| "Linux".into());
    format!("{name} ({})", std::env::consts::ARCH)
}

// The driver of the adapter named `adapter` on `backend`, read once by listing the adapters of that backend (no device is made); "" when not found within 3 s.
fn driver_text(adapter: &str, backend: &str) -> String {
    let key = format!("{adapter}|{backend}");
    if let Ok(held) = DRIVER.lock()
        && let Some((k, driver)) = held.as_ref()
        && *k == key
    {
        return driver.clone();
    }
    let backends = match backend.to_ascii_lowercase().as_str() {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        "metal" => wgpu::Backends::METAL,
        "gl" => wgpu::Backends::GL,
        _ => return String::new(),
    };
    let (send, recv) = std::sync::mpsc::channel();
    let name = adapter.to_string();
    let _ = std::thread::Builder::new().name("lensed adapter list".into()).spawn(move || {
        let found = std::panic::catch_unwind(|| {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
            desc.backends = backends;
            let instance = wgpu::Instance::new(desc);
            let adapters = poll_ready(instance.enumerate_adapters(backends)).unwrap_or_default();
            adapters
                .iter()
                .map(|a| a.get_info())
                .find(|i| i.name == name)
                .map(|i| format!("{} {}", i.driver, i.driver_info).trim().to_string())
                .unwrap_or_default()
        });
        let _ = send.send(found.unwrap_or_default());
    });
    let driver = recv.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or_default();
    if let Ok(mut held) = DRIVER.lock() {
        *held = Some((key, driver.clone()));
    }
    driver
}

// Polls a future that a native wgpu backend completes at once; None when it is not ready after a few polls.
fn poll_ready<F: std::future::Future>(future: F) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..100 {
        if let std::task::Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return Some(out);
        }
        std::thread::yield_now();
    }
    None
}

// The last line of a sidecar log that reports an error, with its paths reduced.
pub fn last_error_line(log: &str) -> Option<String> {
    log.lines()
        .rev()
        .map(str::trim)
        .find(|l| {
            let lower = l.to_ascii_lowercase();
            lower.contains("error") || lower.contains("traceback") || lower.contains("exception")
        })
        .map(reduce_paths)
}

// The shell's lines of the diagnostics, "Name: value" each.
fn shell_lines(app: &AppHandle) -> Vec<(String, String)> {
    let mut lines = vec![("Lensed".to_string(), version_text(&app.package_info().version.to_string())), ("OS".to_string(), os_text())];
    let info = engine_info();
    if info.is_empty() {
        lines.push(("Native engine".into(), "not started".into()));
    } else {
        let (adapter, backend) = split_engine_info(&info);
        let driver = driver_text(&adapter, &backend);
        lines.push(("GPU".into(), adapter));
        lines.push(("Driver".into(), if driver.is_empty() { "unknown".into() } else { driver }));
        lines.push(("Backend".into(), backend));
    }
    if let Some(state) = app.try_state::<crate::ShellState>() {
        let (status, _) = state.shell.python.summary();
        lines.push(("Python helper".into(), status.state.to_string()));
        if status.state == "failed" {
            lines.push(("Python start error".into(), reduce_paths(&status.message)));
        }
        let log = std::fs::read_to_string(state.shell.python.log_path()).unwrap_or_default();
        if let Some(line) = last_error_line(&log) {
            lines.push(("Python last error".into(), line));
        }
    }
    lines
}

// The app log folder.
pub fn log_dir(app: &AppHandle) -> PathBuf {
    app.path().app_log_dir().unwrap_or_else(|_| std::env::temp_dir().join("lensed"))
}

// The shell's part of the diagnostics: {lines: [[name, value]], log, lastRun: {unclean, note}, names}.
// log is the last LOG_TAIL_LINES lines of lensed.log with its paths reduced; names are the user names the page removes from its own part.
#[tauri::command]
pub async fn lensed_diagnostics(app: AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let lines = shell_lines(&app);
        let log = reduce_paths(&crate::log_tail(&log_dir(&app).join(format!("{LOG_NAME}.log")), LOG_TAIL_LINES));
        let last = LAST_RUN.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default();
        json!({ "lines": lines, "log": log, "lastRun": last, "names": private_names() })
    })
    .await
    .map_err(|e| format!("the diagnostics task failed: {e}"))
}

// What the last run left (begin_run), for the page's notice: {unclean, note}.
#[tauri::command]
pub fn lensed_last_run() -> LastRun {
    LAST_RUN.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default()
}

// Opens a new issue page of the public repository in the default browser; refuses any other URL.
#[tauri::command]
pub fn lensed_open_issue(url: String) -> Result<(), String> {
    if !url.starts_with(ISSUE_URL) || url.contains(['\n', '\r', '"', ' ']) {
        return Err("not a new issue URL of the Lensed repository".into());
    }
    std::process::Command::new(crate::URL_OPENER).arg(&url).spawn().map(|_| ()).map_err(|e| format!("{}: {e}", crate::URL_OPENER))
}

// Puts text on the system clipboard.
#[tauri::command]
pub fn lensed_copy_text(text: String) -> Result<(), String> {
    copy_text(&text)
}

#[cfg(windows)]
fn copy_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    // CF_UNICODETEXT.
    const UNICODE_TEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the memory is allocated, filled within its size, and handed to the clipboard, which owns it once SetClipboardData succeeds.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("the clipboard is in use".into());
        }
        let result = (|| {
            EmptyClipboard();
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if mem.is_null() {
                return Err("no memory for the clipboard".to_string());
            }
            let dst = GlobalLock(mem) as *mut u16;
            if dst.is_null() {
                GlobalFree(mem);
                return Err("no memory for the clipboard".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(mem);
            if SetClipboardData(UNICODE_TEXT, mem).is_null() {
                GlobalFree(mem);
                return Err("the clipboard refused the text".to_string());
            }
            Ok(())
        })();
        CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn copy_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    #[cfg(target_os = "macos")]
    let programs: &[(&str, &[&str])] = &[("pbcopy", &[])];
    #[cfg(not(target_os = "macos"))]
    let programs: &[(&str, &[&str])] = &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])];
    for (program, args) in programs {
        let Ok(mut child) = std::process::Command::new(program).args(*args).stdin(std::process::Stdio::piped()).spawn() else { continue };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        if child.wait().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
    }
    Err("no clipboard program".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A test text with %U for the users folder and %H for the home folder, so the source names no machine path.
    fn home(text: &str) -> String {
        text.replace("%U", "Users").replace("%H", "home")
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lensed-report-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_clean_exit_leaves_no_notice() {
        let dir = temp_dir("clean");
        assert_eq!(begin_run(&dir, 10, |_| false, "x"), LastRun { unclean: false, note: None });
        assert!(dir.join("running-10.txt").is_file());
        end_run(&dir, 10);
        assert!(!dir.join("running-10.txt").exists());
        assert_eq!(begin_run(&dir, 11, |_| false, "x"), LastRun { unclean: false, note: None });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_marker_left_behind_is_an_unexpected_exit() {
        let dir = temp_dir("kill");
        begin_run(&dir, 20, |_| false, "x");
        // The process ended without end_run, as after a kill or a driver crash.
        let last = begin_run(&dir, 21, |_| false, "x");
        assert!(last.unclean);
        assert_eq!(last.note, None);
        assert!(!dir.join("running-20.txt").exists());
        assert!(dir.join("running-21.txt").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_window_is_not_a_crash() {
        let dir = temp_dir("alive");
        begin_run(&dir, 30, |_| false, "x");
        let last = begin_run(&dir, 31, |pid| pid == 30, "x");
        assert!(!last.unclean);
        assert!(dir.join("running-30.txt").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_note_is_reported_once() {
        let dir = temp_dir("note");
        begin_run(&dir, 40, |_| false, "x");
        std::fs::write(dir.join(CRASH), crash_note("2026-12-15 10:00:00 UTC", "0.1.1 (release, git abc1234)", "boom", Some("render.rs:12"), "main", ""))
            .unwrap();
        let last = begin_run(&dir, 41, |_| false, "x");
        assert!(last.unclean);
        let note = last.note.unwrap();
        assert!(note.contains("Panic: boom") && note.contains("Location: render.rs:12") && note.contains("Engine: not started"), "{note}");
        assert!(!dir.join(CRASH).exists() && dir.join(CRASH_PREVIOUS).is_file());
        end_run(&dir, 41);
        assert_eq!(begin_run(&dir, 42, |_| false, "x"), LastRun { unclean: false, note: None });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_note_holds_no_user_paths() {
        let note = crash_note(
            "t",
            "v",
            &home("cannot read C:\\%U\\Jane Doe\\shots\\plate.0001.exr: denied"),
            Some(&home("C:\\%U\\jane\\.cargo\\registry\\src\\wgpu-core\\src\\device.rs:88")),
            "main",
            "NVIDIA GeForce RTX 4080 (Dx12, Rgba32Float)",
        );
        assert!(!note.contains("Jane") && !note.contains("jane") && !note.contains("Users"), "{note}");
        assert!(note.contains("Panic: cannot read plate.0001.exr: denied"), "{note}");
        assert!(note.contains("Location: device.rs:88"), "{note}");
        assert!(note.contains("Engine: NVIDIA GeForce RTX 4080 (Dx12, Rgba32Float)"), "{note}");
    }

    #[test]
    fn paths_reduce_to_file_names() {
        assert_eq!(reduce_paths(&home("open /%H/jane/shots/a.exr failed")), "open a.exr failed");
        assert_eq!(reduce_paths("(D:/Shots/x/lens.json)"), "(lens.json)");
        assert_eq!(reduce_paths("at \\\\server\\share\\jane\\b.exr."), "at b.exr.");
        assert_eq!(reduce_paths(&home("home is /%U/jane")), "home is ~");
        assert_eq!(reduce_paths("see https://github.com/a/b and 1/2"), "see https://github.com/a/b and 1/2");
        assert_eq!(reduce_paths("~/Movies/clip.mov"), "clip.mov");
        // Folder names with several spaces, brackets, commas, and quotes.
        assert_eq!(reduce_paths("no file D:/Clients/Acme Secret Project/shot 010/plate.exr: denied"), "no file plate.exr: denied");
        assert_eq!(reduce_paths(&home("C:\\%U\\Jane (Work)\\a, b's\\x.exr failed")), "x.exr failed");
        assert_eq!(reduce_paths(&home("at file:///%H/jane/my shots/x.exr")), "at file://x.exr");
        assert_eq!(reduce_paths(&home("?path=C%3A%5C%U%5Cjane%5Cx.exr")), "?path=x.exr");
        // Two paths, a URL after a path, and a path on the next line stay apart.
        assert_eq!(reduce_paths("from D:\\a b\\c.exr to E:\\d e\\f.exr"), "from c.exr to f.exr");
        assert_eq!(reduce_paths("D:\\a\\c.exr, see https://github.com/a/b"), "c.exr, see https://github.com/a/b");
        assert_eq!(reduce_paths("D:\\a\\c.exr\n1/2"), "c.exr\n1/2");
    }

    #[test]
    fn engine_info_splits_into_adapter_and_backend() {
        assert_eq!(split_engine_info("NVIDIA GeForce RTX 4080 (Dx12, Rgba32Float)"), ("NVIDIA GeForce RTX 4080".into(), "Dx12".into()));
        assert_eq!(split_engine_info("llvmpipe (LLVM 15.0.7, 256 bits) (Vulkan, Rgba16Float)"), ("llvmpipe (LLVM 15.0.7, 256 bits)".into(), "Vulkan".into()));
    }

    #[test]
    fn utc_text_counts_the_calendar() {
        assert_eq!(utc_text(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc_text(951_782_400), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc_text(1_797_334_245), "2026-12-15 11:30:45 UTC");
    }

    #[test]
    fn the_last_error_line_is_found() {
        assert_eq!(
            last_error_line(&home("ok\nTraceback (most recent call last):\n  File \"/%H/jane/x.py\"\nValueError: bad\nserving")),
            Some("ValueError: bad".into())
        );
        assert_eq!(last_error_line("all good"), None);
    }
}
