#!/usr/bin/env node
// Writes plugins/nuke/lensed_rig_data.json, the rig data the Nuke node (plugins/nuke/lensed_nuke.py, lensed_rig.py) reads: the defaults of the sections its tabs edit, the barrel and contamination presets, the edge finishes, the mosaic choices, and the rig fields of its tabs.
// It also writes plugins/ofx/src/lensed_fields.inc and plugins/ae/src/fields.rs, the same rig fields, limits, and presets as C++ tables for the OpenFX plugin (plugins/ofx/src/lensed_ofx.cpp) and Rust tables for the After Effects plugin (plugins/ae/src/lib.rs).
// Usage: node tools/nuke_panel_data.mjs; tests/nukepanel.test.js fails when any of the files is out of date.

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const core = async (name) => import(pathToFileURL(join(ROOT, 'core', name)).href);
const { DOCS, docKeyOf } = await import(pathToFileURL(join(ROOT, 'host', 'web', 'docs', 'index.js')).href);

// The tooltip of a rig path from the app's documentation text (host/web/docs/index.js), without its final period, or null when it has no entry.
// A contamination element (front or rear) reads the entry of contamination.elements[].
function docTip(path) {
  const text = DOCS[docKeyOf(path.replace(/^contamination\.(front|rear)\./, 'contamination.elements[].'))];
  return text ? text.replace(/\.$/, '') : null;
}

// The tabs of the Nuke node that hold rig fields (RIG_FIELDS of lensed_nuke.py), in panel order.
// The fields of the Lensed tab sit in its Lens section, under the lens, in every host.
const RIG_TABS = ['Lensed', 'Sources', 'Barrel and hood', 'Flare', 'Sensor'];

// The rig settings on the node's tabs that are not knobs of the plugin: each becomes a rig override (lensed_rig.set_value) when changed on the node, and follows the rig file and its overrides otherwise.
// A section's on and off is its row on the Lensed tab, so the fields here leave it out; a field the plugin patches from its own knobs (the threshold, the source gain, tracking, flicker) is not here either.
// Each entry: tab, section, rig path, label, kind (f float, i integer, b boolean, c choice, rgb a color of three numbers, a a number or automatic (AUTO_FIELDS), i2 two integers), slider range or choices (a list, or a key of lensed_rig_data.json), tooltip without its final period (the rig path follows it), and the factor from the rig's unit to the knob's.
// A choice is a value, shown as its text, or {value, label} for a value shown as another label.
const RIG_FIELDS = [
  ['Lensed', 'Lens', 'iris.fNumber', 'f-number', 'f', [0.7, 64.0], 'Sets the aperture of the iris', 1.0],
  ['Lensed', 'Lens', 'lens.zoom.position', 'Zoom', 'f', [0.0, 1.0], "Sets the zoom position of a zoom lens, 0 at its first tabulated state and 1 at its last; a lens without zoom ignores it", 1.0],
  ['Sources', 'Detection', 'sources.minPixels', 'Min pixels', 'i', [1, 100], 'Sets the smallest bright area, in pixels, that becomes a source', 1.0],
  ['Sources', 'Detection', 'sources.maxEmitters', 'Max sources', 'i', [1, 512], 'Sets the most sources kept, brightest first', 1.0],
  ['Sources', 'Detection', 'sources.assumedDistanceMm', 'Distance (mm)', 'f', [1000.0, 1e6], "Sets the distance given to the plate's sources", 1.0],
  ['Sources', 'Detection', 'sources.overscan', 'Overscan', 'f', [0.0, 2.0], 'Sets the border beyond the frame where sources are placed or estimated, as a fraction of the frame size', 1.0],
  ['Sources', 'Scene lights', 'sources.usd.includeDome', 'Dome', 'b', null, 'Includes dome lights as one emitter down the camera axis', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.gain', 'Strength', 'f', [0.0, 10.0], 'Sets the gain of the barrel layer', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.clearanceMm', 'Clearance (mm)', 'f', [0.01, 5.0], 'Sets the gap between the rims and the walls', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.reflectance', 'Reflectance', 'f', [0.0, 0.999], "Sets the normal incidence reflectance of the walls' finish", 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.roughnessNm', 'Roughness (nm)', 'f', [0.0, 500.0], 'Sets the rms roughness of the walls', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.wavinessRad', 'Waviness (rad)', 'f', [0.0, 0.3], "Sets the rms slope of the walls' waviness; 0 is a smooth bore", 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.wavinessMm', 'Waviness size (mm)', 'f', [0.05, 20.0], 'Sets the size of the waviness facets', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.grooveDepthUm', 'Grooves (um)', 'f', [0.0, 5.0], 'Sets the depth of the turning marks, which split the reflections into rainbow orders; 0 is none', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.grooveMm', 'Groove pitch (mm)', 'f', [0.01, 2.0], 'Sets the pitch of the turning marks', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.grooveOrders', 'Groove orders', 'i', [0, 20], 'Sets the largest groove order traced', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.seed', 'Seed', 'i', [0, 1000], 'Sets the seed of the waviness', 1.0],
  ['Barrel and hood', 'Barrel', 'lens.barrel.finish', 'Finish', 'c', 'edgeFinishes', 'Sets the diffuse finish of the walls for the edge scatter; none scatters nothing', 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.enabled', 'Own settings', 'b', null, "Gives the throat, the wall from the last element to the sensor, the settings below in place of the barrel's", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.clearanceMm', 'Clearance (mm)', 'f', [0.01, 10.0], "Sets the gap between the frame's corner, or the last rim when larger, and the throat", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.reflectance', 'Reflectance', 'f', [0.0, 0.999], "Sets the normal incidence reflectance of the throat's finish", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.roughnessNm', 'Roughness (nm)', 'f', [0.0, 500.0], 'Sets the rms roughness of the throat', 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.wavinessRad', 'Waviness (rad)', 'f', [0.0, 0.3], "Sets the rms slope of the throat's waviness; 0 is a smooth bore", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.wavinessMm', 'Waviness size (mm)', 'f', [0.05, 20.0], "Sets the size of the throat's waviness facets", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.grooveDepthUm', 'Grooves (um)', 'f', [0.0, 5.0], "Sets the depth of the throat's turning marks or ribs; 0 is none", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.grooveMm', 'Groove pitch (mm)', 'f', [0.01, 2.0], "Sets the pitch of the throat's turning marks or ribs", 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.grooveOrders', 'Groove orders', 'i', [0, 20], 'Sets the largest groove order traced on the throat', 1.0],
  ['Barrel and hood', 'Mount throat', 'lens.barrel.throat.finish', 'Finish', 'c', 'edgeFinishes', 'Sets the diffuse finish of the throat for the edge scatter; none scatters nothing', 1.0],
  ['Barrel and hood', 'Hood', 'lens.hood.lengthMm', 'Length (mm)', 'f', [0.1, 300.0], 'Sets the distance from the first element to the hood opening', 1.0],
  ['Barrel and hood', 'Hood', 'lens.hood.openingRadiusMm', 'Opening (mm)', 'a', [1.0, 200.0], 'Sets the radius of the hood opening', 1.0],
  ['Barrel and hood', 'Hood', 'lens.hood.marginDeg', 'Margin (deg)', 'f', [0.0, 44.0], 'Sets how far past the frame corner the opening passes light', 1.0],
  ['Barrel and hood', 'Rims', 'lens.edgeFinish', 'Rim finish', 'c', 'edgeFinishes', 'Sets the diffuse finish of the lens rims for the edge scatter; none scatters nothing', 1.0],
  ['Barrel and hood', 'Edge scatter', 'edgeScatter.gain', 'Strength', 'f', [0.0, 10.0], 'Sets the gain of the edge scatter layer', 1.0],
  ['Barrel and hood', 'Edge scatter', 'edgeScatter.pupilSamples', 'Pupil samples', 'i', [8, 512], 'Sets the rays per axis of the entrance plane grid each emitter traces', 1.0],
  ['Barrel and hood', 'Edge scatter', 'edgeScatter.maxSamples', 'Max samples', 'i', [64, 65536], 'Caps the scattered samples of one emitter', 1.0],
  ['Barrel and hood', 'Edge scatter', 'edgeScatter.neighbors', 'Neighbors', 'i', [1, 64], 'Sets the nearest landed sample whose distance sets the spread of each scattered sample', 1.0],
  ['Barrel and hood', 'Edge scatter', 'edgeScatter.splatPixels', 'Min splat (px)', 'f', [0.01, 10.0], 'Sets the smallest standard deviation of a scattered sample on the pattern layer', 1.0],
  ['Flare', 'Iris', 'iris.blades', 'Blades', 'i', [0, 20], 'Sets the number of iris blades; 0 is round', 1.0],
  ['Flare', 'Iris', 'iris.roundness', 'Roundness', 'f', [0.0, 1.0], "Sets how round the blades' edges are", 1.0],
  ['Flare', 'Iris', 'iris.rotation', 'Rotation (deg)', 'f', [-180.0, 180.0], 'Sets the rotation of the iris', 57.29577951308232],
  ['Flare', 'Iris', 'iris.mechanism.enabled', 'Mechanism', 'b', null, "Sets the opening at each f-number from the blades' pivots, arms, and curved edges", 1.0],
  ['Flare', 'Iris', 'iris.mechanism.pivotRadius', 'Pivot radius', 'f', [0.1, 3.5], "Sets the distance from the axis to each blade's pivot, in stop semi diameters", 1.0],
  ['Flare', 'Iris', 'iris.mechanism.armLength', 'Arm length', 'f', [0.5, 4.5], "Sets the distance from a blade's pivot to the center of its working edge, in stop semi diameters", 1.0],
  ['Flare', 'Iris', 'iris.mechanism.edgeRadius', 'Edge radius', 'f', [1.0, 10.0], "Sets the radius of each blade's working edge, in stop semi diameters", 1.0],
  ['Flare', 'Iris', 'iris.mechanism.rotation', 'Pivot rotation (deg)', 'f', [-180.0, 180.0], "Rotates the blades' pivots about the axis", 57.29577951308232],
  ['Flare', 'Iris', 'iris.faceReflectance', 'Face reflectance', 'f', [0.0, 1.0], 'Sets the reflectance of the closed blade area, which draws the iris face ghosts', 1.0],
  ['Flare', 'Iris', 'iris.barrelRadius', 'Barrel radius (mm)', 'a', [0.1, 50.0], 'Sets the inner radius of the barrel at the stop, the outer edge of the iris face', 1.0],
  ['Flare', 'Ghosts', 'ghosts.maxReflections', 'Reflections', 'c', [0, 2, 4, 6], 'Sets the most reflections a ghost path takes; 4 and 6 add the fainter ghosts', 1.0],
  ['Flare', 'Ghosts', 'ghosts.minEnergy', 'Min energy', 'f', [0.0, 0.001], 'Draws ghosts below this share of the direct light on a coarse grid', 1.0],
  ['Flare', 'Ghosts', 'ghosts.gridSize', 'Grid size', 'i', [8, 512], "Sets the rays per side of each ghost's grid", 1.0],
  ['Flare', 'Ghosts', 'ghosts.culledGridSize', 'Culled grid size', 'i', [0, 512], 'Sets the grid size of the ghosts min energy culls; 0 drops them', 1.0],
  ['Flare', 'Ghosts', 'ghosts.cullFadeStops', 'Cull fade (stops)', 'f', [0.0, 8.0], 'Sets the range above min energy over which a ghost fades from the culled grid to its own', 1.0],
  ['Flare', 'Ghosts', 'ghosts.cellPixels', 'Cell pixels', 'f', [0.0, 64.0], 'Sets the largest extent in ghost layer pixels a grid cell of a kept ghost may span', 1.0],
  ['Flare', 'Ghosts', 'ghosts.edgeDiffraction', 'Edge diffraction', 'b', null, "Softens each ghost's edge by its diffraction", 1.0],
  ['Flare', 'Ghosts', 'render.wavelengths', 'Wavelengths', 'i', [1, 33], 'Sets the number of wavelengths traced across the spectrum', 1.0],
  ['Flare', 'Starburst', 'render.waveImage', 'Wave image', 'b', null, 'Draws each source as the diffraction pattern of its traced pupil; strength, size, falloff, and field dependent then do not apply', 1.0],
  ['Flare', 'Starburst', 'starburst.gain', 'Strength', 'f', [0.0, 10.0], 'Sets the brightness of the starburst, before its layer gain', 1.0],
  ['Flare', 'Starburst', 'starburst.size', 'Size', 'f', [0.1, 10.0], 'Sets the size of the starburst against its physical scale', 1.0],
  ['Flare', 'Starburst', 'starburst.falloff', 'Falloff', 'f', [0.0, 20.0], "Sets how fast the starburst's rays fade away from the source", 1.0],
  ['Flare', 'Starburst', 'starburst.fieldDependent', 'Field dependent', 'b', null, "Draws each source's starburst from the iris as seen from its own field angle", 1.0],
  ['Flare', 'Glare', 'glare.gain', 'Strength', 'f', [0.0, 10.0], 'Sets the brightness of the glare, before its layer gain', 1.0],
  ['Flare', 'Glare', 'glare.fraction', 'Fraction', 'f', [0.0, 0.05], "Sets the share of each source's light the glare spreads", 1.0],
  ['Flare', 'Glare', 'glare.exponent', 'Exponent', 'f', [1.0, 4.0], 'Sets how fast the glare falls off with angle', 1.0],
  ['Flare', 'Glare', 'glare.thetaZero', 'Core (deg)', 'f', [0.001, 1.0], 'Sets the angle inside which the glare holds flat', 1.0],
  ['Flare', 'Glare', 'glare.veil', 'Veil', 'f', [0.0, 0.01], 'Sets the uniform veil the glare spreads over the frame', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.mix', 'Mix', 'f', [0.0, 1.0], 'Sets how much of the relensed plate replaces the plate', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.fieldSamples', 'Field samples', 'i2', [2, 33], 'Sets the PSF nodes across and down the sensor', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.pupilSamples', 'Pupil samples', 'i', [8, 512], 'Sets the rays per axis of the pupil grid traced at each node and wavelength', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.maxRadiusPx', 'Max radius (px)', 'i', [0, 22], 'Sets the largest blur radius drawn', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.diffraction', 'Diffraction', 'b', null, 'Includes the diffraction of the iris in the blur', 1.0],
  ['Flare', 'Lens blur', 'lensBlur.edge', 'Edge', 'c', ['black', 'repeat'], 'Sets what the blur reads outside the frame: black reads nothing; repeat reads the nearest edge pixel', 1.0],
  ['Flare', 'Focus', 'sensor.focusDistanceMm', 'Focus distance (mm)', 'f', [100.0, 1e5], 'Sets the focus distance from the first surface vertex', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.enabled', 'Enabled', 'b', null, 'Renders the depth layers through the lens in place of the plate', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.useDepth', 'Use depth', 'b', null, "Reads each pixel's distance from the depth channel; off places the whole plate at the flat depth", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.flatDepthMm', 'Flat depth (mm)', 'f', [100.0, 1e5], 'Sets the distance of the whole plate in mm while the depth channel is not used', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.quality', 'Quality', 'c', ['preview', 'low', 'medium', 'high', 'full', 'custom'], 'Sets mode and the sample fields to a rung, preview lowest and full highest; custom keeps the fields as set by hand', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.mode', 'Mode', 'c', ['draft', 'full'], 'Sets the method: draft convolves every pixel with interpolated kernels; full also traces the brightest pixels one by one', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.bandPx', 'Band (px)', 'f', [0.05, 16.0], 'Sets the depth band step in output pixels of blur radius', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.nodePx', 'Node spacing (px)', 'i', [16, 1024], 'Sets the largest spacing of the field nodes whose kernels are traced, in output pixels', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.pupilSamples', 'Pupil samples', 'i', [16, 512], 'Sets the rays per axis of the pupil grid of each kernel and each exact pixel', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.maxConvRadiusPx', 'Max conv radius (px)', 'i', [16, 1024], 'Sets the largest kernel margin convolved at full resolution, in convolution pixels', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.exactThreshold', 'Exact threshold', 'f', [0.001, 1000.0], 'Sets the luminance where full mode starts to trace a pixel on its own', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.exactBlurPx', 'Exact blur (px)', 'f', [0.0, 64.0], 'Sets the kernel radius where full mode starts to trace a bright pixel on its own; 0 traces every bright pixel', 1.0],
  ['Flare', 'Depth of field', 'depthOfField.plateOverscan', 'Plate overscan', 'f', [0.0, 1.0], "Sets how far the depth layers extend past each edge of the frame, as a share of the frame's size", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.extendEdges', 'Extend edges', 'b', null, "Repeats the plate's edge pixels past its edges as far as the blur reaches", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.plateFocalMm', 'Plate focal (mm)', 'f', [0.0, 2000.0], "Sets the focal length of the layers' pinhole camera in mm; 0 takes the lens's efl focused at infinity", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.compensateVignetting', 'Compensate vignetting', 'b', null, "Removes the lens's falloff toward the frame's edges and corners from the result", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.compensateDistortion', 'Compensate distortion', 'b', null, "Places each plate pixel at the scene point whose chief ray at the focus distance lands on that pixel's position in the frame", 1.0],
  ['Flare', 'Depth of field', 'depthOfField.fill', 'Fill', 'b', null, 'Adds a fill layer behind the foreground edges of a single depth layer', 1.0],
  ['Flare', 'Render', 'render.primarySource', 'Primary source', 'c', [{ value: 'none', label: 'none' }, { value: 'relensed', label: 'plate relensed' }, { value: 'emitters', label: 'emitter disks' }], 'Sets what the primary layer shows', 1.0],
  ['Flare', 'Render', 'render.patternScale', 'Pattern scale', 'c', [{ value: 1, label: '1' }, { value: 0.5, label: '1/2' }, { value: 0.25, label: '1/4' }, { value: 0.125, label: '1/8' }, { value: 0.0625, label: '1/16' }], 'Sets the resolution of the pattern layer relative to the sensor', 1.0],
  ['Flare', 'Render', 'render.flareOutput', 'Flare output', 'c', 'outputScales', 'Sets the resolution the ghosts, starburst, glare, contamination, and edge scatter are drawn at before they are upsampled to the output', 1.0],
  ['Flare', 'Render', 'render.plateEffectsOutput', 'Plate effects output', 'c', 'outputScales', 'Sets the resolution the relensed plate, lens blur, and depth of field are computed at before they are upsampled to the output', 1.0],
  ['Sensor', 'Sensor', 'sensor.width', 'Sensor width (mm)', 'f', [1.0, 80.0], 'Sets the width of the sensor', 1.0],
  ['Sensor', 'Sensor', 'sensor.z', 'Sensor z (mm)', 'a', [0.0, 500.0], 'Sets the z of the sensor plane', 1.0],
  ['Sensor', 'Active area', 'sensor.activeArea.enabled', 'Active area', 'b', null, 'Limits the sensor reflection to the active area', 1.0],
  ['Sensor', 'Active area', 'sensor.activeArea.widthMm', 'Width (mm)', 'a', [1.0, 80.0], 'Sets the width of the reflecting rectangle', 1.0],
  ['Sensor', 'Active area', 'sensor.activeArea.heightMm', 'Height (mm)', 'a', [1.0, 60.0], 'Sets the height of the reflecting rectangle', 1.0],
  ['Sensor', 'Active area', 'sensor.activeArea.offsetXMm', 'Offset x (mm)', 'f', [-10.0, 10.0], 'Sets the center of the active area along x', 1.0],
  ['Sensor', 'Active area', 'sensor.activeArea.offsetYMm', 'Offset y (mm)', 'f', [-10.0, 10.0], 'Sets the center of the active area along y', 1.0],
  ['Sensor', 'Reflection', 'sensor.reflectance', 'Reflectance', 'f', [0.0, 1.0], 'Sets the reflectance of the sensor behind its filters', 1.0],
  ['Sensor', 'Reflection', 'sensor.irCut.enabled', 'IR cut filter', 'b', null, 'Adds a dichroic IR cut filter at the sensor plane', 1.0],
  ['Sensor', 'Reflection', 'sensor.irCut.edgeNm', 'IR cut edge (nm)', 'f', [380.0, 900.0], 'Sets the wavelength at which the filter reflects half its maximum', 1.0],
  ['Sensor', 'Reflection', 'sensor.irCut.widthNm', 'IR cut width (nm)', 'f', [0.5, 200.0], 'Sets the width of the edge', 1.0],
  ['Sensor', 'Reflection', 'sensor.irCut.reflectance', 'IR cut reflectance', 'f', [0.0, 1.0], 'Sets the reflectance of the filter well above its edge', 1.0],
  ['Sensor', 'Bloom', 'sensor.bloom.gain', 'Strength', 'f', [0.0, 0.2], "Sets the share of a bright pixel's light the bloom spreads, before its layer gain", 1.0],
  ['Sensor', 'Bloom', 'sensor.bloom.radiusPx', 'Radius (px)', 'f', [0.5, 20.0], "Sets the radius of the bloom's core", 1.0],
  ['Sensor', 'Bloom', 'sensor.bloom.threshold', 'Threshold', 'f', [0.0, 100.0], 'Sets the pixel value above which pixels bloom', 1.0],
  ['Sensor', 'Bloom', 'sensor.bloom.tailFraction', 'Tail', 'f', [0.0, 1.0], 'Sets the share of the bloom in its long tail', 1.0],
  ['Sensor', 'Bloom', 'sensor.bloom.tailExponent', 'Tail exponent', 'f', [1.0, 6.0], 'Sets how fast the tail falls off', 1.0],
  ['Sensor', 'Halation', 'sensor.halation.gain', 'Strength', 'f', [0.0, 0.1], "Sets the share of a bright pixel's light the halation spreads, before its layer gain", 1.0],
  ['Sensor', 'Halation', 'sensor.halation.radiusPx', 'Radius (px)', 'f', [2.0, 100.0], 'Sets the radius of the halation', 1.0],
  ['Sensor', 'Halation', 'sensor.halation.tint', 'Tint', 'rgb', null, 'Sets the color of the halation', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.gain', 'Strength', 'f', [0.0, 4.0], 'Scales the difference from the noise free count', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.shot', 'Shot', 'b', null, 'Adds photon shot noise, from the light each pixel collects', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.readElectrons', 'Read (e-)', 'f', [0.0, 50.0], 'Sets the read noise', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.rowElectrons', 'Row (e-)', 'f', [0.0, 10.0], 'Sets the noise shared along each row', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.columnElectrons', 'Column (e-)', 'f', [0.0, 10.0], 'Sets the noise shared down each column', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.prnu', 'PRNU', 'f', [0.0, 0.05], 'Sets the photo response nonuniformity, the fixed pixel to pixel gain spread', 1.0],
  ['Sensor', 'Noise', 'sensor.noise.seed', 'Seed', 'i', [0, 1000], 'Sets the seed of the noise', 1.0],
  ['Sensor', 'Noise', 'sensor.photosite.fullWellElectrons', 'Full well (e-)', 'f', [1000.0, 200000.0], 'Sets the electrons a pixel holds before it clips', 1.0],
  ['Sensor', 'Noise', 'sensor.photosite.electronsPerUnit', 'Electrons per unit', 'f', [10.0, 20000.0], 'Sets the electrons for a pixel value of 1', 1.0],
  ['Sensor', 'Grain', 'sensor.grain.gain', 'Strength', 'f', [0.0, 4.0], 'Scales the grain', 1.0],
  ['Sensor', 'Grain', 'sensor.grain.radiusUm', 'Radius (um)', 'rgb', null, 'Sets the radius of the grains of the red, green, and blue layers', 1.0],
  ['Sensor', 'Grain', 'sensor.grain.gamma', 'Gamma', 'f', [0.1, 2.0], "Sets the contrast of the film's response", 1.0],
  ['Sensor', 'Grain', 'sensor.grain.fogDensity', 'Fog', 'f', [0.0, 1.0], 'Sets the base density of the film', 1.0],
  ['Sensor', 'Grain', 'sensor.grain.toe', 'Toe', 'f', [0.0, 0.1], 'Sets the softness of the response at the darkest values', 1.0],
  ['Sensor', 'Grain', 'sensor.grain.seed', 'Seed', 'i', [0, 1000], 'Sets the seed of the grain', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.enabled', 'Highlight rolloff', 'b', null, 'Rolls off the highlights as a sensor does', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.clip', 'Clip', 'b', null, 'Clips at the full well', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.desaturation', 'Desaturation', 'f', [0.0, 1.0], 'Sets how far highlights lose their color', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.desaturationStart', 'Desaturation start', 'f', [0.0, 0.99], 'Sets the level where the desaturation starts, as a share of the clip', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.shoulder', 'Shoulder', 'b', null, 'Uses a soft shoulder in place of a hard clip', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.shoulderStart', 'Shoulder start', 'f', [0.0, 16.0], 'Sets the level where the shoulder starts', 1.0],
  ['Sensor', 'Highlights', 'sensor.highlights.shoulderWhite', 'Shoulder white', 'f', [1.0, 64.0], 'Sets the level where the shoulder reaches white, above the start', 1.0],
  ['Sensor', 'Filter and mosaic', 'sensor.olpf.enabled', 'OLPF', 'b', null, 'Adds the optical low pass filter in front of the sensor', 1.0],
  ['Sensor', 'Filter and mosaic', 'sensor.olpf.spacingPx', 'OLPF spacing (px)', 'f', [0.0, 2.0], 'Sets the split of the low pass filter', 1.0],
  ['Sensor', 'Filter and mosaic', 'sensor.mosaic.enabled', 'Mosaic', 'b', null, 'Samples through a color filter array and demosaics', 1.0],
  ['Sensor', 'Filter and mosaic', 'sensor.mosaic.pattern', 'Pattern', 'c', 'mosaicPatterns', 'Sets the layout of the color filter array', 1.0],
  ['Sensor', 'Filter and mosaic', 'sensor.mosaic.demosaic', 'Demosaic', 'c', 'demosaicMethods', 'Sets how the mosaic is filled back in', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.gain', 'Strength', 'f', [0.0, 2.0], 'Scales the shadow depth; 1 is opaque particles', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.level', 'Level', 'f', [0.0, 5000.0], 'Sets the cleanliness level of the dust (IEST-STD-CC1246E); higher is more dust', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.minSizeUm', 'Min size (um)', 'f', [1.0, 200.0], 'Sets the smallest particle size drawn', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.distanceMm', 'Distance (mm)', 'f', [0.1, 5.0], 'Sets the distance of the dust in front of the sensor', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.seed', 'Seed', 'i', [0, 1000], 'Sets the seed of the dust', 1.0],
  ['Sensor', 'Sensor dust', 'sensor.dust.display', 'Display', 'c', [{ value: 'apply', label: 'apply to layers' }, { value: 'map', label: 'show gain map' }], 'Sets what the dust does: apply to layers multiplies the layers by its gain map; show gain map shows the map', 1.0],
];

// The squeeze every host shows read only in the Lens section of the Lensed tab, under the rig fields: the lens's nominal squeeze (lens.squeeze, else the traced squeeze without focus travel, nominal_squeeze of lensed-core).
// It is a property of the lens file and not a rig override; its tooltip is the app's (host/web/docs/text/rig.js).
const LENS_SQUEEZE = { path: 'lens.squeeze', label: 'Squeeze', tip: docTip('lens.squeeze') };
if (!LENS_SQUEEZE.tip) throw new Error('lens.squeeze has no documentation text');

// The rig fields of kind a, a number or automatic: the value that stands for automatic ("auto", or null for a field that is automatic when left out), the number its valid range is probed from (null for a range that depends on the lens, such as a barrel radius at least the stop's semi diameter), and the tooltip of the knob that switches automatic on.
// The Nuke node shows each as a number knob and an auto switch; the OpenFX and After Effects plugins leave out these fields and those of kind i2, since their parameters hold a number alone.
const AUTO_FIELDS = {
  'iris.barrelRadius': { auto: 'auto', probe: null, tip: "Sets the barrel radius at the stop to the stop's semi diameter" },
  'lens.hood.openingRadiusMm': { auto: 'auto', probe: 40.0, tip: 'Derives the opening radius from the frame, clearing the frame corner by the margin' },
  'sensor.z': { auto: 'auto', probe: 50.0, tip: 'Sets the sensor position from the focus distance' },
  'sensor.activeArea.widthMm': { auto: null, probe: 30.0, tip: 'Takes the sensor width as the width of the active area' },
  'sensor.activeArea.heightMm': { auto: null, probe: 20.0, tip: 'Takes the sensor height as the height of the active area' },
};
for (const [, , path, , kind] of RIG_FIELDS) if ((kind === 'a') !== (path in AUTO_FIELDS)) throw new Error(`${path}: a field of kind a needs an entry in AUTO_FIELDS`);

// The integer fields whose valid values have one gap, as [below, above]: a value between the two is not valid, and the Nuke node takes the value above (lensed_rig.clamp).
// ghosts.culledGridSize takes 0, or 2 to MAX_GRID_SIZE of core/rig.js.
const GAP_FIELDS = { 'ghosts.culledGridSize': [0, 2] };

// The kinds of RIG_FIELDS the OpenFX and After Effects plugins have a parameter of.
const PLUGIN_KINDS = ['f', 'i', 'b', 'c', 'rgb'];

// The flicker and tracking settings every plugin has a parameter of, patched into the rig's flicker and sources.track sections (FLICKER_KNOBS and TRACK_KNOBS of lensed_nuke.py, kFlickerParams and kTrackParams of the OpenFX plugin, FLICKER_PARAMS and TRACK_PARAMS of the After Effects plugin).
// Each entry: Nuke knob, plugin parameter, rig field under the section, kind (b boolean, d double, i integer, l line frequency choice), slider range or null, label, and tooltip without its final period.
// The default is the default rig's, and the valid range is the rig schema's (the limits of lensed_rig_data.json), with an open bound at HOST_LIMITS.
const FLICKER_PARAMS = [
  ['flicker_on', 'flickerEnabled', 'enabled', 'b', null, 'Flicker', "Varies each source's brightness from frame to frame"],
  ['flicker_fps', 'flickerFps', 'fps', 'd', [1, 120], 'Frame rate', 'Sets the frames per second of the shot'],
  ['flicker_shutter', 'flickerShutter', 'shutterAngle', 'd', [1, 360], 'Shutter angle', 'Sets the shutter angle in degrees'],
  ['flicker_mains', 'flickerMains', 'mains.amount', 'd', [0, 1], 'Mains', 'Sets the depth of the AC mains pulse of sodium, fluorescent, and some LED lights'],
  ['flicker_line', 'flickerLineHz', 'mains.lineHz', 'l', null, 'Line frequency', 'Sets the mains frequency; lights pulse at twice it'],
  ['flicker_organic', 'flickerOrganic', 'organic.amount', 'd', [0, 1], 'Organic', 'Sets the amount of smooth random flicker, as of fire, candles, and failing bulbs'],
  ['flicker_organic_speed', 'flickerOrganicSpeed', 'organic.speedHz', 'd', [0.1, 20], 'Organic speed', 'Sets the speed of the organic flicker in Hz'],
  ['flicker_twinkle', 'flickerTwinkle', 'twinkle.amount', 'd', [0, 1], 'Twinkle', 'Sets the amount of fast twinkle, as of distant lights through the air'],
  ['flicker_twinkle_speed', 'flickerTwinkleSpeed', 'twinkle.speedHz', 'd', [1, 50], 'Twinkle speed', 'Sets the speed of the twinkle in Hz'],
  ['flicker_variation', 'flickerVariation', 'variation', 'd', [0, 1], 'Variation', "Sets how much each source's flicker differs from the others, from 0 (together) to 1 (each on its own)"],
  ['flicker_seed', 'flickerSeed', 'seed', 'i', [0, 1000], 'Seed', 'Sets the seed of the flicker'],
];
const TRACK_PARAMS = [
  ['track_carry', 'trackCarryFrames', 'maxCarryFrames', 'i', [0, 480], 'Carry frames', 'Sets the most frames a source is carried after it was last seen on the plate'],
  ['track_fade', 'trackFadeStart', 'fadeStartFrames', 'i', [0, 480], 'Fade after', 'Sets the frames a carried source keeps its full brightness before it dims to 0 at Carry frames'],
  ['track_match', 'trackMatchRadius', 'matchRadiusDeg', 'd', [0.1, 10], 'Match radius', "Sets the largest angle in degrees between a source's predicted position and a plate source matched to it"],
  ['track_damping', 'trackDamping', 'damping', 'd', [0, 1], 'Damping', 'Sets how much a carried source slows each frame, from 0 (keeps its motion) to 1 (stops)'],
  ['track_backward', 'trackBackward', 'backward', 'b', null, 'Backward', 'Also tracks from the last frame back to the first, carrying a source that enters the frame back to earlier frames'],
  ['track_camera', 'trackCameraMotion', 'cameraMotion', 'b', null, 'Camera motion', 'Moves a source seen only once with the motion the other sources share'],
  ['track_search', 'trackMotionSearch', 'motionSearchDeg', 'd', [1, 45], 'Motion search', 'Sets the largest angle in degrees searched when the shared motion is estimated'],
];

// The choices of render.flareOutput and render.plateEffectsOutput: OUTPUT_SCALES of core/rig.js with the labels every host shows.
const OUTPUT_SCALE_LABELS = { 1: 'Full', 0.5: '1/2', 0.25: '1/4', 0.125: '1/8' };

// The label of a choice as a parameter shows it, and its value as JSON text.
const choiceLabel = (c) => (c !== null && typeof c === 'object' ? c.label : String(c));
const choiceJson = (c) => JSON.stringify(c !== null && typeof c === 'object' ? c.value : c);

// The values of flicker.mains.lineHz (docs/schema/flicker.md, FLICKER_LINE_HZ of lensed-core), the options of the line frequency choice.
const LINE_HZ = [50, 60];

// The bound of a valid range where the rig schema leaves it open, the largest a parameter of every host holds: a double (After Effects keeps it as a 32 bit float) and an integer (an OpenFX integer parameter is a 32 bit signed integer).
const HOST_LIMITS = { d: 1e10, i: 2147483647 };
// The lower bound of a double the rig schema requires to be above 0, whose probed limit is a bisection step above 0.
const ABOVE_ZERO = 1e-6;

// The plugin parameters of FLICKER_PARAMS or TRACK_PARAMS under the rig section `section`, with the default rig `rig` and the schema limits `limits`: {knob, param, path, field, kind, default, display, min, max, label, tip}.
// default is the rig's value (Hz for the line frequency); min and max are the valid range, null for a boolean or a choice; display is the slider range inside it, or null.
function pluginParams(table, section, rig, limits) {
  return table.map(([knob, param, field, kind, slider, label, tip]) => {
    const path = `${section}.${field}`;
    const value = path.split('.').reduce((o, k) => o[k], rig);
    if (value === undefined) throw new Error(`${path} is not in the default rig`);
    let min = null;
    let max = null;
    if (kind === 'd' || kind === 'i') {
      const lim = limits[path];
      if (!lim) throw new Error(`${path} has no limits`);
      min = Math.max(lim[0] ?? -HOST_LIMITS[kind], -HOST_LIMITS[kind]);
      if (kind === 'd' && min > 0 && min < ABOVE_ZERO) min = ABOVE_ZERO;
      max = Math.min(lim[1] ?? HOST_LIMITS[kind], HOST_LIMITS[kind]);
    }
    if (kind === 'l' && !LINE_HZ.includes(value)) throw new Error(`${path} default ${value} is not one of ${LINE_HZ}`);
    const display = slider ? [Math.max(slider[0], min), Math.min(slider[1], max)] : null;
    return { knob, param, path, field, kind, default: value, display, min, max, label, tip };
  });
}

// Every field with an entry in the app's documentation takes its tooltip from there; the tooltip written above is the fallback.
// A field of kind a leaves out the app's clause on what the field shows while automatic, since the Nuke node shows the number it can work out (auto_number of lensed_nuke_tabs.py).
for (const field of RIG_FIELDS) field[6] = (field[4] === 'a' ? docTip(field[2])?.split('; with auto on')[0] : docTip(field[2])) ?? field[6];

// The fields of each element under the Contamination tab: field under contamination.<element>, label (%s is the element, capitalized), kind (b boolean, d double, i integer), and slider range.
const CONTAMINATION_ELEMENT_FIELDS = [
  ['dust.enabled', '%s dust', 'b', null],
  ['dust.level', 'Level', 'd', [2.0, 5000.0]],
  ['dust.minSizeUm', 'Min size (um)', 'd', [1.0, 1000.0]],
  ['dust.diffuse', 'Diffuse', 'd', [0.0, 1.0]],
  ['dust.seed', 'Seed', 'i', [0, 1000]],
  ['scratches.enabled', '%s scratches', 'b', null],
  ['scratches.count', 'Count', 'i', [0, 256]],
  ['scratches.lengthMm', 'Length (mm)', 'd', [0.01, 200.0]],
  ['scratches.widthUm', 'Width (um)', 'd', [0.1, 100.0]],
  ['scratches.angle', 'Angle (deg)', 'd', [-180.0, 180.0]],
  ['scratches.angleSpread', 'Spread (deg)', 'd', [0.0, 180.0]],
  ['scratches.widthVariation', 'Width variation', 'd', [0.0, 2.0]],
  ['scratches.arcRadiusMm', 'Arc radius (mm)', 'd', [0.0, 500.0]],
  ['scratches.strength', 'Strength', 'd', [0.0, 1.0]],
  ['scratches.seed', 'Seed', 'i', [0, 1000]],
  ['smudge.enabled', '%s smudge', 'b', null],
  ['smudge.radiusMm', 'Radius (mm)', 'd', [0.1, 200.0]],
  ['smudge.thicknessNm', 'Thickness (nm)', 'd', [0.0, 10000.0]],
  ['smudge.rmsNm', 'Streaks rms (nm)', 'd', [0.0, 1000.0]],
  ['smudge.streakWidthUm', 'Streak width (um)', 'd', [0.1, 1000.0]],
  ['smudge.streakLengthUm', 'Streak length (um)', 'd', [0.1, 100000.0]],
  ['smudge.wipeAngle', 'Wipe angle (deg)', 'd', [-180.0, 180.0]],
  ['smudge.wipeRadiusMm', 'Wipe radius (mm)', 'd', [0.0, 500.0]],
  ['smudge.ridgeCount', 'Ridges', 'i', [0, 400]],
  ['smudge.ridgeThicknessNm', 'Ridge thickness (nm)', 'd', [0.0, 5000.0]],
  ['smudge.ridgeWidthUm', 'Ridge width (um)', 'd', [1.0, 1000.0]],
  ['smudge.tailExponent', 'Tail exponent', 'd', [0.0, 8.0]],
  ['smudge.index', 'Smudge index', 'd', [1.0, 3.0]],
  ['smudge.seed', 'Seed', 'i', [0, 1000]],
  ['haze.enabled', '%s haze', 'b', null],
  ['haze.rmsNm', 'Haze rms (nm)', 'd', [0.0, 100.0]],
  ['haze.correlationUm', 'Correlation (um)', 'd', [0.1, 1000.0]],
  ['haze.index', 'Haze index', 'd', [1.0, 3.0]],
  ['drops.enabled', '%s drops', 'b', null],
  ['drops.coverage', 'Coverage', 'd', [0.0, 0.9]],
  ['drops.radiusMinMm', 'Min radius (mm)', 'd', [0.01, 10.0]],
  ['drops.radiusMaxMm', 'Max radius (mm)', 'd', [0.01, 10.0]],
  ['drops.contactAngle', 'Contact angle (deg)', 'd', [1.0, 90.0]],
  ['drops.seed', 'Seed', 'i', [0, 1000]],
];

// The fields of the pane under the Contamination tab: field under contamination.pane, label, kind, and slider range.
const CONTAMINATION_PANE_FIELDS = [
  ['distanceMm', 'Pane distance (mm)', 'd', [1.0, 10000.0]],
  ['index', 'Pane index', 'd', [1.0, 3.0]],
  ['drops.enabled', 'Pane drops', 'b', null],
  ['drops.coverage', 'Coverage', 'd', [0.0, 0.9]],
  ['drops.radiusMinMm', 'Min radius (mm)', 'd', [0.01, 10.0]],
  ['drops.radiusMaxMm', 'Max radius (mm)', 'd', [0.01, 10.0]],
  ['drops.contactAngle', 'Contact angle (deg)', 'd', [1.0, 90.0]],
  ['drops.seed', 'Seed', 'i', [0, 1000]],
  ['dust.enabled', 'Pane dust', 'b', null],
  ['dust.level', 'Level', 'd', [2.0, 5000.0]],
  ['dust.minSizeUm', 'Min size (um)', 'd', [1.0, 1000.0]],
  ['dust.diffuse', 'Diffuse', 'd', [0.0, 1.0]],
  ['dust.seed', 'Seed', 'i', [0, 1000]],
];

// The fields of the inner surface under the Contamination tab: field under contamination.inner, label, kind, and slider range.
const CONTAMINATION_INNER_FIELDS = [
  ['surface', 'Inner surface', 'i', [1, 40]],
  ['dust.enabled', 'Inner dust', 'b', null],
  ['dust.level', 'Level', 'd', [2.0, 5000.0]],
  ['dust.minSizeUm', 'Min size (um)', 'd', [1.0, 1000.0]],
  ['dust.diffuse', 'Diffuse', 'd', [0.0, 1.0]],
  ['dust.seed', 'Seed', 'i', [0, 1000]],
];

// The Contamination section, as CONTAMINATION_FIELDS of lensed_nuke.py: rig path, label, kind, slider range; the gain and min value, then the front element's fields, then the rear's, then the pane's, then the inner surface's.
const CONTAMINATION_FIELDS = [['contamination.gain', 'Gain', 'd', [0.0, 10.0]], ['contamination.minValue', 'Min value', 'd', [0.0, 0.001]]].concat(
  ...['front', 'rear'].map((side) => CONTAMINATION_ELEMENT_FIELDS.map(([field, label, kind, slider]) => [
    `contamination.${side}.${field}`, label.replace('%s', side[0].toUpperCase() + side.slice(1)), kind, slider,
  ])),
  CONTAMINATION_PANE_FIELDS.map(([field, label, kind, slider]) => [`contamination.pane.${field}`, label, kind, slider]),
  CONTAMINATION_INNER_FIELDS.map(([field, label, kind, slider]) => [`contamination.inner.${field}`, label, kind, slider]),
);

// The tooltip of each Contamination field, by its path under contamination or under an element; %s is the element, front or rear.
const CONTAMINATION_TIPS = {
  'gain': 'Scales the contamination patterns, before the layer gain',
  'minValue': 'Sets the smallest value a scratch streak is drawn down to, after exposure',
  'dust.seed': 'Seeds the random placement of the particles',
  'scratches.widthVariation': 'Sets the spread of the scratch width along a scratch',
  'scratches.arcRadiusMm': 'Sets the radius of curvature of the scratches; 0 is straight',
  'scratches.seed': 'Seeds the random placement of the scratches',
  'smudge.streakWidthUm': 'Sets the correlation length across the wipe',
  'smudge.streakLengthUm': 'Sets the correlation length along the wipe',
  'smudge.wipeRadiusMm': 'Sets the radius of the circular wipe; 0 is a straight wipe',
  'smudge.ridgeThicknessNm': 'Sets the mean oil thickness of a ridge',
  'smudge.ridgeWidthUm': 'Sets the mean width of a ridge',
  'smudge.tailExponent': 'Sets the exponent of the correlation spectrum of the streaks',
  'smudge.index': 'Sets the refractive index of the oil film',
  'smudge.seed': 'Seeds the smudge center and its ridges',
  'haze.index': 'Sets the refractive index of the haze film',
  'drops.seed': 'Seeds the random sizes and placement of the drops',
  'pane.drops.seed': 'Seeds the random sizes and placement of the drops',
  'pane.dust.seed': 'Seeds the random placement of the particles',
  'inner.dust.seed': 'Seeds the random placement of the particles',
  'dust.enabled': 'Adds dust to the %s element',
  'dust.level': 'Sets the cleanliness level of the dust (IEST-STD-CC1246E); higher is more dust',
  'dust.minSizeUm': 'Sets the smallest particle size drawn',
  'dust.diffuse': 'Sets the share of the light a particle blocks that it scatters on into the lens',
  'scratches.enabled': 'Adds scratches to the %s element',
  'scratches.count': 'Sets the number of scratches',
  'scratches.lengthMm': 'Sets the length of the scratches',
  'scratches.widthUm': 'Sets the width of the scratches',
  'scratches.angle': 'Sets the direction of the scratches',
  'scratches.angleSpread': "Sets how far the scratches' directions vary around the angle",
  'scratches.strength': 'Sets how much light a scratch blocks, from 0 to 1',
  'smudge.enabled': 'Adds an oil smudge to the %s element',
  'smudge.radiusMm': 'Sets the radius of the smudge',
  'smudge.thicknessNm': 'Sets the thickness of the oil film',
  'smudge.rmsNm': "Sets the rms thickness of the smudge's fine streaks",
  'smudge.wipeAngle': 'Sets the direction of the wipe',
  'smudge.ridgeCount': 'Sets the number of thicker oil ridges along the wipe',
  'haze.enabled': 'Adds haze over the %s element',
  'haze.rmsNm': "Sets the rms thickness of the haze's fine structure",
  'haze.correlationUm': "Sets the correlation length of the haze's fine structure",
  'drops.enabled': 'Adds water drops to the %s element',
  'drops.coverage': 'Sets the fraction of the clear aperture the drops cover',
  'drops.radiusMinMm': 'Sets the smallest drop radius',
  'drops.radiusMaxMm': 'Sets the largest drop radius',
  'drops.contactAngle': 'Sets the angle between the drop surface and the glass',
  'pane.distanceMm': 'Sets the distance of a pane of glass in front of the lens',
  'pane.index': 'Sets the refractive index of the pane',
  'pane.drops.enabled': 'Adds water drops to the pane',
  'pane.drops.coverage': 'Sets the fraction of the pane the drops cover',
  'pane.drops.radiusMinMm': 'Sets the smallest drop radius',
  'pane.drops.radiusMaxMm': 'Sets the largest drop radius',
  'pane.drops.contactAngle': 'Sets the angle between the drop surface and the glass',
  'pane.dust.enabled': 'Adds dust to the pane',
  'pane.dust.level': 'Sets the cleanliness level of the dust (IEST-STD-CC1246E); higher is more dust',
  'pane.dust.minSizeUm': 'Sets the smallest particle size drawn',
  'pane.dust.diffuse': 'Sets the share of the light a particle blocks that it scatters on into the lens',
  'inner.surface': 'Sets the lens surface that carries the inner dust',
  'inner.dust.enabled': 'Adds dust to an inner lens surface',
  'inner.dust.level': 'Sets the cleanliness level of the dust (IEST-STD-CC1246E); higher is more dust',
  'inner.dust.minSizeUm': 'Sets the smallest particle size drawn',
  'inner.dust.diffuse': 'Sets the share of the light a particle blocks that it scatters on into the lens',
};

// Each Contamination tooltip comes from the app's documentation when it has an entry.
for (const key of Object.keys(CONTAMINATION_TIPS)) {
  CONTAMINATION_TIPS[key] = docTip(['gain', 'minValue'].includes(key) ? `contamination.${key}` : key.startsWith('pane.') || key.startsWith('inner.') ? `contamination.${key}` : `contamination.front.${key}`) ?? CONTAMINATION_TIPS[key];
}

// The tooltip of a contamination rig field without its final period, as contamination_tip of lensed_nuke.py builds it before the path.
function contaminationTip(path) {
  const parts = path.split('.');
  const side = ['front', 'rear'].includes(parts[1]) ? parts[1] : null;
  const tip = CONTAMINATION_TIPS[(side ? parts.slice(2) : parts.slice(1)).join('.')];
  return side ? tip.replace('%s', side) : tip;
}

// The valid range of every numeric field of the sections the node edits, found by asking validateRig and normalizeRig (core/rig.js), so the node's knobs keep to the rig schema without a copy of its rules.
// The probe rig is the default rig with the barrel and the hood on; for each numeric field, and each number of an array field (path.i), the bounds are bisected from its default toward -1e12 and 1e12, and a field whose default is an integer that rejects a half on both sides is an integer field.
// Returns {path: [lo or null, hi or null, integer]}, null for a side the schema leaves open; a bound coupled to another field (a shoulder above its start) is the one at that field's default, and a field whose valid values have gaps (ghosts.maxReflections) is a choice on the node, which its bounds do not describe.
// `paths` names single numeric fields probed in place of whole sections.
// With `normalizeRig` null only validateRig decides, for a field whose valid values depend on the lens (sensor.focusDistanceMm, which the lens must be able to reach).
function probeLimits(validateRig, normalizeRig, rig, sections, paths = []) {
  const valid = (path, v) => {
    const r = structuredClone(rig);
    const parts = path.split('.');
    let o = r;
    for (const k of parts.slice(0, -1)) o = o[k];
    o[parts.at(-1)] = v;
    if (validateRig(r).errors.length) return false;
    if (!normalizeRig) return true;
    // normalizeRig also checks what validation cannot see alone, such as the walls the barrel derives clearing the lens's rims.
    try {
      normalizeRig(r);
      return true;
    } catch {
      return false;
    }
  };
  const bound = (path, from, to, integer) => {
    if (valid(path, to)) return null;
    let good = from;
    let bad = to;
    for (let k = 0; k < 200; k++) {
      const mid = integer ? Math.trunc((good + bad) / 2) : (good + bad) / 2;
      if (mid === good || mid === bad) break;
      if (valid(path, mid)) good = mid;
      else bad = mid;
      if (!integer && Math.abs(bad - good) <= 1e-9 * Math.max(1, Math.abs(good))) break;
    }
    // The bound is the roundest number within 1e-6 of the bisected one that still validates, so a closed bound such as 0.5 or 0 comes out exact; an open bound keeps the bisected value.
    for (let d = 0; d <= 9 && !integer; d++) {
      const c = Math.round(good * 10 ** d) / 10 ** d;
      if (Math.abs(c - good) <= 1e-6 * Math.max(1, Math.abs(good)) && valid(path, c)) return c;
    }
    return good;
  };
  const limits = {};
  const probe = (path, v) => {
    const integer = Number.isInteger(v) && !valid(path, v + 0.5) && !valid(path, v - 0.5);
    const lo = bound(path, v, -1e12, integer);
    const hi = bound(path, v, 1e12, integer);
    // A field whose valid values have gaps (ghosts.maxReflections takes 0, 2, 4, or 6) is not a range, so it gets no limits; a value a few steps past a bound that validates shows the gap.
    const past = (b, sign) => b !== null && [1, 2, 3, 4].some((k) => valid(path, b + sign * k * (integer ? 1 : Math.max(1e-6, Math.abs(b) * 1e-3))));
    if (past(lo, -1) || past(hi, 1)) return;
    limits[path] = [lo, hi, integer];
  };
  const walk = (o, prefix) => {
    for (const [k, v] of Object.entries(o)) {
      const path = prefix + k;
      if (typeof v === 'number') probe(path, v);
      else if (Array.isArray(v)) v.forEach((x, i) => { if (typeof x === 'number') probe(`${path}.${i}`, x); });
      else if (v && typeof v === 'object') walk(v, path + '.');
    }
  };
  for (const s of sections) {
    const parts = s.split('.');
    let o = rig;
    for (const k of parts) o = o[k];
    walk(o, s + '.');
  }
  for (const path of paths) probe(path, path.split('.').reduce((o, k) => o[k], rig));
  return limits;
}

// The panel data as a JSON string, with a newline at the end, computed once per process: fieldsInclude and fieldsRust read it as well.
let panelText = null;
export function panelData() {
  panelText ??= buildPanelData();
  return panelText;
}

async function buildPanelData() {
  const { defaultRig, validateRig, normalizeRig, MAX_GRID_SIZE, BARREL_DEFAULTS, HOOD_DEFAULTS, EDGE_FINISHES, THROAT_FIELDS, THROAT_DEFAULTS, OUTPUT_SCALES, DEPTH_OF_FIELD_RUNGS } = await core('rig.js');
  const { BARREL_PRESETS, BARREL_PRESET_FIELDS } = await core('barrels.js');
  const { CONTAMINATION_PRESETS, CONTAMINATION_PRESET_FIELDS } = await core('contaminationpresets.js');
  const { MOSAIC_PATTERNS, DEMOSAIC_METHODS } = await core('response.js');
  const { presetEntries } = await core('sensorpresets.js');
  const sensorPresetData = JSON.parse(readFileSync(join(ROOT, 'core', 'sensorpresets.json'), 'utf8'));
  // The grain and noise presets as the menu entries of core/sensorpresets.js presetEntries: key, label, tooltip, and the rig fields each sets.
  const sensorPresets = Object.fromEntries(['grain', 'noise'].map((kind) => [kind, presetEntries(sensorPresetData, kind).map((e) => ({ key: e.key, label: e.label, note: e.note, fields: e.fields }))]));
  const d = defaultRig();
  const data = {
    generated: 'tools/nuke_panel_data.mjs',
    defaults: {
      'lens.barrel': BARREL_DEFAULTS,
      'lens.barrel.throat': THROAT_DEFAULTS,
      'lens.hood': HOOD_DEFAULTS,
      iris: d.iris,
      ghosts: d.ghosts,
      starburst: d.starburst,
      glare: d.glare,
      edgeScatter: d.edgeScatter,
      contamination: d.contamination,
      sources: d.sources,
      sensor: d.sensor,
      lensBlur: d.lensBlur,
      depthOfField: d.depthOfField,
      render: d.render,
    },
    barrelPresets: Object.fromEntries(Object.entries(BARREL_PRESETS).map(([name, p]) => [name, { label: p.label, note: p.note, values: p.values }])),
    barrelPresetFields: BARREL_PRESET_FIELDS,
    throatFields: THROAT_FIELDS,
    edgeFinishes: EDGE_FINISHES,
    outputScales: OUTPUT_SCALES.map((value) => {
      if (!(value in OUTPUT_SCALE_LABELS)) throw new Error(`output scale ${value} has no label`);
      return { value, label: OUTPUT_SCALE_LABELS[value] };
    }),
    contaminationPresets: Object.fromEntries(Object.entries(CONTAMINATION_PRESETS).map(([name, p]) => [name, { label: p.label, note: p.note, values: p.values }])),
    contaminationPresetFields: CONTAMINATION_PRESET_FIELDS,
    sensorPresets,
    // The rungs of depthOfField.quality, lowest first, each with the fields it sets (core/rig.js), and the quality and field values of a depthOfField section that names no quality, as normalizeRig gives them.
    depthOfFieldRungs: DEPTH_OF_FIELD_RUNGS,
    depthOfFieldLegacy: (() => {
      const rig = defaultRig();
      rig.depthOfField = { enabled: false };
      const section = normalizeRig(rig).depthOfField;
      const fields = Object.keys(DEPTH_OF_FIELD_RUNGS[0]).filter((k) => k !== 'quality');
      return { quality: section.quality, fields: Object.fromEntries(fields.map((k) => [k, section[k]])) };
    })(),
    mosaicPatterns: MOSAIC_PATTERNS,
    demosaicMethods: DEMOSAIC_METHODS,
    limits: (() => {
      const rig = defaultRig();
      rig.lens.barrel = { ...BARREL_DEFAULTS, enabled: true, throat: { ...THROAT_DEFAULTS, enabled: true } };
      rig.lens.hood = { ...HOOD_DEFAULTS, enabled: true };
      // A quality that names a rung sets the depth of field's sample fields over any value, so they are probed under custom.
      rig.depthOfField.quality = 'custom';
      // The zoom position is probed on the Zoom-Nikkor, a lens with lens.zoom.
      const zoom = JSON.parse(readFileSync(join(ROOT, 'lenses', 'zoom-nikkor-1981.80mm.json'), 'utf8'));
      const limits = {
        ...probeLimits(validateRig, normalizeRig, rig, ['lens.barrel', 'lens.hood', 'iris', 'ghosts', 'starburst', 'glare', 'edgeScatter', 'contamination', 'sources', 'sensor', 'lensBlur', 'depthOfField', 'render', 'flicker']),
        ...probeLimits(validateRig, normalizeRig, zoom, [], ['lens.zoom.position']),
        ...probeLimits(validateRig, null, rig, [], ['sensor.focusDistanceMm']),
      };
      // A field of kind a is probed with its number in place of automatic.
      for (const [path, { probe }] of Object.entries(AUTO_FIELDS)) {
        if (probe === null) continue;
        const numbered = structuredClone(rig);
        const parts = path.split('.');
        let o = numbered;
        for (const k of parts.slice(0, -1)) o = o[k];
        o[parts.at(-1)] = probe;
        Object.assign(limits, probeLimits(validateRig, normalizeRig, numbered, [], [path]));
      }
      // A field of GAP_FIELDS has the range from below its gap to the schema's largest value.
      limits['ghosts.culledGridSize'] = [GAP_FIELDS['ghosts.culledGridSize'][0], MAX_GRID_SIZE, true];
      // A choice field takes only its choices, which no range describes; the bisection would find a range around its default (render.flareOutput takes 1, 1/2, 1/4, and 1/8, and finds [1, 1]).
      for (const [, , path, , kind] of RIG_FIELDS) if (kind === 'c') delete limits[path];
      return limits;
    })(),
    panel: {
      rigTabs: RIG_TABS,
      rigFields: RIG_FIELDS,
      gapFields: GAP_FIELDS,
      autoFields: Object.fromEntries(Object.entries(AUTO_FIELDS).map(([path, { auto, tip }]) => [path, { auto, tip }])),
      contaminationFields: CONTAMINATION_FIELDS,
      contaminationTips: CONTAMINATION_TIPS,
      lensSqueeze: LENS_SQUEEZE,
    },
  };
  // The effect switches of core/switches.js: each row's rig switches, what switching it on writes, and the first look of a new node, with the scene schema's manual source.
  const { ROW_SWITCHES, ROW_ON, EDGE_SCATTER_FINISH, CONTAMINATION_WEAR, FIRST_LOOK } = await core('switches.js');
  const { defaultManualEmitter } = await core('scene.js');
  data.switches = { rows: ROW_SWITCHES, rowOn: ROW_ON, edgeScatterFinish: EDGE_SCATTER_FINISH, contaminationWear: CONTAMINATION_WEAR, firstLook: FIRST_LOOK, manual: defaultManualEmitter() };
  data.panel.lineHz = LINE_HZ;
  data.panel.flickerParams = pluginParams(FLICKER_PARAMS, 'flicker', d, data.limits);
  data.panel.trackParams = pluginParams(TRACK_PARAMS, 'sources.track', d, data.limits);
  return `${JSON.stringify(data, null, 2)}\n`;
}

// A C++ string literal of ASCII text.
function cstr(text) {
  if (!/^[\x20-\x7e]*$/.test(text)) throw new Error(`not printable ASCII: ${text}`);
  return `"${text.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
}

// A C++ double literal.
function cnum(x) {
  const s = String(x);
  return /[.e]/.test(s) ? s : `${s}.0`;
}

// The name of a rig field's parameter, as rig_knob of lensed_nuke.py names its knob.
const fieldName = (path) => `rig_${path.replace(/\W/g, '_')}`;

// The name of a section's group parameter: its tab and section, lower case, other characters as underscores.
const sectionName = (tab, section) => `section_${`${tab}_${section}`.replace(/\W/g, '_').toLowerCase()}`;

// The rig fields of the Nuke node's tabs in panel order, their choices, sections, and limits, and the barrel and contamination presets, as the plugins' tables hold them.
// A limit is a number in the parameter's unit, or null when the field has none.
async function fieldModel() {
  const data = JSON.parse(await panelData());
  const limits = data.limits;
  // Every field as the plugins define it: the rig fields, then the contamination fields as a tab of their own (Contamination settings, a closed group on the Nuke node).
  const list = [
    ...RIG_FIELDS.filter((f) => PLUGIN_KINDS.includes(f[4])).map(([tab, section, path, label, kind, spec, tip, factor]) => ({ tab, section, path, label, kind, spec, tip, factor })),
    ...CONTAMINATION_FIELDS.map(([path, label, kind, spec]) => ({
      tab: 'Contamination', section: 'Contamination settings', path, label, kind: kind === 'd' ? 'f' : kind, spec, tip: contaminationTip(path), factor: 1.0,
    })),
  ];
  const choiceKeys = [];
  const choiceOf = (spec) => {
    const key = JSON.stringify(spec);
    if (!choiceKeys.includes(key)) choiceKeys.push(key);
    return choiceKeys.indexOf(key);
  };
  const sections = [];
  const fields = list.map((f) => {
    const name = sectionName(f.tab, f.section);
    if (!sections.some((s) => s.name === name)) sections.push({ tab: f.tab, name, label: f.section });
    // Three numbers: a color is an RGB parameter, any other a 3D double.
    const kind = f.kind === 'rgb' ? (f.path.endsWith('.tint') ? 'r' : 'v') : f.kind;
    const n = kind === 'r' || kind === 'v' ? 3 : 1;
    const lo = [];
    const hi = [];
    for (let k = 0; k < 3; k++) {
      const lim = k < n ? limits[n === 3 ? `${f.path}.${k}` : f.path] : null;
      lo.push(lim && lim[0] !== null ? lim[0] * f.factor : null);
      hi.push(lim && lim[1] !== null ? lim[1] * f.factor : null);
    }
    let display = [0, 1];
    if (kind === 'f' || kind === 'i') {
      const lim = limits[f.path];
      const a = lim && lim[0] !== null ? lim[0] * f.factor : -Infinity;
      const b = lim && lim[1] !== null ? lim[1] * f.factor : Infinity;
      display = [Math.min(Math.max(f.spec[0], a), b), Math.max(Math.min(f.spec[1], b), a)];
    }
    const choices = kind === 'c' ? choiceOf(typeof f.spec === 'string' ? data[f.spec] : f.spec) : -1;
    return {
      section: sections.findIndex((s) => s.name === name), name: fieldName(f.path), path: f.path, label: f.label, hint: `${f.tip} (${f.path}).`,
      kind, display, lo, hi, factor: f.factor, choices,
    };
  });
  const presets = {};
  const presetList = (name, entries) => {
    const conditions = [];
    const items = entries.map(([key, p, patch, enabled, conds]) => {
      const first = conditions.length;
      conditions.push(...conds);
      return { key, label: p.label, patch: JSON.stringify(patch), enabled: enabled ? 1 : 0, first, count: conds.length };
    });
    presets[name] = { conditions: conditions.map(([path, value]) => [path, JSON.stringify(value)]), items };
  };
  // A barrel preset sets the barrel's fields; its switch is the Barrel row, and a barrel matches it when every field but the switch is the preset's (lensed_rig.barrel_preset).
  presetList('Barrel', Object.entries(data.barrelPresets).map(([key, p]) => {
    const fieldsOf = data.barrelPresetFields.filter((f) => f !== 'enabled');
    const barrel = Object.fromEntries(fieldsOf.map((f) => [f, p.values[f]]));
    return [key, p, { lens: { barrel } }, p.values.enabled, fieldsOf.map((f) => [`lens.barrel.${f}`, p.values[f]])];
  }));
  // A contamination preset sets the preset fields of both elements and the section's switch; a rig matches it when each component the preset has off is off and each it has on has the preset's fields (contamination_preset of lensed_nuke.py), and clean, first, is every component off.
  const names = Object.keys(data.contaminationPresets);
  if (names[0] !== 'clean') throw new Error('the clean contamination preset must come first');
  presetList('Contamination', names.map((key) => {
    const p = data.contaminationPresets[key];
    const section = { enabled: true };
    const conds = [];
    for (const side of ['front', 'rear']) {
      section[side] = {};
      for (const [kind, fieldList] of Object.entries(data.contaminationPresetFields)) {
        const want = p.values[side][kind];
        section[side][kind] = Object.fromEntries(fieldList.map((f) => [f, want[f]]));
        if (!want.enabled) conds.push([`contamination.${side}.${kind}.enabled`, false]);
        else for (const f of fieldList) conds.push([`contamination.${side}.${kind}.${f}`, want[f]]);
      }
    }
    if (key === 'clean' && conds.some(([, v]) => v !== false)) throw new Error('the clean contamination preset must have every component off');
    return [key, p, { contamination: section }, key !== 'clean', conds];
  }));
  // The flicker and tracking parameters as the plugins' tables hold them: the default as a number (a boolean as 0 or 1, the line frequency as its option's index), the valid range, and the slider range.
  const params = (list) => list.map((p) => {
    const def = p.kind === 'b' ? (p.default ? 1 : 0) : p.kind === 'l' ? data.panel.lineHz.indexOf(p.default) : p.default;
    const [lo, hi] = p.min === null ? [0, p.kind === 'l' ? data.panel.lineHz.length - 1 : 1] : [p.min, p.max];
    const [displayLo, displayHi] = p.display ?? [lo, hi];
    return { name: p.param, label: p.label, hint: `${p.tip} (${p.path}).`, field: p.field, kind: p.kind, def, lo, hi, displayLo, displayHi };
  });
  return { choices: choiceKeys.map((key) => JSON.parse(key)), sections, fields, presets, flicker: params(data.panel.flickerParams), track: params(data.panel.trackParams), lineHz: data.panel.lineHz, switches: await switchModel() };
}

// The effect switches of core/switches.js as the plugins' tables hold them: each row's rig switches, the rows spec of lensed_rig_rows_on, what switching a row on writes, and the first look of a new instance with the scene schema's manual source.
async function switchModel() {
  const { ROW_SWITCHES, ROW_ON, EDGE_SCATTER_FINISH, CONTAMINATION_WEAR, CONTAMINATION_PATHS, FIRST_LOOK } = await core('switches.js');
  const { applyWear } = await core('conditionpresets.js');
  const { defaultManualEmitter } = await core('scene.js');
  // The rows rowOn of core/switches.js reads in its own way: the barrel by its walls, edge scatter by its finishes, contamination by its components under the master.
  const kindOf = (key) => ({ barrel: 'walls', edgeScatter: 'edgeScatter', contamination: 'components' })[key] ?? 'any';
  const rows = Object.entries(ROW_SWITCHES).map(([key, paths]) => ({ key, paths: paths.join(' '), kind: kindOf(key), components: key === 'contamination' ? CONTAMINATION_PATHS.join(' ') : '' }));
  // The last line asks whether the document names an edge finish (hasFinish of core/switches.js).
  const query = [...rows.map((r) => `${r.key}\t${r.kind}\t${r.paths}\t${r.components}`), 'edgeFinish\tfinish\t\t'].join('\n');
  const wear = {};
  applyWear(wear, CONTAMINATION_WEAR, 0);
  const sources = FIRST_LOOK.sources;
  if (!sources.enabled) throw new Error('the plugins have no Sources switch: the first look must have sources on');
  return {
    rows,
    query,
    rowOn: Object.entries(ROW_ON).flatMap(([key, fields]) => Object.entries(fields).map(([path, value]) => ({ key, path, value: JSON.stringify(value) }))),
    edgeScatterFinish: JSON.stringify(EDGE_SCATTER_FINISH),
    contaminationPaths: CONTAMINATION_PATHS,
    wearPatch: JSON.stringify({ contamination: wear.contamination }),
    lens: FIRST_LOOK.lens,
    rowsOn: FIRST_LOOK.rowsOn,
    plate: sources.plate ? 1 : 0,
    manual: sources.manual ? 1 : 0,
    manualFrame: FIRST_LOOK.manualFrame,
    manualSizePx: FIRST_LOOK.manualSizePx,
    manualEmitter: defaultManualEmitter(),
  };
}

// A C or Rust string literal of ASCII text that may hold tabs and newlines, written as escapes.
function escaped(text) {
  if (!/^[\x20-\x7e\t\n]*$/.test(text)) throw new Error(`not printable ASCII: ${text}`);
  return `"${text.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\t/g, '\\t').replace(/\n/g, '\\n')}"`;
}

// The C++ tables of the OpenFX plugin (plugins/ofx/src/lensed_fields.inc): the rig fields of the Nuke node's tabs in panel order, their choices and limits, and the barrel and contamination presets.
export async function fieldsInclude() {
  const model = await fieldModel();
  const out = [];
  out.push('// Generated by tools/nuke_panel_data.mjs: the rig fields of the Nuke node\'s tabs (plugins/nuke/lensed_rig_data.json), their limits, and the barrel and contamination presets, for lensed_ofx.cpp.');
  out.push('// tests/nukepanel.test.js fails when this file is out of date.');
  out.push('');
  out.push('// A limit a field does not have.');
  out.push('const double kFieldNoMin = -1e308;');
  out.push('const double kFieldNoMax = 1e308;');
  out.push('');
  out.push('// The options of a choice field: labels as the parameter shows them, and each value as JSON text.');
  out.push('struct RigFieldChoices {');
  out.push('    int count;');
  out.push('    const char *const *labels;');
  out.push('    const char *const *values;');
  out.push('};');
  model.choices.forEach((list, i) => {
    out.push(`const char *const kRigChoiceLabels${i}[] = {${list.map((v) => cstr(choiceLabel(v))).join(', ')}};`);
    out.push(`const char *const kRigChoiceValues${i}[] = {${list.map((v) => cstr(choiceJson(v))).join(', ')}};`);
  });
  out.push('const RigFieldChoices kRigFieldChoices[] = {');
  model.choices.forEach((list, i) => out.push(`    {${list.length}, kRigChoiceLabels${i}, kRigChoiceValues${i}},`));
  out.push('};');
  out.push('');
  out.push('// A section of a tab: the tab\'s label, the group parameter\'s name, and its label.');
  out.push('struct RigSection {');
  out.push('    const char *tab, *name, *label;');
  out.push('};');
  out.push('const RigSection kRigSections[] = {');
  for (const s of model.sections) out.push(`    {${cstr(s.tab)}, ${cstr(s.name)}, ${cstr(s.label)}},`);
  out.push('};');
  out.push(`const int kRigSectionCount = ${model.sections.length};`);
  out.push('');
  out.push('// A rig field: its section, parameter name, rig path, label, tooltip, kind (f float, i integer, b boolean, c choice, r RGB, v 3D double), slider range, hard range per component, the factor from the rig\'s unit to the parameter\'s, and its choices (an index of kRigFieldChoices, or -1).');
  out.push('// Ranges are in the parameter\'s unit; the hard range is the rig schema\'s (the limits of lensed_rig_data.json).');
  out.push('struct RigField {');
  out.push('    int section;');
  out.push('    const char *name, *path, *label, *hint;');
  out.push('    char kind;');
  out.push('    double displayMin, displayMax;');
  out.push('    double min[3], max[3];');
  out.push('    double factor;');
  out.push('    int choices;');
  out.push('};');
  out.push('const RigField kRigFields[] = {');
  for (const f of model.fields) {
    const lo = f.lo.map((x) => (x === null ? 'kFieldNoMin' : cnum(x)));
    const hi = f.hi.map((x) => (x === null ? 'kFieldNoMax' : cnum(x)));
    out.push(`    {${f.section}, ${cstr(f.name)}, ${cstr(f.path)}, ${cstr(f.label)}, ${cstr(f.hint)}, '${f.kind}', ${cnum(f.display[0])}, ${cnum(f.display[1])}, {${lo.join(', ')}}, {${hi.join(', ')}}, ${cnum(f.factor)}, ${f.choices}},`);
  }
  out.push('};');
  out.push(`const int kRigFieldCount = ${model.fields.length};`);
  out.push('');
  out.push('// A preset: its name, label, the JSON merge patch of rig overrides it sets, its switch (the Barrel row, or whether the contamination preset draws anything), and its conditions, the rig fields and JSON values the rig must have to match it.');
  out.push('struct RigPresetCondition {');
  out.push('    const char *path, *value;');
  out.push('};');
  out.push('struct RigPreset {');
  out.push('    const char *name, *label, *patch;');
  out.push('    int enabled;');
  out.push('    int first, count;');
  out.push('};');
  for (const [name, p] of Object.entries(model.presets)) {
    out.push(`const RigPresetCondition k${name}PresetConditions[] = {`);
    for (const [path, value] of p.conditions) out.push(`    {${cstr(path)}, ${cstr(value)}},`);
    out.push('};');
    out.push(`const RigPreset k${name}Presets[] = {`);
    for (const it of p.items) out.push(`    {${cstr(it.key)}, ${cstr(it.label)}, ${cstr(it.patch)}, ${it.enabled}, ${it.first}, ${it.count}},`);
    out.push('};');
    out.push(`const int k${name}PresetCount = ${p.items.length};`);
    out.push('');
  }
  out.push('// The choice option of a preset menu for rig fields that match no preset.');
  out.push(`const char *const kCustomPreset = ${cstr('custom')};`);
  out.push('');
  out.push('// The read only squeeze of the Lens section: its label and tooltip.');
  out.push(`const char *const kLensSqueezeLabel = ${cstr(LENS_SQUEEZE.label)};`);
  out.push(`const char *const kLensSqueezeHint = ${cstr(`${LENS_SQUEEZE.tip.replace(/\.$/, '')} (${LENS_SQUEEZE.path}).`)};`);
  out.push('');
  out.push('// The values of the line frequency choice in Hz (flicker.mains.lineHz), and their labels.');
  out.push(`const int kFlickerLineHz[] = {${model.lineHz.join(', ')}};`);
  out.push(`const char *const kFlickerLineLabels[] = {${model.lineHz.map((hz) => cstr(`${hz} Hz`)).join(', ')}};`);
  out.push(`const int kFlickerLineCount = ${model.lineHz.length};`);
  out.push('');
  out.push('// A parameter patched into the rig\'s flicker or sources.track section: name, label, tooltip, rig field, kind (b boolean, d double, i integer, l line frequency choice), default (a choice\'s index), valid range, and slider range.');
  out.push('// The valid range is the rig schema\'s, the same in every host.');
  out.push('struct PluginParam {');
  out.push('    const char *name, *label, *hint, *field;');
  out.push('    char kind;');
  out.push('    double def, lo, hi, displayLo, displayHi;');
  out.push('};');
  for (const [table, list] of [['kFlickerParams', model.flicker], ['kTrackParams', model.track]]) {
    out.push(`const PluginParam ${table}[] = {`);
    for (const p of list) out.push(`    {${cstr(p.name)}, ${cstr(p.label)}, ${cstr(p.hint)}, ${cstr(p.field)}, '${p.kind}', ${cnum(p.def)}, ${cnum(p.lo)}, ${cnum(p.hi)}, ${cnum(p.displayLo)}, ${cnum(p.displayHi)}},`);
    out.push('};');
  }
  const sw = model.switches;
  out.push('');
  out.push('// The effect rows of core/switches.js: each row\'s key and its rig switches, separated by spaces; a row shows on while the rig has its effect on.');
  out.push('struct RowSwitch {');
  out.push('    const char *key, *paths;');
  out.push('};');
  out.push('const RowSwitch kRowSwitches[] = {');
  for (const r of sw.rows) out.push(`    {${cstr(r.key)}, ${cstr(r.paths)}},`);
  out.push('};');
  out.push(`const int kRowSwitchCount = ${sw.rows.length};`);
  out.push('// The rows of lensed_rig_rows_on: a line per row of kRowSwitches in its order, then a line that asks whether the rig names an edge finish.');
  out.push(`const char *const kRowsOnQuery = ${escaped(sw.query)};`);
  out.push('// Rig fields a row writes when it is switched on, beyond its switches: the row, the rig path, and the JSON value.');
  out.push('struct RowOnField {');
  out.push('    const char *key, *path, *value;');
  out.push('};');
  out.push('const RowOnField kRowOnFields[] = {');
  for (const f of sw.rowOn) out.push(`    {${cstr(f.key)}, ${cstr(f.path)}, ${cstr(f.value)}},`);
  out.push('};');
  out.push(`const int kRowOnFieldCount = ${sw.rowOn.length};`);
  out.push('// The edge finish (JSON) the Edge scatter row writes to lens.edgeFinish while no rim, surface, or wall has one.');
  out.push(`const char *const kEdgeScatterFinish = ${cstr(sw.edgeScatterFinish)};`);
  out.push('// The contamination components, whose switches the Contamination row reads under contamination.enabled.');
  out.push(`const char *const kContaminationPaths[] = {${sw.contaminationPaths.map(cstr).join(', ')}};`);
  out.push(`const int kContaminationPathCount = ${sw.contaminationPaths.length};`);
  out.push('// The JSON merge patch of the wear level the Contamination row writes while no component is on (applyWear of core/conditionpresets.js at condition seed 0).');
  out.push(`const char *const kContaminationWearPatch = ${cstr(sw.wearPatch)};`);
  out.push('// The first look of a new instance: the rows switched on over the lens\'s own, whether the plate and the manual source are the sources, the manual source\'s position as a fraction of the frame from its bottom left, and its radius in pixels.');
  out.push(`const char *const kFirstLookRowsOn[] = {${sw.rowsOn.map(cstr).join(', ')}};`);
  out.push(`const int kFirstLookRowsOnCount = ${sw.rowsOn.length};`);
  out.push(`const int kFirstLookPlate = ${sw.plate};`);
  out.push(`const int kFirstLookManual = ${sw.manual};`);
  out.push(`const double kFirstLookManualFrame[2] = {${sw.manualFrame.map(cnum).join(', ')}};`);
  out.push(`const double kFirstLookManualSizePx = ${cnum(sw.manualSizePx)};`);
  out.push('// The library lens a new instance opens, by its path under the lens library.');
  out.push(`const char *const kFirstLookLens = ${cstr(sw.lens)};`);
  out.push('// The scene schema\'s default manual source (defaultManualEmitter of core/scene.js): its intensity, the radiance of its disc, and the whole emitter as JSON.');
  out.push(`const double kManualIntensity = ${cnum(sw.manualEmitter.intensity)};`);
  out.push(`const char *const kManualEmitter = ${cstr(JSON.stringify(sw.manualEmitter))};`);
  return `${out.join('\n')}\n`;
}

// A Rust string literal of ASCII text.
function rstr(text) {
  if (!/^[\x20-\x7e]*$/.test(text)) throw new Error(`not printable ASCII: ${text}`);
  return `"${text.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
}

// A Rust f64 literal, or the constant of a limit the field does not have.
const rnum = (x, none) => (x === null ? none : cnum(x));

// The Rust tables of the After Effects plugin (plugins/ae/src/fields.rs): the same rig fields, choices, limits, and presets as lensed_fields.inc.
export async function fieldsRust() {
  const model = await fieldModel();
  const out = [];
  out.push('// Generated by tools/nuke_panel_data.mjs: the rig fields of the Nuke node\'s tabs (plugins/nuke/lensed_rig_data.json), their limits, and the barrel and contamination presets, for the After Effects plugin.');
  out.push('// tests/nukepanel.test.js fails when this file is out of date.');
  out.push('');
  out.push('// A limit a field does not have.');
  out.push('pub const FIELD_NO_MIN: f64 = -1e308;');
  out.push('pub const FIELD_NO_MAX: f64 = 1e308;');
  out.push('');
  out.push('// The options of a choice field: labels as the parameter shows them, and each value as JSON text.');
  out.push('pub struct RigFieldChoices {');
  out.push('    pub labels: &\'static [&\'static str],');
  out.push('    pub values: &\'static [&\'static str],');
  out.push('}');
  out.push('pub const RIG_FIELD_CHOICES: &[RigFieldChoices] = &[');
  for (const list of model.choices) {
    out.push(`    RigFieldChoices { labels: &[${list.map((v) => rstr(choiceLabel(v))).join(', ')}], values: &[${list.map((v) => rstr(choiceJson(v))).join(', ')}] },`);
  }
  out.push('];');
  out.push('');
  out.push('// A section of a tab: the tab\'s label, the group parameter\'s name, and its label.');
  out.push('pub struct RigSection {');
  out.push('    pub tab: &\'static str,');
  out.push('    pub name: &\'static str,');
  out.push('    pub label: &\'static str,');
  out.push('}');
  out.push('pub const RIG_SECTIONS: &[RigSection] = &[');
  for (const s of model.sections) out.push(`    RigSection { tab: ${rstr(s.tab)}, name: ${rstr(s.name)}, label: ${rstr(s.label)} },`);
  out.push('];');
  out.push('');
  out.push('// A rig field: its section, parameter name, rig path, label, tooltip, kind (f float, i integer, b boolean, c choice, r RGB, v 3D double), slider range, hard range per component, the factor from the rig\'s unit to the parameter\'s, and its choices (an index of RIG_FIELD_CHOICES, or -1).');
  out.push('// Ranges are in the parameter\'s unit; the hard range is the rig schema\'s (the limits of lensed_rig_data.json).');
  out.push('pub struct RigField {');
  out.push('    pub section: usize,');
  out.push('    pub name: &\'static str,');
  out.push('    pub path: &\'static str,');
  out.push('    pub label: &\'static str,');
  out.push('    pub hint: &\'static str,');
  out.push('    pub kind: u8,');
  out.push('    pub display_min: f64,');
  out.push('    pub display_max: f64,');
  out.push('    pub min: [f64; 3],');
  out.push('    pub max: [f64; 3],');
  out.push('    pub factor: f64,');
  out.push('    pub choices: i32,');
  out.push('}');
  out.push('pub const RIG_FIELDS: &[RigField] = &[');
  for (const f of model.fields) {
    const lo = f.lo.map((x) => rnum(x, 'FIELD_NO_MIN'));
    const hi = f.hi.map((x) => rnum(x, 'FIELD_NO_MAX'));
    out.push(`    RigField { section: ${f.section}, name: ${rstr(f.name)}, path: ${rstr(f.path)}, label: ${rstr(f.label)}, hint: ${rstr(f.hint)}, kind: b'${f.kind}', display_min: ${cnum(f.display[0])}, display_max: ${cnum(f.display[1])}, min: [${lo.join(', ')}], max: [${hi.join(', ')}], factor: ${cnum(f.factor)}, choices: ${f.choices} },`);
  }
  out.push('];');
  out.push('');
  out.push('// A preset: its name, label, the JSON merge patch of rig overrides it sets, its switch (the Barrel row, or whether the contamination preset draws anything), and its conditions, the rig fields and JSON values the rig must have to match it.');
  out.push('pub struct RigPresetCondition {');
  out.push('    pub path: &\'static str,');
  out.push('    pub value: &\'static str,');
  out.push('}');
  out.push('pub struct RigPreset {');
  out.push('    pub name: &\'static str,');
  out.push('    pub label: &\'static str,');
  out.push('    pub patch: &\'static str,');
  out.push('    pub enabled: bool,');
  out.push('    pub first: usize,');
  out.push('    pub count: usize,');
  out.push('}');
  for (const [name, p] of Object.entries(model.presets)) {
    const upper = name.toUpperCase();
    out.push(`pub const ${upper}_PRESET_CONDITIONS: &[RigPresetCondition] = &[`);
    for (const [path, value] of p.conditions) out.push(`    RigPresetCondition { path: ${rstr(path)}, value: ${rstr(value)} },`);
    out.push('];');
    out.push(`pub const ${upper}_PRESETS: &[RigPreset] = &[`);
    for (const it of p.items) out.push(`    RigPreset { name: ${rstr(it.key)}, label: ${rstr(it.label)}, patch: ${rstr(it.patch)}, enabled: ${it.enabled ? 'true' : 'false'}, first: ${it.first}, count: ${it.count} },`);
    out.push('];');
    out.push('');
  }
  out.push('// The choice option of a preset menu for rig fields that match no preset.');
  out.push(`pub const CUSTOM_PRESET: &str = ${rstr('custom')};`);
  out.push('');
  out.push('// The read only squeeze of the Lens section: its label and tooltip.');
  out.push(`pub const LENS_SQUEEZE_LABEL: &str = ${rstr(LENS_SQUEEZE.label)};`);
  out.push(`pub const LENS_SQUEEZE_HINT: &str = ${rstr(`${LENS_SQUEEZE.tip.replace(/\.$/, '')} (${LENS_SQUEEZE.path}).`)};`);
  out.push('');
  out.push('// The values of the line frequency choice in Hz (flicker.mains.lineHz), and their labels.');
  out.push(`pub const FLICKER_LINE_HZ: &[i64] = &[${model.lineHz.join(', ')}];`);
  out.push(`pub const FLICKER_LINE_LABELS: &[&str] = &[${model.lineHz.map((hz) => rstr(`${hz} Hz`)).join(', ')}];`);
  out.push('');
  out.push('// A parameter patched into the rig\'s flicker or sources.track section: name, label, tooltip, rig field, kind (b boolean, d double, i integer, l line frequency choice), default (a choice\'s index), valid range, and slider range.');
  out.push('// The valid range is the rig schema\'s, the same in every host.');
  out.push('pub struct PluginParam {');
  out.push('    pub name: &\'static str,');
  out.push('    pub label: &\'static str,');
  out.push('    pub hint: &\'static str,');
  out.push('    pub field: &\'static str,');
  out.push('    pub kind: u8,');
  out.push('    pub def: f64,');
  out.push('    pub lo: f64,');
  out.push('    pub hi: f64,');
  out.push('    pub display_lo: f64,');
  out.push('    pub display_hi: f64,');
  out.push('}');
  for (const [table, list] of [['FLICKER_PARAMS', model.flicker], ['TRACK_PARAMS', model.track]]) {
    out.push(`pub const ${table}: &[PluginParam] = &[`);
    for (const p of list) out.push(`    PluginParam { name: ${rstr(p.name)}, label: ${rstr(p.label)}, hint: ${rstr(p.hint)}, field: ${rstr(p.field)}, kind: b'${p.kind}', def: ${cnum(p.def)}, lo: ${cnum(p.lo)}, hi: ${cnum(p.hi)}, display_lo: ${cnum(p.displayLo)}, display_hi: ${cnum(p.displayHi)} },`);
    out.push('];');
  }
  const sw = model.switches;
  out.push('');
  out.push('// The effect rows of core/switches.js: each row\'s key and its rig switches, separated by spaces; a row shows on while the rig has its effect on.');
  out.push('pub struct RowSwitch {');
  out.push('    pub key: &\'static str,');
  out.push('    pub paths: &\'static str,');
  out.push('}');
  out.push('pub const ROW_SWITCHES: &[RowSwitch] = &[');
  for (const r of sw.rows) out.push(`    RowSwitch { key: ${rstr(r.key)}, paths: ${rstr(r.paths)} },`);
  out.push('];');
  out.push('// The rows of lensed_rig_rows_on: a line per row of ROW_SWITCHES in its order, then a line that asks whether the rig names an edge finish.');
  out.push(`pub const ROWS_ON_QUERY: &str = ${escaped(sw.query)};`);
  out.push('// Rig fields a row writes when it is switched on, beyond its switches: the row, the rig path, and the JSON value.');
  out.push('pub struct RowOnField {');
  out.push('    pub key: &\'static str,');
  out.push('    pub path: &\'static str,');
  out.push('    pub value: &\'static str,');
  out.push('}');
  out.push('pub const ROW_ON_FIELDS: &[RowOnField] = &[');
  for (const f of sw.rowOn) out.push(`    RowOnField { key: ${rstr(f.key)}, path: ${rstr(f.path)}, value: ${rstr(f.value)} },`);
  out.push('];');
  out.push('// The edge finish (JSON) the Edge scatter row writes to lens.edgeFinish while no rim, surface, or wall has one.');
  out.push(`pub const EDGE_SCATTER_FINISH: &str = ${rstr(sw.edgeScatterFinish)};`);
  out.push('// The contamination components, whose switches the Contamination row reads under contamination.enabled.');
  out.push(`pub const CONTAMINATION_PATHS: &[&str] = &[${sw.contaminationPaths.map(rstr).join(', ')}];`);
  out.push('// The JSON merge patch of the wear level the Contamination row writes while no component is on (applyWear of core/conditionpresets.js at condition seed 0).');
  out.push(`pub const CONTAMINATION_WEAR_PATCH: &str = ${rstr(sw.wearPatch)};`);
  out.push('// The first look of a new instance: the rows switched on over the lens\'s own, whether the plate and the manual source are the sources, the manual source\'s position as a fraction of the frame from its bottom left, and its radius in pixels.');
  out.push(`pub const FIRST_LOOK_ROWS_ON: &[&str] = &[${sw.rowsOn.map(rstr).join(', ')}];`);
  out.push(`pub const FIRST_LOOK_PLATE: bool = ${sw.plate ? 'true' : 'false'};`);
  out.push(`pub const FIRST_LOOK_MANUAL: bool = ${sw.manual ? 'true' : 'false'};`);
  out.push(`pub const FIRST_LOOK_MANUAL_FRAME: [f64; 2] = [${sw.manualFrame.map(cnum).join(', ')}];`);
  out.push(`pub const FIRST_LOOK_MANUAL_SIZE_PX: f64 = ${cnum(sw.manualSizePx)};`);
  out.push('// The library lens a new instance opens, by its path under the lens library.');
  out.push(`pub const FIRST_LOOK_LENS: &str = ${rstr(sw.lens)};`);
  out.push('// The scene schema\'s default manual source (defaultManualEmitter of core/scene.js): its intensity, the radiance of its disc, and the whole emitter as JSON.');
  out.push(`pub const MANUAL_INTENSITY: f64 = ${cnum(sw.manualEmitter.intensity)};`);
  out.push(`pub const MANUAL_EMITTER: &str = ${rstr(JSON.stringify(sw.manualEmitter))};`);
  return `${out.join('\n')}\n`;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const path = join(ROOT, 'plugins', 'nuke', 'lensed_rig_data.json');
  writeFileSync(path, await panelData());
  console.log(`wrote ${path}`);
  const inc = join(ROOT, 'plugins', 'ofx', 'src', 'lensed_fields.inc');
  writeFileSync(inc, await fieldsInclude());
  console.log(`wrote ${inc}`);
  const rs = join(ROOT, 'plugins', 'ae', 'src', 'fields.rs');
  writeFileSync(rs, await fieldsRust());
  console.log(`wrote ${rs}`);
}
