// Loopback HTTP server for the native viewport's frames (docs/APP.md, Native viewport).
// GET /frame/<token>?view=<JSON> draws one display frame as lensed_view_frame does and answers with the same bytes.
// POST /frame/<token> with the body {"view": ..., "scene": ...} first applies the scene change as lensed_view_scene does, then draws the frame, so a frame and the scene it shows take one request.
// It binds 127.0.0.1 on a free port, as serve.py does, and answers only paths carrying the token made at startup, which the page learns from lensed_view_begin.
// Every answer allows any origin, since the page is served from the sidecar's loopback origin; the page posts its body as text/plain, which needs no preflight.
// Each connection gets its own thread and is kept alive between requests, so the page can have two frames in flight on two connections.
// A POST carries the page's session and a frame number, and frames are drawn in the order of their numbers: a frame waits for the one before it for at most ORDER_WAIT, so a lost request cannot stop the frames after it.
// GET /progress/<token> answers the progress of the frame being drawn (lensed_core::progress::Report::to_json) without taking the renderer's lock, so the page can ask while a frame is drawn.
// A frame begins on the progress handle once it holds the renderer, numbered with its frame number, and ends when it is drawn or fails.
// A POST with a scene change, or with a view other than the last POST's, records the change on the progress handle as it arrives (Progress::supersede), so the frame in flight, which does not show it, is canceled; a canceled frame answers 409 Conflict with the body "canceled".
// A frame whose turn comes after a later frame of its session has arrived applies its scene change and answers 409 Conflict without drawing, so only the newest of the frames waiting is drawn.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use lensed_core::progress::Progress;

use super::render::{RenderError, Renderer};
use super::viewport::{ScenePatch, ViewRequest};
use super::{query_param, with_renderer};

// Bytes of a request line and its headers that a connection may send before it is closed.
const MAX_HEAD_BYTES: usize = 16 * 1024;

// Largest request body: a scene change with the emitter list.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

// Longest time a numbered frame waits for the frame before it.
const ORDER_WAIT: Duration = Duration::from_secs(1);

// The page session whose frames are being ordered, the number of the frame to draw next, the highest frame number that has arrived, and the view of the last frame that arrived.
#[derive(Default)]
struct Order {
    session: String,
    next: u64,
    newest: u64,
    view: Option<ViewRequest>,
}

type Turns = Arc<(Mutex<Order>, Condvar)>;

// Records the arrival of frame `seq` of `session` with `view`, and returns true when its view differs from the view of the frame that arrived before it.
// A new session's frames are numbered from 1.
fn arrive(turns: &Turns, session: &str, seq: u64, view: &ViewRequest) -> bool {
    let (lock, _) = &**turns;
    let mut o = lock.lock().unwrap_or_else(|p| p.into_inner());
    if o.session != session {
        *o = Order { session: session.to_string(), next: 1, newest: 0, view: None };
    }
    o.newest = o.newest.max(seq);
    o.view.replace(view.clone()).as_ref() != Some(view)
}

// True when a frame of `session` numbered after `seq` has arrived.
fn overtaken(turns: &Turns, session: &str, seq: u64) -> bool {
    let o = turns.0.lock().unwrap_or_else(|p| p.into_inner());
    o.session == session && o.newest > seq
}

// Waits until frame `seq` of `session` is the next one to draw, or ORDER_WAIT has passed.
fn wait_turn(turns: &Turns, session: &str, seq: u64) {
    let (lock, cv) = &**turns;
    let mut o = lock.lock().unwrap_or_else(|p| p.into_inner());
    if o.session != session {
        o.session = session.to_string();
        o.next = 1;
    }
    let deadline = Instant::now() + ORDER_WAIT;
    while seq > o.next {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        o = cv.wait_timeout(o, left).unwrap_or_else(|p| p.into_inner()).0;
    }
}

// Makes the frame after `seq` the next one, once frame `seq` holds the renderer.
fn end_turn(turns: &Turns, session: &str, seq: u64) {
    let (lock, cv) = &**turns;
    let mut o = lock.lock().unwrap_or_else(|p| p.into_inner());
    if o.session == session && seq >= o.next {
        o.next = seq + 1;
    }
    cv.notify_all();
}

pub struct FrameServer {
    pub port: u16,
    pub token: String,
}

impl FrameServer {
    // The URL the page fetches frames from, without the query.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/frame/{}", self.port, self.token)
    }

    // The URL the page reads the progress of the frame being drawn from.
    pub fn progress_url(&self) -> String {
        format!("http://127.0.0.1:{}/progress/{}", self.port, self.token)
    }
}

// The body of a POST: the view of the frame, the scene change to apply before it, if any, and the page's session and frame number, which order the frames.
#[derive(Deserialize)]
struct FrameRequest {
    view: ViewRequest,
    #[serde(default)]
    scene: Option<ScenePatch>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    seq: Option<u64>,
}

// A token of 128 random bits, from the operating system seeded hashers of the standard library.
fn token() -> String {
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(std::process::id() as u64);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

// The routes of a server whose token is `token`, and the handle the viewport's frames report their progress to.
struct Routes {
    frame: String,
    progress: String,
    report: Progress,
}

// Starts the server on a thread of its own; `progress` is the viewport's progress handle (Viewport::progress).
pub fn start(renderer: Arc<Mutex<Renderer>>, progress: Progress) -> std::io::Result<FrameServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = token();
    let routes = Arc::new(Routes { frame: format!("/frame/{token}"), progress: format!("/progress/{token}"), report: progress });
    let turns: Turns = Arc::default();
    std::thread::Builder::new().name("lensed-frame-server".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let (renderer, routes, turns) = (renderer.clone(), routes.clone(), turns.clone());
            let _ = std::thread::Builder::new().name("lensed-frame-connection".into()).spawn(move || serve(stream, &renderer, &routes, &turns));
        }
    })?;
    Ok(FrameServer { port, token })
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    respond_parts(stream, status, kind, &[], body)
}

// Answers with a body of two parts written one after the other, so the pixels of a frame are not first copied behind its header.
fn respond_parts(stream: &mut TcpStream, status: &str, kind: &str, first: &[u8], rest: &[u8]) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\n",
        first.len() + rest.len()
    )
    .into_bytes();
    head.extend_from_slice(first);
    stream.write_all(&head)?;
    stream.write_all(rest)?;
    stream.flush()
}

// Draws a frame in its turn, after applying a scene change when there is one, and answers with its bytes.
// A numbered frame with a scene change or a new view cancels the frame in flight; one overtaken by a later frame applies its scene change and is not drawn.
fn frame(out: &mut TcpStream, renderer: &Arc<Mutex<Renderer>>, turns: &Turns, progress: &Progress, request: FrameRequest) -> std::io::Result<()> {
    let turn = request.session.as_deref().zip(request.seq);
    let changed = turn.is_some_and(|(session, seq)| arrive(turns, session, seq, &request.view));
    let shows = (request.scene.is_some() || changed).then(|| progress.supersede());
    if let Some((session, seq)) = turn {
        wait_turn(turns, session, seq);
    }
    let result = with_renderer(renderer, |r| {
        if let Some((session, seq)) = turn {
            end_turn(turns, session, seq);
            if overtaken(turns, session, seq) {
                if let Some(patch) = &request.scene {
                    r.viewport.set_scene(patch)?;
                }
                return Err(RenderError::new(lensed_core::progress::CANCELED));
            }
        }
        progress.begin_showing(request.seq, shows);
        let drawn = match &request.scene {
            Some(patch) => r.viewport.set_scene(patch).and_then(|_| r.view_frame(&request.view)),
            None => r.view_frame(&request.view),
        };
        progress.end();
        drawn
    });
    match result {
        Ok(frame) => respond_parts(out, "200 OK", "application/octet-stream", &frame.header(), &frame.rgba),
        Err(RenderError { code: "canceled", .. }) => respond(out, "409 Conflict", "text/plain", b"canceled"),
        Err(RenderError { message, .. }) => respond(out, "500 Internal Server Error", "text/plain", message.as_bytes()),
    }
}

// Answers the requests of one connection until it closes.
fn serve(stream: TcpStream, renderer: &Arc<Mutex<Renderer>>, routes: &Routes, turns: &Turns) {
    let _ = stream.set_nodelay(true);
    let Ok(mut out) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        let mut head = 0;
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) => head += n,
        }
        // Of the headers only Content-Length is read, for a POST body.
        let mut length = 0usize;
        loop {
            let mut h = String::new();
            match reader.read_line(&mut h) {
                Ok(0) | Err(_) => return,
                Ok(n) => head += n,
            }
            if h == "\r\n" || h == "\n" {
                break;
            }
            if head > MAX_HEAD_BYTES {
                return;
            }
            if let Some((name, value)) = h.split_once(':')
                && name.trim().eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap_or(usize::MAX);
            }
        }
        let mut parts = line.split_whitespace();
        let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let (route, query) = target.split_once('?').unwrap_or((target, ""));
        if length > MAX_BODY_BYTES {
            let _ = respond(&mut out, "413 Payload Too Large", "text/plain", b"body too large");
            return;
        }
        let mut body = vec![0u8; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let result = if route == routes.progress && method == "GET" {
            respond(&mut out, "200 OK", "application/json", routes.report.report().to_json().to_string().as_bytes())
        } else if route != routes.frame || (method != "GET" && method != "POST") {
            respond(&mut out, "404 Not Found", "text/plain", b"not found")
        } else {
            let request: Result<FrameRequest, String> = if method == "POST" {
                serde_json::from_slice(&body).map_err(|e| e.to_string())
            } else {
                query_param(query, "view")
                    .ok_or_else(|| "missing view".to_string())
                    .and_then(|v| serde_json::from_str(&v).map_err(|e| e.to_string()))
                    .map(|view| FrameRequest { view, scene: None, session: None, seq: None })
            };
            match request {
                Err(e) => respond(&mut out, "400 Bad Request", "text/plain", e.as_bytes()),
                Ok(request) => frame(&mut out, renderer, turns, &routes.report, request),
            }
        };
        if result.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(exposure: f64) -> ViewRequest {
        ViewRequest { exposure, ..Default::default() }
    }

    #[test]
    fn a_frame_with_a_new_view_is_a_change_and_a_later_frame_overtakes_the_ones_before() {
        let turns: Turns = Arc::default();
        assert!(arrive(&turns, "a", 1, &view(0.0)), "the first frame of a session is a change");
        assert!(!arrive(&turns, "a", 2, &view(0.0)), "the same view again is not");
        assert!(arrive(&turns, "a", 3, &view(1.0)), "another view is");
        assert!(overtaken(&turns, "a", 2));
        assert!(!overtaken(&turns, "a", 3), "the newest frame is drawn");
        assert!(!overtaken(&turns, "b", 1), "another session's frames do not overtake");
        assert!(arrive(&turns, "b", 1, &view(1.0)), "a new session starts again");
        assert!(!overtaken(&turns, "b", 1));
    }
}
