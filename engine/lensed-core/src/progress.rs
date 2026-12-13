// Progress of the frame a host draws: the engine, the session, and the host write it at the natural boundaries of the work, and another thread reads it without waiting for the work (docs/ENGINE.md, Progress).
// Nothing here measures the GPU: a count is of work handed to it, unless the report says the work is finished.
// The handle also carries the cancel tickets: a host records each change of what it draws (supersede), and the engine asks canceled between its units of GPU work.

use serde_json::{json, Value};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

// Phases of a frame, in the order a frame goes through them; "" between frames.
pub const IDLE: &str = "";
pub const LOADING: &str = "loading";
pub const PACKING: &str = "packing";
pub const UPLOADING: &str = "uploading";
pub const RENDERING: &str = "rendering";
pub const FINISHING: &str = "finishing";

// One reading of a frame's progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    // Counts the frames begun on the handle; 0 before the first.
    pub frame: u64,
    // The host's number of the frame, when it gave one (the native viewport's request number).
    pub seq: Option<u64>,
    // One of the phase constants above.
    pub phase: &'static str,
    // The engine stage being encoded (lensed_gpu registry Stage::id) and the step inside it, or what is loaded in the loading phase; "" for none.
    pub stage: &'static str,
    pub step: &'static str,
    // Parts of the stage or step done so far and planned; planned is 0 when the stage does not count its parts.
    pub done: u32,
    pub planned: u32,
    // True when done counts parts the GPU has finished, false when it counts parts submitted to it.
    pub finished: bool,
}

impl Report {
    // The fraction of the planned parts done, or None when the stage plans none.
    pub fn fraction(&self) -> Option<f64> {
        (self.planned > 0).then(|| f64::from(self.done.min(self.planned)) / f64::from(self.planned))
    }

    // The report as the native viewport's frame server answers it: {frame, seq, phase, stage, step, done, planned, finished}.
    pub fn to_json(&self) -> Value {
        json!({
            "frame": self.frame,
            "seq": self.seq,
            "phase": self.phase,
            "stage": self.stage,
            "step": self.step,
            "done": self.done,
            "planned": self.planned,
            "finished": self.finished,
        })
    }
}

// The message of the error a frame returns when it is canceled (Progress::canceled).
pub const CANCELED: &str = "frame canceled";

// The time a change waits before the frame drawn without it is canceled, in milliseconds (Progress::canceled).
pub const CANCEL_GRACE_MS: u64 = 200;

// The changes a host made and the change the frame being drawn shows.
#[derive(Debug)]
struct Tickets {
    // The ticket of the newest change, counted from 0.
    latest: AtomicU64,
    // The ticket of the newest change the frame being drawn shows.
    drawing: AtomicU64,
    // When the oldest change the frame being drawn does not show was made.
    since: Mutex<Option<Instant>>,
    // The grace of Progress::canceled in milliseconds.
    grace_ms: AtomicU64,
}

impl Default for Tickets {
    fn default() -> Tickets {
        Tickets { latest: AtomicU64::new(0), drawing: AtomicU64::new(0), since: Mutex::new(None), grace_ms: AtomicU64::new(CANCEL_GRACE_MS) }
    }
}

// The cancel check of the call running on this thread (with_cancel_check), as a pointer whose lifetime the guard of with_cancel_check bounds.
thread_local! {
    static CHECK: Cell<Option<*const (dyn Fn() -> bool + 'static)>> = const { Cell::new(None) };
}

// Runs `f` with `check` asked by every Progress::canceled on this thread while `f` runs, as a host's own cancel callback (the C ABI's cancel field).
pub fn with_cancel_check<T>(check: &dyn Fn() -> bool, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<*const (dyn Fn() -> bool + 'static)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHECK.with(|c| c.set(self.0));
        }
    }
    // The pointer is cleared again by Restore before `check` goes out of scope, also on unwind.
    let erased: *const (dyn Fn() -> bool + '_) = check;
    let erased: *const (dyn Fn() -> bool + 'static) = unsafe { std::mem::transmute(erased) };
    let _restore = Restore(CHECK.with(|c| c.replace(Some(erased))));
    f()
}

// A shared progress handle: clones write and read one report, and share the cancel tickets of the frames.
// Each write takes an uncontended lock and copies a few words; nothing waits on the work it describes.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    report: Arc<Mutex<Report>>,
    tickets: Arc<Tickets>,
}

impl Progress {
    fn edit(&self, f: impl FnOnce(&mut Report)) {
        f(&mut self.report.lock().unwrap_or_else(|p| p.into_inner()));
    }

    // A copy of the current report.
    pub fn report(&self) -> Report {
        self.report.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    // True when both handles write one report.
    pub fn same(&self, other: &Progress) -> bool {
        Arc::ptr_eq(&self.report, &other.report)
    }

    // Starts a frame, numbered `seq` by the host when it numbers its frames; the frame shows every change made so far.
    pub fn begin(&self, seq: Option<u64>) {
        self.begin_showing(seq, None);
    }

    // Starts a frame that shows the changes up to ticket `shows` (a ticket supersede returned), every change made so far when None.
    pub fn begin_showing(&self, seq: Option<u64>, shows: Option<u64>) {
        let t = &self.tickets;
        let latest = t.latest.load(Ordering::SeqCst);
        let shows = shows.map_or(latest, |s| s.min(latest));
        t.drawing.store(shows, Ordering::SeqCst);
        *t.since.lock().unwrap_or_else(|p| p.into_inner()) = (shows < latest).then(Instant::now);
        self.edit(|r| *r = Report { frame: r.frame + 1, seq, ..Report::default() });
    }

    // Records a change of what the host draws that the frame being drawn does not show, and returns its ticket.
    // The frame being drawn is canceled once the change has waited CANCEL_GRACE_MS.
    pub fn supersede(&self) -> u64 {
        let t = &self.tickets;
        let mut since = t.since.lock().unwrap_or_else(|p| p.into_inner());
        let ticket = t.latest.fetch_add(1, Ordering::SeqCst) + 1;
        if since.is_none() {
            *since = Some(Instant::now());
        }
        ticket
    }

    // Sets the grace of canceled in milliseconds, CANCEL_GRACE_MS by default.
    pub fn set_cancel_grace(&self, ms: u64) {
        self.tickets.grace_ms.store(ms, Ordering::SeqCst);
    }

    // True when the frame being drawn should stop: a change it does not show has waited the grace, or the cancel check of with_cancel_check says so.
    // The engine asks between its units of GPU work and returns an error with the message CANCELED.
    pub fn canceled(&self) -> bool {
        let t = &self.tickets;
        if t.latest.load(Ordering::SeqCst) > t.drawing.load(Ordering::SeqCst) {
            let since = *t.since.lock().unwrap_or_else(|p| p.into_inner());
            if since.is_some_and(|s| s.elapsed().as_millis() as u64 >= t.grace_ms.load(Ordering::SeqCst)) {
                return true;
            }
        }
        // The pointer is set only while with_cancel_check runs on this thread, which keeps its target alive.
        CHECK.with(|c| c.get()).is_some_and(|f| unsafe { (*f)() })
    }

    // Ends the frame: the phase goes back to idle and the frame's numbers stay.
    pub fn end(&self) {
        self.edit(|r| {
            let (frame, seq) = (r.frame, r.seq);
            *r = Report { frame, seq, ..Report::default() };
        });
    }

    // Enters a phase without counted parts; `what` names what is loaded in the loading phase, else "".
    pub fn phase(&self, phase: &'static str, what: &'static str) {
        self.edit(|r| {
            r.phase = phase;
            r.stage = what;
            r.step = "";
            r.done = 0;
            r.planned = 0;
            r.finished = false;
        });
    }

    // Starts encoding an engine stage with `planned` parts to submit, 0 when it does not count them.
    pub fn stage(&self, stage: &'static str, planned: u32) {
        self.edit(|r| {
            r.phase = RENDERING;
            r.stage = stage;
            r.step = "";
            r.done = 0;
            r.planned = planned;
            r.finished = false;
        });
    }

    // Starts a step of the current stage with `planned` parts; `finished` tells whether each part counted is finished on the GPU or only submitted.
    pub fn step(&self, step: &'static str, planned: u32, finished: bool) {
        self.edit(|r| {
            r.step = step;
            r.done = 0;
            r.planned = planned;
            r.finished = finished;
        });
    }

    // Counts one part of the current stage or step done.
    pub fn part(&self) {
        self.edit(|r| r.done = r.done.saturating_add(1));
    }
}

// The number of runs a list of chunks splits into, given (first, last) of each chunk: a run ends at a chunk marked last, at the end of the list, or before a chunk marked first.
// The trace of lensed_gpu draws each run in one render pass and submits it as one part.
pub fn runs(marks: &[(bool, bool)]) -> u32 {
    let mut count = 0;
    let mut k = 0;
    while k < marks.len() {
        loop {
            let last = marks[k].1;
            k += 1;
            if last || k == marks.len() || marks[k].0 {
                break;
            }
        }
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_goes_through_its_phases_and_counts_its_parts() {
        let p = Progress::default();
        let reader = p.clone();
        assert_eq!(reader.report(), Report::default());
        p.begin(Some(7));
        p.phase(LOADING, "depth");
        assert_eq!((reader.report().phase, reader.report().stage), (LOADING, "depth"));
        p.phase(PACKING, "");
        assert_eq!(reader.report().fraction(), None, "packing plans no parts");
        p.stage("ghosts", 4);
        p.part();
        p.part();
        let r = reader.report();
        assert_eq!((r.phase, r.stage, r.done, r.planned, r.finished), (RENDERING, "ghosts", 2, 4, false));
        assert_eq!(r.fraction(), Some(0.5));
        p.stage("depthOfField", 0);
        p.step("exact", 3, true);
        p.part();
        let r = reader.report();
        assert_eq!((r.stage, r.step, r.done, r.planned, r.finished), ("depthOfField", "exact", 1, 3, true));
        p.phase(FINISHING, "");
        assert_eq!(reader.report().stage, "");
        p.end();
        let r = reader.report();
        assert_eq!((r.frame, r.seq, r.phase), (1, Some(7), IDLE));
        p.begin(None);
        assert_eq!((reader.report().frame, reader.report().seq), (2, None));
    }

    #[test]
    fn the_fraction_stays_within_the_plan() {
        let p = Progress::default();
        p.stage("primary", 2);
        for _ in 0..3 {
            p.part();
        }
        assert_eq!(p.report().fraction(), Some(1.0));
        let j = p.report().to_json();
        assert_eq!(j["done"], 3);
        assert_eq!(j["planned"], 2);
        assert_eq!(j["phase"], "rendering");
        assert!(j["seq"].is_null());
    }

    #[test]
    fn handles_share_one_report() {
        let a = Progress::default();
        assert!(a.same(&a.clone()));
        assert!(!a.same(&Progress::default()));
    }

    #[test]
    fn a_change_cancels_the_frame_drawn_without_it_after_the_grace() {
        let p = Progress::default();
        p.set_cancel_grace(0);
        let engine = p.clone();
        p.begin(Some(1));
        assert!(!engine.canceled(), "a frame begun with every change is not canceled");
        let t = p.supersede();
        assert!(engine.canceled(), "a change the frame does not show cancels it");
        // The next frame shows the change and is not canceled; a newer change cancels it.
        p.begin_showing(Some(2), Some(t));
        assert!(!engine.canceled());
        let t2 = p.supersede();
        let t3 = p.supersede();
        assert!(engine.canceled());
        // A frame showing only an older ticket is canceled at once.
        p.begin_showing(Some(3), Some(t2));
        assert!(engine.canceled());
        p.begin_showing(Some(4), Some(t3));
        assert!(!engine.canceled());
        p.begin(None);
        assert!(!engine.canceled());
    }

    #[test]
    fn a_change_waits_the_grace() {
        let p = Progress::default();
        p.set_cancel_grace(60_000);
        p.begin(None);
        p.supersede();
        assert!(!p.canceled(), "the change has not waited the grace");
    }

    #[test]
    fn the_cancel_check_is_asked_only_inside_its_call() {
        let p = Progress::default();
        let asked = std::cell::Cell::new(0);
        let yes = || {
            asked.set(asked.get() + 1);
            true
        };
        assert!(with_cancel_check(&yes, || p.canceled()));
        assert_eq!(asked.get(), 1);
        assert!(!p.canceled(), "the check is gone after the call");
        assert!(!with_cancel_check(&|| false, || p.canceled()));
    }

    #[test]
    fn runs_split_at_last_and_before_first() {
        assert_eq!(runs(&[]), 0);
        assert_eq!(runs(&[(true, true)]), 1);
        // A path of three chunks, then a path of one.
        assert_eq!(runs(&[(true, false), (false, false), (false, true), (true, true)]), 2);
        // A batch that ends inside a path: the last chunk of the batch ends its run.
        assert_eq!(runs(&[(true, false), (false, false)]), 1);
        // A batch that starts inside a path, then a new path.
        assert_eq!(runs(&[(false, false), (false, true), (true, false)]), 2);
        // A chunk marked first ends the run before it even without last.
        assert_eq!(runs(&[(true, false), (true, false), (true, false)]), 3);
    }
}
