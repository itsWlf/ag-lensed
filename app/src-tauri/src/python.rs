// The Python sidecar, started on demand (docs/APP.md, Sidecar).
// The shell answers the routes that need no Python library itself; the first request that needs one (a USD stage, a video file, an OpenColorIO color space, an image format the Rust reader does not cover) starts `serve.py` on a free loopback port, and that request and the later ones are forwarded to it.
// A start reports its steps to the page through the `notify` callback: starting with the reason, then ready or failed with a message for the status line.
// A copy of the app without Python answers those requests with one message that says so.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

// Longest wait for the sidecar's first answer.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(60);
// Longest wait for the sidecar's answer to one request: a video import or a large EXR can take minutes.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

// The message of a request that needs Python in a copy of the app that has none.
pub const NOT_INSTALLED: &str =
    "Python is not installed with this copy of Lensed. USD stages, video files, OpenColorIO color spaces, and image formats other than EXR and PNG need it.";

// One step of the sidecar's life, sent to the page as the `sidecar:status` event.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    // idle, starting, running, or failed.
    pub state: &'static str,
    pub message: String,
}

#[derive(Default)]
struct State {
    child: Option<Child>,
    port: u16,
    // The message of a start that failed; later requests answer with it without starting again.
    failed: Option<String>,
    // The sidecar's own answer to /api/health, read once it runs.
    health: Option<Value>,
}

type Notify = Box<dyn Fn(&Status) + Send + Sync>;
// A request to the launcher thread: the port to start the sidecar on, and where its process goes.
type Launch = (u16, mpsc::Sender<Result<Child, String>>);

pub struct Python {
    base: PathBuf,
    log_path: PathBuf,
    // The project folder and output root passed to serve.py.
    folders: crate::Folders,
    state: Mutex<State>,
    notify: Mutex<Option<Notify>>,
    // The thread every sidecar process is started from; it lives as long as this value.
    // On Linux the kernel ends a sidecar when the thread that started it ends (end_with_parent in lib.rs), and the threads that ask for one, a connection's or a command's, end sooner.
    launcher: Mutex<Option<mpsc::Sender<Launch>>>,
    // How many times the sidecar was started; the page reads it to know when to ask for its lists again.
    starts: AtomicU64,
}

// One answer of the sidecar.
pub struct Answer {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Python {
    // The sidecar of an app whose repository or packaged resources are at `base`, logging to `log_path`; nothing is started.
    pub fn new(base: PathBuf, log_path: PathBuf) -> Python {
        let folders = crate::Folders::of_repo(&base);
        Python::with_folders(base, log_path, folders)
    }

    // The sidecar of an app at `base` that writes to `folders`.
    pub fn with_folders(base: PathBuf, log_path: PathBuf, folders: crate::Folders) -> Python {
        Python { base, log_path, folders, state: Mutex::new(State::default()), notify: Mutex::new(None), launcher: Mutex::new(None), starts: AtomicU64::new(0) }
    }

    // Sets the callback that receives each status.
    pub fn on_status(&self, notify: impl Fn(&Status) + Send + Sync + 'static) {
        *self.notify.lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(notify));
    }

    fn tell(&self, state: &'static str, message: String) {
        if let Some(notify) = self.notify.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            notify(&Status { state, message });
        }
    }

    // Starts the sidecar process on `port` from the launcher thread.
    fn launch(&self, port: u16) -> Result<Child, String> {
        let mut launcher = self.launcher.lock().unwrap_or_else(|p| p.into_inner());
        if launcher.is_none() {
            let (requests, queue) = mpsc::channel::<Launch>();
            let (base, log_path, folders) = (self.base.clone(), self.log_path.clone(), self.folders.clone());
            std::thread::Builder::new()
                .name("lensed-sidecar-launcher".into())
                .spawn(move || {
                    for (port, reply) in queue {
                        let _ = reply.send(crate::spawn_sidecar(&base, port, &log_path, &folders));
                    }
                })
                .map_err(|e| format!("Cannot start the sidecar's launcher thread: {e}"))?;
            *launcher = Some(requests);
        }
        let (reply, result) = mpsc::channel();
        let sent = launcher.as_ref().map(|l| l.send((port, reply)).is_ok()).unwrap_or(false);
        if !sent {
            return Err("the sidecar's launcher thread has ended".into());
        }
        result.recv().map_err(|_| "the sidecar's launcher thread has ended".to_string())?
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn starts(&self) -> u64 {
        self.starts.load(Ordering::SeqCst)
    }

    // The sidecar's port while it runs.
    pub fn port(&self) -> Option<u16> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.child.as_ref().map(|_| state.port)
    }

    // False once a start has failed, so the shell answers what it can itself.
    pub fn usable(&self) -> bool {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).failed.is_none()
    }

    // The state for /api/health and the About dialog: {state, error, port} and the sidecar's own health once it runs.
    pub fn summary(&self) -> (Status, Option<Value>) {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        match (&state.child, &state.failed) {
            (Some(_), _) => (Status { state: "running", message: format!("Python answers on port {}", state.port) }, state.health.clone()),
            (None, Some(message)) => (Status { state: "failed", message: message.clone() }, None),
            (None, None) => (Status { state: "idle", message: "Python starts with the first USD stage, video file, or OpenColorIO color space".into() }, None),
        }
    }

    // The port of the running sidecar, starting it first when it is not running; `reason` says what needs it.
    // Callers that arrive while it starts wait for the same start.
    pub fn ensure(&self, reason: &str) -> Result<u16, String> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(child) = state.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return Ok(state.port),
                // A sidecar that ended is started again.
                _ => state.child = None,
            }
        }
        if let Some(message) = &state.failed {
            return Err(message.clone());
        }
        let python = crate::find_python(&self.base);
        let named = python.is_file();
        self.tell("starting", format!("Starting Python: {reason}"));
        let started = Instant::now();
        let result = (|| {
            let port = crate::pick_free_port().map_err(|e| format!("Python did not start: no free loopback port ({e})"))?;
            let mut child = match self.launch(port) {
                Ok(child) => child,
                // The fallback command is not on this machine and the app carries no interpreter.
                Err(_) if !named => return Err(NOT_INSTALLED.to_string()),
                Err(e) => return Err(format!("Python did not start: {e}")),
            };
            match wait_for_health(port, HEALTH_TIMEOUT, || child.try_wait().ok().flatten()) {
                Health::Ready => {
                    // serve.py answers without its libraries too, and says so in its health.
                    let health: Option<Value> =
                        forward(port, "GET", "/api/health", &[], &[], Duration::from_secs(10)).ok().and_then(|a| serde_json::from_slice(&a.body).ok());
                    if health.as_ref().is_some_and(|h| h["ok"] == false) {
                        let _ = child.kill();
                        let _ = child.wait();
                        let error = health.as_ref().and_then(|h| h["error"].as_str()).unwrap_or("unknown error").to_string();
                        return Err(if named {
                            format!("Python at {} lacks the sidecar's libraries: {error}", python.display())
                        } else {
                            NOT_INSTALLED.to_string()
                        });
                    }
                    Ok((child, port, health))
                }
                Health::Exited(_) if !named => Err(NOT_INSTALLED.to_string()),
                Health::Exited(status) => Err(format!(
                    "Python stopped before it answered ({status}), started from {}. The end of the log at {}: {}",
                    python.display(),
                    self.log_path.display(),
                    crate::log_tail(&self.log_path, 4)
                )),
                Health::TimedOut => {
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(format!("Python did not answer within {} seconds. The log is at {}.", HEALTH_TIMEOUT.as_secs(), self.log_path.display()))
                }
            }
        })();
        match result {
            Ok((child, port, health)) => {
                state.child = Some(child);
                state.port = port;
                state.health = health;
                self.starts.fetch_add(1, Ordering::SeqCst);
                self.tell("running", format!("Python started in {:.1} s", started.elapsed().as_secs_f64()));
                Ok(port)
            }
            Err(message) => {
                state.failed = Some(message.clone());
                self.tell("failed", message.clone());
                Err(message)
            }
        }
    }

    // Sends one request to the sidecar, starting it first when needed.
    pub fn ask(&self, reason: &str, method: &str, target: &str, headers: &[(String, String)], body: &[u8]) -> Result<Answer, String> {
        let port = self.ensure(reason)?;
        forward(port, method, target, headers, body, ANSWER_TIMEOUT).map_err(|e| format!("Python did not answer {target}: {e}"))
    }

    // Ends the sidecar, when it runs.
    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Python {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Health {
    Ready,
    // The sidecar process ended before it answered, with this exit status.
    Exited(std::process::ExitStatus),
    TimedOut,
}

// Polls /api/health until it answers, the sidecar exits (`exited` returns its status), or the timeout passes.
fn wait_for_health(port: u16, timeout: Duration, mut exited: impl FnMut() -> Option<std::process::ExitStatus>) -> Health {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if matches!(forward(port, "GET", "/api/health", &[], &[], Duration::from_millis(1000)), Ok(Answer { status: 200, .. })) {
            return Health::Ready;
        }
        if let Some(status) = exited() {
            return Health::Exited(status);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Health::TimedOut
}

// The request headers the sidecar reads, passed on as they came.
const FORWARDED: [&str; 7] = ["content-type", "x-width", "x-height", "x-channels", "x-metadata", "x-file-name", "accept"];

// One request to a loopback port, answered in full: serve.py closes the connection after each answer.
// The Host header names the sidecar's own address and no Origin is sent, which its origin check requires.
pub fn forward(port: u16, method: &str, target: &str, headers: &[(String, String)], body: &[u8], timeout: Duration) -> std::io::Result<Answer> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    stream.set_read_timeout(Some(timeout))?;
    let mut head = format!("{method} {target} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers.iter().filter(|(name, _)| FORWARDED.contains(&name.to_ascii_lowercase().as_str())) {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not an HTTP answer");
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(bad)?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse::<u16>().ok()).ok_or_else(bad)?;
    let content_type = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_else(|| "application/octet-stream".into());
    Ok(Answer { status, content_type, body: raw[split + 4..].to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;

    // A server that answers one request as serve.py would and returns what it received.
    fn one_answer(answer: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut received = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                received.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            received.push_str(&String::from_utf8_lossy(&body));
            let mut out = stream;
            out.write_all(answer.as_bytes()).unwrap();
            received
        });
        (port, handle)
    }

    #[test]
    fn requests_are_forwarded_with_the_sidecar_as_host() {
        let (port, server) = one_answer("HTTP/1.0 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 16\r\n\r\n{\"error\":\"nope\"}");
        let headers = vec![("Content-Type".to_string(), "application/json".to_string()), ("Origin".to_string(), "http://127.0.0.1:1".to_string())];
        let answer = forward(port, "POST", "/api/usd/camera", &headers, b"{}", Duration::from_secs(5)).unwrap();
        assert_eq!(answer.status, 404);
        assert_eq!(answer.content_type, "application/json");
        assert_eq!(answer.body, b"{\"error\":\"nope\"}");
        let received = server.join().unwrap();
        assert!(received.starts_with("POST /api/usd/camera HTTP/1.0\r\n"));
        assert!(received.contains(&format!("Host: 127.0.0.1:{port}\r\n")));
        assert!(received.contains("Content-Type: application/json\r\n"));
        assert!(!received.contains("Origin"));
        assert!(received.ends_with("\r\n\r\n{}"));
    }

    #[test]
    fn a_folder_without_python_says_so_once() {
        let dir = std::env::temp_dir().join(format!("lensed-no-python-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The interpreter is named, and is not a program.
        let python = crate::venv_python(&dir);
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, b"").unwrap();
        let sidecar = Python::new(dir.clone(), dir.join("sidecar.log"));
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        sidecar.on_status(move |s| sink.lock().unwrap().push(s.state));
        assert!(sidecar.usable());
        let first = sidecar.ensure("a test").unwrap_err();
        assert!(first.starts_with("Python did not start") || first.starts_with("Python stopped"), "{first}");
        assert!(!sidecar.usable());
        assert_eq!(sidecar.ensure("a test").unwrap_err(), first);
        assert_eq!(*seen.lock().unwrap(), ["starting", "failed"]);
        assert_eq!(sidecar.summary().0.state, "failed");
        assert_eq!(sidecar.starts(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
