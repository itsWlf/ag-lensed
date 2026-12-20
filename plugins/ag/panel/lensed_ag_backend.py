"""The Lensed panel's backend: the QObject its QML talks to, a thin wrapper of one lensed_ag_controller.Controller.

There is one Backend for the whole session, shared by every view of the panel (Autograph makes a new panel object each time
the panel is opened from the Panels menu). Its timer runs only while a view is shown and a project is open: init.py tells
it when a view's QML item is shown, hidden, or destroyed, and when a project closes or opens.
"""
import datetime
import os

import Autograph
from PySide6.QtCore import Property, QObject, QTimer, QUrl, Signal, Slot, qWarning

import lensed_ag_controller as controller
import lensed_ag_rig as rig

POLL_MS = 120
WAIT_MS = 2000
PLUGIN_DIR = os.path.dirname(os.path.abspath(__file__))

# The panel's own log, started fresh each session (print() shows nowhere in Autograph); LENSED_PANEL_LOG names another file.
_LOG_FILE = os.environ.get("LENSED_PANEL_LOG") or os.path.join(os.environ.get("LOCALAPPDATA", os.path.expanduser("~")), "Maxon", "Autograph-lensed.log")
try:
    open(_LOG_FILE, "w", encoding="utf-8").close()
except OSError:
    _LOG_FILE = None


def log(text):
    qWarning("[lensed] %s" % text)
    if _LOG_FILE:
        try:
            with open(_LOG_FILE, "a", encoding="utf-8") as f:
                f.write("%s %s\n" % (datetime.datetime.now().strftime("%H:%M:%S"), text))
        except OSError:
            pass


class Backend(QObject):
    stateChanged = Signal()
    lensesChanged = Signal()

    def __init__(self, parent=None):
        super().__init__(parent)
        self.c = controller.Controller(Autograph, PLUGIN_DIR, log)
        thumbs = QUrl.fromLocalFile(self.c.thumbs_dir).toString()
        self.c.thumb_url = lambda name: thumbs + "/" + name
        self.c.on_state = self.stateChanged.emit
        self.c.on_lenses = self.lensesChanged.emit
        self.c.on_active = self._set_polling
        self._timer = QTimer(self)
        self._timer.setInterval(POLL_MS)
        self._timer.timeout.connect(self.c.tick)
        # While a project close is pending (it may be cancelled, which sends no event): one cheap look every 2 s.
        self._wait = QTimer(self)
        self._wait.setInterval(WAIT_MS)
        self._wait.timeout.connect(self.c.recheck_project)
        self.c.on_waiting = self._set_waiting

    def _set_polling(self, on):
        if on and not self._timer.isActive():
            self._timer.start()
        elif not on and self._timer.isActive():
            self._timer.stop()

    def _set_waiting(self, on):
        if on and not self._wait.isActive():
            self._wait.start()
        elif not on and self._wait.isActive():
            self._wait.stop()

    @property
    def polling(self):
        return self._timer.isActive()

    # ------------------------------------------------------------------ properties
    def _get_state(self):
        return self.c.state

    state = Property("QVariantMap", _get_state, notify=stateChanged)

    def _get_lenses(self):
        return self.c.lens_rows

    lensRows = Property("QVariantList", _get_lenses, notify=lensesChanged)

    def _get_quick_info(self):
        return [{"id": q["id"], "label": q["label"], "kind": q["kind"], "decimals": q.get("decimals", 2), "section": q.get("section", "quick")}
                for q in rig.QUICK]

    quickInfo = Property("QVariantList", _get_quick_info, constant=True)

    # ------------------------------------------------------------------ slots
    @Slot()
    def addEffect(self):
        self.c.add_effect()

    @Slot(int)
    def pickInstance(self, i):
        self.c.pick_instance(i)

    @Slot()
    def dismissError(self):
        self.c.dismiss()

    @Slot(str, "QVariant")
    def setQuick(self, qid, value):
        self.c.set_quick(qid, value)

    @Slot(str)
    def connectFootage(self, name):
        self.c.connect_footage(name)

    @Slot(str)
    def setDepthPart(self, part):
        self.c.set_depth_part(part)

    @Slot(str, bool)
    def connectLayer(self, name, hide):
        self.c.connect_layer(name, hide)

    @Slot(bool)
    def connect3d(self, follow):
        self.c.connect_3d(follow)

    @Slot()
    def disconnectDepth(self):
        self.c.disconnect_depth()

    @Slot(str, str, str, str)
    def searchLenses(self, text, category, use, era):
        self.c.search_lenses(text, category, use, era)

    @Slot(str)
    def pickLens(self, rel):
        self.c.pick_lens(rel)

    @Slot(str)
    def pickRigFile(self, url):
        if url:
            self.c.pick_rig_file(QUrl(url).toLocalFile() if url.startswith("file:") else url)

    @Slot(str, str)
    def setPreset(self, kind, value):
        self.c.set_preset(kind, value)

    @Slot()
    def resetToLens(self):
        self.c.reset_to_lens()
