// Documentation text of the viewport controls: one line per doc key (host/web/docs/index.js).

export const TEXT = {
  // Viewport header.
  'viewport.draft': 'Opens the draft settings: the viewport quality, when the viewport drafts, and the draft limits, all view settings kept out of the rig.',
  'viewport.desqueeze': 'Stretches the view horizontally by the lens squeeze times the sensor pixel aspect, showing an anamorphic frame desqueezed (view only).',
  'viewport.display': 'Rolls highlights off to white and desaturates colors outside the display range when on, and clips each channel when off (view only).',
  'viewport.hostView': 'Shows the frame through the viewer transform of the linked host when on; present only while a host link sends a view (view only).',
  'viewport.native': 'Draws the viewport with the native engine of the desktop shell when on, or the browser WebGPU engine when off.',
  'viewport.fit': 'Fits the frame to the viewport. Double clicking the image does the same.',
  'viewport.oneToOne': 'Zooms to one sensor pixel per screen pixel.',
  'viewport.progress': 'Shows the last frame time and quality, or the work in progress with the bar above the image; draft or stale marks an unfinished image.',

  // Draft settings panel.
  'viewport.draft.quality': 'Sets the viewport quality: fast drafts every frame, normal as the mode says, and the last culls no ghost and adds wavelengths and field dependence.',
  'viewport.draft.mode': 'Sets when the normal quality drafts: off never, interactive while the rig or the emitters change, always on every frame.',
  'viewport.draft.gridSize': 'Sets the largest ghosts.gridSize in draft.',
  'viewport.draft.culledGridSize': 'Sets the largest ghosts.culledGridSize in draft; 0 drops culled ghosts.',
  'viewport.draft.wavelengths': 'Sets the largest render.wavelengths in draft; the starburst keeps the rig value.',
  'viewport.draft.resolution': 'Scales sensor.cols and sensor.rows in draft.',
  'viewport.draft.patternScale': 'Sets the largest render.patternScale in draft: the resolution of the starburst, glare, and contamination layers relative to the sensor.',
  'viewport.draft.ghostScale': 'Sets the largest render.ghostScale in draft: the resolution of the ghost layer relative to the sensor.',
  'viewport.draft.idleMs': 'Sets the milliseconds without a change before the interactive mode draws the full quality frame.',
  'viewport.draft.realWavelengths': 'Sets the smallest render.wavelengths of the last quality option, which also culls no ghost and makes the starburst field dependent.',

  // Transport bar.
  'transport.play': 'Plays or pauses the sequence. Space.',
  'transport.loop': 'Loops playback from the out point back to the in point.',
  'transport.first': 'Goes to the in point, or to the first frame when no in point is set. Home.',
  'transport.prev': 'Steps back one frame. Left arrow, or Shift+Left arrow for 10 frames.',
  'transport.next': 'Steps forward one frame. Right arrow, or Shift+Right arrow for 10 frames.',
  'transport.last': 'Goes to the out point, or to the last frame when no out point is set. End.',
  'transport.markIn': 'Sets the in point to the current frame.',
  'transport.markOut': 'Sets the out point to the current frame.',
  'transport.clearInOut': 'Clears the in and out points.',
  'transport.fps': 'Sets the playback frame rate; empty uses the frame rate of the source.',
  'transport.settings': 'Opens the playback settings: background fill, cache budget, precision, source memory, prefetch, and cull headroom.',

  // Playback settings panel.
  'transport.fill': 'Renders uncached frames ahead of the playhead when idle: off renders none, draft uses the Draft panel settings at full resolution, full renders full quality.',
  'transport.cacheMB': 'Sets the GPU memory for cached frames, in MB.',
  'transport.precision': 'Sets the precision of cached layers: auto stores float when the whole range fits the budget at float, and half otherwise.',
  'transport.sourceMB': 'Sets the browser memory for decoded plate frames, in MB.',
  'transport.prefetch': 'Sets how many frames ahead of the playhead have their plate and emitters read before they are needed.',
  'transport.cullHeadroom': 'Sets the stops above render.exposure at which ghosts.minEnergy culls cached ghost layers.',
  'transport.flush': 'Drops every cached frame.',
};
