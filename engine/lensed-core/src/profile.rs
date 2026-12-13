// Stage timing of a render: named spans recorded while profiling is on, read back with take().
// Profiling is off unless the LENSED_PROFILE environment variable is set to a value other than 0 or empty, or set_enabled(true) is called.
// Off, a span costs one relaxed atomic load and records nothing.
// Names are dotted paths ("pack.trace.meshes"); a span nested in another names the outer one as its prefix, and spans of one name in one frame are summed by the reader.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

// The environment variable that turns profiling on.
pub const ENV: &str = "LENSED_PROFILE";

// 0 before the environment is read, 1 off, 2 on.
static STATE: AtomicU8 = AtomicU8::new(0);

static RECORDS: Mutex<Vec<(String, f64)>> = Mutex::new(Vec::new());

// True while profiling is on.
#[inline]
pub fn enabled() -> bool {
    match STATE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => from_env(),
    }
}

#[cold]
fn from_env() -> bool {
    let on = std::env::var_os(ENV).is_some_and(|v| !v.is_empty() && v != "0");
    STATE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
    on
}

// Turns profiling on or off for the process, whatever LENSED_PROFILE says.
pub fn set_enabled(on: bool) {
    STATE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

// The clock of the spans, in milliseconds from any fixed origin, when a host set one.
static CLOCK: OnceLock<fn() -> f64> = OnceLock::new();

// Sets the clock the spans read, once per process.
// A WebAssembly build has no clock of its own, so its host sets one before it turns profiling on.
pub fn set_clock(clock: fn() -> f64) {
    let _ = CLOCK.set(clock);
}

// Milliseconds on the host's clock, else since the first call on the system clock; 0 on a WebAssembly build without a clock.
fn now_ms() -> f64 {
    if let Some(clock) = CLOCK.get() {
        return clock();
    }
    #[cfg(not(target_family = "wasm"))]
    {
        static ORIGIN: OnceLock<std::time::Instant> = OnceLock::new();
        ORIGIN.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e3
    }
    #[cfg(target_family = "wasm")]
    0.0
}

// A running span: records its name and elapsed milliseconds when dropped, if profiling was on when it started.
#[must_use = "a span records when it is dropped"]
pub struct Span(Option<(&'static str, f64)>);

// Starts a span named `name`.
#[inline]
pub fn span(name: &'static str) -> Span {
    Span(if enabled() { Some((name, now_ms())) } else { None })
}

impl Span {
    // Ends the span now.
    pub fn end(self) {}
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, start)) = self.0.take() {
            record(name, now_ms() - start);
        }
    }
}

// Records `ms` milliseconds under `name`, when profiling is on; GPU stage times measured with timestamp queries come in this way.
pub fn record(name: impl Into<String>, ms: f64) {
    if enabled() {
        RECORDS.lock().unwrap_or_else(|p| p.into_inner()).push((name.into(), ms));
    }
}

// Every record since the last call, in the order recorded.
pub fn take() -> Vec<(String, f64)> {
    std::mem::take(&mut *RECORDS.lock().unwrap_or_else(|p| p.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_record_only_while_on() {
        set_enabled(false);
        drop(span("off"));
        set_enabled(true);
        drop(span("on"));
        record("gpu", 1.5);
        let r = take();
        set_enabled(false);
        assert!(r.iter().all(|(n, _)| n != "off"));
        assert!(r.iter().any(|(n, ms)| n == "on" && *ms >= 0.0));
        assert!(r.iter().any(|(n, ms)| n == "gpu" && *ms == 1.5));
    }
}
