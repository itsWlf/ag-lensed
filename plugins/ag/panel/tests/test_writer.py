"""The write sequencer against a fake Autograph that reproduces the overwrite the panel has to design around:
a script edit made in the same turn as creating an effect, or as an edit whose handler writes parameters, is put back at
the end of that turn (seen in Autograph 2027.1).

Run: uv run --no-project --with pytest python -I -m pytest plugins/ag/panel/tests
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("LENSED_PANEL_DIR") or os.path.dirname(HERE))

import lensed_ag_writer as W  # noqa: E402


class FakeAutograph:
    """Parameters, the effect's handlers, and what Autograph does at the end of a turn."""

    def __init__(self):
        self.values = {"lens": "A", "rigFile": "a.json", "focus": 3000.0, "fNumber": 2.0, "quality": "medium", "rigOverrides": ""}
        # The effect's handlers write parameters: a lens choice sets the rig file and the overrides are synced.
        self.handlers = {
            "lens": lambda: self._handler_write("rigFile", self.values["lens"].lower() + ".json"),
            "rigOverrides": lambda: self._handler_write("fNumber", 2.8),
        }
        self.stubborn = set()       # Autograph puts these back at the end of every turn
        self.late = set()           # put back at the end of the second turn after the write, once
        self._late_due = {}
        self.turn = 0
        self.writes_per_turn = []
        self.effects = 0
        self.alive = True

    def _handler_write(self, name, value):
        self.values[name] = value
        self._handler_wrote = True

    def begin(self):
        self.turn += 1
        self._start = dict(self.values)
        self._script = []
        self._handler_wrote = False
        self._created = False

    def write(self, name, value):
        self._script.append(name)
        self.values[name] = value
        if name in self.handlers:
            self.handlers[name]()
            self._handler_trigger = name

    def create_effect(self):
        self._created = True
        self.effects += 1

    def end_turn(self):
        self.writes_per_turn.append(len(self._script))
        if self._created or self._handler_wrote:
            trigger = getattr(self, "_handler_trigger", None) if self._handler_wrote and not self._created else None
            for name in self._script:
                if name != trigger:
                    self.values[name] = self._start[name]
        for name in self._script:
            if name in self.stubborn:
                self.values[name] = self._start[name]
        for name, (due, value) in list(self._late_due.items()):
            if self.turn >= due:
                self.values[name] = value
                del self._late_due[name]
        for name in self._script:
            if name in self.late:
                self.late.discard(name)
                self._late_due[name] = (self.turn + 2, self._start[name])
        self._handler_trigger = None


def set_step(fake, name, value, **kw):
    return W.Step(name, lambda ctx: fake.write(name, value), lambda ctx: (W.same_value(fake.values.get(name), value), repr(fake.values.get(name))), **kw)


def run(writer, fake, turns=60):
    for _ in range(turns):
        fake.begin()
        writer.tick()
        fake.end_turn()
        if not writer.busy:
            break


def test_the_fake_loses_edits_as_autograph_does():
    """Two script edits in one turn, the first with a handler that writes parameters: the second is put back.
    Creating an effect and setting its rig file in one turn: the rig file is put back. (Without this the tests below prove nothing.)"""
    fake = FakeAutograph()
    fake.begin()
    fake.write("lens", "B")
    fake.write("focus", 1234.0)
    fake.end_turn()
    assert fake.values["lens"] == "B" and fake.values["rigFile"] == "b.json"
    assert fake.values["focus"] == 3000.0
    fake.begin()
    fake.create_effect()
    fake.write("rigFile", "custom.json")
    fake.end_turn()
    assert fake.values["rigFile"] == "b.json"


def test_one_write_per_turn_and_nothing_lost():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("several", [set_step(fake, "lens", "B"), set_step(fake, "focus", 1234.0), set_step(fake, "rigOverrides", '{"a":1}'),
                             set_step(fake, "quality", "high")]))
    run(w, fake)
    assert not w.busy and w.error == ""
    assert fake.values["lens"] == "B" and fake.values["rigFile"] == "b.json"
    assert fake.values["focus"] == 1234.0 and fake.values["rigOverrides"] == '{"a":1}' and fake.values["quality"] == "high"
    assert max(fake.writes_per_turn) == 1
    assert w.writes == 4


def test_jobs_queue_behind_each_other():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("a", [set_step(fake, "lens", "C")]))
    w.push(W.Job("b", [set_step(fake, "focus", 500.0)]))
    w.push(W.Job("c", [set_step(fake, "fNumber", 5.6)]))
    run(w, fake)
    assert (fake.values["lens"], fake.values["focus"], fake.values["fNumber"]) == ("C", 500.0, 5.6)
    assert max(fake.writes_per_turn) == 1


def test_create_then_set_waits_for_autograph():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("add", [W.Step("Add", lambda ctx: fake.create_effect(), lambda ctx: (fake.effects == 1, "%d effects" % fake.effects), attempts=1, stable=1),
                         W.Wait(2), set_step(fake, "rigFile", "custom.json")]))
    run(w, fake)
    assert w.error == "" and fake.effects == 1 and fake.values["rigFile"] == "custom.json"


def test_value_that_never_sticks_is_a_plain_error():
    fake = FakeAutograph()
    fake.stubborn.add("focus")
    done = []
    w = W.Writer()
    w.push(W.Job("Focus (mm)", [set_step(fake, "focus", 1234.0, attempts=3), set_step(fake, "quality", "low")], done=lambda ok, e: done.append((ok, e))))
    w.push(W.Job("f-number", [set_step(fake, "fNumber", 8.0)]))
    run(w, fake)
    assert "Focus (mm)" in w.error or done[0][1].startswith("Focus (mm)")
    assert done[0][0] is False and "did not stick" in done[0][1] and "3000.0" in done[0][1] and "3 tries" in done[0][1]
    assert fake.values["quality"] == "medium"          # the failed job's next step was not run
    assert fake.values["fNumber"] == 8.0                # the next job still ran
    assert w.writes == 4


def test_button_press_then_a_write():
    """A press with no value to read back (Reset to lens) whose handler writes parameters, then a write: the write waits a turn."""
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("Reset, then f-number", [W.Step("Press", lambda ctx: fake.write("rigOverrides", "")),
                                         set_step(fake, "fNumber", 11.0)]))
    run(w, fake)
    assert w.error == "" and fake.values["fNumber"] == 11.0
    assert max(fake.writes_per_turn) == 1


def test_value_put_back_a_turn_later_is_written_again():
    fake = FakeAutograph()
    fake.late.add("focus")
    w = W.Writer()
    w.push(W.Job("Focus", [set_step(fake, "focus", 4321.0)]))
    run(w, fake)
    assert w.error == "" and fake.values["focus"] == 4321.0
    assert w.writes == 2


def test_check_once_is_not_enough():
    """With stable=1 a late put-back is missed; the default (stable=2) catches it. Shows the default matters."""
    fake = FakeAutograph()
    fake.late.add("focus")
    w = W.Writer()
    w.push(W.Job("Focus", [set_step(fake, "focus", 4321.0, stable=1)]))
    run(w, fake)
    for _ in range(3):
        fake.begin()
        fake.end_turn()
    assert fake.values["focus"] == 3000.0


def test_gone_effect_ends_the_job():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("Lens", [set_step(fake, "lens", "B")], alive=lambda: fake.alive))
    fake.alive = False
    run(w, fake)
    assert "no longer in the project" in w.error and fake.values["lens"] == "A"


def test_retyped_value_replaces_the_waiting_one():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("busy", [set_step(fake, "quality", "high")]))
    w.replace(("quick", "focus"), W.Job("Focus", [set_step(fake, "focus", 1.0)]))
    w.replace(("quick", "focus"), W.Job("Focus", [set_step(fake, "focus", 2.0)]))
    assert len(w.pending_labels()) == 2
    run(w, fake)
    assert fake.values["focus"] == 2.0 and w.writes == 2


def test_apply_that_raises_fails_at_once():
    w = W.Writer()

    def boom(ctx):
        raise ValueError("Raises ValueError on a Param that cannot have a generator\nmore")
    w.push(W.Job("Depth", [W.Step("Connect", boom, lambda ctx: (True, ""))]))
    fake = FakeAutograph()
    run(w, fake)
    assert w.error == "Depth: Connect failed: Raises ValueError on a Param that cannot have a generator"
    assert w.writes == 1


def test_status_text():
    fake = FakeAutograph()
    w = W.Writer()
    w.push(W.Job("Depth from the 3D render", [set_step(fake, "lens", "B"), set_step(fake, "focus", 1.0)]))
    w.push(W.Job("Lens", [set_step(fake, "lens", "C")]))
    assert w.busy
    assert w.status == "Depth from the 3D render (1 of 2: lens), 1 more waiting"
    run(w, fake)
    assert not w.busy and w.status == "" and w.last_done == "Lens"


def test_same_value():
    assert W.same_value(2.0, 2.0000000001)
    assert not W.same_value(2.0, 2.01)
    assert W.same_value([1.0, 2.0], (1.0, 2.0))
    assert not W.same_value([1.0], [1.0, 2.0])
    assert W.same_value(True, True) and not W.same_value(True, False) and not W.same_value(True, "True")
    assert W.same_value("Half", "Half") and not W.same_value("Half", "Full")
