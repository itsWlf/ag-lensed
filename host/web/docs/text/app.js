// Documentation text of the top bar: one line per doc key (host/web/docs/index.js).

export const TEXT = {
  'top.new': 'Starts a new untitled scene with the default rig, every section and source off, and no input.',
  'top.open': 'Opens a scene (.lensedscene.json); a rig (.json), pbrt prescription (.txt), or Zemax file (.zmx) replaces the rig or lens. Ctrl+O.',
  'top.save': 'Saves the scene to its file, asking for a name when it has none. Ctrl+S.',
  'top.saveAs': 'Saves the scene to a new file. Ctrl+Shift+S.',
  'top.render': 'Opens the Render panel, which sets the layers, STMaps, output folder, and file types.',
  'top.library': 'Opens the lens library.',
  'top.openLens': 'Replaces the lens with a lens preset, a rig file\'s lens, or a prescription; footage and sources stay.',
  'top.saveLens': 'Saves the lens as a lens preset (.lens.json) to the preset file it came from, asking for a name otherwise.',
  'top.saveLensAs': 'Saves the lens as a lens preset to a new file.',
  'top.locate': 'Asks for the moved file and opens it in place of the missing one.',
  'top.missingDismiss': 'Hides the list of missing files; the scene keeps their paths.',
  'top.undo': 'Undoes the last rig edit. Ctrl+Z.',
  'top.redo': 'Redoes the last undone rig edit. Ctrl+Shift+Z or Ctrl+Y.',
  'top.docs': 'Opens this documentation. F1 opens it at the control under the pointer.',
  'top.linkCancel': 'Closes the window and tells the host plugin to keep its node as it was.',
  'top.linkAccept': 'Sends the edited scene back to the host plugin and closes the window.',
  'top.sidecar': 'Shows whether the Python sidecar is running; EXR, USD, video, and the lens listing need it.',
  'top.webNote': 'Lists what the desktop app adds to this web version.',
  'top.gpu': 'Shows which engine draws the viewport, WebGPU or native, and whether it started.',

  // Column collapse chevrons and the strips that bring a collapsed column back (collapsible in app.js).
  'app.collapseLeft': 'Hides the lens and sources column, leaving a strip at the left edge.',
  'app.collapseRig': 'Hides the rig panel, leaving a strip at the right edge.',
  'app.stripLeft': 'Shows the lens and sources column again.',
  'app.stripRig': 'Shows the rig panel again.',
};
