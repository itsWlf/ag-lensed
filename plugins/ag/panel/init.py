"""The Lensed panel for Autograph: a front end to the Lensed effect (org.lensed.autograph).

Autograph runs this file at start-up from <Documents>\\Maxon\\Autograph\\Python\\lensed_autograph\\init.py. It registers
one panel, "Lensed", in the Panels menu. The panel edits the selected layer's Lensed effect; it renders nothing itself.

Rules of Autograph's Python this file keeps (2027):
- every object handed to Autograph is referenced from this module (the factory is a module-level def, panels are kept in
  _live_panels, callbacks are module-level functions), or Autograph crashes on quit;
- the QML engine is touched only in createMainItem, never at import time;
- the panel saves no text in the workspace (Autograph corrupts text values there).

One backend serves every view: Autograph makes a new panel object each time the panel is opened, and the backend's timer runs
only while a view is shown and a project is open, so closing the panel stops all polling and reopening it adds none.
"""
import os
import sys
import traceback

import Autograph
from PySide6.QtCore import QByteArray, QTimer, QUrl
from PySide6.QtQml import QQmlComponent
from PySide6.QtQuick import QQuickItem  # noqa: F401  (PySide's QQuickItem converters)

PLUGIN_DIR = os.path.dirname(os.path.abspath(__file__))
if PLUGIN_DIR not in sys.path:
    sys.path.insert(0, PLUGIN_DIR)

import lensed_ag_backend  # noqa: E402

PANEL_ID = "org.lensed.autograph.panel"
PANEL_LABEL = "Lensed"
MAIN_QML = os.path.join(PLUGIN_DIR, "qml", "Main.qml")
ICON = os.path.join(PLUGIN_DIR, "icon.svg")
log = lensed_ag_backend.log

_FAILED_QML = b"""
import QtQuick
Rectangle {
    property string message
    color: "#2b1f1f"
    Text {
        anchors.fill: parent; anchors.margins: 10
        color: "#f0c8c8"; wrapMode: Text.Wrap
        text: "The Lensed panel could not load.\\n\\n" + parent.message
    }
}
"""


_shared = {"backend": None}


def backend():
    """The one backend of the session, made with the first panel."""
    if _shared["backend"] is None:
        _shared["backend"] = lensed_ag_backend.Backend()
    return _shared["backend"]


class LensedPanel(Autograph.CustomPanel):
    """The panel; its Qt properties and slots live in the shared lensed_ag_backend.Backend (CustomPanel cannot be a QObject)."""

    def __init__(self):
        super().__init__()
        self._backend = backend()
        self._component = None
        self._item = None
        self._token = id(self)

    def _view_changed(self, *args):
        """The QML item was shown, hidden, moved to another window, or destroyed: the backend polls only while a view shows."""
        item = self._item
        try:
            shown = item is not None and item.isVisible() and item.window() is not None and item.window().isVisible()
        except Exception:      # the item is gone
            shown = None
        self._backend.c.set_view_shown(self._token, shown)

    def _view_destroyed(self, *args):
        self._item = None
        self._backend.c.set_view_shown(self._token, None)

    def createMainItem(self):
        try:
            engine = Autograph.app.getQmlEngine()
            comp = QQmlComponent(engine, QUrl.fromLocalFile(MAIN_QML))
            if comp.isError():
                raise RuntimeError(comp.errorString())
            item = comp.createWithInitialProperties({"backend": self._backend})
            if item is None:
                raise RuntimeError(comp.errorString() or "the panel's QML made no item")
        except Exception:
            text = traceback.format_exc()
            log("createMainItem failed:\n" + text)
            comp = QQmlComponent(Autograph.app.getQmlEngine())
            comp.setData(QByteArray(_FAILED_QML), QUrl("lensed_failed.qml"))
            item = comp.createWithInitialProperties({"message": text})
        self._component, self._item = comp, item
        try:
            item.visibleChanged.connect(self._view_changed)
            item.windowChanged.connect(self._view_changed)
            item.destroyed.connect(self._view_destroyed)
        except Exception:
            log("the panel cannot follow its view:\n" + traceback.format_exc())
        QTimer.singleShot(0, self._view_changed)
        return item

    def saveInWorkspace(self):
        return {"lensed": 1}

    def loadFromWorkspace(self, data):
        pass


_live_panels = []


def _make_panel():
    panel = LensedPanel()
    _live_panels.append(panel)
    return panel


def _on_project_about_to_close(*args):
    """Autograph is about to close the project: drop every object of it, stop polling until a project is open again."""
    if _shared["backend"] is not None:
        try:
            _shared["backend"].c.project_closing()
        except Exception:
            log("project_closing failed:\n" + traceback.format_exc())


def _on_project_open(*args):
    if _shared["backend"] is not None:
        try:
            _shared["backend"].c.project_opened()
        except Exception:
            log("project_opened failed:\n" + traceback.format_exc())


def _on_application_closing(*args):
    if _shared["backend"] is not None:
        try:
            _shared["backend"].c.shutdown()
        except Exception:
            log("shutdown failed:\n" + traceback.format_exc())


def register():
    Autograph.app.onProjectAboutToClose(_on_project_about_to_close)
    Autograph.app.onProjectCreated(_on_project_open)
    Autograph.app.onProjectLoaded(_on_project_open)
    Autograph.app.onApplicationClosing(_on_application_closing)
    Autograph.app.registerPanelClass(_make_panel, PANEL_ID, PANEL_LABEL, ICON, True)
    log("registered panel %s (Autograph %s)" % (PANEL_ID, Autograph.VERSION_STRING))


# A start-up script registers at import; a test that imports this file by path calls register() itself.
if __name__.startswith("autograph_scripts"):
    register()
