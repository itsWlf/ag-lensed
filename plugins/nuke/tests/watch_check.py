"""Drives lensed_link.watch in headless Nuke: an accepted answer is applied, a cancel is not, and the watch ends after either or when the app exits."""
import json
import os
import sys

import nuke

out = sys.argv[1].replace("\\", "/")
if not os.path.isdir(out):
    os.makedirs(out)
nuke.scriptClear()
nuke.scriptSaveAs(out + "/watch.nk", overwrite=1)

try:
    from PySide6 import QtCore
except ImportError:
    from PySide2 import QtCore
app = QtCore.QCoreApplication.instance() or QtCore.QCoreApplication([])

import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402
import lensed_link as llink  # noqa: E402

group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
name = group.fullName()
ret = llink._paths(group)["return"]
results = []


def spin(ms):
    loop = QtCore.QEventLoop()
    QtCore.QTimer.singleShot(ms, loop.quit)
    loop.exec()


def check(label, ok, detail=""):
    results.append(ok)
    print("%s %s %s" % ("PASS" if ok else "FAIL", label, detail))


def write(scene):
    with open(ret, "w", encoding="utf-8") as fh:
        json.dump(scene, fh)


class FakeProc:
    def __init__(self, code):
        self.code = code

    def poll(self):
        return self.code


# Accept: applied, and the watch ends.
group["exposure"].setValue(0.0)
if os.path.isfile(ret):
    os.remove(ret)
llink.watch(group, ret, FakeProc(None))
spin(700)
check("watch running before an answer", name in llink._WATCHERS)
write({"kind": "scene", "view": {"exposure": 1.75}, "link": {"action": "accept", "lensEdited": False}})
spin(1200)
check("accept applied", abs(group["exposure"].value() - 1.75) < 1e-9, "exposure %s" % group["exposure"].value())
check("watch ended after accept", name not in llink._WATCHERS)

# Cancel: not applied, and the watch ends.
os.remove(ret)
llink.watch(group, ret, FakeProc(None))
spin(700)
write({"kind": "scene", "view": {"exposure": 3.0}, "link": {"action": "cancel"}})
spin(1200)
check("cancel not applied", abs(group["exposure"].value() - 1.75) < 1e-9, "exposure %s" % group["exposure"].value())
check("watch ended after cancel", name not in llink._WATCHERS)

# The app exits with no answer: the watch ends.
os.remove(ret)
proc = FakeProc(None)
llink.watch(group, ret, proc)
spin(700)
check("watch running while the app is open", name in llink._WATCHERS)
proc.code = 0
spin(1200)
check("watch ended when the app exited", name not in llink._WATCHERS)

print("SUMMARY %d passed, %d failed" % (results.count(True), results.count(False)))
sys.exit(0 if all(results) else 1)
