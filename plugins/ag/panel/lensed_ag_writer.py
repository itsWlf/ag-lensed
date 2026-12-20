"""The panel's write sequencer: one write per event-loop turn, each confirmed by reading it back.

Autograph overwrites a script's edit made in the same turn as creating an effect, or in the same turn as an edit whose
handler writes parameters (the Lensed effect's handlers write the rig fields, the rig file, and the overrides). So the panel
never writes twice in one turn: every change is a list of steps, and the panel's timer calls `Writer.tick()` once per turn.
A tick does at most one write; the steps after it wait for later ticks. A write counts only once it reads back the same on
`stable` ticks in a row after `settle` ticks.

What a read back that differs means:
- the value from before the write: Autograph put it back, so it is written again, up to `attempts` writes, then the job ends
  with a plain error;
- any other value: someone else (the user in the Inspector, a script) set it while the panel was confirming. Their value
  wins: the job ends with a notice and is not written again. (A step that does not say what it read before, such as a
  wiring step, treats every difference as a put back.)
A job may name a rollback: the job that undoes what its failed steps left (put the previous Depth wiring back); it runs next.
Nothing here waits or sleeps: a tick returns at once.

Plain Python with no Autograph or Qt import, so it is tested against a fake host (tests/test_writer.py, tests/test_backend.py).
"""
import traceback

_UNREAD = object()


class Step:
    """One write and how to confirm it.

    apply(ctx)   makes the write; may raise. ctx is the job's dict, which a step may fill for the steps after it.
    check(ctx)   returns (ok, detail) or (ok, detail, superseded): whether the write holds now, what was read (for the error
                 text), and whether the value read is someone else's. None: the step is done once written (a button press).
    """

    def __init__(self, label, apply, check=None, attempts=3, settle=1, stable=2):
        self.label = label
        self.apply = apply
        self.check = check
        self.attempts = attempts
        self.settle = settle
        self.stable = stable


def value_step(label, read, write, want, same=None, attempts=3):
    """A Step that writes one value and confirms it, telling a put back (the value from before) from someone else's edit.
    read() and write(value) act at a fixed time the caller chose (the time of the user's edit on a keyed parameter)."""
    same = same or same_value

    def apply(ctx):
        if ctx.get("before", _UNREAD) is _UNREAD:
            try:
                ctx["before"] = read()
            except Exception:
                ctx["before"] = None
        write(want)

    def check(ctx):
        got = read()
        if same(got, want):
            return True, repr(got), False
        before = ctx.get("before")
        put_back = before is None or same(got, before)
        return False, repr(got), not put_back
    return Step(label, apply, check, attempts=attempts)


class Wait:
    """Lets `ticks` turns pass without a write: after an effect is created, Autograph's own writes come first."""

    def __init__(self, ticks, label="Waiting for Autograph"):
        self.ticks = ticks
        self.label = label


class Job:
    """Steps that make one change together (wiring the Depth input, a preset); a step that fails ends the job.

    alive()          False when the effect the job writes to is gone.
    done(ok, text)   called when the job ends.
    rollback(ctx)    returns a Job that undoes what a failed job left, run next; or None.
    """

    def __init__(self, label, steps, alive=None, done=None, rollback=None, key=None):
        self.label = label
        self.steps = list(steps)
        self.alive = alive
        self.done = done
        self.rollback = rollback
        self.key = key
        self.ctx = {}
        self.index = 0


class Writer:
    """Runs jobs one step per tick. `writes` counts apply() calls, so tests can see that a tick never writes twice."""

    def __init__(self, log=None):
        self._jobs = []
        self._log = log or (lambda text: None)
        self._phase = None          # None, "write", "settle", "check"
        self._left = 0              # ticks left in the settle phase
        self._tries = 0
        self._held = 0
        self.error = ""
        self.notice = ""
        self.last_done = ""
        self.writes = 0

    # ---------------------------------------------------------------- state for the panel
    @property
    def busy(self):
        return bool(self._jobs)

    @property
    def status(self):
        """What is being applied, for the panel's busy line."""
        if not self._jobs:
            return ""
        job = self._jobs[0]
        n = len(job.steps)
        i = min(job.index, n - 1)
        step = job.steps[i] if n else None
        text = job.label
        if step is not None and n > 1:
            text += " (%d of %d: %s)" % (i + 1, n, step.label)
        elif step is not None and step.label and step.label != job.label:
            text += " (%s)" % step.label
        if len(self._jobs) > 1:
            text += ", %d more waiting" % (len(self._jobs) - 1)
        return text

    def pending_labels(self):
        return [j.label for j in self._jobs]

    def has(self, key):
        """Whether a job with this key is queued or running."""
        return any(j.key == key for j in self._jobs)

    def push(self, job):
        """Queues a job behind the others. A new job clears the last error and notice."""
        self.error = ""
        self.notice = ""
        self._jobs.append(job)
        return job

    def replace(self, key, job):
        """Queues a job in place of a queued, not yet started job with the same key (a value typed again before it was written)."""
        job.key = key
        for i, j in enumerate(self._jobs):
            if j.key == key and (i > 0 or (j.index == 0 and self._phase is None)):
                self._jobs[i] = job
                self.error = ""
                self.notice = ""
                return job
        return self.push(job)

    def clear(self, error=""):
        """Drops every job (the effect was removed, the project closes)."""
        jobs, self._jobs = self._jobs, []
        self._phase = None
        for job in jobs:
            if job.done:
                try:
                    job.done(False, error or "cancelled")
                except Exception:
                    self._log(traceback.format_exc())
        if error:
            self.error = error

    # ---------------------------------------------------------------- the tick
    def tick(self):
        """One turn: at most one write, or one read back. Returns True when something was written."""
        if not self._jobs:
            return False
        job = self._jobs[0]
        if job.alive is not None:
            try:
                alive = job.alive()
            except Exception:
                alive = False
            if not alive:
                self._end(job, False, "%s: the Lensed effect is no longer in the project." % job.label, rollback=False)
                return False
        if job.index >= len(job.steps):
            self._end(job, True, "")
            return False
        step = job.steps[job.index]
        if isinstance(step, Wait):
            if self._phase is None:
                self._phase, self._left = "settle", step.ticks
            if self._left > 0:
                self._left -= 1
                return False
            self._next(job)
            return False
        if self._phase is None:
            self._phase, self._tries, self._held = "write", 0, 0
        if self._phase == "write":
            self._tries += 1
            self.writes += 1
            try:
                step.apply(job.ctx)
            except Exception as e:
                self._log("%s: %s failed:\n%s" % (job.label, step.label, traceback.format_exc()))
                self._end(job, False, "%s: %s failed: %s" % (job.label, step.label, _plain(e)))
                return True
            if step.check is None:
                self._next(job)
            else:
                self._phase, self._left, self._held = "settle", step.settle, 0
            return True
        if self._phase == "settle" and self._left > 0:
            self._left -= 1
            return False
        # read back
        superseded = False
        try:
            r = step.check(job.ctx)
            ok, detail = r[0], r[1]
            superseded = bool(r[2]) if len(r) > 2 else False
        except Exception as e:
            ok, detail = False, "could not be read (%s)" % _plain(e)
        if ok:
            self._held += 1
            self._phase = "check"
            if self._held >= step.stable:
                self._next(job)
            return False
        if superseded:
            text = "%s: changed elsewhere to %s while the panel was applying it; that value is kept." % (job.label, detail)
            self._log(text)
            self._end(job, False, text, superseded=True)
            return False
        if self._tries >= step.attempts:
            self._end(job, False, "%s: %s did not stick; Autograph has %s after %d tries." % (job.label, step.label, detail, self._tries))
            return False
        self._log("%s: %s was put back (%s); writing it again" % (job.label, step.label, detail))
        self._phase = "write"
        return False

    def _next(self, job):
        job.index += 1
        self._phase = None
        if job.index >= len(job.steps):
            self._end(job, True, "")

    def _end(self, job, ok, text, superseded=False, rollback=True):
        if job in self._jobs:
            self._jobs.remove(job)
        self._phase = None
        if ok:
            self.last_done = job.label
        elif superseded:
            self.notice = text
        else:
            self._log(text)
            self.error = text
            if rollback and job.rollback is not None:
                try:
                    undo = job.rollback(job.ctx)
                except Exception:
                    self._log(traceback.format_exc())
                    undo = None
                if undo is not None:
                    self._jobs.insert(0, undo)
        if job.done:
            try:
                job.done(ok, text)
            except Exception:
                self._log(traceback.format_exc())


def _plain(e):
    text = str(e).strip() or type(e).__name__
    return text.splitlines()[0][:200]


def same_value(a, b, tol=1e-6):
    """Whether a value read back is the value written: numbers within a relative tolerance, lists element by element."""
    if isinstance(a, (list, tuple)) or isinstance(b, (list, tuple)):
        if not isinstance(a, (list, tuple)) or not isinstance(b, (list, tuple)) or len(a) != len(b):
            return False
        return all(same_value(x, y, tol) for x, y in zip(a, b))
    if isinstance(a, bool) or isinstance(b, bool):
        return bool(a) == bool(b) and isinstance(a, (bool, int)) and isinstance(b, (bool, int))
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(float(a) - float(b)) <= tol * max(1.0, abs(float(b)))
    return a == b
