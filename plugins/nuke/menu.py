# Nuke menu entry of the Lensed panel (lensed_nuke.py), registered when this folder is on NUKE_PATH and the plugin bundle is on the plugin path.
# The plugin's own Filter/lensed entry is removed so the Tab menu only offers the panel.

import nuke

try:
    import lensed_nuke as _lnuke
    if _lnuke.bundle_dir():
        _toolbar = nuke.toolbar("Nodes")
        _filter = _toolbar.findItem("Filter")
        if _filter is not None and _filter.findItem("lensed") is not None:
            _filter.removeItem("lensed")
        _toolbar.addCommand("Filter/Lensed", "import lensed_nuke; lensed_nuke.create()", icon="lensed.png")
        # The lens library commands (docs/PACKS.md): list the lens packs again, and open the folder packs are extracted into.
        _menu = nuke.menu("Nuke")
        _menu.addCommand("Lensed/Refresh lens library", "import lensed_nuke; lensed_nuke.refresh_library()")
        _menu.addCommand("Lensed/Show lens packs folder", "import lensed_nuke; lensed_nuke.show_packs_folder()")
except Exception as _e:
    nuke.tprint("Lensed: the menu entry was not added: %s" % _e)
