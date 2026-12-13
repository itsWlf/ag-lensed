"""Runs test scripts of plugins/nuke/tests inside Nuke's window, one after another, with their output in a log, then quits Nuke.

LENSED_GUI_TESTS lists "script|arg1|arg2" entries separated by ";"; LENSED_GUI_LOG is the log.
"""
import io
import os
import sys
import traceback

import nuke

try:
    from PySide6 import QtCore
except ImportError:
    from PySide2 import QtCore

LOG = os.environ["LENSED_GUI_LOG"]


def run():
    for entry in os.environ["LENSED_GUI_TESTS"].split(";"):
        parts = entry.split("|")
        script, args = parts[0], parts[1:]
        buf = io.StringIO()
        real_out, real_argv = sys.stdout, sys.argv
        sys.stdout = buf
        sys.argv = [script] + args
        code = 0
        try:
            nuke.scriptClear(True)
            with open(script, encoding="utf-8") as fh:
                exec(compile(fh.read(), script, "exec"), {"__name__": "__main__", "__file__": script})
        except SystemExit as exc:
            code = exc.code or 0
        except Exception:
            buf.write("CRASH " + traceback.format_exc())
            code = 2
        finally:
            sys.stdout, sys.argv = real_out, real_argv
        with open(LOG, "a", encoding="utf-8") as fh:
            fh.write("=== %s exit %s\n%s\n" % (os.path.basename(script), code, buf.getvalue()))
    nuke.root().setModified(False)
    QtCore.QTimer.singleShot(500, lambda: os._exit(0))
