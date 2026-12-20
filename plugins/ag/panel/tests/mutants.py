"""Shows that the panel's tests can fail: each mutant is a copy of the panel's modules with one deliberate fault, and the
tests must fail on every one of them.

Run: uv run --no-project --with pytest python -I plugins/ag/panel/tests/mutants.py
Exit status 0 when every mutant was caught.
"""
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PANEL = os.path.dirname(HERE)

# (module, text, replacement, what the fault is)
MUTANTS = [
    ("lensed_ag_writer.py", "            if step.check is None:\n                self._next(job)",
     "            if True:\n                self._next(job)", "a write is never read back"),
    ("lensed_ag_writer.py", "        if self._tries >= step.attempts:", "        if True:", "a value put back is never written again"),
    ("lensed_ag_writer.py", "    def __init__(self, label, apply, check=None, attempts=3, settle=1, stable=2):",
     "    def __init__(self, label, apply, check=None, attempts=3, settle=1, stable=1):", "one read back counts as stuck"),
    ("lensed_ag_writer.py", "            if step.check is None:\n                self._next(job)\n            else:",
     "            if step.check is None:\n                self._next(job)\n                self.tick()\n            else:",
     "a step after a button press writes in the same turn"),
    ("lensed_ag_writer.py", "            if not alive:", "            if False:", "a removed effect is still written to"),
    ("lensed_ag_lenses.py", 'return "".join(c for c in "%s  |  %s" % (category(doc), name) if c not in _LABEL_DROPPED)',
     'return "%s  |  %s" % (category(doc), name)', "labels keep the characters the effect drops"),
    ("lensed_ag_lenses.py", "    kept.sort(key=lambda e: (rank(e), e[\"sortFocal\"], e[\"name\"], e[\"rel\"]))",
     "    kept.sort(key=lambda e: (rank(e), e[\"name\"], e[\"rel\"]))", "the gallery is not in the menu's order"),
    ("lensed_ag_lenses.py", '    if "anamorphic" in name:\n        return "Anamorphic"', '    if False:\n        return "Anamorphic"', "anamorphic lenses are filed as spherical"),
    ("lensed_ag_lenses.py", "        if all(w in e[\"search\"] for w in words):", "        if any(w in e[\"search\"] for w in words) or not words:",
     "search takes any word instead of every word"),
    ("lensed_ag_lenses.py", "    return hashlib.sha1(data).hexdigest()[:16]", "    return hashlib.md5(data).hexdigest()[:16]", "previews looked up under the wrong name"),
    ("lensed_ag_rig.py", "        if v is None:\n            out.pop(key, None)", "        if v is None:\n            out[key] = None", "a null in the overrides does not remove"),
    ("lensed_ag_rig.py", '    set_path(out, "sensor.%s.enabled" % kind, True)', "    pass", "a sensor preset does not switch its section on"),
    ("lensed_ag_rig.py", '    {"id": "fNumber", "param": "rig_iris_fNumber",', '    {"id": "fNumber", "param": "rig_iris_fnumber",',
     "a quick control names a parameter the effect does not have"),
    ("lensed_ag_rig.py", "            data[\"contamination\"] = after[\"contamination\"]", "            pass", "a wear level is not written"),
    ("lensed_ag_rig.py", "        ov[\"lens\"].pop(\"surfaces\", None)", "        pass", "a build is made over another lens's surface list"),
    ("lensed_ag_writer.py", "        put_back = before is None or same(got, before)", "        put_back = True", "an Inspector edit made while the panel confirms is overwritten"),
    ("lensed_ag_host.py", "        return writer.value_step(label, lambda: self.read(name, t), lambda v: self.write(name, v, t), value)",
     "        return writer.value_step(label, lambda: self.read(name), lambda v: self.write(name, v), value)", "a keyed edit follows the playhead"),
    ("lensed_ag_host.py", "        if not ctx.get(\"connected\"):", "        if True:", "a failed wiring is not undone"),
    ("lensed_ag_host.py", "        if sig != self.sig or", "        if True or sig != self.sig or", "every tick searches every layer"),
    ("lensed_ag_host.py", "        if lay is not None and ctx[\"noted\"] != keep and layer_visible(lay) is False and not layer_visibility_keyed(lay):",
     "        if False:", "a disconnect leaves the layer the panel hid hidden"),
    ("lensed_ag_host.py", "        if layer_visible(layer) is True and not layer_visibility_keyed(layer):", "        if not layer_visibility_keyed(layer):",
     "a layer the user hid is noted as the panel's"),
    ("lensed_ag_host.py", "        inst.param(DEPTH).setGeneratorEffect(ctx[\"new\"], 0, True)\n        ctx[\"connected\"] = True",
     "        inst.param(DEPTH).setGeneratorEffect(_layer_image(), 0, True)\n        inst.param(DEPTH).setGeneratorEffect(ctx[\"new\"], 0, True)\n        ctx[\"connected\"] = True",
     "a wiring connects a half-made generator first"),
    ("lensed_ag_controller.py", "        want = self._project_open and (any(self._views.values()) or self.writer.busy)", "        want = self._project_open",
     "the poller runs with no view shown"),
    ("lensed_ag_controller.py", "        want = self._project_open and (any(self._views.values()) or self.writer.busy)",
     "        want = self._project_open and any(self._views.values())", "a job waits for the panel to be shown again"),
    ("lensed_ag_controller.py", "                self._follow[inst.key] = (inst, rig_file, build, seed)", "                pass",
     "a Build preset does not follow a lens picked in the panel"),
    ("lensed_ag_controller.py", "        steps = list(steps) + host.unhide_steps(inst, comp, keep=keep_layer) + list(hide)",
     "        steps = list(steps) + list(hide) + host.unhide_steps(inst, comp, keep=keep_layer)", "a second hidden layer takes the first one's note"),
    ("lensed_ag_host.py", "    return layer if effect == inst.key and layer else \"\"", "    return layer", "a copied effect's note shows the original's layer"),
    ("lensed_ag_controller.py", "        if not closing:\n            self.project_opened()", "        if False:\n            self.project_opened()",
     "a cancelled close leaves the panel stopped"),
    ("lensed_ag_controller.py", "        self.writer.clear()\n        self.writer.error = self.writer.notice = self.writer.last_done = \"\"\n        self._reset()",
     "        self.writer.clear(\"The project was closed.\")\n        self._reset()", "closing a project shows a red error"),
    ("lensed_ag_controller.py", "self.writer.error = self.writer.notice = self.writer.last_done = \"\"", "self.writer.error = self.writer.notice = \"\"",
     "the last notice comes back after reopening"),
    ("lensed_ag_controller.py", "                look = not e[\"busy\"] and now - e[\"at\"] >= self.refresh", "                look = False",
     "a rig file is never read again"),
    ("lensed_ag_host.py", "    below = list(reversed(layers[:idx])) if idx >= 0 else layers      # nearest first",
     "    below = layers[idx + 1:] if idx >= 0 else layers", "the layers over the effect are taken as under it"),
    ("lensed_ag_controller.py", "        if self.writer.has(key):", "        if False:", "Add pressed twice adds two"),
    ("lensed_ag_controller.py", "            if ok:\n                self.writer.push(writer.Job(\"3D render depth settings\"", "            if True:\n                self.writer.push(writer.Job(\"3D render depth settings\"",
     "a failed 3D wiring still changes the depth settings"),
    ("lensed_ag_controller.py", "        self._layer = None\n", "        pass\n", "a closed project's layer is kept"),
    ("lensed_ag_lenses.py", "            try:\n                self.found.append(_entry(rel, path, data, doc, self.thumbs))\n            except Exception as e:",
     "            if True:\n                self.found.append(_entry(rel, path, data, doc, self.thumbs))\n            if False:", "one odd lens file empties the gallery"),
]


def main():
    caught = 0
    for module, text, repl, what in MUTANTS:
        with tempfile.TemporaryDirectory() as d:
            for f in os.listdir(PANEL):
                if f.endswith(".py"):
                    shutil.copyfile(os.path.join(PANEL, f), os.path.join(d, f))
            path = os.path.join(d, module)
            with open(path, encoding="utf-8") as f:
                src = f.read()
            if src.count(text) != 1:
                print("STALE  %s: the text to change is not in %s once" % (what, module))
                continue
            with open(path, "w", encoding="utf-8") as f:
                f.write(src.replace(text, repl))
            env = dict(os.environ, LENSED_PANEL_DIR=d)
            r = subprocess.run([sys.executable, "-I", "-m", "pytest", "-q", "-x", "-p", "no:cacheprovider", HERE], env=env,
                               capture_output=True, text=True)
            if r.returncode != 0:
                caught += 1
                failed = [line for line in r.stdout.splitlines() if line.startswith("FAILED")]
                print("caught %s (%s)" % (what, failed[0].split("::")[-1].split(" ")[0] if failed else "error"))
            else:
                print("MISSED %s" % what)
    print("%d of %d mutants caught" % (caught, len(MUTANTS)))
    return 0 if caught == len(MUTANTS) else 1


if __name__ == "__main__":
    sys.exit(main())
