"""The Lensed panel's logic, without Qt: what it shows, what each control does, and when it polls.

lensed_ag_backend.Backend wraps one Controller for QML (properties, slots, and the timer); the tests drive a Controller
directly against a fake Autograph (tests/test_backend.py).

Each tick:
1. the writer makes at most one write or one read back (lensed_ag_writer);
2. the selection is read (one call; the layers are searched only when it changed);
3. what the panel shows is read again: every second tick, every fourth after a while with no change, and at once after an
   edit, a job's end, or a new selection;
4. a few more lens files are read for the gallery until the index is complete.
Nothing waits: a tick returns at once. Rig files are read on a thread of their own (a file on an unreachable share would
otherwise hold Autograph's main thread).

The poller runs only while a view of the panel is shown and a project is open (`active`); the backend starts and stops its
timer on `on_active`.
"""
import json
import os
import threading
import time
import traceback

import lensed_ag_host as host
import lensed_ag_lenses as lenses
import lensed_ag_rig as rig
import lensed_ag_writer as writer

LIST_EVERY = 16          # ticks between readings of the project's footage and layers
INDEX_FILES_PER_TICK = 20
READ_EVERY = 2           # ticks between readings of the shown effect
READ_EVERY_IDLE = 4      # ... once nothing changed for IDLE_AFTER readings
IDLE_AFTER = 25
NO_BUILD = (None, "", "perfect", rig.CUSTOM)


def _norm(path):
    return os.path.normcase(os.path.normpath(path)) if path else ""


class RigFiles:
    """Rig documents: get(path) returns the parsed document, None while it is first read, or False when it cannot be read.
    A file of the installed lens library (local, under `local_root`) is read at once; any other (a custom rig file, which may be
    on a share) on a daemon thread of its own, so a read that hangs neither holds Autograph's main thread nor keeps it from
    quitting. The thread runs only file reading and JSON parsing, no Autograph or Qt call.
    A file is looked at again once `refresh` seconds have passed since the last look: read again when its size or modification
    time changed, or when it could not be read before (a share back online). Until then get() returns what was read last."""

    def __init__(self, threaded=True, refresh=3.0, clock=None):
        self._docs = {}             # path -> {"doc", "stamp", "at", "busy"}
        self._lock = threading.Lock()
        self.threaded = threaded
        self.refresh = refresh
        self.clock = clock or time.monotonic
        self.local_root = ""
        self.threads = 0
        self.reads = 0

    @staticmethod
    def _stamp(path):
        try:
            st = os.stat(path)
            return (st.st_size, st.st_mtime_ns)
        except OSError:
            return None

    def _look(self, path):
        stamp = self._stamp(path)
        with self._lock:
            e = self._docs[path]
            same = stamp is not None and stamp == e["stamp"] and e["doc"] not in (None, False)
        doc = None
        if not same:
            try:
                with open(path, "r", encoding="utf-8") as f:
                    doc = json.load(f)
                doc = doc if isinstance(doc, dict) else False
            except Exception:
                doc = False
        with self._lock:
            e = self._docs[path]
            if not same:
                e["doc"], e["stamp"] = doc, stamp
                self.reads += 1
            e["at"], e["busy"] = self.clock(), False

    def get(self, path):
        if not path:
            return False
        now = self.clock()
        with self._lock:
            e = self._docs.get(path)
            if e is None:
                e = self._docs[path] = {"doc": None, "stamp": None, "at": now, "busy": False}
                look = True
            else:
                look = not e["busy"] and now - e["at"] >= self.refresh
            if look:
                e["busy"] = True
        if look:
            local = bool(self.local_root) and _norm(path).startswith(_norm(self.local_root) + os.sep)
            if self.threaded and not local:
                self.threads += 1
                threading.Thread(target=self._look, args=(path,), daemon=True, name="lensed-rig-read").start()
            else:
                self._look(path)
        with self._lock:
            return self._docs[path]["doc"]


class Controller:
    def __init__(self, autograph, plugin_dir, log=None, clock=None, threaded_files=True):
        self.ag = autograph
        self.plugin_dir = plugin_dir
        self.thumbs_dir = os.path.join(plugin_dir, "thumbs")
        self.log = log or (lambda text: None)
        self.clock = clock or time.perf_counter
        self.on_state = None          # () -> None, after `state` changed
        self.on_lenses = None         # () -> None, after `lens_rows` changed
        self.on_active = None         # (bool) -> None, when the poller should start or stop
        self.on_waiting = None        # (bool) -> None, while a project close is pending: look again now and then (recheck_project)
        self.thumb_url = lambda name: name
        self.state = {"target": "starting"}
        self.lens_rows = []
        self.writer = writer.Writer(self.log)
        self.selection = host.Selection()
        self.depth = host.DepthReader()
        self.files = RigFiles(threaded_files, clock=clock)
        self._views = {}
        self._project_open = True
        self._active = False
        self._reset()
        self._resources = ""
        self._builder = None
        self._index = []
        self._filter_values = {"category": [], "use": [], "era": []}
        self._search = {"text": "", "category": lenses.ALL, "use": lenses.ALL, "era": lenses.ALL}
        self._sensor = self._load_sensor()
        self._sensor_entries = {k: rig.sensor_entries(self._sensor, k) for k in ("grain", "noise")}
        try:
            import lensed_ag_condition as cond      # staged copy of plugins/nuke/lensed_condition.py
        except Exception:
            cond = None
        self.condition = cond
        self.ticks = 0
        self.stats = {"ticks": 0, "reads": 0, "totalMs": 0.0, "maxMs": 0.0, "readMs": 0.0, "maxReadMs": 0.0, "selectionScans": 0}

    def _load_sensor(self):
        try:
            with open(os.path.join(self.plugin_dir, "data", "sensorpresets.json"), "r", encoding="utf-8") as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    def _reset(self):
        """Drops every Autograph object (a closed project's wrappers must not be used again)."""
        self._inst = None
        self._layer = None
        self._effects = []
        self._insts = {}
        self._choice = {}
        self._pending = {}
        self._lists = {"footage": [], "layers": []}
        self._follow = {}
        self._rig_key = None
        self._rig_info = {}
        self._notice = ""
        self._last_done = ""
        self._dirty = True
        self._unchanged = 0
        self._layer_scan = 0
        self.selection = host.Selection()
        self.depth = host.DepthReader()

    # ------------------------------------------------------------------ the poller
    @property
    def active(self):
        return self._active

    def _update_active(self):
        # A job still being applied keeps the poller going with no view shown, so an edit lands at once, never when the
        # panel is next shown.
        want = self._project_open and (any(self._views.values()) or self.writer.busy)
        if want != self._active:
            self._active = want
            self.log("panel %s" % ("polling" if want else "stopped polling"))
            if self.on_active:
                self.on_active(want)

    def set_view_shown(self, token, shown):
        """A view of the panel (its QML item) is shown or hidden; token None forgets it (destroyed)."""
        if shown is None:
            self._views.pop(token, None)
        else:
            self._views[token] = bool(shown)
        self._dirty = True
        self._update_active()

    def project_closing(self):
        """Autograph is about to close the project: drop its objects and its jobs (no message: closing is not an error), and
        look now and then whether a project is open again, since a cancelled close sends no event."""
        self.writer.clear()
        self.writer.error = self.writer.notice = self.writer.last_done = ""
        self._reset()
        self._project_open = False
        self._publish({"target": "noProject"})
        self._update_active()
        if self.on_waiting:
            self.on_waiting(True)

    def project_opened(self):
        self._project_open = True
        self.writer.error = self.writer.notice = ""
        self._notice = ""
        self._dirty = True
        self._update_active()
        if self.on_waiting:
            self.on_waiting(False)

    def recheck_project(self):
        """While a close is pending: a project that is open and not closing (a close that was cancelled, or a project opened
        without the event) starts the panel again."""
        project = self.ag.app.getActiveProject()
        try:
            closing = project is None or project.isClosingProject()
        except Exception:
            closing = True
        if not closing:
            self.project_opened()

    def shutdown(self):
        self._views = {}
        self._project_open = False
        self.writer.clear()
        self._reset()
        self._update_active()
        if self.on_waiting:
            self.on_waiting(False)

    # ------------------------------------------------------------------ the tick
    def tick(self):
        start = self.clock()
        try:
            self._tick()
        except Exception:
            self.log("tick failed:\n" + traceback.format_exc())
        ms = (self.clock() - start) * 1000.0
        s = self.stats
        s["ticks"] += 1
        s["totalMs"] += ms
        s["maxMs"] = max(s["maxMs"], ms)

    def _tick(self):
        self.ticks += 1
        project = self.ag.app.getActiveProject()
        if project is None or project.isClosingProject():
            if self._inst is not None or self.writer.busy or self._layer is not None:
                self.writer.clear()
                self._reset()
            self._publish({"target": "noProject"})
            return
        try:
            if project.loadingSerialization:
                return
        except Exception:
            pass
        wrote = self.writer.tick()
        if self.writer.last_done and self.writer.last_done != self._last_done:
            self._last_done = self.writer.last_done
            self._notice = "Applied: %s" % self.writer.last_done
            self._dirty = True
        tl = host.timeline(project)
        if self._find_instance(tl):
            self._dirty = True
        if self.ticks % LIST_EVERY == 1 or self._dirty and not self._lists["footage"] and self.ticks % 4 == 0:
            self._read_lists(project, tl)
        self._index_tick()
        self._follow_tick()
        every = READ_EVERY_IDLE if self._unchanged >= IDLE_AFTER else READ_EVERY
        if self._dirty or (not wrote and self.ticks % every == 0):
            self.refresh(tl)
        self._update_active()

    def refresh(self, tl=None):
        """Reads what the panel shows and publishes it."""
        start = self.clock()
        if tl is None:
            project = self.ag.app.getActiveProject()
            tl = host.timeline(project) if project is not None else None
        changed = self._publish(self._read_state(tl))
        self._unchanged = 0 if changed else self._unchanged + 1
        self._dirty = False
        ms = (self.clock() - start) * 1000.0
        self.stats["reads"] += 1
        self.stats["readMs"] += ms
        self.stats["maxReadMs"] = max(self.stats["maxReadMs"], ms)
        self.stats["selectionScans"] = self.selection.scans

    def _publish(self, state):
        if state != self.state:
            self.state = state
            if self.on_state:
                self.on_state()
            return True
        return False

    def _find_instance(self, tl):
        """Reads the selection; True when what the panel edits changed."""
        before = (host.unique(self._layer), self._inst.key if self._inst is not None else "")
        layer, effects, picked = self.selection.read(tl)
        if layer is None or not effects:
            self._layer, self._effects, self._inst = layer, [], None
            return (host.unique(layer), "") != before
        keys = [host.unique(e) for e in effects]
        lkey = host.unique(layer)
        if picked is not None:
            want = host.unique(picked)
            self._choice[lkey] = want
        else:
            want = self._choice.get(lkey)
            if want not in keys:
                want = keys[0]
        insts = {}
        for e in effects:
            k = host.unique(e)
            old = self._insts.get(k)
            insts[k] = old if old is not None and old.alive() and host.unique(old.layer) == lkey else host.Instance(e, layer, tl)
            insts[k].tl = tl
        self._insts = insts
        self._layer = layer
        self._effects = effects
        self._inst = insts[want]
        if not self._index and self._builder is None:
            self._take_resources(self._inst.resources())
        return (lkey, want) != before

    def _read_lists(self, project, tl):
        foot = []
        for it in host.footage_items(project):
            foot.append({"id": host.unique(it), "name": host.name_of(it)})
        lays = []
        own = host.unique(self._layer) if self._layer is not None else ""
        try:
            comp = tl.activeComposition if tl is not None else None
        except Exception:
            comp = None
        for l in reversed(host.layers_of(comp)):      # top first, as the Timeline lists them
            u = host.unique(l)
            if u and u != own:
                lays.append({"id": u, "name": host.name_of(l), "is3d": host.is_3d_layer(l)})
        if {"footage": foot, "layers": lays} != self._lists:
            self._lists = {"footage": foot, "layers": lays}
            self._dirty = True
        if not self._resources and self.ticks <= LIST_EVERY + 1:
            for c in host.resources_candidates():
                if os.path.isdir(os.path.join(c, "lenses")):
                    self._take_resources(c)
                    break

    # ------------------------------------------------------------------ the lens index
    def _take_resources(self, path):
        if not path or _norm(path) == _norm(self._resources):
            return
        if not os.path.isdir(os.path.join(path, "lenses")):
            return
        self._resources = path
        self.files.local_root = path
        self._builder = lenses.IndexBuilder(os.path.join(path, "lenses"), self.thumbs_dir)
        self._index = []
        self.log("lens library: %s (%d files)" % (path, self._builder.total))

    def _index_tick(self):
        if self._builder is None:
            return
        if self._builder.step(INDEX_FILES_PER_TICK):
            self._index = self._builder.entries
            for rel, why in self._builder.skipped:
                self.log("lens library: %s left out: %s" % (rel, why))
            self._builder = None
            self._filter_values = lenses.filter_values(self._index)
            self.log("lens library indexed: %d lenses, %d with a preview" % (len(self._index), sum(1 for e in self._index if e["thumb"])))
            self._refilter()
            self._dirty = True

    def _refilter(self):
        s = self._search
        hits = lenses.search(self._index, s["text"], s["category"], s["use"], s["era"])
        rows = []
        for e in hits:
            rows.append({
                "rel": e["rel"], "name": e["name"], "label": e["label"], "category": e["category"],
                "maker": e["maker"], "type": e["type"], "year": e["year"], "focal": e["focalText"], "fnum": e["fText"],
                "tags": ", ".join(e["tags"]), "elements": e["elements"], "groups": e["groups"],
                "thumb": self.thumb_url(e["thumb"]) if e["thumb"] else "",
            })
        self.lens_rows = rows
        if self.on_lenses:
            self.on_lenses()

    # ------------------------------------------------------------------ a Build preset follows the lens
    def _follow_tick(self):
        """After the panel itself changed an effect's lens (its gallery or Custom rig file) over a Build preset, it writes the same
        build for the new lens, as the Nuke node does (the effect has dropped the surface list made for the last lens).
        A lens changed anywhere else (the Inspector, a script, while the panel is hidden) is left to the effect: the Build is
        dropped and the new lens renders as designed; the panel never acts later on something it did not do."""
        for key, (inst, rig_file, build, seed) in list(self._follow.items()):
            if not inst.alive():
                self._follow.pop(key, None)
                continue
            doc = self.files.get(rig_file)
            if doc is None:
                continue
            self._follow.pop(key, None)
            if doc is False or self.condition is None:
                continue
            title = "Build \u201c%s\u201d for the new lens" % build

            def make(ov, inst=inst, rig_file=rig_file, build=build, seed=seed):
                if _norm(inst.read("rigFile") or "") != _norm(rig_file):
                    raise RuntimeError("the lens changed again")
                return rig.condition_overrides(self.condition, self.files.get(rig_file), ov, build=build, seed=seed)
            self.writer.push(writer.Job(title, [self._overrides_step(inst, "Build", make)], alive=inst.alive, key=("preset", key, "build")))

    def _build_now(self, inst):
        """(build, seed) the shown rig matches, if the panel has worked it out for this effect and its current rig file."""
        key = self._rig_key
        if key is None or key[0] != inst.key or _norm(key[1]) != _norm(inst.read("rigFile", host.INV) or ""):
            return None, None
        return self._rig_info.get("build"), self._rig_info.get("seed")

    def _lens_job_done(self, inst, build, seed):
        """The done callback of the panel's own lens jobs: a real Build before the change is written again for the new lens."""
        def done(ok, error):
            if ok and build not in NO_BUILD and inst.alive():
                rig_file = inst.read("rigFile", host.INV) or ""
                self._follow[inst.key] = (inst, rig_file, build, seed)
                self.files.get(rig_file)
        return done

    # ------------------------------------------------------------------ what the panel shows
    def _read_state(self, tl):
        st = {
            "target": "none",
            "busy": self.writer.busy,
            "busyText": self.writer.status,
            "error": self.writer.error,
            "notice": self.writer.notice or self._notice,
            "library": {"ready": bool(self._index), "count": len(self._index), "shown": len(self.lens_rows),
                        "loading": self._builder is not None, "found": bool(self._resources),
                        "filters": self._filter_values, "search": dict(self._search)},
            "footage": self._lists["footage"],
            "layers": self._lists["layers"],
        }
        layer = self._layer
        if layer is None or not host.alive(layer):
            st["target"] = "noLayer"
            return st
        st["layerName"] = host.name_of(layer)
        effects = self._effects
        if not effects or self._inst is None:
            st["target"] = "noEffect"
            st["canAdd"] = host.modifiers_of(layer) is not None and not self.writer.has(("add", host.unique(layer)))
            return st
        inst = self._inst
        if not inst.alive():
            st["target"] = "noEffect"
            return st
        st["target"] = "one" if len(effects) == 1 else "several"
        st["effects"] = ["%s %d" % (host.name_of(e), i + 1) if len(effects) > 1 else host.name_of(e) for i, e in enumerate(effects)]
        st["effectIndex"] = next((i for i, e in enumerate(effects) if host.unique(e) == inst.key), 0)
        values, choices, keyed = {}, {}, {}
        for q in rig.QUICK:
            v = inst.read(q["param"])
            if q["kind"] == "choice":
                choices[q["id"]] = inst.entries(q["param"])
                v = str(v) if v is not None else ""
            elif q["kind"] == "bool":
                v = bool(v)
            else:
                v = float(v) if isinstance(v, (int, float)) else 0.0
            if q["id"] in self._pending:
                v = self._pending[q["id"]]
            values[q["id"]] = v
            keyed[q["id"]] = inst.keyed(q["param"]) if q["kind"] == "number" else False
        st["values"] = values
        st["choices"] = choices
        st["keyed"] = keyed
        st["shown"] = {q["id"]: rig.visible(q, values) for q in rig.QUICK}
        st["focusNote"] = rig.FOCUS_NOTES.get(values.get("focusFrom"), "")
        st["depth"] = self.depth.read(inst)
        st["lens"] = self._lens_state(inst)
        st["presets"] = self._preset_state(inst, st["lens"]["path"])
        return st

    def _lens_state(self, inst):
        label = inst.read("lens")
        path = inst.read("rigFile") or ""
        e = lenses.find_by_path(self._index, path) if self._index else None
        return {"label": str(label or ""), "path": str(path), "rel": e["rel"] if e else "",
                "name": e["name"] if e else (os.path.basename(str(path)) or "none"),
                "detail": ("%s  %s" % (e["focalText"], e["fText"])).strip() if e else "custom rig file", "custom": e is None}

    def _preset_state(self, inst, rig_file):
        out = {}
        for p in rig.EFFECT_PRESETS:
            out[p["id"]] = {"value": str(inst.read(p["param"]) or ""), "entries": inst.entries(p["param"])}
        info = self._rig_presets(inst, rig_file)
        for kind in ("grain", "noise"):
            labels = [e["label"] for e in self._sensor_entries[kind]] + [rig.CUSTOM]
            key = info.get(kind, rig.CUSTOM)
            label = next((e["label"] for e in self._sensor_entries[kind] if e["key"] == key), rig.CUSTOM)
            out[kind] = {"value": label, "entries": labels if self._sensor_entries[kind] else []}
        if self.condition is not None:
            out["build"] = {"value": info.get("build", ""), "entries": list(self.condition.BUILD_PRESETS) + [rig.CUSTOM]}
            out["wear"] = {"value": info.get("wear", ""), "entries": list(self.condition.WEAR_PRESETS) + [rig.CUSTOM]}
            out["seed"] = info.get("seed", 1)
        return out

    def _rig_presets(self, inst, rig_file):
        """The sensor presets and the build and wear the rig matches, worked out again only when the rig file, its overrides,
        or a sensor field changed; build and wear are left out while the rig file is still being read."""
        fields = {}
        for kind in ("grain", "noise"):
            for e in self._sensor_entries[kind]:
                for path in e["fields"]:
                    fields.setdefault(path, None)
        for path in fields:
            fields[path] = inst.read(rig.param_of_path(path))
        ov_text = inst.read("rigOverrides") or ""
        doc = self.files.get(rig_file) if self.condition is not None else False
        key = (inst.key, rig_file, ov_text, json.dumps(fields, sort_keys=True, default=str), doc is None)
        if key == self._rig_key:
            return self._rig_info
        info = {}
        for kind in ("grain", "noise"):
            info[kind] = rig.sensor_preset_of(self._sensor_entries[kind], lambda p: fields.get(p))
        if isinstance(doc, dict):
            try:
                ov = rig.parse_overrides(ov_text)
            except ValueError:
                ov = {}
            merged = rig.merge_patch(doc, ov)
            seed = rig.condition_seed(self.condition, merged)
            info["build"], info["wear"] = rig.condition_of(self.condition, merged, seed)
            info["seed"] = seed
        self._rig_key, self._rig_info = key, info
        return info

    # ------------------------------------------------------------------ jobs
    def _job(self, label, steps, key=None, done=None, rollback=None):
        inst = self._inst
        job = writer.Job(label, steps, alive=inst.alive if inst is not None else None, done=done, rollback=rollback)
        if key is not None:
            self.writer.replace(key, job)
        else:
            self.writer.push(job)
        self._notice = ""
        self._dirty = True
        self._update_active()
        return job

    def _need_instance(self):
        if self._inst is None or not self._inst.alive():
            self.writer.error = "Select a layer with a Lensed effect first."
            self._dirty = True
            return None
        return self._inst

    def _comp(self):
        project = self.ag.app.getActiveProject()
        tl = host.timeline(project) if project is not None else None
        try:
            return tl.activeComposition if tl is not None else None
        except Exception:
            return None

    # ------------------------------------------------------------------ actions: the effect
    def add_effect(self):
        layer = self._layer
        if layer is None or not host.alive(layer):
            self.writer.error = "Select a layer in the Timeline first."
            self._dirty = True
            return
        key = ("add", host.unique(layer))
        if self.writer.has(key):
            return
        steps = [host.add_lensed_step(layer), writer.Wait(3, "Letting Autograph set up the effect")]
        self.writer.push(writer.Job("Add Lensed to \u201c%s\u201d" % host.name_of(layer), steps, alive=lambda: host.alive(layer), key=key))
        self._notice = ""
        self._dirty = True
        self._update_active()

    def pick_instance(self, i):
        if 0 <= i < len(self._effects) and self._layer is not None:
            self._choice[host.unique(self._layer)] = host.unique(self._effects[i])
            self._dirty = True

    def dismiss(self):
        self.writer.error = ""
        self.writer.notice = ""
        self._notice = ""
        self._dirty = True

    # ------------------------------------------------------------------ actions: quick controls
    def set_quick(self, qid, value):
        inst = self._need_instance()
        q = rig.QUICK_BY_ID.get(qid)
        if inst is None or q is None:
            return
        try:
            v = rig.coerce(q, value)
        except (TypeError, ValueError):
            self.writer.error = "%s: \u201c%s\u201d is not a number." % (q["label"], value)
            self._dirty = True
            return
        t = inst.edit_time(q["param"])
        if qid not in self._pending and writer.same_value(inst.read(q["param"], t), v):
            return
        self._pending[qid] = v

        def done(ok, error, qid=qid, v=v):
            if self._pending.get(qid) == v:
                self._pending.pop(qid, None)
        self._job(q["label"], [inst.set_step(q["label"], q["param"], v, t)], key=("quick", inst.key, qid), done=done)

    # ------------------------------------------------------------------ actions: depth
    def _wiring(self, label, inst, steps, keep_layer=None, comp=None, done=None, hide=()):
        """A wiring job: the wiring steps, then the layer the panel hid for the last wiring shown again (its note read and
        cleared), then the new wiring's own hide; a failure puts the previous wiring back."""
        comp = comp if comp is not None else self._comp()
        steps = list(steps) + host.unhide_steps(inst, comp, keep=keep_layer) + list(hide)
        self._job(label, steps, rollback=host.rollback_job(inst, label), done=done)

    def connect_footage(self, name):
        inst = self._need_instance()
        if inst is None:
            return
        item = host.item_by_name(self.ag.app.getActiveProject(), name)
        if item is None:
            self.writer.error = "That footage is no longer in the project."
            self._dirty = True
            return
        self._wiring("Depth from \u201c%s\u201d" % host.name_of(item), inst, host.connect_footage_steps(inst, item))

    def set_depth_part(self, part):
        inst = self._need_instance()
        if inst is None:
            return
        self._job("Depth part \u201c%s\u201d" % part, [host.depth_part_step(inst, part)])

    def connect_layer(self, name, hide):
        inst = self._need_instance()
        if inst is None:
            return
        comp = self._comp()
        layer = next((l for l in host.layers_of(comp) if host.unique(l) == name), None)
        if layer is None:
            self.writer.error = "That layer is no longer in the composition."
            self._dirty = True
            return
        self._wiring("Depth from layer \u201c%s\u201d" % host.name_of(layer), inst, host.connect_layer_steps(inst, layer), keep_layer=host.unique(layer),
                     comp=comp, hide=host.hide_steps(inst, layer) if hide else ())

    def connect_3d(self, follow):
        inst = self._need_instance()
        if inst is None:
            return
        comp = self._comp()
        try:
            wiring, settings = host.connect_3d_steps(inst, comp, follow)
        except RuntimeError as e:
            self.writer.error = "Depth from the 3D render: %s." % e
            self._dirty = True
            return
        def done(ok, error):
            if ok:
                self.writer.push(writer.Job("3D render depth settings", settings, alive=inst.alive))
        self._wiring("Depth from the 3D render", inst, wiring, comp=comp, done=done)

    def disconnect_depth(self):
        inst = self._need_instance()
        if inst is None:
            return
        self._wiring("Disconnect the Depth input", inst, [host.disconnect_step(inst)])

    # ------------------------------------------------------------------ actions: lenses
    def search_lenses(self, text, category, use, era):
        self._search = {"text": text or "", "category": category or lenses.ALL, "use": use or lenses.ALL, "era": era or lenses.ALL}
        self._refilter()
        self._dirty = True

    def pick_lens(self, rel):
        inst = self._need_instance()
        if inst is None:
            return
        e = next((x for x in self._index if x["rel"] == rel), None)
        if e is None:
            self.writer.error = "That lens is not in the library."
            self._dirty = True
            return
        path = e["path"]
        if e["label"] in inst.entries("lens"):
            label = e["label"]

            def apply(ctx):
                inst.write("lens", label, host.INV)

            def check(ctx):
                got, rf = inst.read("lens", host.INV), inst.read("rigFile", host.INV) or ""
                return got == label and _norm(rf) == _norm(path), "%r with rig file %s" % (got, os.path.basename(rf))
            step = writer.Step("Lens", apply, check)
        else:
            step = self._rig_file_step(inst, path)
        build, seed = self._build_now(inst)
        self._job("Lens \u201c%s\u201d" % e["name"], [step], key=("lens", inst.key), done=self._lens_job_done(inst, build, seed))

    def _rig_file_step(self, inst, path):
        path = path.replace("\\", "/")

        def apply(ctx):
            inst.write("rigFile", path, host.INV)

        def check(ctx):
            got = inst.read("rigFile", host.INV) or ""
            return _norm(got) == _norm(path), repr(got)
        return writer.Step("Rig file", apply, check)

    def pick_rig_file(self, path):
        """A rig file the user chose in the file dialog (which only returns files that exist; the effect reports one it cannot read)."""
        inst = self._need_instance()
        if inst is None or not path:
            return
        build, seed = self._build_now(inst)
        self._job("Custom rig file \u201c%s\u201d" % os.path.basename(path), [self._rig_file_step(inst, path)], key=("lens", inst.key),
                  done=self._lens_job_done(inst, build, seed))

    # ------------------------------------------------------------------ actions: presets
    def set_preset(self, kind, value):
        inst = self._need_instance()
        if inst is None or not value or value == rig.CUSTOM:
            return
        effect_preset = next((p for p in rig.EFFECT_PRESETS if p["id"] == kind), None)
        if effect_preset is not None:
            step = inst.set_step(effect_preset["label"], effect_preset["param"], value)
            self._job("%s preset \u201c%s\u201d" % (effect_preset["label"], value), [step], key=("preset", inst.key, kind))
            return
        if kind in ("grain", "noise"):
            entries = self._sensor_entries[kind]
            entry = next((e for e in entries if e["label"] == value), None)
            if entry is None:
                return
            title = "Film grain" if kind == "grain" else "Sensor noise"

            def make(ov, kind=kind, key=entry["key"]):
                return rig.sensor_preset_overrides(ov, entries, kind, key), rig.sensor_preset_paths(entries, kind, key)
            self._job("%s \u201c%s\u201d" % (title, value), [self._overrides_step(inst, title, make)], key=("preset", inst.key, kind))
            return
        if kind in ("build", "wear") and self.condition is not None:
            title = "Build" if kind == "build" else "Wear"
            rig_file = inst.read("rigFile") or ""
            doc = self.files.get(rig_file)
            if not isinstance(doc, dict):
                self.writer.error = "%s: the rig file %s." % (title, "is still being read; try again" if doc is None else "cannot be read")
                self._dirty = True
                return
            seed = self._rig_info.get("seed")

            def make(ov, kind=kind, value=value):
                if _norm(inst.read("rigFile") or "") != _norm(rig_file):
                    raise RuntimeError("the lens changed")
                return rig.condition_overrides(self.condition, doc, ov, build=value if kind == "build" else None,
                                               wear=value if kind == "wear" else None, seed=seed)
            self._job("%s \u201c%s\u201d" % (title, value), [self._overrides_step(inst, title, make)], key=("preset", inst.key, kind))

    def _overrides_step(self, inst, label, make):
        """One write of the rig overrides: `make(overrides)` returns (new overrides, the paths to read back), worked out from
        the overrides as they are at the time of the write."""
        def apply(ctx):
            ov = rig.parse_overrides(inst.read("rigOverrides", host.INV) or "")
            want, paths = make(ov)
            ctx["want"], ctx["paths"] = want, paths
            inst.write("rigOverrides", rig.dump_overrides(want), host.INV)

        def check(ctx):
            try:
                got = rig.parse_overrides(inst.read("rigOverrides", host.INV) or "")
            except ValueError as e:
                return False, str(e)
            return rig.overrides_hold(got, ctx["want"], ctx["paths"]), "other rig overrides"
        return writer.Step(label, apply, check)

    def reset_to_lens(self):
        inst = self._need_instance()
        if inst is None:
            return

        def apply(ctx):
            inst.trigger("resetToLens")

        def check(ctx):
            got = inst.read("rigOverrides", host.INV) or ""
            return not str(got).strip(), "overrides %d characters long" % len(str(got))
        self._job("Reset to lens", [writer.Step("Reset to lens", apply, check)])
