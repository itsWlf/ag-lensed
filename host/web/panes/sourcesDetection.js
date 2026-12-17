// Detection and Frame sections of the sources pane (panes/sourcesPane.js): the sources settings, the signatures an extraction is valid for, and the extraction of a single plate.

import { emittersFromLuminance, imageScale } from '../../../core/sources.js';
import { scrub } from '../ui/scrub.js';
import { group, props } from '../ui/layout.js';
import { costLabel } from '../ui/costs.js';
import { extension } from '../io/files.js';
import { sidecar } from '../io/sidecar.js';
import { hostBlock } from './hostSources.js';
import { SOURCE_MODE_LABELS, plateMode } from './sourceChoice.js';

// Adds the Detection and Frame sections to pane, the object the modules of the sources pane share.
export function installDetection(pane, app) {
  Object.assign(pane, { extractionSignature, lensSignature, exrSignature, scheduleExtract, exrEmitters, cameraMatrix });

  const thresholdField = scrub({
    value: app.doc.sources.threshold, log: true, digits: 4, min: 1e-6, doc: 'sources.threshold',
    onChange: (v) => app.edit((d) => { d.sources.threshold = v; }, 'sources.threshold'),
  });
  const sourceField = (key, opts) => scrub({
    value: app.doc.sources[key], ...opts,
    onChange: (v) => app.edit((d) => { d.sources[key] = v; }, 'sources.' + key),
  });
  const minPixelsField = sourceField('minPixels', { doc: 'sources.minPixels', integer: true, step: 0.2, min: 1 });
  const gainField = sourceField('gain', { doc: 'sources.gain', log: true, digits: 3, min: 0, max: 1e6 });
  const maxEmittersField = sourceField('maxEmitters', { doc: 'sources.maxEmitters', integer: true, step: 2, min: 1, max: 100000 });
  const distanceField = sourceField('assumedDistanceMm', { doc: 'sources.assumedDistanceMm', log: true, digits: 4, min: 1 });
  const overscanField = sourceField('overscan', { doc: 'sources.overscan', step: 0.005, digits: 3, min: 0, max: 4 });
  const detectGroup = group('src.detect', 'Detection');
  detectGroup.body.append(props([
    ['threshold', thresholdField.el],
    ['gain', gainField.el],
    ['min pixels', minPixelsField.el],
    [costLabel('max emitters', 'sources.maxEmitters'), maxEmittersField.el],
    ['distance (mm)', distanceField.el],
  ]));
  // The border around the frame (sources.overscan) shapes the view and the manual placement as well as the plate's edge estimate, so it shows in every Sources choice.
  const frameGroup = group('src.frame', 'Frame');
  frameGroup.body.append(props([['overscan', overscanField.el]]));
  let extractTimer = 0;
  pane.extractSig = '';
  let extractSeq = 0;

  // Extraction.

  // Fields extraction reads besides the lens: mode, threshold, and the rest of sources, the sensor format, and camera.sceneUnitToMm.
  // The pinhole model extraction uses maps a pixel to a direction from the sensor's physical width and height and the image scale for sources.assumedDistanceMm (core/sources.js imageScale), which reads the lens, sensor.z, and sensor.focusDistanceMm; sensorFormat has the focus distance and lensSignature below has the lens and z.
  function extractionSignature() {
    const r = app.rig;
    // sources.usd.frame is left out: in a USD sequence the frame is the playhead, and outside one extractUsd reads it directly.
    const usd = r.sources.usd ? { ...r.sources.usd, frame: null } : null;
    return JSON.stringify([{ ...r.sources, track: null, usd }, sensorFormat(r), r.camera]);
  }

  // The sensor fields extraction reads: its physical size, resolution, and the focus distance the user set, all independent of the lens.
  function sensorFormat(r) {
    const { width, height, cols, rows, focusDistanceMm } = r.sensor;
    return [width, height, cols, rows, focusDistanceMm];
  }

  // The lens surfaces extraction also reads, through the pinhole mapping from a pixel to a direction: left out of trackSignature below, since a Track run keeps the directions it measured (docs/TRACKING.md, Rig changes).
  // The resolved sensor z (sensorGeometry) is the lens's own back focal distance for the rig's focus distance, so it belongs here too, not in extractionSignature.
  function lensSignature(r) {
    const surfaces = r.lens.surfaces.map((s) => [s.radius, s.radiusX, s.radiusY, s.axis, s.thickness, s.glass, s.semiDiameter, s.type]);
    return JSON.stringify([surfaces, r.sensor.z]);
  }

  function signature() {
    return extractionSignature() + lensSignature(app.rig);
  }

  // EXR settings outside the rig that change the extracted emitters.
  function exrSignature() {
    return JSON.stringify([pane.exr.position, pane.exr.color, pane.presetSel.value, pane.cameraText.value, pane.exr.inputSpace]);
  }

  // The camera to world matrix typed or read from USD: 16 numbers, null when the field is empty.
  // Throws when the field holds something other than 16 numbers.
  function cameraMatrix() {
    const text = pane.cameraText.value.trim();
    if (!text) return null;
    const numbers = (text.match(/[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g) || []).map(Number);
    if (numbers.length !== 16 || !numbers.every(Number.isFinite)) throw new Error(`camera: expected 16 numbers, found ${numbers.length}`);
    return numbers;
  }

  function scheduleExtract(delay = 40) {
    clearTimeout(extractTimer);
    extractTimer = setTimeout(extract, delay);
  }

  async function extract() {
    if (app.sequence) {
      pane.refreshSequence();
      return;
    }
    const plate = app.plate;
    if (!plate) return;
    // In a host window whose Sources choice is the 3D scene or the manual source, the plate is the backdrop only.
    if (!hostBlock(pane.hostKind).extractPlate) return;
    const sig = signature() + (plate.kind === 'exr' ? exrSignature() : '');
    if (sig === pane.extractSig) return;
    pane.extractSig = sig;
    const seq = ++extractSeq;
    // The mode the plate is read in; with Sources on 3D the plate is the backdrop only.
    const mode = plateMode(app.rig.sources.mode);
    if (!mode) {
      pane.setInputEmitters([]);
      return;
    }
    if (plate.kind === 'browser') {
      if (mode !== 'luminance') {
        pane.note(`Sources is ${SOURCE_MODE_LABELS[app.rig.sources.mode]}. A ${extension(plate.name).toUpperCase()} plate extracts its sources from luminance only.`);
        pane.setInputEmitters([]);
        return;
      }
      pane.note('');
      try {
        const t0 = performance.now();
        const list = emittersFromLuminance({ width: plate.width, height: plate.height, data: plate.data }, app.rig);
        pane.setInputEmitters(list);
        app.status(`Extracted ${list.length} emitters in ${(performance.now() - t0).toFixed(0)} ms`, false, 'extract');
      } catch (err) {
        app.status('Extraction failed: ' + err.message, true, 'extract');
      }
    } else if (plate.kind === 'exr') {
      try {
        app.status('Extracting emitters through the sidecar', false, 'extract');
        const res = await exrEmitters(null);
        if (seq !== extractSeq) return;
        // The sources of a plate closed or replaced meanwhile are not this session's.
        if (app.plate !== plate) {
          pane.extractSig = '';
          return;
        }
        pane.setInputEmitters(res.emitters || []);
        app.status(`Extracted ${(res.emitters || []).length} emitters (${res.mode}, ${res.colorspace})`, false, 'extract');
        if (!pane.exr.used || !app.plate.display) pane.loadExrPreview();
      } catch (err) {
        if (seq !== extractSeq) return;
        pane.extractSig = '';
        if (app.plate !== plate) return;
        app.status(err.message, true, 'extract');
        if (/cameraToWorld/.test(err.message)) pane.note('This EXR has no camera matrix. Paste the camera to world matrix in the camera row, or read it from a USD stage with the camera button.');
      }
    }
  }

  // Extracts an EXR, or one frame of an EXR sequence, through the sidecar, passing the colorspace hint read with the info.
  // The rig is sent with sources.mode set to the mode the plate is read in (plateMode), luminance for Plate + 3D.
  async function exrEmitters(frameNo) {
    // The sidecar cannot evaluate catalog glasses, so the paraxial efl and eflX from core/sensor.js and the image scale at sources.assumedDistanceMm (imageScale in core/sources.js) are passed along.
    const mode = plateMode(app.rig.sources.mode) || 'luminance';
    const position = mode === 'position';
    const rig = mode === app.rig.sources.mode ? app.rig : { ...app.rig, sources: { ...app.rig.sources, mode } };
    const scale = app.paraxial ? imageScale(app.rig, app.rig.sources.assumedDistanceMm) : null;
    const res = await sidecar.exrEmitters(pane.exr.path, rig, { position: pane.exr.position, color: pane.exr.color }, app.paraxial?.efl, {
      frame: frameNo, colorspace: pane.colorspaceOf(pane.exr.info), inputSpace: pane.exr.inputSpace, preset: pane.presetSel.value || null, cameraToWorld: position ? cameraMatrix() : null, eflXMm: app.paraxial?.eflX, imageScaleMm: scale,
    });
    pane.showUsedChannels(res.channels);
    return res;
  }

  Object.assign(pane, { thresholdField, minPixelsField, gainField, maxEmittersField, distanceField, overscanField, detectGroup, frameGroup });
}
