"""Many Lensed nodes in one Nuke script: builds N Groups on N stills, then opens and renders the script and records times and process memory.

Nuke17.1.exe -ti many_nodes.py build <N> <out dir> [width] [height] [same|mixed]   (default 1280 720 mixed)
Nuke17.1.exe -ti many_nodes.py measure <script.nk> <out dir> [multiple|each]
Nuke17.1.exe -ti many_nodes.py compare <render dir A> <render dir B>

Expects NUKE_PATH to include plugins/nuke and the folder holding lensed.ofx.bundle, and OFX_PLUGIN_PATH to include that folder (docs/TESTING.md, Nuke, headless).
build writes <out dir>/plates/plate_<k>.exr, <out dir>/many_<N>.nk, and <out dir>/manifest.json, in one Nuke process.
measure runs in a fresh Nuke process: it writes its process id to <out dir>/nuke.pid (vram_sampler.ps1 waits for it and kills this process at its limits), opens the script, renders every Write four times, and writes <out dir>/measure.json after every phase, so a run that is killed keeps what it measured.
The passes: cold (every engine made), again (Nuke's caches and the plugin's render cache answer), after nuke.clearRAMCache (which clears Nuke's cache of files read), and with each Group's exposure moved by 1e-4 stops (each node draws again on the scene its engine holds or uploads it).
compare prints the mean of |A - B| over r, g, b for each EXR the two folders share, and exits nonzero when one is not 0.
nuke.executeMultiple(nodes, ranges, views) and nuke.clearRAMCache() are as the Nuke 17.1 Python API reference in the install documents them.
"""

import ctypes
import ctypes.wintypes as wt
import json
import os
import sys
import time
import traceback

import nuke

WRITE_PREFIX = "LensedWrite"


# ---- Process memory (Windows) ----

class _Counters(ctypes.Structure):
    _fields_ = [
        ("cb", wt.DWORD),
        ("PageFaultCount", wt.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]


def memory():
    """The working set, its peak, the private commit, and its peak, in bytes, of this process (GetProcessMemoryInfo)."""
    c = _Counters()
    c.cb = ctypes.sizeof(_Counters)
    k32 = ctypes.windll.kernel32
    k32.GetCurrentProcess.restype = wt.HANDLE
    psapi = ctypes.windll.psapi
    psapi.GetProcessMemoryInfo.argtypes = [wt.HANDLE, ctypes.POINTER(_Counters), wt.DWORD]
    psapi.GetProcessMemoryInfo.restype = wt.BOOL
    if not psapi.GetProcessMemoryInfo(k32.GetCurrentProcess(), ctypes.byref(c), c.cb):
        return {}
    return {
        "workingSet": c.WorkingSetSize,
        "peakWorkingSet": c.PeakWorkingSetSize,
        "private": c.PrivateUsage,
        "peakPrivate": c.PeakPagefileUsage,
    }


# ---- build ----

def _deselect():
    for n in nuke.allNodes():
        n.setSelected(False)


def _write_node(path):
    w = nuke.nodes.Write(file=path, file_type="exr")
    w["channels"].setValue("rgb")
    w["datatype"].setValue("32 bit float")
    if "raw" in w.knobs():
        w["raw"].setValue(True)
    return w


def _plates(n, folder, fmt, width, height):
    """Writes n float EXR stills, each three hard discs of value 50 to 300 on black at positions that differ from still to still."""
    black = nuke.nodes.Constant(color=0)
    black["format"].setValue(fmt)
    discs = []
    acc = black
    for d in range(3):
        disc = nuke.nodes.Radial()
        disc["softness"].setValue(0)
        disc.setInput(0, black)
        plus = nuke.nodes.Merge2(operation="plus")
        plus.setInput(0, acc)
        plus.setInput(1, disc)
        acc = plus
        discs.append((disc, plus))
    w = _write_node("")
    w.setInput(0, acc)
    s = max(4, width // 240)
    paths = []
    for k in range(n):
        for d, (disc, _) in enumerate(discs):
            x = width * (0.15 + 0.7 * ((k * 0.37 + d * 0.29) % 1.0))
            y = height * (0.2 + 0.6 * ((k * 0.53 + d * 0.41) % 1.0))
            disc["area"].setValue([x - s, y - s, x + s, y + s])
            disc["color"].setValue(50.0 + 100.0 * d + k)
        path = "%s/plate_%04d.exr" % (folder, k + 1)
        w["file"].setValue(path)
        nuke.execute(w, 1, 1)
        paths.append(path)
    nuke.delete(w)
    for disc, plus in discs:
        nuke.delete(plus)
        nuke.delete(disc)
    nuke.delete(black)
    return paths


def build(n, out, width=1280, height=720, lenses="mixed"):
    import lensed_nuke as lnuke
    import lensed_rig

    plates_dir, renders_dir = out + "/plates", out + "/renders"
    for d in (out, plates_dir, renders_dir):
        if not os.path.isdir(d):
            os.makedirs(d)
    nuke.scriptClear()
    root = nuke.root()
    root["first_frame"].setValue(1)
    root["last_frame"].setValue(1)
    fmt = nuke.addFormat("%d %d 1 lensed_many_%dx%d" % (width, height, width, height))
    root["format"].setValue(fmt)
    plates = _plates(n, plates_dir, fmt, width, height)

    library = [e["rel"] for e in lnuke.library()]
    if not library:
        raise RuntimeError("the lens library is empty: is lensed.ofx.bundle on the plugin path?")
    if lenses == "same":
        picks = [lnuke.DEFAULT_RIG]
    else:
        # Eight lenses spread over the library's menu order, the same eight on every run of one library.
        count = min(8, len(library))
        picks = [library[(i * len(library)) // count] for i in range(count)]
    manifest = {"n": n, "width": width, "height": height, "lenses": lenses, "nodes": []}
    for k, plate in enumerate(plates):
        read = nuke.nodes.Read(file=plate)
        read["first"].setValue(1)
        read["last"].setValue(1)
        read["raw"].setValue(True)
        read.setXYpos(k * 160, 0)
        _deselect()
        read.setSelected(True)
        group = lnuke.create()
        # A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
        # This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
        group["sources"].setValue("Plate")
        group["sensorResponse_on"].setValue(False)
        if group is None:
            raise RuntimeError("lensed_nuke.create() made no Group")
        rel = picks[k % len(picks)]
        if rel != lnuke.DEFAULT_RIG:
            lnuke.set_rig(group, rel)
        group["threshold"].setValue(2.5)
        group["exposure"].setValue(0.25 * (k % 4))
        w = _write_node("%s/lensed_%04d.exr" % (renders_dir, k + 1))
        w.setName("%s%d" % (WRITE_PREFIX, k + 1))
        w.setInput(0, group)
        w.setXYpos(k * 160, 160)
        manifest["nodes"].append({"group": group.fullName(), "write": w.name(), "plate": plate, "rig": rel})
    script = "%s/many_%d.nk" % (out, n)
    nuke.scriptSaveAs(script, overwrite=1)
    with open(out + "/manifest.json", "w", encoding="utf-8") as fh:
        json.dump(manifest, fh, indent=1)
    print("BUILT %s with %d Groups" % (script, n))


# ---- measure ----

def measure(script, out, how):
    if not os.path.isdir(out):
        os.makedirs(out)
    with open(out + "/nuke.pid", "w") as fh:
        fh.write(str(os.getpid()))
    # The sampler polls about every half second; this gives it a sample before the load starts.
    time.sleep(2.0)
    marks = []
    errors = []
    passes = {}
    state = {"script": script, "render": how, "nuke": nuke.NUKE_VERSION_STRING}

    def save():
        with open(out + "/measure.json", "w", encoding="utf-8") as fh:
            json.dump(dict(state, marks=marks, passes=passes, errors=errors), fh, indent=1)

    def mark(name):
        entry = {"phase": name, "t": time.time(), "mem": memory()}
        usage = getattr(getattr(nuke, "memory2", None), "usage", None)
        if usage is not None:
            entry["nukeUsage"] = usage()
        marks.append(entry)
        save()
        print("MARK %s %.3f" % (name, entry["t"]))
        sys.stdout.flush()

    mark("start")
    nuke.scriptOpen(script)
    mark("loaded")
    writes = sorted((n for n in nuke.allNodes("Write") if n.name().startswith(WRITE_PREFIX)), key=lambda n: int(n.name()[len(WRITE_PREFIX):]))
    groups = [n for n in nuke.allNodes("Group") if n.knob("rig") is not None]
    state["groups"] = len(groups)
    state["writes"] = len(writes)

    def render_all(label):
        t0 = time.time()
        per = []
        try:
            if how == "each":
                for w in writes:
                    t = time.time()
                    nuke.execute(w, 1, 1)
                    per.append(round(time.time() - t, 4))
            else:
                nuke.executeMultiple(writes, ((1, 1, 1),), None)
        except Exception as exc:
            errors.append("%s: %s" % (label, exc))
            traceback.print_exc()
        mark(label)
        return {"seconds": round(time.time() - t0, 4), "perWrite": per}

    # Cold: every engine is made here, at each Group's first render.
    passes["render_cold"] = render_all("render_cold")
    # Again: what Nuke's own caching saves; LENSED_OFX_LOG counts the renders the plugin was asked for.
    passes["render_again"] = render_all("render_again")
    # After clearing Nuke's RAM cache: the plugin renders again with its engines made.
    clear = getattr(nuke, "clearRAMCache", None)
    if clear is not None:
        clear()
        mark("cleared")
        passes["render_after_clear"] = render_all("render_after_clear")
    else:
        passes["render_after_clear"] = None
    # A new exposure on every Group: the plugin draws each node again.
    for g in groups:
        g["exposure"].setValue(g["exposure"].value() + 1e-4)
    mark("exposure_moved")
    passes["render_new_exposure"] = render_all("render_new_exposure")

    missing = []
    for w in writes:
        path = w["file"].value()
        if not os.path.isfile(path) or os.path.getsize(path) == 0:
            missing.append(path)
    state["missingOutputs"] = missing
    save()
    ok = not missing and not errors and len(groups) == len(writes)
    print("%s %d Groups, load %.2f s, cold render %.2f s" % ("PASS" if ok else "FAIL", len(groups), marks[1]["t"] - marks[0]["t"], passes["render_cold"]["seconds"]))
    return ok


# ---- compare ----

def mean_abs_difference(a, b):
    ra = nuke.nodes.Read(file=a)
    rb = nuke.nodes.Read(file=b)
    for r in (ra, rb):
        r["raw"].setValue(True)
    diff = nuke.nodes.Merge2(operation="difference")
    diff.setInput(0, rb)
    diff.setInput(1, ra)
    stats = nuke.nodes.CurveTool()
    stats["operation"].setValue("Avg Intensities")
    stats["ROI"].setValue([0, 0, ra.width(), ra.height()])
    stats.setInput(0, diff)
    nuke.execute(stats, 1, 1)
    value = sum(stats["intensitydata"].valueAt(1, i) for i in range(3))
    for n in (stats, diff, rb, ra):
        nuke.delete(n)
    return value


def compare(dir_a, dir_b):
    names = sorted(set(f for f in os.listdir(dir_a) if f.endswith(".exr")) & set(f for f in os.listdir(dir_b) if f.endswith(".exr")))
    differing = 0
    for name in names:
        v = mean_abs_difference(dir_a + "/" + name, dir_b + "/" + name)
        differing += v != 0.0
        print("%s %s mean |A-B| %.9g" % ("SAME" if v == 0.0 else "DIFF", name, v))
    print("SUMMARY %d files, %d differ" % (len(names), differing))
    return differing == 0 and bool(names)


if __name__ == "__main__":
    args = [a.replace("\\", "/") for a in sys.argv[1:]]
    mode = args[0] if args else ""
    if mode == "build":
        build(int(args[1]), args[2], int(args[3]) if len(args) > 3 else 1280, int(args[4]) if len(args) > 4 else 720, args[5] if len(args) > 5 else "mixed")
        ok = True
    elif mode == "measure":
        ok = measure(args[1], args[2], args[3] if len(args) > 3 else "multiple")
    elif mode == "compare":
        ok = compare(args[1], args[2])
    else:
        print(__doc__)
        ok = False
    sys.exit(0 if ok else 1)
