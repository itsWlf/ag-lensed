"""Runs the tests of plugins/nuke/tests inside Nuke's window when LENSED_GUI_TESTS is set (gui_tests.py); put this folder first on NUKE_PATH."""
import os

import nuke

if nuke.GUI and os.environ.get("LENSED_GUI_TESTS"):
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    import gui_tests

    QtCore.QTimer.singleShot(5000, gui_tests.run)
