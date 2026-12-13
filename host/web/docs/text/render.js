// Documentation text of the render controls: one line per doc key (host/web/docs/index.js).

export const TEXT = {
  // Presets.
  'render.preset.beauty': 'Selects the current frame, every layer except the plate, and every ghost path, with no STMaps.',
  'render.preset.ghostLayers': 'Selects the current frame, every layer including the plate, and every ghost path, with no STMaps.',
  'render.preset.stmaps': 'Selects the current frame and both STMap sets, with no layers.',
  'render.preset.sequence': 'Selects the sequence range, every layer except the plate, and every ghost path, with no STMaps.',

  // Output.
  'render.outputDir': 'Sets the output folder, relative to the repository root or absolute.',
  'render.browse': 'Chooses the output folder in a file dialog.',
  'render.pattern': 'Sets the file name pattern: {rig} is the rig name and %04d the frame number; .exr is added when missing.',
  'render.frames': 'Renders the current frame, or the range from first to last of the loaded sequence.',
  'render.first': 'Sets the first frame of the sequence range.',
  'render.last': 'Sets the last frame of the sequence range.',
  'render.fileType': 'Sets the sample format of the EXR files: half (16 bit) or float (32 bit).',
  'render.png': 'Also writes an sRGB PNG preview of the beauty frame at render.exposure beside each EXR.',
  'render.ghostScaleOverride': 'Sets render.ghostScale for this render only; it shows the rig value while not overridden.',
  'render.ghostScaleInherit': 'Returns the ghost resolution to the rig value of render.ghostScale.',

  // Layers: one switch per request of the artifact registry (host/web/gpu/artifacts/registry.js).
  'render.layers.plate': 'Writes the loaded plate as a layer.',
  'render.layers.primary': 'Writes the primary layer.',
  'render.layers.ghosts': 'Writes the combined ghost layer.',
  'render.layers.barrel': 'Writes the barrel layer: the ghost paths that reflect off the lens walls.',
  'render.layers.starburst': 'Writes the starburst layer.',
  'render.layers.glare': 'Writes the glare layer.',
  'render.layers.contamination': 'Writes the lens contamination layer.',
  'render.layers.edgeScatter': 'Writes the edge scatter layer: the diffuse scatter of the finished rims and walls.',
  'render.layers.bloom': 'Writes the sensor bloom layer.',
  'render.layers.halation': 'Writes the halation layer.',
  'render.layers.dust': 'Writes the sensor dust layer as a gain.',
  'render.layers.response': 'Writes the sensor response as three layers: response, noise, and grain.',
  'render.ghostList': 'Shows or hides the list of ghost paths, one switch per ghost layer.',
  'render.ghostsAll': 'Selects every ghost path for a layer of its own.',
  'render.ghostsNone': 'Clears every ghost path in the list.',
  'render.ghost': 'Writes this ghost path as a layer of its own.',

  // STMaps.
  'render.stmaps.mono': 'Writes the distort and undistort STMaps at 550 nm.',
  'render.stmaps.chromatic': 'Writes the distort and undistort STMaps with a red, green, and blue layer at 650, 550, and 450 nm.',

  // Run.
  'render.run': 'Starts the render with these settings.',
  'render.cancel': 'Stops the running render, or closes the dialog when no render runs. Escape.',
};
